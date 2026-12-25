//! Graph registration (`docs/contracts.md` 3.5) against a core started with
//! `tm_core::start` and the mock graphs of `mock_graph::multi_fixture`:
//! hot add and removal, the planner swap, auth, the synchronous checks.

mod common;

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{connect, fixture_path, get, grid, post_json, send, spawn};
use tm_contract::admin::{GraphSource, RegistryEntry, RegistryResponse, RegistryState};
use tm_contract::plan::{InfoResponse, PlanResponse};
use tm_contract::{ErrorBody, ErrorCode, Mode};
use tm_core::mock_graph::{self, MockGraph};
use tm_core::registry::NO_LINKED_STOPS;
use tm_core::{app, start, Config, RegisterToken};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::{BoundingBox, ListPlacesInBboxRequest, SearchStopsRequest};
use serde_json::Value;

const TOKEN: &str = "s3cret";
const VERSION: &str = "mock00000000";
const DEP: &str = "2026-11-30T06:15:00+01:00";

/// Static graphs, registration on.
fn config(statics: &[(&str, &MockGraph)]) -> Config {
    let graphs: Vec<_> = statics.iter().map(|(id, mock)| (*id, mock.url())).collect();
    let mut config = common::config(&graphs, fixture_path());
    config.register_token = RegisterToken::new(TOKEN);
    config.params.graph_retry = Duration::from_millis(50);
    config
}

/// A core with its rebuild worker.
fn core(config: Config) -> axum::Router {
    let (state, _worker) = start(config);
    app(state)
}

fn admin(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    match body {
        Some(body) => builder
            .header("content-type", "application/json")
            .body(Body::from(body.to_string())),
        None => builder.body(Body::empty()),
    }
    .unwrap()
}

fn registration(feed_id: &str, url: &str, version: &str) -> Value {
    serde_json::json!({ "feed_id": feed_id, "url": url, "feed_version": version })
}

async fn register(router: &axum::Router, feed_id: &str, url: &str) -> (StatusCode, Value) {
    let body = registration(feed_id, url, VERSION);
    let (status, _, json) = send(
        router,
        admin("POST", "/admin/graphs", Some(TOKEN), Some(body)),
    )
    .await;
    (status, json)
}

async fn delete(router: &axum::Router, feed_id: &str) -> (StatusCode, Value) {
    let uri = format!("/admin/graphs/{feed_id}");
    let (status, _, json) = send(router, admin("DELETE", &uri, Some(TOKEN), None)).await;
    (status, json)
}

async fn registry(router: &axum::Router) -> RegistryResponse {
    let (status, _, json) = send(router, admin("GET", "/admin/graphs", Some(TOKEN), None)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    serde_json::from_value(json).expect("matches the contract")
}

fn entry<'a>(r: &'a RegistryResponse, feed_id: &str) -> Option<&'a RegistryEntry> {
    r.graphs.iter().find(|g| g.feed_id == feed_id)
}

fn state_of(r: &RegistryResponse, feed_id: &str) -> Option<RegistryState> {
    entry(r, feed_id).map(|e| e.state)
}

/// Polls `GET /admin/graphs` until `done`.
async fn wait_for(
    router: &axum::Router,
    what: &str,
    done: impl Fn(&RegistryResponse) -> bool,
) -> RegistryResponse {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let r = registry(router).await;
        if done(&r) {
            return r;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {r:#?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn health(router: &axum::Router) -> String {
    let (_, _, json) = send(router, get("/health")).await;
    json["status"].as_str().unwrap().to_string()
}

async fn info(router: &axum::Router) -> InfoResponse {
    let (status, _, json) = send(router, get("/info")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    serde_json::from_value(json).unwrap()
}

fn feed_ids(info: &InfoResponse) -> Vec<&str> {
    info.feeds.iter().map(|f| f.feed_id.as_str()).collect()
}

/// NW corner -> SW corner: by transit this needs bus-a then rail-b.
fn nw_to_sw() -> String {
    plan_body(grid(3, 0), grid(0, 0))
}

fn plan_body(from: [f64; 2], to: [f64; 2]) -> String {
    serde_json::json!({
        "from": { "lat": from[1], "lon": from[0] },
        "to": { "lat": to[1], "lon": to[0] },
        "departure": DEP,
        "max_itineraries": 5,
    })
    .to_string()
}

async fn plan(router: &axum::Router) -> PlanResponse {
    let (status, _, json) = send(router, post_json("/plan", &nw_to_sw())).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    serde_json::from_value(json).expect("matches the contract")
}

fn uses_rail(plan: &PlanResponse) -> bool {
    plan.itineraries
        .iter()
        .any(|i| i.legs.iter().any(|l| l.mode == Mode::Rail))
}

fn plan_graphs(plan: &PlanResponse) -> Vec<&str> {
    plan.timing
        .graphs
        .iter()
        .map(|g| g.graph_id.as_str())
        .collect()
}

fn error_code(json: Value) -> ErrorCode {
    serde_json::from_value::<ErrorBody>(json)
        .unwrap()
        .error
        .code
}

/// A core serving static bus-a (`graphs_version` 1).
async fn core_with_bus(bus: &MockGraph) -> axum::Router {
    let router = core(config(&[("bus-a", bus)]));
    let r = wait_for(&router, "bus-a active", |r| {
        state_of(r, "bus-a") == Some(RegistryState::Active)
    })
    .await;
    assert_eq!(r.graphs_version, 1);
    assert_eq!(health(&router).await, "ok");
    router
}

#[tokio::test]
async fn register_use_and_remove_a_graph() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let (bus, rail) = (spawn(bus).await, spawn(rail).await);
    let router = core_with_bus(&bus).await;
    let static_entry = registry(&router).await.graphs[0].clone();
    assert_eq!(
        (static_entry.source, static_entry.registered_at),
        (GraphSource::Static, None)
    );
    assert_eq!(static_entry.feed_version.as_deref(), Some(VERSION));
    assert!(!uses_rail(&plan(&router).await));

    let (status, json) = register(&router, "rail-b", &format!("{}/", rail.url())).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    assert_eq!(json["status"], "pending");
    assert_eq!(json["graphs_version"], 1);
    let r = wait_for(&router, "rail-b active", |r| {
        state_of(r, "rail-b") == Some(RegistryState::Active) && r.graphs_version > 1
    })
    .await;
    assert_eq!(r.graphs_version, 2);
    let ids: Vec<&str> = r.graphs.iter().map(|g| g.feed_id.as_str()).collect();
    assert_eq!(ids, ["bus-a", "rail-b"]);
    let e = entry(&r, "rail-b").unwrap();
    assert_eq!(e.url, rail.url(), "trailing / dropped");
    assert_eq!(e.source, GraphSource::Registered);
    assert_eq!(e.feed_version.as_deref(), Some(VERSION));
    assert!(e.registered_at.is_some() && e.last_seen.is_some());
    assert_eq!(e.error, None);

    // The plan now changes graph, and /info credits both feeds.
    let changing = plan(&router).await;
    let it = changing
        .itineraries
        .iter()
        .find(|i| i.transfers == 1)
        .unwrap_or_else(|| panic!("a bus + rail itinerary: {changing:#?}"));
    let modes: Vec<Mode> = it.legs.iter().map(|l| l.mode).collect();
    assert_eq!(
        modes,
        [Mode::Walk, Mode::Bus, Mode::Walk, Mode::Rail, Mode::Walk]
    );
    let both = info(&router).await;
    assert_eq!(feed_ids(&both), ["bus-a", "rail-b"]);
    assert_eq!(both.attributions.len(), 3, "OSM + one per feed");
    assert_eq!(both.feeds[1].connected_feeds, ["bus-a"]);

    // Heartbeat: nothing changes.
    let (status, json) = register(&router, "rail-b", &rail.url()).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["status"], "active");
    assert_eq!(json["graphs_version"], 2);
    let beat = entry(&registry(&router).await, "rail-b").unwrap().clone();
    assert_eq!(beat.registered_at, e.registered_at);
    assert!(beat.last_seen > e.last_seen);

    // Removal.
    let (status, json) = delete(&router, "rail-b").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    assert_eq!(json["status"], "pending");
    let r = wait_for(&router, "rebuild without rail-b", |r| r.graphs_version == 3).await;
    assert!(entry(&r, "rail-b").is_none());
    assert_eq!(feed_ids(&info(&router).await), ["bus-a"]);
    assert!(!uses_rail(&plan(&router).await));
    let (status, json) = delete(&router, "rail-b").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert_eq!(error_code(json), ErrorCode::NotFound);
    let (status, json) = delete(&router, "bus-a").await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(error_code(json), ErrorCode::Conflict);
}

#[tokio::test]
async fn plan_in_flight_during_a_swap_finishes_on_the_old_planner() {
    let delay = Duration::from_millis(2500);
    let [mut bus, rail, _] = mock_graph::multi_fixture();
    bus.delayed_paths = vec![("/v1/calendar".into(), delay)];
    let (bus, rail) = (spawn(bus).await, spawn(rail).await);
    let router = core_with_bus(&bus).await;

    // NW -> SE: bus-a alone serves it; with rail-b, rail-b is an endpoint
    // graph too (its SE station is next to the bus stop).
    let nw_to_se = plan_body(grid(3, 0), grid(0, 3));
    let r = router.clone();
    let body = nw_to_se.clone();
    let in_flight = tokio::spawn(async move { send(&r, post_json("/plan", &body)).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (status, _) = register(&router, "rail-b", &rail.url()).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    wait_for(&router, "rail-b active", |r| {
        state_of(r, "rail-b") == Some(RegistryState::Active)
    })
    .await;
    assert!(
        !in_flight.is_finished(),
        "the swap happened during the plan"
    );

    let (status, _, json) = in_flight.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{json}");
    let old: PlanResponse = serde_json::from_value(json).unwrap();
    assert_eq!(plan_graphs(&old), ["bus-a"], "{old:#?}");
    assert!(old.timing.total_ms >= delay.as_millis() as u64);
    assert!(!old.itineraries.is_empty());

    // New requests use the new planner. bus-a's calendar answer was carried
    // over (same feed_version): no second slow calendar call.
    let started = Instant::now();
    let (status, _, json) = send(&router, post_json("/plan", &nw_to_se)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let new: PlanResponse = serde_json::from_value(json).unwrap();
    assert!(started.elapsed() < delay, "{:?}", started.elapsed());
    assert_eq!(plan_graphs(&new), ["bus-a", "rail-b"], "{new:#?}");
    assert!(uses_rail(&plan(&router).await));
}

#[tokio::test]
async fn empty_static_list_becomes_ready_on_the_first_registration() {
    let [bus, rail, far] = mock_graph::multi_fixture();
    let (bus, rail, far) = (spawn(bus).await, spawn(rail).await, spawn(far).await);
    let router = core(config(&[]));
    assert_eq!(health(&router).await, "loading");
    let (status, _, json) = send(&router, post_json("/plan", &nw_to_sw())).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error_code(json), ErrorCode::NotReady);
    let r = registry(&router).await;
    assert_eq!((r.graphs_version, r.graphs.len()), (0, 0));

    // Three graphs starting together: one rebuild.
    for (id, mock) in [("bus-a", &bus), ("rail-b", &rail), ("far-c", &far)] {
        let (status, json) = register(&router, id, &mock.url()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{id}: {json}");
        assert_eq!(json["graphs_version"], 0);
    }
    let r = wait_for(&router, "all active", |r| {
        r.graphs.len() == 3 && r.graphs.iter().all(|g| g.state == RegistryState::Active)
    })
    .await;
    assert_eq!(r.graphs_version, 1, "coalesced into one rebuild");
    assert_eq!(health(&router).await, "ok");
    let far = entry(&r, "far-c").unwrap();
    assert_eq!(far.error.as_deref(), Some(NO_LINKED_STOPS));
    assert_eq!(entry(&r, "bus-a").unwrap().error, None);

    let all = info(&router).await;
    assert_eq!(
        feed_ids(&all),
        ["bus-a", "rail-b", "far-c"],
        "registration order"
    );
    assert_eq!(all.timezone, "Europe/Rome");
    assert_eq!(all.feeds[2].stop_count, 0);
    assert!(uses_rail(&plan(&router).await));

    // Removing every graph: no planner, loading again.
    for id in ["bus-a", "rail-b", "far-c"] {
        assert_eq!(delete(&router, id).await.0, StatusCode::ACCEPTED);
    }
    let r = wait_for(&router, "no graph left", |r| r.graphs_version == 2).await;
    assert!(r.graphs.is_empty());
    assert_eq!(health(&router).await, "loading");
    let (status, _, _) = send(&router, get("/info")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn admin_endpoints_do_not_exist_without_a_token() {
    let [bus, _, _] = mock_graph::multi_fixture();
    let bus = spawn(bus).await;
    let mut config = config(&[("bus-a", &bus)]);
    config.register_token = None;
    let router = core(config);
    let (status, _, unknown) = send(&router, get("/no/such/path")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let body = registration("rail-b", "http://127.0.0.1:1", VERSION);
    for request in [
        admin("GET", "/admin/graphs", Some(TOKEN), None),
        admin("POST", "/admin/graphs", Some(TOKEN), Some(body)),
        admin("DELETE", "/admin/graphs/bus-a", None, None),
    ] {
        let (status, _, json) = send(&router, request).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(json, unknown, "same body as an unknown path");
    }
}

#[tokio::test]
async fn wrong_or_missing_token_is_401() {
    let [bus, _, _] = mock_graph::multi_fixture();
    let bus = spawn(bus).await;
    bus.set_down(true);
    let router = core(config(&[("bus-a", &bus)]));
    for token in [Some("wrong"), Some("s3cre"), Some("s3crte"), Some(""), None] {
        for request in [
            admin("GET", "/admin/graphs", token, None),
            // The token is checked before the body.
            admin("POST", "/admin/graphs", token, Some(Value::Null)),
            admin("DELETE", "/admin/graphs/bus-a", token, None),
        ] {
            let (status, _, json) = send(&router, request).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{token:?}: {json}");
            assert_eq!(error_code(json), ErrorCode::Unauthorized);
        }
    }
    let list = |header: &str| {
        let request = Request::get("/admin/graphs").header("authorization", header);
        send(&router, request.body(Body::empty()).unwrap())
    };
    for header in [format!("Basic {TOKEN}"), "Bearer".into(), TOKEN.into()] {
        assert_eq!(list(&header).await.0, StatusCode::UNAUTHORIZED, "{header}");
    }
    assert_eq!(list(&format!("bearer  {TOKEN} ")).await.0, StatusCode::OK);
    // Answers while loading (no 503).
    assert_eq!(registry(&router).await.graphs_version, 0);
}

#[tokio::test]
async fn synchronous_checks() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let (bus, rail) = (spawn(bus).await, spawn(rail).await);
    let router = core(config(&[("bus-a", &bus)]));
    let post = |body: Value| admin("POST", "/admin/graphs", Some(TOKEN), Some(body));

    // 1. Body shape, feed_id, url: 400.
    for body in [
        serde_json::json!({ "feed_id": "rail-b", "url": rail.url() }),
        registration("rail b", &rail.url(), VERSION),
        registration("", &rail.url(), VERSION),
        registration("rail-b", "ftp://127.0.0.1:1", VERSION),
        registration("rail-b", "http://", VERSION),
        registration("rail-b", "http:///x", VERSION),
        registration("rail-b", "http://a b", VERSION),
    ] {
        let (status, _, json) = send(&router, post(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {json}");
        assert_eq!(error_code(json), ErrorCode::InvalidRequest);
    }
    let not_json = Request::post("/admin/graphs")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::from("{"))
        .unwrap();
    assert_eq!(send(&router, not_json).await.0, StatusCode::BAD_REQUEST);

    // 2. Unreachable URL: 502.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    for url in ["http://{}", "https://{}", "http://{}/x"] {
        let url = url.replace("{}", &closed.to_string());
        let (status, _, json) = send(&router, post(registration("rail-b", &url, VERSION))).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{url}: {json}");
        assert_eq!(error_code(json), ErrorCode::GraphUnavailable);
    }
    // Non-2xx from the graph: 502.
    rail.set_down(true);
    let (status, _, _) = send(&router, post(registration("rail-b", &rail.url(), VERSION))).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    rail.set_down(false);

    // 2. What the graph reports must match the body: 400.
    let (status, _, json) = send(&router, post(registration("rail-b", &rail.url(), "v2"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert!(json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("feed_version"));
    let (status, _, json) = send(&router, post(registration("bus-x", &rail.url(), VERSION))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert!(json["error"]["message"]
        .as_str()
        .unwrap()
        .contains("feed_id"));

    // Nothing was registered.
    assert!(entry(&registry(&router).await, "rail-b").is_none());
}

#[tokio::test]
async fn url_conflict_and_takeover() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let (bus, rail_a) = (spawn(bus).await, spawn(rail.clone()).await);
    let rail_b = spawn(rail).await;
    let router = core_with_bus(&bus).await;
    assert_eq!(
        register(&router, "rail-b", &rail_a.url()).await.0,
        StatusCode::ACCEPTED
    );
    wait_for(&router, "rail-b active", |r| {
        state_of(r, "rail-b") == Some(RegistryState::Active)
    })
    .await;

    // Another live process claims rail-b: 409, nothing changes.
    let (status, json) = register(&router, "rail-b", &rail_b.url()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert!(json["error"]["message"].as_str().unwrap().contains(&rail_a.url()));
    assert_eq!(error_code(json), ErrorCode::Conflict);
    assert_eq!(
        entry(&registry(&router).await, "rail-b").unwrap().url,
        rail_a.url()
    );

    // The first process is gone: the graph moved.
    rail_a.set_down(true);
    let (status, json) = register(&router, "rail-b", &rail_b.url()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let r = wait_for(&router, "rail-b moved", |r| {
        entry(r, "rail-b")
            .is_some_and(|e| e.state == RegistryState::Active && e.url == rail_b.url())
    })
    .await;
    assert_eq!(entry(&r, "rail-b").unwrap().source, GraphSource::Registered);
    let before = rail_b.call_count();
    let moved = plan(&router).await;
    assert!(uses_rail(&moved), "{moved:#?}");
    assert!(moved.warnings.is_empty(), "{:?}", moved.warnings);
    assert!(rail_b.call_count() > before, "served by the new URL");
}

#[tokio::test]
async fn unusable_snapshot_fails_alone() {
    let [bus, mut rail, _] = mock_graph::multi_fixture();
    rail.feed.timezone = "Mars/Olympus_Mons".into();
    let (bus, rail) = (spawn(bus).await, spawn(rail).await);
    let router = core_with_bus(&bus).await;
    assert_eq!(
        register(&router, "rail-b", &rail.url()).await.0,
        StatusCode::ACCEPTED
    );
    let r = wait_for(&router, "rail-b failed", |r| {
        state_of(r, "rail-b") == Some(RegistryState::Failed)
    })
    .await;
    let e = entry(&r, "rail-b").unwrap();
    assert!(e.error.as_deref().unwrap().contains("timezone"), "{e:?}");
    assert_eq!(r.graphs_version, 1, "the serving planner stays");
    assert_eq!(feed_ids(&info(&router).await), ["bus-a"]);
    // A failed entry is retried by the next registration.
    let (status, json) = register(&router, "rail-b", &rail.url()).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    assert_eq!(json["status"], "pending");
}

#[tokio::test]
async fn optional_static_graph_missing_at_startup_attaches_by_registering() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let (bus, rail) = (spawn(bus).await, spawn(rail).await);
    rail.set_down(true);
    let mut config = config(&[("bus-a", &bus), ("rail-b", &rail)]);
    config.graphs[1].optional = true;
    config.params.optional_graph_wait = Duration::from_millis(300);
    let started = Instant::now();
    let router = core(config);
    let r = wait_for(&router, "first planner", |r| r.graphs_version == 1).await;
    assert!(started.elapsed() < Duration::from_secs(5), "no longer than its wait");
    let e = entry(&r, "rail-b").unwrap();
    assert_eq!(
        (e.state, e.source),
        (RegistryState::Unavailable, GraphSource::Static)
    );
    assert!(e.error.is_some());
    assert!(rail.call_count() >= 2, "retried");
    let info0 = info(&router).await;
    assert_eq!(info0.unavailable_graphs, ["rail-b"]);
    assert_eq!(feed_ids(&info0), ["bus-a"]);
    assert!(!uses_rail(&plan(&router).await));
    let mut client = MobilityServiceClient::new(connect(router.clone()).await);
    let found = client.search_stops(SearchStopsRequest::default()).await.unwrap().into_inner();
    assert_eq!(found.unavailable_feeds, ["rail-b"]);
    let [min_lon, min_lat, max_lon, max_lat] = info0.bbox;
    let bbox = Some(BoundingBox { min_lon, min_lat, max_lon, max_lat });
    let area = ListPlacesInBboxRequest { bbox, ..Default::default() };
    let found = client.list_places_in_bbox(area).await.unwrap().into_inner();
    assert_eq!(found.unavailable_feeds, ["rail-b"]);

    rail.set_down(false);
    assert_eq!(
        register(&router, "rail-b", &rail.url()).await.0,
        StatusCode::ACCEPTED
    );
    let r = wait_for(&router, "rail-b active", |r| {
        state_of(r, "rail-b") == Some(RegistryState::Active)
    })
    .await;
    assert_eq!(entry(&r, "rail-b").unwrap().source, GraphSource::Static);
    let info1 = info(&router).await;
    assert!(info1.unavailable_graphs.is_empty());
    assert_eq!(feed_ids(&info1), ["bus-a", "rail-b"], "configuration order");
    assert!(uses_rail(&plan(&router).await));
}

/// A static graph does not register itself: the core sees by itself that it
/// came back with another timetable.
#[tokio::test]
async fn static_graph_restarted_on_a_new_timetable_is_reloaded() {
    let [bus, _, _] = mock_graph::multi_fixture();
    let mut renewed = bus.clone();
    renewed.feed.feed_version = "mock00000001".into();
    renewed.feed.name = "The new timetable".into();
    let bus = spawn(bus).await;
    let mut config = config(&[("bus-a", &bus)]);
    config.params.graph_check = Duration::from_millis(50);
    let router = core(config);
    wait_for(&router, "first planner", |r| r.graphs_version == 1).await;

    let addr = bus.addr.to_string();
    drop(bus);
    let _renewed = loop {
        // The port is free a moment after the old graph ends.
        match mock_graph::spawn(renewed.clone(), &addr).await {
            Ok(graph) => break graph,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let r = wait_for(&router, "the new timetable", |r| r.graphs_version == 2).await;
    let e = entry(&r, "bus-a").unwrap();
    assert_eq!(e.feed_version.as_deref(), Some("mock00000001"));
    assert_eq!(info(&router).await.feeds[0].name, "The new timetable");
    assert!(!plan(&router).await.itineraries.is_empty());
}

#[tokio::test]
async fn wrong_static_feed_id_is_still_a_startup_error() {
    let [bus, _, _] = mock_graph::multi_fixture();
    let bus = spawn(bus).await;
    let (_state, worker) = start(config(&[("rail-b", &bus)]));
    let ended = tokio::time::timeout(Duration::from_secs(15), worker).await;
    let error = ended.expect("the core ends").unwrap().unwrap_err();
    assert!(error.contains("expected \"rail-b\""), "{error}");
}
