//! HTTP client for the graph service API (`docs/contracts.md`, section 2).
//! Bodies are rkyv with a graph of the same schema, JSON with any other
//! (contract 1.3). Every call records its wall time in a caller-owned
//! [`CallStats`] so `/plan` can report `timing.graph_ms` / `timing.graph_calls`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Bytes};
use hyper::{header, Method, Request, StatusCode};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use percent_encoding::{utf8_percent_encode, PercentEncode, NON_ALPHANUMERIC};
use tm_contract::graph::{
    CalendarResponse, FeedInfo, PatternsByStopsRequest, PatternsByStopsResponse, RoutesResponse,
    StopsResponse, TripSegmentsRequest, TripSegmentsResponse,
};
use tm_contract::http::{WireFormat, RKYV_MEDIA_TYPE, SCHEMA_HEADER};
use tm_contract::mobility::{StopDetail, TripDetail, TripsQuery, TripsResponse};
use tm_contract::wire::{encode, AlignedVec, ValidatedArchive, WireType, RKYV_SCHEMA};
use tm_contract::{ErrorBody, ErrorDetail};

/// Largest response body read from a graph.
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

/// Wall time and count of graph calls made on behalf of one request, with
/// a per-call breakdown for logging. Calls to several graphs may run in
/// parallel: each task fills its own `CallStats`, then they are merged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallStats {
    pub calls: u32,
    /// Sum of the calls' wall times.
    pub elapsed: Duration,
    /// `(graph label, endpoint, wall time)` per call, in call order. The
    /// endpoint is as in [`endpoint`].
    pub per_call: Vec<(String, String, Duration)>,
}

impl CallStats {
    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed.as_millis() as u64
    }

    fn record(&mut self, graph: &str, path: &str, elapsed: Duration) {
        self.calls += 1;
        self.elapsed += elapsed;
        self.per_call.push((graph.to_string(), endpoint(path).to_string(), elapsed));
    }

    /// Appends the calls of `other` (e.g. a parallel task's stats).
    pub fn merge(&mut self, other: CallStats) {
        self.calls += other.calls;
        self.elapsed += other.elapsed;
        self.per_call.extend(other.per_call);
    }

    /// `(calls, summed wall time)` per graph label.
    pub fn per_graph(&self) -> BTreeMap<String, (u32, Duration)> {
        let mut out: BTreeMap<String, (u32, Duration)> = BTreeMap::new();
        for (graph, _, d) in &self.per_call {
            let e = out.entry(graph.clone()).or_default();
            e.0 += 1;
            e.1 += *d;
        }
        out
    }

    /// `actv-aut:calendar=1.2 actv-aut:patterns-by-stops=3.4 ...`
    /// (milliseconds); the graph prefix is left out for unlabelled clients.
    pub fn breakdown(&self) -> String {
        self.per_call
            .iter()
            .map(|(graph, endpoint, d)| {
                let ms = d.as_secs_f64() * 1000.0;
                if graph.is_empty() {
                    format!("{endpoint}={ms:.1}")
                } else {
                    format!("{graph}:{endpoint}={ms:.1}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The first part of a path after `/v1/`, e.g. `patterns-by-stops`: this goes to
/// the log, and the rest can name the trip that somebody is on.
fn endpoint(path: &str) -> &str {
    let path = path.strip_prefix("/v1/").unwrap_or(path.trim_start_matches('/'));
    path.split(['/', '?']).next().unwrap_or(path)
}

/// A failed graph call: transport error, timeout, non-2xx, or bad body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphError {
    /// Label of the client (graph id), may be empty.
    pub graph: String,
    pub path: String,
    pub message: String,
    /// Of an answer other than 200.
    pub status: Option<StatusCode>,
    /// The error body of a graph that answered with an error.
    pub answer: Option<ErrorDetail>,
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.graph.is_empty() {
            write!(f, "graph {}: {}", self.path, self.message)
        } else {
            write!(f, "graph {} {}: {}", self.graph, self.path, self.message)
        }
    }
}

impl std::error::Error for GraphError {}

impl GraphError {
    /// The error for the log: without the path and the text of the graph, which
    /// can name a trip or a stop that somebody asked about.
    pub fn for_log(&self) -> String {
        let endpoint = endpoint(&self.path);
        match (self.status, &self.answer) {
            (Some(status), Some(e)) => format!("graph {} {endpoint}: HTTP {status}: {:?}", self.graph, e.code),
            (Some(status), None) => format!("graph {} {endpoint}: HTTP {status}", self.graph),
            (None, _) => format!("graph {} {endpoint}: {}", self.graph, self.message),
        }
    }
}

#[derive(Clone)]
pub struct GraphClient {
    /// Graph id used in [`CallStats`] and errors (empty: unlabelled).
    label: String,
    base_url: String,
    timeout: Duration,
    http: Client<HttpConnector, Full<Bytes>>,
    /// The graph has answered in rkyv, so request bodies are sent in rkyv too.
    speaks_rkyv: Arc<AtomicBool>,
    /// Calls and failures of all clones.
    counts: Arc<[AtomicU64; 2]>,
}

/// A 200 answer, not decoded yet.
struct Reply {
    format: WireFormat,
    body: AlignedVec,
}

impl Reply {
    fn into_value<T: WireType>(self) -> Result<T, String> {
        match self.format {
            WireFormat::Json => serde_json::from_slice(&self.body).map_err(|e| e.to_string()),
            WireFormat::Rkyv => ValidatedArchive::<T>::new(self.body)
                .and_then(|archive| archive.to_value())
                .map_err(|e| e.to_string()),
        }
    }

    /// For answers that are read in place; a JSON one is archived here, so
    /// that the caller has a single form to read.
    fn into_archive<T: WireType>(self) -> Result<ValidatedArchive<T>, String> {
        match self.format {
            WireFormat::Json => {
                let value: T = serde_json::from_slice(&self.body).map_err(|e| e.to_string())?;
                ValidatedArchive::from_value(&value)
            }
            WireFormat::Rkyv => ValidatedArchive::new(self.body),
        }
        .map_err(|e| e.to_string())
    }
}

impl fmt::Debug for GraphClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphClient")
            .field("label", &self.label)
            .field("base_url", &self.base_url)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl GraphClient {
    /// `base_url` like `http://127.0.0.1:8081` (a trailing `/` is ignored).
    pub fn new(base_url: &str, timeout: Duration) -> GraphClient {
        GraphClient {
            label: String::new(),
            base_url: base_url.trim_end_matches('/').to_string(),
            timeout,
            http: Client::builder(TokioExecutor::new()).build_http(),
            speaks_rkyv: Arc::default(),
            counts: Arc::default(),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The same client, reporting its calls under `label` (the graph id).
    pub fn labelled(mut self, label: &str) -> GraphClient {
        self.label = label.to_string();
        self
    }

    /// Calls to the graph, and those that failed.
    pub fn counts(&self) -> (u64, u64) {
        (self.counts[0].load(Relaxed), self.counts[1].load(Relaxed))
    }

    /// The page of `/metrics`.
    pub async fn metrics(&self, stats: &mut CallStats) -> Result<String, GraphError> {
        let reply = self.send(Method::GET, "/metrics", None::<&()>, stats).await?;
        Ok(String::from_utf8_lossy(&reply.body).into_owned())
    }

    pub async fn feed(&self, stats: &mut CallStats) -> Result<FeedInfo, GraphError> {
        self.get("/v1/feed", stats).await
    }

    pub async fn stops(&self, stats: &mut CallStats) -> Result<StopsResponse, GraphError> {
        self.get("/v1/stops", stats).await
    }

    pub async fn routes(&self, stats: &mut CallStats) -> Result<RoutesResponse, GraphError> {
        self.get("/v1/routes", stats).await
    }

    pub async fn calendar(
        &self,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        stats: &mut CallStats,
    ) -> Result<CalendarResponse, GraphError> {
        self.get(&format!("/v1/calendar?from={from}&to={to}"), stats).await
    }

    pub async fn patterns_by_stops(
        &self,
        request: &PatternsByStopsRequest,
        stats: &mut CallStats,
    ) -> Result<ValidatedArchive<PatternsByStopsResponse>, GraphError> {
        let path = "/v1/patterns-by-stops";
        let reply = self.send(Method::POST, path, Some(request), stats).await?;
        reply.into_archive().map_err(|e| self.bad_body(path, e))
    }

    pub async fn trip_segments(
        &self,
        request: &TripSegmentsRequest,
        stats: &mut CallStats,
    ) -> Result<TripSegmentsResponse, GraphError> {
        self.post("/v1/trip-segments", request, stats).await
    }

    pub async fn trips(
        &self,
        query: &TripsQuery,
        stats: &mut CallStats,
    ) -> Result<TripsResponse, GraphError> {
        let mut path = format!("/v1/trips?limit={}", query.limit);
        if let Some(date) = query.date {
            path += &format!("&date={date}");
        }
        if let Some(id) = &query.route_id {
            path += &format!("&route_id={}", encoded(id));
        }
        if let Some(direction) = query.direction_id {
            path += &format!("&direction_id={direction}");
        }
        if let Some(id) = &query.after {
            path += &format!("&after={}", encoded(id));
        }
        self.get(&path, stats).await
    }

    pub async fn trip_detail(
        &self,
        trip_id: &str,
        date: Option<chrono::NaiveDate>,
        stats: &mut CallStats,
    ) -> Result<TripDetail, GraphError> {
        let mut path = format!("/v1/trips/{}", encoded(trip_id));
        if let Some(date) = date {
            path += &format!("?date={date}");
        }
        self.get(&path, stats).await
    }

    pub async fn stop_detail(
        &self,
        stop_id: &str,
        date: chrono::NaiveDate,
        stats: &mut CallStats,
    ) -> Result<StopDetail, GraphError> {
        let path = format!("/v1/stops/{}?date={date}", encoded(stop_id));
        self.get(&path, stats).await
    }

    /// `GET path` (with its query) of any graph API endpoint.
    pub async fn get<T: WireType>(
        &self,
        path: &str,
        stats: &mut CallStats,
    ) -> Result<T, GraphError> {
        let reply = self.send(Method::GET, path, None::<&()>, stats).await?;
        reply.into_value().map_err(|e| self.bad_body(path, e))
    }

    /// `POST path` of any graph API endpoint.
    pub async fn post<B: WireType, T: WireType>(
        &self,
        path: &str,
        body: &B,
        stats: &mut CallStats,
    ) -> Result<T, GraphError> {
        let reply = self.send(Method::POST, path, Some(body), stats).await?;
        reply.into_value().map_err(|e| self.bad_body(path, e))
    }

    fn error(&self, path: &str, message: String) -> GraphError {
        GraphError {
            graph: self.label.clone(),
            path: path.to_string(),
            message,
            status: None,
            answer: None,
        }
    }

    /// The error of a call that counts as failed.
    fn failure(&self, path: &str, message: String) -> GraphError {
        self.counts[1].fetch_add(1, Relaxed);
        self.error(path, message)
    }

    /// The error for a 200 answer to `path` that breaks the contract.
    pub fn bad_body(&self, path: &str, error: impl fmt::Display) -> GraphError {
        self.failure(path, format!("invalid response body: {error}"))
    }

    /// One call: the 200 reply, or an error for anything else. A graph that
    /// no longer reads our rkyv (restarted in another version) refuses the
    /// body with 400; it gets the same request again in JSON.
    async fn send<B: WireType>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        stats: &mut CallStats,
    ) -> Result<Reply, GraphError> {
        let fail = |message: String| self.failure(path, message);
        let mut binary = body.is_some() && self.speaks_rkyv.load(Relaxed);
        loop {
            let bytes = match body {
                None => Bytes::new(),
                Some(b) if binary => Bytes::from_owner(encode(b).map_err(|e| fail(e.to_string()))?),
                Some(b) => Bytes::from(serde_json::to_vec(b).map_err(|e| fail(e.to_string()))?),
            };
            let content_type = if binary {
                RKYV_MEDIA_TYPE
            } else {
                "application/json"
            };
            let request = Request::builder()
                .method(&method)
                .uri(format!("{}{}", self.base_url, path))
                .header(header::CONTENT_TYPE, content_type)
                .header(header::ACCEPT, "application/x-rkyv, application/json;q=0.9")
                .header(SCHEMA_HEADER, RKYV_SCHEMA)
                .body(Full::new(bytes))
                .map_err(|e| fail(e.to_string()))?;

            let started = Instant::now();
            let outcome = tokio::time::timeout(self.timeout, self.exchange(request)).await;
            stats.record(&self.label, path, started.elapsed());
            self.counts[0].fetch_add(1, Relaxed);

            let (status, reply) = match outcome {
                Err(_) => return Err(fail(format!("timed out after {:?}", self.timeout))),
                Ok(result) => result.map_err(fail)?,
            };
            if status == StatusCode::BAD_REQUEST && binary {
                self.speaks_rkyv.store(false, Relaxed);
                binary = false;
                continue;
            }
            if status != StatusCode::OK {
                let answer = serde_json::from_slice::<ErrorBody>(&reply.body)
                    .ok()
                    .map(|b| b.error);
                let detail = match &answer {
                    Some(e) => format!("{:?}: {}", e.code, e.message),
                    None => String::from_utf8_lossy(&reply.body).chars().take(200).collect(),
                };
                let message = format!("HTTP {status}: {detail}");
                // A client can ask for a trip that the graph does not have, and an
                // older graph has no metrics.
                let can_refuse = ["/v1/trips", "/v1/stops/", "/metrics"].iter().any(|p| path.starts_with(p));
                let is_good = can_refuse && status.is_client_error() && answer.is_some();
                let error = if is_good { self.error(path, message) } else { fail(message) };
                return Err(GraphError { status: Some(status), answer, ..error });
            }
            if reply.format == WireFormat::Rkyv {
                self.speaks_rkyv.store(true, Relaxed);
            }
            return Ok(reply);
        }
    }

    /// Sends `request` and reads the whole answer into one aligned buffer, so
    /// that an archive can be used where it arrived.
    async fn exchange(&self, request: Request<Full<Bytes>>) -> Result<(StatusCode, Reply), String> {
        let response = self
            .http
            .request(request)
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status();
        let format = WireFormat::of_body(response.headers());
        let mut incoming = response.into_body();
        let announced = incoming.size_hint().lower().min(MAX_RESPONSE_BYTES as u64);
        let mut body = AlignedVec::with_capacity(announced as usize);
        while let Some(frame) = incoming.frame().await {
            if let Ok(data) = frame.map_err(|e| e.to_string())?.into_data() {
                if body.len() + data.len() > MAX_RESPONSE_BYTES {
                    return Err(format!("response larger than {MAX_RESPONSE_BYTES} bytes"));
                }
                body.extend_from_slice(&data);
            }
        }
        Ok((status, Reply { format, body }))
    }
}

/// An id as one path segment or query value: ids can hold any character.
fn encoded(id: &str) -> PercentEncode<'_> {
    utf8_percent_encode(id, NON_ALPHANUMERIC)
}
