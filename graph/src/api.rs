//! Axum routes for the graph API (contract section 2).

use std::{
    sync::{Arc, OnceLock, RwLock},
    time::Instant,
};

use axum::{
    extract::{rejection::QueryRejection, MatchedPath, Query, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::{DateTime, Utc};
use tm_contract::{
    graph::{
        CalendarQuery, CalendarResponse, FeedInfo, PatternsByStopsRequest, PatternsByStopsResponse,
        RoutesResponse, StopsQuery, StopsResponse, TripSegmentsRequest, TripSegmentsResponse,
    },
    http::{WireBody, WireFormat, WireResponse},
    parse_bbox, ErrorBody, ErrorCode, Health, HealthStatus,
};

use crate::{
    feed::Feed,
    metrics, mobility,
    query::{self, invalid_request, QueryError},
    realtime::{overlay::Overlay, poll::SourceStatus, Snapshot},
    SERVICE_NAME,
};

/// Shared handler state: empty while the feed loads, then the feed, and what
/// the real-time sources say about it.
#[derive(Clone, Default)]
pub struct AppState {
    feed: Arc<OnceLock<Arc<Feed>>>,
    /// The current one, then the one before it for the requests of a search
    /// that has begun with it. Empty without real-time data.
    overlays: Arc<RwLock<Vec<Arc<Overlay>>>>,
    sources: Arc<RwLock<Vec<SourceStatus>>>,
}

impl AppState {
    pub fn loading() -> AppState {
        AppState::default()
    }

    pub fn ready(feed: Feed) -> AppState {
        let state = AppState::default();
        state.set_feed(feed);
        state
    }

    /// Marks the service ready; later calls are ignored.
    pub fn set_feed(&self, feed: Feed) {
        let _ = self.feed.set(Arc::new(feed));
    }

    pub(crate) fn feed(&self) -> Result<&Feed, QueryError> {
        self.feed.get().map(|f| f.as_ref()).ok_or(QueryError {
            code: ErrorCode::NotReady,
            message: "the GTFS feed is still loading".into(),
        })
    }

    /// Lays the state of all sources over the timetable, for the requests that
    /// arrive from now on. `now` tells which run an update without a date means.
    pub fn set_realtime(&self, snapshots: &[Arc<Snapshot>], now: DateTime<Utc>) {
        let Ok(feed) = self.feed() else { return };
        let before = self.overlays.read().expect("overlays lock").clone();
        let version = before.first().map_or(1, |o| o.version.wrapping_add(1));
        let overlay = Arc::new(Overlay::build(feed, snapshots, &before, version, now));
        drop(before);
        let mut kept = self.overlays.write().expect("overlays lock");
        kept.insert(0, overlay);
        // Freed after the lock.
        let count = kept.len().min(2);
        let outdated = kept.split_off(count);
        drop(kept);
        drop(outdated);
    }

    pub fn set_sources(&self, sources: Vec<SourceStatus>) {
        *self.sources.write().expect("sources lock") = sources;
    }

    pub(crate) fn sources(&self) -> Vec<SourceStatus> {
        self.sources.read().expect("sources lock").clone()
    }

    /// The real-time state for one request: the one it names as `version`, if
    /// the graph still has it, else the current one.
    pub(crate) fn overlay(&self, version: Option<u32>) -> Option<Arc<Overlay>> {
        let kept = self.overlays.read().expect("overlays lock");
        let named = kept.iter().find(|o| Some(o.version) == version);
        named.or(kept.first()).cloned()
    }
}

impl IntoResponse for QueryError {
    fn into_response(self) -> Response {
        ErrorBody::new(self.code, self.message).into_response()
    }
}

/// A request body that could not be read.
impl From<ErrorBody> for QueryError {
    fn from(body: ErrorBody) -> QueryError {
        QueryError {
            code: body.error.code,
            message: body.error.message,
        }
    }
}

/// JSON or rkyv, as the client asked (contract 1.3); errors are always JSON.
pub(crate) type ApiResult<T> = Result<WireResponse<T>, QueryError>;

/// Builds the HTTP router.
pub fn app(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics::page))
        .route("/v1/feed", get(feed_info))
        .route("/v1/stops", get(stops))
        .route("/v1/routes", get(routes))
        .route("/v1/calendar", get(calendar))
        .route("/v1/patterns-by-stops", post(patterns_by_stops))
        .route("/v1/trip-segments", post(trip_segments))
        .merge(mobility::router())
        .fallback(not_found)
        .method_not_allowed_fallback(not_found)
        .layer(middleware::from_fn(log_request))
        .with_state(state)
}

/// With the route in place of the path, which can name the trip that somebody is
/// on.
async fn log_request(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let route = request.extensions().get::<MatchedPath>().cloned();
    let response = next.run(request).await;
    tracing::debug!(
        %method,
        route = route.as_ref().map_or("unknown", MatchedPath::as_str),
        status = response.status().as_u16(),
        elapsed_us = started.elapsed().as_micros() as u64,
        "request"
    );
    response
}

async fn health(State(state): State<AppState>) -> Json<Health> {
    let status = match state.feed() {
        Ok(_) => HealthStatus::Ok,
        Err(_) => HealthStatus::Loading,
    };
    Json(Health {
        status,
        service: SERVICE_NAME.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

async fn feed_info(State(state): State<AppState>, format: WireFormat) -> ApiResult<FeedInfo> {
    Ok(WireResponse(format, state.feed()?.info.clone()))
}

async fn stops(
    State(state): State<AppState>,
    format: WireFormat,
    query: Result<Query<StopsQuery>, QueryRejection>,
) -> ApiResult<StopsResponse> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    let bbox = query
        .bbox
        .as_deref()
        .map(parse_bbox)
        .transpose()
        .map_err(invalid_request)?;
    Ok(WireResponse(format, query::stops_in_bbox(feed, bbox)))
}

async fn routes(State(state): State<AppState>, format: WireFormat) -> ApiResult<RoutesResponse> {
    let routes = state.feed()?.routes.clone();
    Ok(WireResponse(format, RoutesResponse { routes }))
}

async fn calendar(
    State(state): State<AppState>,
    format: WireFormat,
    query: Result<Query<CalendarQuery>, QueryRejection>,
) -> ApiResult<CalendarResponse> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    query::calendar_days(feed, query.from, query.to).map(|days| WireResponse(format, days))
}

async fn patterns_by_stops(
    State(state): State<AppState>,
    format: WireFormat,
    body: Result<WireBody<PatternsByStopsRequest>, ErrorBody>,
) -> ApiResult<PatternsByStopsResponse> {
    let feed = state.feed()?;
    let WireBody(request) = body?;
    let overlay = state.overlay(request.realtime_version);
    query::patterns_by_stops(feed, overlay.as_deref(), &request).map(|found| WireResponse(format, found))
}

async fn trip_segments(
    State(state): State<AppState>,
    format: WireFormat,
    body: Result<WireBody<TripSegmentsRequest>, ErrorBody>,
) -> ApiResult<TripSegmentsResponse> {
    let feed = state.feed()?;
    let WireBody(request) = body?;
    let overlay = state.overlay(request.realtime_version);
    query::trip_segments(feed, overlay.as_deref(), &request).map(|found| WireResponse(format, found))
}

async fn not_found() -> QueryError {
    QueryError {
        code: ErrorCode::NotFound,
        message: "no such endpoint".into(),
    }
}
