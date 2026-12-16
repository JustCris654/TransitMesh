//! Axum routes for the graph API (contract section 2).

use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};

use axum::{
    body::Bytes,
    extract::{rejection::BytesRejection, rejection::QueryRejection, Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use tm_contract::{
    graph::{
        CalendarQuery, CalendarResponse, FeedInfo, PatternsByStopsResponse, RoutesResponse,
        StopsQuery, StopsResponse, TripSegmentsResponse,
    },
    parse_bbox, ErrorBody, ErrorCode, Health, HealthStatus,
};
use serde::de::DeserializeOwned;

use crate::{
    feed::Feed,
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

    fn feed(&self) -> Result<&Feed, QueryError> {
        self.feed.get().map(|f| f.as_ref()).ok_or(QueryError {
            code: ErrorCode::NotReady,
            message: "the GTFS feed is still loading".into(),
        })
    }
}

impl IntoResponse for QueryError {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.code.http_status())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(ErrorBody::new(self.code, self.message))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, QueryError>;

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

async fn feed_info(State(state): State<AppState>) -> ApiResult<FeedInfo> {
    Ok(Json(state.feed()?.info.clone()))
}

async fn stops(
    State(state): State<AppState>,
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
    Ok(Json(StopsResponse {
        stops: query::stops_in_bbox(feed, bbox),
    }))
}

async fn routes(State(state): State<AppState>) -> ApiResult<RoutesResponse> {
    Ok(Json(RoutesResponse {
        routes: state.feed()?.routes.clone(),
    }))
}

async fn calendar(
    State(state): State<AppState>,
    query: Result<Query<CalendarQuery>, QueryRejection>,
) -> ApiResult<CalendarResponse> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    query::calendar_days(feed, query.from, query.to).map(Json)
}

async fn patterns_by_stops(
    State(state): State<AppState>,
    body: Result<Bytes, BytesRejection>,
) -> ApiResult<PatternsByStopsResponse> {
    let feed = state.feed()?;
    let request = parse_json(body)?;
    query::patterns_by_stops(feed, &request).map(Json)
}

async fn trip_segments(
    State(state): State<AppState>,
    body: Result<Bytes, BytesRejection>,
) -> ApiResult<TripSegmentsResponse> {
    let feed = state.feed()?;
    let request = parse_json(body)?;
    query::trip_segments(feed, &request).map(Json)
}

/// Decodes a JSON body regardless of `Content-Type`; oversized bodies are 413.
fn parse_json<T: DeserializeOwned>(body: Result<Bytes, BytesRejection>) -> Result<T, QueryError> {
    let bytes = body.map_err(|e| {
        let code = if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ErrorCode::PayloadTooLarge
        } else {
            ErrorCode::InvalidRequest
        };
        QueryError {
            code,
            message: e.body_text(),
        }
    })?;
    serde_json::from_slice(&bytes).map_err(|e| invalid_request(format!("invalid JSON body: {e}")))
}

async fn not_found() -> QueryError {
    QueryError {
        code: ErrorCode::NotFound,
        message: "no such endpoint".into(),
    }
}
