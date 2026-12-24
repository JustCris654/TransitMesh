//! The page of metrics of a core and two graphs, after requests of every kind.

mod common;

use std::collections::HashSet;

use axum::body::{to_bytes, Body};
use axum::http::{Method, Request};
use common::*;
use tm_graph::realtime::{Snapshot, TripChange};
use tower::ServiceExt;

/// The series and the number of a line `name{label="value",..} number`.
fn parse(line: &str) -> Option<(&str, f64)> {
    let (series, value) = line.rsplit_once(' ')?;
    let (name, labels) = match series.split_once('{') {
        Some((name, labels)) => (name, labels.strip_suffix('}')?),
        None => (series, ""),
    };
    let is_name = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    let mut pairs = labels.split_terminator(',').map(|l| l.split_once('='));
    let is_label = |l: Option<(&str, &str)>| {
        l.is_some_and(|(n, v)| is_name(n) && v.len() > 1 && v.starts_with('"') && v.ends_with('"'))
    };
    (is_name(name) && pairs.all(is_label)).then_some((series, value.parse().ok()?))
}

#[tokio::test]
async fn the_page_parses_and_has_nothing_of_a_request() {
    let stop = |id, [lon, lat]: [f64; 2]| (id, lat, lon);
    let stops = [stop("hidden-a", grid(0, 0)), stop("hidden-b", grid(3, 3))];
    let calls: &[(&str, &str)] = &[("hidden-a", "08:02:00"), ("hidden-b", "08:04:00")];
    let feed = |id| load_feed(id, &stops, &["1"], &[("1,ALL,hidden-trip,,,", calls)]);
    let north = tm_graph::AppState::ready(feed("north"));
    let update = |trip| trip_update(trip, "2026-12-16", TripChange::Canceled, vec![]);
    let trips = vec![update("hidden-trip"), update("hidden-other")];
    set_realtime(&north, Snapshot { trips, ..Snapshot::default() });
    let graphs = [("north", serve(tm_graph::app(north)).await), ("south", serve(graph(feed("south"))).await)];
    let state = start_core(config(&graphs, fixture_path())).await;

    let router = tm_core::app(state.clone());
    let plan = r#"{"from":{"lat":45.4930,"lon":12.2400},"to":{"lat":45.4900,"lon":12.2442},"departure":"2026-12-16T08:00:00"}"#;
    let grpc = |path: &str| {
        let request = Request::post(path).header("content-type", "application/grpc-web+proto");
        request.body(Body::from(&b"\0\0\0\0\0"[..])).unwrap()
    };
    let mut wrong_verb = grpc("/transitmesh.v1.PlannerService/hidden");
    *wrong_verb.method_mut() = Method::GET;
    for request in [
        post_json("/plan", plan),
        post_json("/plan", &plan.replace("45.4930", "41.9000")),
        get("/stops?bbox=12.2,45.4,12.3,45.5"),
        get("/hidden"),
        grpc("/transitmesh.v1.PlannerService/GetInfo"),
        grpc("/transitmesh.v1.PlannerService/Plan"),
        grpc("/transitmesh.v1.PlannerService/hidden"),
        wrong_verb,
    ] {
        router.clone().oneshot(request).await.unwrap();
    }

    let answer = tm_core::metrics::app(state).oneshot(get("/metrics")).await.unwrap();
    let text = String::from_utf8(to_bytes(answer.into_body(), 1 << 20).await.unwrap().to_vec()).unwrap();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let series = match line.starts_with("# ") {
            true => line,
            false => parse(line).unwrap_or_else(|| panic!("{line}")).0,
        };
        assert!(seen.insert(series), "twice: {line}");
    }
    for part in ["hidden", "12.2", "45.4", "41.9", "bbox"] {
        assert!(!text.contains(part), "{part} in\n{text}");
    }
    for line in [
        r#"tm_core_requests_total{method="/plan",result="ok"} 1"#,
        r#"tm_core_requests_total{method="/plan",result="outside_coverage"} 1"#,
        r#"tm_core_requests_total{method="transitmesh.v1.PlannerService/GetInfo",result="ok"} 1"#,
        r#"tm_core_requests_total{method="transitmesh.v1.PlannerService/Plan",result="invalid_request"} 1"#,
        r#"tm_core_requests_total{method="unknown",result="Unimplemented"} 1"#,
        r#"tm_core_search_seconds_count 2"#,
        r#"tm_core_graph_in_use{feed_id="south"} 1"#,
        r#"tm_core_graph_call_failures_total{feed_id="south"} 0"#,
        // 2027-12-31.
        r#"tm_graph_last_day_timestamp_seconds{feed_id="north"} 1830211200"#,
        r#"tm_graph_last_day_timestamp_seconds{feed_id="south"} 1830211200"#,
        r#"tm_graph_realtime_trips{feed_id="north",matched="true"} 1"#,
        r#"tm_graph_realtime_trips{feed_id="north",matched="false"} 1"#,
    ] {
        assert!(text.contains(&format!("{line}\n")), "no {line} in\n{text}");
    }
    // The public port has no such page.
    assert_eq!(send(&router, get("/metrics")).await.0, 404);
}
