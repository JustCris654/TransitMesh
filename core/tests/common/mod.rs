//! Shared test helpers.
//!
//! `fixtures/grid.osm.pbf` is generated from `fixtures/grid.osm`:
//! `osmium cat core/tests/fixtures/grid.osm -o core/tests/fixtures/grid.osm.pbf --overwrite`.
//! The grid: node `1 + 4 r + c` (rows r, columns c in 0..4) sits at
//! lat `45.490 + 0.001 r`, lon `12.240 + 0.0014 c`; rows are residential
//! streets, all but the first oneway to the east, columns footways. Extra ways: a
//! motorway 1-16 and a `foot=no`
//! primary 4-13 (both excluded), a private `foot=yes` service diagonal 6-11
//! (included), a building (excluded) and two separate footways 301-302 and 303-304.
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
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::IntoResponse;
use axum::Router;
use tm_core::mock_graph::{self, MockGraph, MockGraphData};
use tm_core::street::StreetGraph;
use tm_core::{app, AppState, Config, GraphSpec};
use tm_graph::realtime::{CallUpdate, Snapshot, TripChange, TripRef, TripUpdate};
use tonic::transport::{Channel, Endpoint};
use tower::ServiceExt;

pub fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/grid.osm.pbf")
}

pub fn town_path() -> PathBuf {
    fixture_path().with_file_name("town.osm.pbf")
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

/// `[lon, lat]` of a crossing in the streets of [`town_path`].
pub fn town(row: u32, col: u32) -> [f64; 2] {
    [12.24 + 0.0064 * f64::from(col), 45.49 + 0.0045 * f64::from(row)]
}

/// A core over `(feed id, URL)` graphs and the streets of `osm_path`.
pub fn config(graphs: &[(&str, String)], osm_path: PathBuf) -> Config {
    let var = |name: &str| (name == "TM_OSM_PATH").then(|| osm_path.display().to_string());
    let mut config = Config::from_lookup(var, |_| unreachable!("no file is named")).unwrap();
    config.graphs = graphs.iter().map(|(id, url)| GraphSpec::required(Some(id), url)).collect();
    config
}

/// A core started like the server, once it has a planner.
pub async fn start_core(config: Config) -> AppState {
    // Only the log says why a planner cannot be built.
    let log = tracing_subscriber::fmt().with_max_level(tracing::Level::ERROR);
    let _ = log.with_test_writer().try_init();
    let (state, worker) = tm_core::start(config);
    let planner = async {
        while state.current_planner().is_none() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::select! {
        ended = worker => panic!("the core ended: {ended:?}"),
        found = tokio::time::timeout(Duration::from_secs(60), planner) => found.expect("a planner"),
    }
    state
}

/// A core whose only graph never answers.
pub fn loading_core() -> Router {
    app(tm_core::start(config(&[("gone", "http://127.0.0.1:1".into())], fixture_path())).0)
}

/// A mock graph and a ready core router wired to it.
pub async fn ready_app() -> (MockGraph, Router) {
    ready_app_with(mock_graph::fixture()).await
}

/// [`ready_app`] over custom mock data.
pub async fn ready_app_with(data: MockGraphData) -> (MockGraph, Router) {
    let mock = spawn(data).await;
    let mut config = config(&[("any", mock.url())], fixture_path());
    // As with `TM_GRAPH_URL`: whatever the graph reports.
    config.graphs[0].id = None;
    let state = start_core(config).await;
    (mock, app(state))
}

pub async fn spawn(data: MockGraphData) -> MockGraph {
    mock_graph::spawn(data, "127.0.0.1:0").await.unwrap()
}

pub async fn send(
    router: &Router,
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

/// Rows of `trips.txt` (`route,service,trip,headsign,short name,direction`, and `,1`
/// for a trip that takes a bicycle) with the stop times of each trip, `arrival/departure` where it stays.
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
        "route_id,service_id,trip_id,trip_headsign,trip_short_name,direction_id,bikes_allowed",
        trips.iter().map(|(row, _)| row.to_string() + &",".repeat(6 - row.matches(',').count())).collect(),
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
    let feed = tm_graph::Feed::load(&dir, tm_graph::FeedMeta::new(id));
    std::fs::remove_dir_all(&dir).unwrap();
    feed.unwrap()
}

/// A graph service.
pub fn graph(feed: tm_graph::Feed) -> Router {
    tm_graph::app(tm_graph::AppState::ready(feed))
}

/// The router of a graph service, and a switch: while it is set, all answers are 503.
pub fn with_switch(router: Router) -> (Router, Arc<AtomicBool>) {
    let is_down = Arc::new(AtomicBool::new(false));
    let switch = is_down.clone();
    let layer = from_fn(move |request, next: Next| {
        let is_down = is_down.load(Ordering::SeqCst);
        async move {
            match is_down {
                true => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                false => next.run(request).await,
            }
        }
    });
    (router.layer(layer), switch)
}

/// Lays what a source says over a graph, at 08:00 of 2026-12-16 in Rome.
pub fn set_realtime(graph: &tm_graph::AppState, snapshot: Snapshot) {
    graph.set_realtime(&[Arc::new(snapshot)], "2026-12-16T07:00:00Z".parse().unwrap());
}

pub fn trip_update(
    trip_id: &str,
    date: &str,
    change: TripChange,
    calls: Vec<CallUpdate>,
) -> TripUpdate {
    let trip = TripRef {
        trip_id: Some(trip_id.into()),
        start_date: Some(date.parse().unwrap()),
        ..TripRef::default()
    };
    TripUpdate { trip, change, calls }
}

pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    url
}

/// A gRPC connection to the router on a real socket.
pub async fn connect(router: Router) -> Channel {
    let url = serve(router).await;
    Endpoint::from_shared(url).unwrap().connect().await.unwrap()
}
