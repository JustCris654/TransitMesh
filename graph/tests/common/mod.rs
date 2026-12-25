#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use chrono::{Datelike, NaiveDate, Weekday};
use tm_contract::graph::{
    PatternsByStopsRequest, PatternsByStopsResponse, TripSegment, TripSegmentRef, TripSegmentsRequest,
};
use tm_graph::{app, query, AppState, Feed, FeedMeta};
use serde_json::Value;
use tower::ServiceExt;

pub fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tiny")
}

pub fn load_fixture() -> Feed {
    Feed::load(&fixture_dir(), FeedMeta::new("tiny")).expect("fixture loads")
}

/// A copy of the fixture to change; the test removes it.
pub fn copy_fixture() -> PathBuf {
    static COPIES: AtomicU32 = AtomicU32::new(0);
    let n = COPIES.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tm-graph-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(fixture_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    dir
}

/// New text of a file of the fixture, from the old one.
pub type Edit<'a> = (&'a str, &'a dyn Fn(String) -> String);

/// The fixture with some of its files changed.
pub fn load_edited(edits: &[Edit]) -> Feed {
    let dir = copy_fixture();
    for (file, edit) in edits {
        let old = std::fs::read_to_string(dir.join(file)).unwrap();
        let new = edit(old.clone());
        assert_ne!(old, new, "{file}");
        std::fs::write(dir.join(file), new).unwrap();
    }
    let feed = Feed::load(&dir, FeedMeta::new("tiny"));
    std::fs::remove_dir_all(&dir).unwrap();
    feed.unwrap()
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

/// The first Monday that has the day before it in the timetable too.
pub fn first_monday(feed: &Feed) -> NaiveDate {
    let mut days = feed.info.valid_from.iter_days().skip(1);
    days.find(|day| day.weekday() == Weekday::Mon).unwrap()
}

/// What a search gets from these stops between `from` and `to`, checked.
pub fn patterns_of(
    feed: &Feed,
    stop_ids: Vec<String>,
    date: NaiveDate,
    (from_time, to_time): (i32, i32),
) -> PatternsByStopsResponse {
    let request = PatternsByStopsRequest {
        stop_ids,
        date,
        from_time,
        to_time,
        exclude_pattern_ids: Vec::new(),
        alighting: false,
        realtime_version: None,
        bicycles: false,
    };
    let response = query::patterns_by_stops(feed, None, &request).unwrap();
    assert_pattern_invariants(&response);
    response
}

/// The first trip of each of the first patterns, from its first to its last stop.
pub fn whole_rides(feed: &Feed, response: &PatternsByStopsResponse) -> Vec<TripSegment> {
    let ride = |p: &tm_contract::graph::Pattern| TripSegmentRef {
        trip_id: p.trips[0].trip_id.clone(),
        service_date: None,
        from_index: 0,
        to_index: p.stop_ids.len() as u32 - 1,
    };
    let request = TripSegmentsRequest {
        segments: response.patterns.iter().take(10).map(ride).collect(),
        realtime_version: None,
    };
    query::trip_segments(feed, None, &request).unwrap().segments
}

pub fn stops_near(feed: &Feed, (lat, lon): (f64, f64), radius_m: f64) -> Vec<String> {
    let stops = feed.boarding_stops.iter().map(|&s| &feed.stops[s as usize].stop);
    stops
        .filter(|s| {
            let dx = (s.lon - lon) * lat.to_radians().cos() * 111_320.0;
            let dy = (s.lat - lat) * 111_320.0;
            (dx * dx + dy * dy).sqrt() <= radius_m
        })
        .map(|s| s.stop_id.clone())
        .collect()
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
        let mut seen: Vec<(&str, NaiveDate)> = pattern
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

/// Checks `POST /v1/departures` against the timetables of the single stops
/// (contract 2.10) of every service day around: the windows of three hours that
/// start every 20 minutes from an hour before `midnight` to a day after it.
pub async fn assert_departures_are_those_of_the_stops(
    app: &Router,
    date: &str,
    midnight: i64,
    stop_ids: &[&str],
) {
    let date: NaiveDate = date.parse().unwrap();
    let mut timetables: Vec<Vec<(i64, Value)>> = Vec::new();
    for stop_id in stop_ids {
        let mut timetable = Vec::new();
        for day in -2..=2 {
            let date = date + chrono::Duration::days(day);
            let path = percent_encoded(stop_id);
            let (status, body) = get(app, &format!("/v1/stops/{path}?date={date}")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            for departure in body["departures"].as_array().unwrap() {
                let mut departure = departure.clone();
                departure["service_date"] = date.to_string().into();
                let time = departure["departure"].as_i64().unwrap();
                timetable.push((midnight + day * 86_400 + time, departure));
            }
        }
        timetable.sort_by_key(|(at, d)| (*at, d["trip_id"].to_string()));
        timetables.push(timetable);
    }
    for start in (-3..=72).map(|n| midnight + n * 1200) {
        let window = start..start + 3 * 3600;
        let request = serde_json::json!({
            "stop_ids": stop_ids, "from": window.start, "to": window.end
        });
        let (status, mut body) = post(app, "/v1/departures", request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // Only this call tells where a train goes on to.
        let lists = body["departures"].as_array_mut().unwrap().iter_mut();
        for departure in lists.flat_map(|list| list.as_array_mut().unwrap()) {
            let onward = departure.as_object_mut().unwrap().remove("onward_stop_ids");
            assert!(onward.is_none() || !departure["trip_short_name"].is_null(), "{departure}");
        }
        let expected: Vec<Vec<&Value>> = timetables
            .iter()
            .map(|t| t.iter().filter(|(at, _)| window.contains(at)).map(|(_, d)| d).collect())
            .collect();
        assert_eq!(body["departures"], serde_json::json!(expected), "{window:?}");
        let mut routes: Vec<&str> = expected
            .iter()
            .flatten()
            .map(|d| d["route_id"].as_str().unwrap())
            .collect();
        routes.sort();
        routes.dedup();
        let listed = body["routes"].as_array().unwrap().iter();
        let listed: Vec<&str> = listed.map(|r| r["route_id"].as_str().unwrap()).collect();
        assert_eq!(listed, routes);
    }
}

fn percent_encoded(id: &str) -> String {
    id.bytes().map(|b| format!("%{b:02X}")).collect()
}
