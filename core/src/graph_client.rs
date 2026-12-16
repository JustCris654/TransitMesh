//! HTTP client for the graph service API (`docs/contracts.md`, section 2).
//! Every call records its wall time in a caller-owned [`CallStats`] so `/plan`
//! can report `timing.graph_ms` / `timing.graph_calls`.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use tm_contract::graph::{
    CalendarResponse, FeedInfo, PatternsByStopsRequest, PatternsByStopsResponse, RoutesResponse,
    StopsResponse, TripSegmentsRequest, TripSegmentsResponse,
};
use tm_contract::{Bbox, ErrorBody, Health};
use serde::de::DeserializeOwned;
use serde::Serialize;

/// Wall time and count of graph calls made on behalf of one request, with
/// a per-call breakdown for logging. Calls to several graphs may run in
/// parallel: each task fills its own `CallStats`, then they are merged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallStats {
    pub calls: u32,
    /// Sum of the calls' wall times.
    pub elapsed: Duration,
    /// `(graph label, endpoint, wall time)` per call, in call order. The
    /// endpoint is the path without `/v1/` and query, e.g. `patterns-by-stops`.
    pub per_call: Vec<(String, String, Duration)>,
}

impl CallStats {
    pub fn elapsed_ms(&self) -> u64 {
        self.elapsed.as_millis() as u64
    }

    fn record(&mut self, graph: &str, path: &str, elapsed: Duration) {
        let endpoint = path.split('?').next().unwrap_or(path);
        let endpoint = endpoint.strip_prefix("/v1/").unwrap_or(endpoint);
        self.calls += 1;
        self.elapsed += elapsed;
        self.per_call.push((
            graph.to_string(),
            endpoint.trim_start_matches('/').to_string(),
            elapsed,
        ));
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

    /// Calls of one endpoint to one graph.
    pub fn count(&self, graph: &str, endpoint: &str) -> u32 {
        self.per_call
            .iter()
            .filter(|(g, e, _)| g == graph && e == endpoint)
            .count() as u32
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

/// A failed graph call: transport error, timeout, non-2xx, or bad body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphError {
    /// Label of the client (graph id), may be empty.
    pub graph: String,
    pub path: String,
    pub message: String,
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

#[derive(Clone)]
pub struct GraphClient {
    /// Graph id used in [`CallStats`] and errors (empty: unlabelled).
    label: String,
    base_url: String,
    timeout: Duration,
    http: Client<HttpConnector, Full<Bytes>>,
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

    pub fn label(&self) -> &str {
        &self.label
    }

    pub async fn health(&self, stats: &mut CallStats) -> Result<Health, GraphError> {
        self.call(Method::GET, "/health".into(), None::<&()>, stats)
            .await
    }

    pub async fn feed(&self, stats: &mut CallStats) -> Result<FeedInfo, GraphError> {
        self.call(Method::GET, "/v1/feed".into(), None::<&()>, stats)
            .await
    }

    pub async fn stops(
        &self,
        bbox: Option<Bbox>,
        stats: &mut CallStats,
    ) -> Result<StopsResponse, GraphError> {
        let path = match bbox {
            Some([a, b, c, d]) => format!("/v1/stops?bbox={a},{b},{c},{d}"),
            None => "/v1/stops".into(),
        };
        self.call(Method::GET, path, None::<&()>, stats).await
    }

    pub async fn routes(&self, stats: &mut CallStats) -> Result<RoutesResponse, GraphError> {
        self.call(Method::GET, "/v1/routes".into(), None::<&()>, stats)
            .await
    }

    pub async fn calendar(
        &self,
        from: chrono::NaiveDate,
        to: Option<chrono::NaiveDate>,
        stats: &mut CallStats,
    ) -> Result<CalendarResponse, GraphError> {
        let path = match to {
            Some(to) => format!("/v1/calendar?from={from}&to={to}"),
            None => format!("/v1/calendar?from={from}"),
        };
        self.call(Method::GET, path, None::<&()>, stats).await
    }

    pub async fn patterns_by_stops(
        &self,
        request: &PatternsByStopsRequest,
        stats: &mut CallStats,
    ) -> Result<PatternsByStopsResponse, GraphError> {
        self.call(
            Method::POST,
            "/v1/patterns-by-stops".into(),
            Some(request),
            stats,
        )
        .await
    }

    pub async fn trip_segments(
        &self,
        request: &TripSegmentsRequest,
        stats: &mut CallStats,
    ) -> Result<TripSegmentsResponse, GraphError> {
        self.call(
            Method::POST,
            "/v1/trip-segments".into(),
            Some(request),
            stats,
        )
        .await
    }

    async fn call<B: Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: String,
        body: Option<&B>,
        stats: &mut CallStats,
    ) -> Result<T, GraphError> {
        let fail = |message: String| GraphError {
            graph: self.label.clone(),
            path: path.clone(),
            message,
        };
        let body = match body {
            Some(b) => Bytes::from(serde_json::to_vec(b).map_err(|e| fail(e.to_string()))?),
            None => Bytes::new(),
        };
        let request = Request::builder()
            .method(method)
            .uri(format!("{}{}", self.base_url, path))
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(Full::new(body))
            .map_err(|e| fail(e.to_string()))?;

        let started = Instant::now();
        let outcome = tokio::time::timeout(self.timeout, async {
            let response = self
                .http
                .request(request)
                .await
                .map_err(|e| e.to_string())?;
            let status = response.status();
            let bytes = response
                .into_body()
                .collect()
                .await
                .map_err(|e| e.to_string())?
                .to_bytes();
            Ok::<_, String>((status, bytes))
        })
        .await;
        stats.record(&self.label, &path, started.elapsed());

        let (status, bytes) = match outcome {
            Err(_) => return Err(fail(format!("timed out after {:?}", self.timeout))),
            Ok(Err(e)) => return Err(fail(e)),
            Ok(Ok(ok)) => ok,
        };
        if status != StatusCode::OK {
            let detail = serde_json::from_slice::<ErrorBody>(&bytes)
                .map(|b| format!("{:?}: {}", b.error.code, b.error.message))
                .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).chars().take(200).collect());
            return Err(fail(format!("HTTP {status}: {detail}")));
        }
        serde_json::from_slice(&bytes).map_err(|e| fail(format!("invalid response body: {e}")))
    }
}
