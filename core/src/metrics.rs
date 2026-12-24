//! `GET /metrics`, on an address of its own (`TM_METRICS_ADDR`): the numbers of
//! the core and, asked when the page is read, those of its graphs.
//!
//! Only totals per method, feed and sharing system: nothing here says where
//! somebody is or goes.

use std::collections::BTreeMap;
use std::sync::Mutex;

use axum::extract::{MatchedPath, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use tm_contract::metrics::Page;
use tm_contract::ErrorCode;
use tokio::task::JoinSet;
use tonic::Code;

use crate::graph_client::CallStats;
use crate::{grpc, AppState};

/// Answers by method and result.
#[derive(Default)]
pub struct Requests(Mutex<BTreeMap<(String, String), u64>>);

/// Counts the answers to the requests, those to CORS preflights left out.
pub async fn count(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let route = request.extensions().get::<MatchedPath>().map(|r| r.as_str().to_string());
    let call = grpc::is_grpc(&request).then(|| request.uri().path().trim_start_matches('/').to_string());
    let response = next.run(request).await;
    let result = result_of(&response);
    // A path that is not of a method can be any text. A method answers with a
    // gRPC status, and the HTTP status of it is always 200.
    let is_method = response.status() == StatusCode::OK && result != format!("{:?}", Code::Unimplemented);
    let method = route.or(call.filter(|_| is_method)).unwrap_or_else(|| "unknown".into());
    let mut requests = state.requests().0.lock().unwrap_or_else(|e| e.into_inner());
    *requests.entry((method, result)).or_default() += 1;
    response
}

/// `ok`, the code of the contract, or what the layer below said: the name of a
/// gRPC status or the number of an HTTP one.
fn result_of(response: &Response) -> String {
    let header = |name| response.headers().get(name).and_then(|v| v.to_str().ok());
    if let Some(code) = response.extensions().get::<ErrorCode>() {
        return code.to_string();
    }
    if let Some(code) = header("tm-error-code") {
        return code.into();
    }
    match header("grpc-status").map(|v| Code::from_bytes(v.as_bytes())) {
        None | Some(Code::Ok) if response.status().is_success() => "ok".into(),
        Some(code) => format!("{code:?}"),
        None => response.status().as_u16().to_string(),
    }
}

pub fn app(state: AppState) -> Router {
    Router::new().route("/metrics", get(page)).with_state(state)
}

async fn page(State(state): State<AppState>) -> Page {
    let mut page = Page::default();
    {
        let mut answers = page.counter("tm_core_requests_total", "Answers by method and result.");
        let requests = state.requests().0.lock().unwrap_or_else(|e| e.into_inner());
        for ((method, result), n) in requests.iter() {
            answers.add(&[("method", method), ("result", result)], *n as f64);
        }
    }
    state.searches().write_metrics(&mut page);
    {
        let registry = state.registry();
        let mut in_use = page.gauge("tm_core_graph_in_use", "1 when the core plans with the graph, else 0.");
        for (feed_id, is_in_use) in registry.in_use() {
            in_use.add(&[("feed_id", feed_id)], f64::from(u8::from(is_in_use)));
        }
        page.gauge("tm_core_rebuild_timestamp_seconds", "When the graphs in use last changed.")
            .add(&[], registry.built_at().map_or(0.0, |t| t.timestamp() as f64));
    }
    let mut updated = page.gauge(
        "tm_core_sharing_updated_timestamp_seconds",
        "Time of the vehicles of a sharing system, 0 before they are read.",
    );
    for system in &state.sharing().snapshot().systems {
        let at = system.updated_at.map_or(0.0, |t| t.timestamp() as f64);
        updated.add(&[("system_id", &system.id)], at);
    }
    let Some(planner) = state.current_planner() else {
        return page;
    };
    let mut asked = JoinSet::new();
    for graph in &planner.graphs {
        let client = graph.client.clone();
        asked.spawn(async move { client.metrics(&mut CallStats::default()).await });
    }
    // One that does not answer shows in its failures.
    for text in asked.join_all().await.into_iter().flatten() {
        page.merge(&text, "tm_graph_");
    }
    let mut calls = page.counter(
        "tm_core_graph_calls_total",
        "Calls to a graph, with one for every reading of this page.",
    );
    for graph in &planner.graphs {
        calls.add(&[("feed_id", &graph.id)], graph.client.counts().0 as f64);
    }
    let mut failures = page.counter(
        "tm_core_graph_call_failures_total",
        "Calls to a graph that failed, timed out or were not understood.",
    );
    for graph in &planner.graphs {
        failures.add(&[("feed_id", &graph.id)], graph.client.counts().1 as f64);
    }
    page
}
