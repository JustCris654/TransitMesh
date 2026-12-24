//! Central planner. See `docs/contracts.md`, section "Core API".

pub mod access;
pub mod admin;
pub mod alternatives;
pub mod config;
mod docs;
pub mod error;
pub mod fleets;
pub mod geo;
pub mod graph_client;
pub mod graphs;
pub mod grpc;
pub mod locality;
pub mod mock_graph;
pub mod osm;
pub mod own;
pub mod parking;
pub mod plan;
pub mod planner;
pub mod raptor;
pub mod registry;
pub mod rental;
pub mod ride;
pub mod same_train;
pub mod serve;
pub mod sharing;
mod sidewalks;
pub mod steps;
pub mod stop_search;
pub mod stops;
pub mod street;
pub mod walk;
pub mod way;
pub mod zones;

use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use tm_contract::plan::{InfoResponse, PlanRequest, PlanResponse, StopsResponse};
use tm_contract::{parse_bbox, ErrorCode, Health, HealthStatus};
use serde::Deserialize;
use tokio::sync::Notify;
use tower::ServiceExt;

pub use config::{
    Config, GraphSpec, Params, RegisterToken, DEFAULT_ADDR, DEFAULT_GRAPH_URL, DEFAULT_OSM_PATH,
};
pub use error::ApiError;
pub use fleets::Fleets;
pub use planner::Planner;
pub use registry::Registry;
pub use sharing::Sharing;

pub const SERVICE_NAME: &str = "core";

/// Shared handler state: the serving planner (none while loading), the graph
/// registry and the admin token.
#[derive(Clone)]
pub struct AppState {
    inner: Arc<Shared>,
}

struct Shared {
    /// Swapped by the rebuild worker. Handlers clone the `Arc` once per
    /// request and use only that clone, so a request never mixes planner
    /// generations; an old planner is dropped with its last request.
    planner: RwLock<Option<Arc<Planner>>>,
    registry: Mutex<Registry>,
    /// Admin handlers wake the rebuild worker after a registry change.
    wake: Notify,
    /// `None`: the admin endpoints do not exist (404).
    token: Option<RegisterToken>,
    graph_timeout: Duration,
    /// Shared vehicles; without systems when `TM_SHARING_FILE` is not set.
    sharing: Sharing,
    /// The same linked to the streets, kept by [`fleets::run_worker`].
    fleets: RwLock<Arc<Fleets>>,
}

impl AppState {
    fn new(
        registry: Registry,
        token: Option<RegisterToken>,
        graph_timeout: Duration,
        sharing: Sharing,
    ) -> AppState {
        AppState {
            inner: Arc::new(Shared {
                planner: RwLock::new(None),
                registry: Mutex::new(registry),
                wake: Notify::new(),
                token,
                graph_timeout,
                sharing,
                fleets: RwLock::default(),
            }),
        }
    }

    /// No planner and no registration; nothing will make it ready.
    pub fn loading() -> AppState {
        let graph_timeout = Params::default().graph_timeout;
        AppState::new(Registry::default(), None, graph_timeout, Sharing::default())
    }

    /// Serves `planner`, without registration (tests and tools).
    pub fn ready(planner: Planner) -> AppState {
        let state = AppState::loading();
        state.set_planner(Some(Arc::new(planner)));
        state
    }

    /// Loading state of a core started from `config`: the registry with the
    /// static graphs, the admin endpoints when `TM_REGISTER_TOKEN` is set.
    /// [`start`] adds the rebuild worker that makes it ready, and the shared
    /// vehicles.
    pub fn for_config(config: &Config) -> AppState {
        AppState::with_sharing(config, Sharing::default())
    }

    fn with_sharing(config: &Config, sharing: Sharing) -> AppState {
        AppState::new(
            Registry::new(&config.graphs),
            config.register_token.clone(),
            config.params.graph_timeout,
            sharing,
        )
    }

    /// The shared vehicles; they do not depend on the planner.
    pub fn sharing(&self) -> &Sharing {
        &self.inner.sharing
    }

    /// The shared vehicles for the planner. A request takes them once.
    pub fn fleets(&self) -> Arc<Fleets> {
        let fleets = self.inner.fleets.read();
        fleets.unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set_fleets(&self, fleets: Arc<Fleets>) {
        let current = self.inner.fleets.write();
        *current.unwrap_or_else(|e| e.into_inner()) = fleets;
    }

    /// Whether the `/admin/graphs` endpoints exist.
    pub fn registration_enabled(&self) -> bool {
        self.inner.token.is_some()
    }

    /// The serving planner, if any.
    pub fn current_planner(&self) -> Option<Arc<Planner>> {
        self.inner
            .planner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replaces the serving planner (`None`: back to loading). Requests in
    /// flight keep the planner they cloned.
    pub(crate) fn set_planner(&self, planner: Option<Arc<Planner>>) {
        *self
            .inner
            .planner
            .write()
            .unwrap_or_else(|e| e.into_inner()) = planner;
    }

    pub(crate) fn registry(&self) -> MutexGuard<'_, Registry> {
        self.inner
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn token(&self) -> Option<&RegisterToken> {
        self.inner.token.as_ref()
    }

    pub(crate) fn graph_timeout(&self) -> Duration {
        self.inner.graph_timeout
    }

    /// Tells the rebuild worker the registry changed. Wake-ups sent while it
    /// is busy are not lost (they collapse into one).
    pub(crate) fn wake_worker(&self) {
        self.inner.wake.notify_one();
    }

    pub(crate) async fn woken(&self) {
        self.inner.wake.notified().await;
    }

    fn planner(&self) -> Result<Arc<Planner>, ApiError> {
        self.current_planner()
            .ok_or_else(|| ApiError::new(ErrorCode::NotReady, "core is still loading"))
    }
}

/// Starts a core from `config`: its state (loading) and the rebuild worker
/// that loads the street network and the static graphs, serves the first
/// planner and rebuilds it on every registry change
/// ([`registry::run_worker`]). The task ends only on a startup error. The
/// sharing systems are polled by tasks of their own ([`sharing::start`]).
pub fn start(config: Config) -> (AppState, tokio::task::JoinHandle<Result<(), String>>) {
    let sharing = sharing::start(config.sharing.clone(), config.sharing_polling);
    let state = AppState::with_sharing(&config, sharing);
    let worker = tokio::spawn(registry::run_worker(state.clone(), config));
    (state, worker)
}

/// Builds the router of the HTTP and gRPC APIs. The admin endpoints exist only
/// with a token, so without one they answer exactly like an unknown path.
pub fn app(state: AppState) -> Router {
    let grpc = grpc::router(state.clone());
    let mut router = Router::new()
        .route("/health", get(health))
        .route("/info", get(info))
        .route("/stops", get(stops))
        .route("/plan", post(plan))
        .merge(docs::routes());
    if state.registration_enabled() {
        router = router
            .route(
                "/admin/graphs",
                get(admin::list_graphs).post(admin::register_graph),
            )
            .route("/admin/graphs/{feed_id}", delete(admin::remove_graph));
    }
    router
        .fallback(move |request: Request| async move {
            if grpc::is_grpc(&request) {
                grpc.oneshot(request).await.into_response()
            } else {
                ApiError::new(ErrorCode::NotFound, "no such endpoint").into_response()
            }
        })
        .layer(axum::middleware::from_fn(cors))
        .with_state(state)
}

async fn health(State(state): State<AppState>) -> Json<Health> {
    Json(Health {
        status: if state.current_planner().is_some() {
            HealthStatus::Ok
        } else {
            HealthStatus::Loading
        },
        service: SERVICE_NAME.into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

async fn info(State(state): State<AppState>) -> Result<Json<InfoResponse>, ApiError> {
    Ok(Json(state.planner()?.info()))
}

/// `GET /stops` query.
#[derive(Debug, Deserialize)]
struct StopsQuery {
    bbox: Option<String>,
    graph_id: Option<String>,
}

async fn stops(
    State(state): State<AppState>,
    query: Result<Query<StopsQuery>, QueryRejection>,
) -> Result<Json<StopsResponse>, ApiError> {
    let planner = state.planner()?;
    let Query(query) = query.map_err(|e| ApiError::invalid_request(e.body_text()))?;
    let raw = query
        .bbox
        .ok_or_else(|| ApiError::invalid_request("bbox is required"))?;
    let bbox = parse_bbox(&raw).map_err(ApiError::invalid_request)?;
    let graph = query
        .graph_id
        .map(|id| {
            planner
                .graph_idx(&id)
                .ok_or_else(|| ApiError::invalid_request(format!("unknown graph_id {id:?}")))
        })
        .transpose()?;
    Ok(Json(planner.stops_in_bbox(bbox, graph)))
}

async fn plan(State(state): State<AppState>, body: Bytes) -> Result<Json<PlanResponse>, ApiError> {
    let request: PlanRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::invalid_request(format!("invalid plan request: {e}")))?;
    let planner = state.planner()?;
    let plan = planner.plan(request, chrono::Utc::now(), state.fleets());
    Ok(Json(plan.await?))
}

/// `Access-Control-Allow-Origin: *` on every response, and preflight answers.
/// The headers are those of gRPC-web clients; JSON needs only `content-type`.
async fn cors(request: Request, next: Next) -> Response {
    let mut response = if request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("content-type, x-grpc-web, grpc-timeout, x-user-agent"),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("grpc-status, grpc-message, tm-error-code"),
    );
    response
}
