//! Axum routes for the graph API (contract section 2).

use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};

use axum::{
    extract::{rejection::QueryRejection, Query, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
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
    mobility,
    query::{self, invalid_request, QueryError},
    SERVICE_NAME,
};

/// Shared handler state: empty while the feed loads, then the feed.
#[derive(Clone, Default)]
pub struct AppState {
    feed: Arc<OnceLock<Arc<Feed>>>,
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

async fn log_request(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let (method, path) = (request.method().clone(), request.uri().path().to_string());
    let response = next.run(request).await;
    tracing::debug!(
        %method,
        %path,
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
    let stops = query::stops_in_bbox(feed, bbox);
    Ok(WireResponse(format, StopsResponse { stops }))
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
    query::patterns_by_stops(feed, &request).map(|found| WireResponse(format, found))
}

async fn trip_segments(
    State(state): State<AppState>,
    format: WireFormat,
    body: Result<WireBody<TripSegmentsRequest>, ErrorBody>,
) -> ApiResult<TripSegmentsResponse> {
    let feed = state.feed()?;
    let WireBody(request) = body?;
    query::trip_segments(feed, &request).map(|found| WireResponse(format, found))
}

async fn not_found() -> QueryError {
    QueryError {
        code: ErrorCode::NotFound,
        message: "no such endpoint".into(),
    }
}
