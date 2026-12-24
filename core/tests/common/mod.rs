//! Shared test helpers.
//!
//! `fixtures/grid.osm.pbf` is generated from `fixtures/grid.osm`:
//! `osmium cat core/tests/fixtures/grid.osm -o core/tests/fixtures/grid.osm.pbf --overwrite`.
//! The grid: node `1 + 4 r + c` (rows r, columns c in 0..4) sits at
//! lat `45.490 + 0.001 r`, lon `12.240 + 0.0014 c`; rows are residential
//! streets, columns footways. Extra ways: a motorway 1-16 and a `foot=no`
//! primary 4-13 (both excluded), a private `foot=yes` service diagonal 6-11
//! (included), a building (excluded) and a separate footway 301-302.
//!
//! `fixtures/town.osm.pbf` is generated from `fixtures/town.osm` in the same way.
//! Its streets are 500 m apart: 3 rows (south to north) and 11 columns (west to
//! east), node `1 + 11 r + c` at lat `45.490 + 0.0045 r`, lon `12.240 + 0.0064 c`.
//! One more street, nodes 101 to 103, is 18 km east of the others. Node 104 is 500 m
//! north of its end, along a street for pedestrians, and node 105 is 27.5 km east.
//!
//! `fixtures/boundaries.osm.pbf` holds municipalities along the road of
//! `stop_search.rs`; `fixtures/boundaries.osm` says how it is generated.
//!
//! `fixtures/parking.osm.pbf` holds parking places on the southern street of the
//! grid and of the town; `fixtures/parking.osm` says how it is generated.
//!
//! `fixtures/quarter.osm.pbf` is generated from `fixtures/quarter.osm` in the
//! same way: the few streets that `walk_steps.rs` draws.

#![allow(dead_code)]

use std::future::IntoFuture;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tm_core::mock_graph::{self, MockGraph};
use tm_core::street::StreetGraph;
use tm_core::{app, AppState, Config, Planner};
use tower::ServiceExt;

pub fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grid.osm.pbf")
}

pub fn boundaries_path() -> PathBuf {
    fixture_path().with_file_name("boundaries.osm.pbf")
}

pub fn parking_path() -> PathBuf {
    fixture_path().with_file_name("parking.osm.pbf")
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

/// Rows of `trips.txt` (`route,service,trip,headsign,short name,direction`)
/// with the stop times of each trip, `arrival/departure` where it stays.
pub type Trips<'a> = &'a [(&'a str, &'a [(&'a str, &'a str)])];

/// A feed for graph services in process: stops `(id, lat, lon)` and routes;
/// services `ALL` (every day) and `NEVER`. Buses, or trains when `id` ends with
/// `rail`.
pub fn load_feed(id: &str, stops: &[(&str, f64, f64)], routes: &[&str], trips: Trips) -> tm_graph::Feed {
    load_feed_in("Europe/Rome", &[], id, stops, routes, trips)
}

/// [`load_feed`] in a timezone, with the `stop_timezone` of the first stops.
pub fn load_feed_in(
    timezone: &str,
    stop_timezones: &[&str],
    id: &str,
    stops: &[(&str, f64, f64)],
    routes: &[&str],
    trips: Trips,
) -> tm_graph::Feed {
    static LOADED: AtomicU32 = AtomicU32::new(0);
    let n = LOADED.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tm-core-feed-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |file: &str, header: &str, rows: Vec<String>| {
        std::fs::write(dir.join(file), format!("{header}\n{}\n", rows.join("\n"))).unwrap();
    };
    write(
        "agency.txt",
        "agency_id,agency_name,agency_url,agency_timezone",
        vec![format!("1,{id} S.p.A.,https://example.org,{timezone}")],
    );
    write(
        "calendar.txt",
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date",
        vec![
            "ALL,1,1,1,1,1,1,1,20260101,20271231".into(),
            "NEVER,0,0,0,0,0,0,0,20260101,20271231".into(),
        ],
    );
    write(
        "stops.txt",
        "stop_id,stop_name,stop_lat,stop_lon,stop_timezone",
        stops
            .iter()
            .zip(stop_timezones.iter().chain(std::iter::repeat(&"")))
            .map(|((s, lat, lon), tz)| format!("{s},Stop {s},{lat},{lon},{tz}"))
            .collect(),
    );
    let route_type = if id.ends_with("rail") { 2 } else { 3 };
    write(
        "routes.txt",
        "route_id,route_short_name,route_type",
        routes.iter().map(|r| format!("{r},{r},{route_type}")).collect(),
    );
    write(
        "trips.txt",
        "route_id,service_id,trip_id,trip_headsign,trip_short_name,direction_id",
        trips.iter().map(|(row, _)| row.to_string()).collect(),
    );
    let times = trips.iter().flat_map(|(row, calls)| {
        let trip = row.split(',').nth(2).unwrap();
        let call = move |(i, (stop, time)): (usize, &(&str, &str))| {
            let (arrival, departure) = time.split_once('/').unwrap_or((time, time));
            format!("{trip},{arrival},{departure},{stop},{i}")
        };
        calls.iter().enumerate().map(call)
    });
    write(
        "stop_times.txt",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence",
        times.collect(),
    );
    let feed = tm_graph::Feed::load(&dir, tm_graph::FeedMeta::actv(id));
    std::fs::remove_dir_all(&dir).unwrap();
    feed.unwrap()
}

pub async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    url
}
