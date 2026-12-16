#![allow(dead_code)]

use std::path::{Path, PathBuf};

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use tm_contract::graph::PatternsByStopsResponse;
use tm_graph::{app, AppState, Feed, FeedMeta};
use serde_json::Value;
use tower::ServiceExt;

pub fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tiny")
}

pub fn load_fixture() -> Feed {
    Feed::load(&fixture_dir(), FeedMeta::actv("tiny")).expect("fixture loads")
}

pub fn fixture_app() -> Router {
    app(AppState::ready(load_fixture()))
}

/// Seconds for `h:m` on the service-day clock.
pub fn hm(h: i32, m: i32) -> i32 {
    h * 3600 + m * 60
}

pub async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| panic!("non-JSON body: {}", String::from_utf8_lossy(&bytes)));
    (status, body)
}

pub async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    send(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

pub async fn post_raw(app: &Router, uri: &str, body: impl Into<Body>) -> (StatusCode, Value) {
    let request = Request::post(uri)
        .header("content-type", "application/json")
        .body(body.into())
        .unwrap();
    send(app, request).await
}

pub async fn post(app: &Router, uri: &str, body: Value) -> (StatusCode, Value) {
    post_raw(app, uri, body.to_string()).await
}

/// Asserts the error body shape and returns the code.
pub fn error_code(body: &Value) -> &str {
    let error = &body["error"];
    assert!(
        error["message"].is_string(),
        "error body without message: {body}"
    );
    error["code"].as_str().expect("error code")
}

/// Contract 2.6 invariants that must hold for every response.
pub fn assert_pattern_invariants(response: &PatternsByStopsResponse) {
    let mut route_ids: Vec<&str> = response
        .patterns
        .iter()
        .map(|p| p.route_id.as_str())
        .collect();
    route_ids.sort_unstable();
    route_ids.dedup();
    let listed: Vec<&str> = response
        .routes
        .iter()
        .map(|r| r.route_id.as_str())
        .collect();
    assert_eq!(
        listed, route_ids,
        "routes must list each referenced route once"
    );
    for pattern in &response.patterns {
        assert!(
            !pattern.trips.is_empty(),
            "{} has no trips",
            pattern.pattern_id
        );
        let n = pattern.stop_ids.len();
        for trip in &pattern.trips {
            assert_eq!(trip.arrivals.len(), n, "{}", trip.trip_id);
            assert_eq!(trip.departures.len(), n, "{}", trip.trip_id);
            for i in 0..n {
                assert!(
                    trip.arrivals[i] <= trip.departures[i],
                    "{} dwell",
                    trip.trip_id
                );
                if i > 0 {
                    assert!(
                        trip.departures[i - 1] <= trip.arrivals[i],
                        "{} order",
                        trip.trip_id
                    );
                }
            }
        }
        for pair in pattern.trips.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            assert!(
                (a.departures[0], &a.trip_id) <= (b.departures[0], &b.trip_id),
                "{}: trips not sorted",
                pattern.pattern_id
            );
            assert!(
                (0..n).all(|i| a.departures[i] <= b.departures[i]),
                "{}: {} overtakes {}",
                pattern.pattern_id,
                b.trip_id,
                a.trip_id
            );
        }
        let mut seen: Vec<(&str, chrono::NaiveDate)> = pattern
            .trips
            .iter()
            .map(|t| (t.trip_id.as_str(), t.service_date))
            .collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        assert_eq!(
            before,
            seen.len(),
            "a trip appears twice for one service date"
        );
    }
}
