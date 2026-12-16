//! Shared test helpers.
//!
//! `fixtures/grid.osm.pbf` is generated from `fixtures/grid.osm`:
//! `osmium cat core/tests/fixtures/grid.osm -o core/tests/fixtures/grid.osm.pbf --overwrite`.
//! The grid: node `1 + 4 r + c` (rows r, columns c in 0..4) sits at
//! lat `45.490 + 0.001 r`, lon `12.240 + 0.0014 c`; rows are residential
//! streets, columns footways. Extra ways: a motorway 1-16 and a `foot=no`
//! primary 4-13 (both excluded), a private `foot=yes` service diagonal 6-11
//! (included), a building (excluded) and a separate footway 301-302.

#![allow(dead_code)]

use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tm_core::mock_graph::{self, MockGraph};
use tm_core::street::StreetGraph;
use tm_core::{app, AppState, Config, Planner};
use tower::ServiceExt;

pub fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grid.osm.pbf")
}

pub fn fixture_graph() -> StreetGraph {
    tm_core::planner::load_street_graph(&fixture_path()).expect("fixture loads")
}

/// `[lon, lat]` of grid node `(row, col)`, bit-identical to the graph's coordinates.
pub fn grid(row: u32, col: u32) -> [f64; 2] {
    [
        (122_400_000 + 14_000 * col as i32) as f64 / 1e7,
        (454_900_000 + 10_000 * row as i32) as f64 / 1e7,
    ]
}

pub fn fixture_config(graph_url: String) -> Config {
    Config::single("127.0.0.1:0", &graph_url, fixture_path())
}

/// A mock graph and a ready core router wired to it.
pub async fn ready_app() -> (MockGraph, axum::Router) {
    ready_app_with(mock_graph::fixture()).await
}

/// [`ready_app`] over custom mock data.
pub async fn ready_app_with(data: mock_graph::MockGraphData) -> (MockGraph, axum::Router) {
    let mock = mock_graph::spawn(data, "127.0.0.1:0")
        .await
        .expect("mock graph binds");
    let planner = Planner::load(&fixture_config(mock.url()))
        .await
        .expect("planner loads");
    (mock, app(AppState::ready(planner)))
}

pub async fn send(
    router: &axum::Router,
    request: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, serde_json::Value) {
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("router answers");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, headers, json)
}

pub fn get(uri: &str) -> Request<Body> {
    Request::get(uri)
        .body(Body::empty())
        .expect("valid request")
}

pub fn post_json(uri: &str, body: &str) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("valid request")
}
