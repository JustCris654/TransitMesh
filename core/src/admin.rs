//! Admin API: graph registration (`docs/contracts.md` 3.5). The routes exist
//! only when `TM_REGISTER_TOKEN` is set (`crate::app`); every request needs
//! `Authorization: Bearer <token>`. The handlers answer while the core is
//! still loading: they only change the [`crate::Registry`] and wake the
//! rebuild worker (`crate::registry`).

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::Json;
use chrono::Utc;
use tm_contract::admin::{RegisterRequest, RegisterResponse, RegisterStatus, RegistryResponse};
use tm_contract::ErrorCode;

use crate::config::{is_graph_id, is_graph_url};
use crate::graph_client::{CallStats, GraphClient};
use crate::registry::{normalize_url, Decision, OldUrlProbe, RemoveError};
use crate::{ApiError, AppState};

/// Byte comparison whose time does not depend on where the inputs differ
/// (only on their lengths), so a wrong token reveals nothing about the
/// right one.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// The token of an `Authorization: Bearer <token>` header value.
fn bearer(value: &str) -> Option<&str> {
    let (scheme, token) = value.trim().split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

/// 401 `unauthorized` unless the request carries the configured token.
fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let expected = state.token().expect("the routes exist only with a token");
    let given = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(bearer);
    match given {
        Some(token) if constant_time_eq(expected.as_str().as_bytes(), token.as_bytes()) => Ok(()),
        Some(_) => Err(ApiError::new(ErrorCode::Unauthorized, "wrong bearer token")),
        None => Err(ApiError::new(
            ErrorCode::Unauthorized,
            "missing Authorization: Bearer <token> header",
        )),
    }
}

/// A base URL with a host after the scheme and no whitespace.
fn valid_base_url(url: &str) -> bool {
    is_graph_url(url)
        && !url.chars().any(char::is_whitespace)
        && url
            .split_once("://")
            .is_some_and(|(_, rest)| !rest.is_empty() && !rest.starts_with('/'))
}

fn response(feed_id: &str, status: RegisterStatus, graphs_version: u64) -> Json<RegisterResponse> {
    Json(RegisterResponse {
        feed_id: feed_id.to_string(),
        status,
        graphs_version,
    })
}

/// `GET {url}/v1/feed` still answers with `feed_id`.
async fn serves(url: &str, feed_id: &str, state: &AppState) -> bool {
    GraphClient::new(url, state.graph_timeout())
        .feed(&mut CallStats::default())
        .await
        .is_ok_and(|f| f.feed_id == feed_id)
}

/// `POST /admin/graphs`: checks in the order of contract 3.5, then the
/// registry decides; the rebuild runs in the background.
pub async fn register_graph(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<RegisterResponse>), ApiError> {
    authorize(&state, &headers)?;
    // 1. Body shape, feed_id and url.
    let mut req: RegisterRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::invalid_request(format!("invalid registration: {e}")))?;
    if !is_graph_id(&req.feed_id) {
        return Err(ApiError::invalid_request(format!(
            "feed_id {:?} must be a non-empty slug of [A-Za-z0-9._-]",
            req.feed_id
        )));
    }
    req.url = normalize_url(req.url.trim());
    if !valid_base_url(&req.url) {
        return Err(ApiError::invalid_request(format!(
            "url {:?} must be an http:// or https:// base URL",
            req.url
        )));
    }
    // 2. The core must reach the graph at the URL it was given.
    let feed = GraphClient::new(&req.url, state.graph_timeout())
        .labelled(&req.feed_id)
        .feed(&mut CallStats::default())
        .await?;
    if feed.feed_id != req.feed_id {
        return Err(ApiError::invalid_request(format!(
            "graph at {} reports feed_id {:?}, not {:?}",
            req.url, feed.feed_id, req.feed_id
        )));
    }
    if feed.feed_version != req.feed_version {
        return Err(ApiError::invalid_request(format!(
            "graph at {} reports feed_version {:?}, not {:?}",
            req.url, feed.feed_version, req.feed_version
        )));
    }
    // 3. Conflicts on feed_id. The registry lock is never held across a
    // probe; a URL that changes meanwhile is probed again.
    let mut probe: Option<OldUrlProbe> = None;
    for _ in 0..3 {
        let (decision, version) = {
            let mut registry = state.registry();
            let decision = registry.register(&req, probe.as_ref(), Utc::now());
            (decision, registry.graphs_version())
        };
        match decision {
            Decision::Queued => {
                state.wake_worker();
                return Ok((StatusCode::ACCEPTED, response(&req.feed_id, RegisterStatus::Pending, version)));
            }
            Decision::Unchanged(status) => {
                return Ok((StatusCode::OK, response(&req.feed_id, status, version)));
            }
            Decision::Conflict(message) => {
                tracing::warn!(feed_id = %req.feed_id, url = %req.url, %message, "graph registration refused");
                return Err(ApiError::new(ErrorCode::Conflict, message));
            }
            Decision::ProbeOldUrl(old) => {
                let alive = serves(&old, &req.feed_id, &state).await;
                probe = Some(OldUrlProbe { url: old, alive });
            }
        }
    }
    Err(ApiError::new(
        ErrorCode::Conflict,
        format!(
            "the URL of graph {} kept changing during the registration; retry",
            req.feed_id
        ),
    ))
}

/// `GET /admin/graphs`.
pub async fn list_graphs(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<RegistryResponse>, ApiError> {
    authorize(&state, &headers)?;
    let list = state.registry().list();
    Ok(Json(list))
}

/// `DELETE /admin/graphs/{feed_id}`: 202 and a rebuild without it.
pub async fn remove_graph(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(feed_id): Path<String>,
) -> Result<(StatusCode, Json<RegisterResponse>), ApiError> {
    authorize(&state, &headers)?;
    let (result, version) = {
        let mut registry = state.registry();
        (registry.remove(&feed_id), registry.graphs_version())
    };
    match result {
        Ok(()) => {
            state.wake_worker();
            Ok((
                StatusCode::ACCEPTED,
                response(&feed_id, RegisterStatus::Pending, version),
            ))
        }
        Err(RemoveError::NotFound) => Err(ApiError::new(
            ErrorCode::NotFound,
            format!("unknown graph {feed_id:?}"),
        )),
        Err(RemoveError::Static) => Err(ApiError::new(
            ErrorCode::Conflict,
            format!(
                "graph {feed_id} is static (configuration): change the configuration and restart the core to remove it"
            ),
        )),
    }
}
