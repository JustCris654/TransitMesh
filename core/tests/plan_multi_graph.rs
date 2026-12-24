//! `/plan` over several mock graphs (`tm_core::mock_graph::multi_fixture`):
//! an itinerary that must change graph, parallel calls, graph selection,
//! a graph going down, optional graphs at startup.

mod common;

use std::time::Duration;

use axum::http::StatusCode;
use common::{fixture_path, get, grid, post_json, send, serve};
use tm_contract::plan::{GraphPlanStatus, GraphRole, InfoResponse, PlanResponse, WarningCode};
use tm_contract::{ErrorBody, ErrorCode, Mode};
use tm_core::mock_graph::{self, MockGraph, MockGraphData, MockWire};
use tm_core::{app, AppState, Config, GraphSpec, Planner};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::{BoundingBox, ListPlacesInBboxRequest, SearchStopsRequest};
use tonic::transport::Endpoint;

const DEP: &str = "2026-11-30T06:15:00+01:00";

fn body(from: [f64; 2], to: [f64; 2]) -> String {
    serde_json::json!({
        "from": { "lat": from[1], "lon": from[0] },
        "to": { "lat": to[1], "lon": to[0] },
        "departure": DEP,
        "max_itineraries": 5,
    })
    .to_string()
}

fn config(mocks: &[&MockGraph], ids: &[&str]) -> Config {
    let mut config = Config::single("127.0.0.1:0", "http://unused", fixture_path());
    config.graphs = mocks
        .iter()
        .zip(ids)
        .map(|(m, id)| GraphSpec::required(Some(id), &m.url()))
        .collect();
    config
}

/// The three graphs of the multi fixture (optionally changed) and a core.
async fn ready(change: impl FnOnce(&mut [MockGraphData; 3])) -> (Vec<MockGraph>, axum::Router) {
    ready_with(change, |_| {}).await
}

async fn ready_with(
    change: impl FnOnce(&mut [MockGraphData; 3]),
    tune: impl FnOnce(&mut tm_core::Params),
) -> (Vec<MockGraph>, axum::Router) {
    let mut data = mock_graph::multi_fixture();
    change(&mut data);
    let mut mocks = Vec::new();
    for d in data {
        mocks.push(mock_graph::spawn(d, "127.0.0.1:0").await.unwrap());
    }
    let mut config = config(
        &mocks.iter().collect::<Vec<_>>(),
        &["bus-a", "rail-b", "far-c"],
    );
    tune(&mut config.params);
    let planner = Planner::load(&config).await.expect("planner loads");
    (mocks, app(AppState::ready(planner)))
}

/// Adds bus-a line `B`: `1` (NW) -> `3` (NE corner), 1 min ride.
fn add_north_line(data: &mut [MockGraphData; 3]) {
    let bus = &mut data[0];
    bus.stops.push(tm_contract::graph::Stop {
        stop_id: "3".into(),
        name: "Bus Nord Est".into(),
        lat: 45.4931,
        lon: 12.2442,
        code: None,
        parent_station: None,
    });
    let mut line = bus.patterns[0].clone();
    line.pattern_id = "B:0".into();
    line.route_id = "B".into();
    line.stop_ids = vec!["1".into(), "3".into()];
    for t in &mut line.trips {
        t.trip_id = t.trip_id.replace("BA", "BB");
        t.arrivals[1] = t.arrivals[0] + 60;
        t.departures[1] = t.arrivals[1];
    }
    bus.patterns.push(line);
    bus.routes.push(tm_contract::graph::Route {
        route_id: "B".into(),
        short_name: Some("B".into()),
        ..bus.routes[0].clone()
    });
}

async fn plan(router: &axum::Router, body: &str) -> PlanResponse {
    let (status, _, json) = send(router, post_json("/plan", body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    serde_json::from_value(json).expect("matches the contract")
}

/// NW corner -> SW corner: bus-a to the SE corner, walk, rail-b west.
fn nw_to_sw() -> String {
    body(grid(3, 0), grid(0, 0))
}

/// Without a timetable at one end nothing can be found: that is not an empty answer,
/// although the graph at the other end has one.
#[tokio::test]
async fn a_date_without_a_timetable_at_one_end_is_an_error() {
    let expire = |data: &mut MockGraphData, from: &str, to: &str| {
        data.feed.valid_from = from.parse().unwrap();
        data.feed.valid_to = to.parse().unwrap();
    };
    let bus = |data: &mut [MockGraphData; 3]| expire(&mut data[0], "2026-10-01", "2026-11-29");
    // Only the days until the first of the two ends have a journey.
    let both = |data: &mut [MockGraphData; 3]| {
        bus(data);
        expire(&mut data[1], "2026-10-15", "2026-11-20");
    };
    let mut request: serde_json::Value = serde_json::from_str(&nw_to_sw()).unwrap();
    // Only the bus is that near to the origin, and only the train to the destination.
    request["max_access_m"] = 100.into();
    let only_rides = |p: &mut tm_core::Params| p.max_direct_walk_m = 100.0;
    for ((_mocks, router), dates) in [
        (ready_with(bus, only_rides).await, "2026-10-01..2026-11-29"),
        (ready_with(both, only_rides).await, "2026-10-15..2026-11-20"),
    ] {
        for arrive_by in [false, true] {
            request["arrive_by"] = arrive_by.into();
            let (status, _, json) = send(&router, post_json("/plan", &request.to_string())).await;
            let ErrorBody { error } = serde_json::from_value(json).unwrap();
            assert_eq!((status, error.code), (StatusCode::UNPROCESSABLE_ENTITY, ErrorCode::DateOutOfRange));
            assert!(error.message.ends_with(&format!("validity {dates}")), "{}", error.message);
        }
    }
    // The walk is an answer.
    let (_mocks, router) = ready(bus).await;
    let walk = plan(&router, &request.to_string()).await;
    assert_eq!((walk.itineraries.len(), walk.warnings.len()), (1, 1));
}

#[tokio::test]
async fn itinerary_changes_graph() {
    let (mocks, router) = ready(|_| {}).await;
    let before: Vec<u32> = mocks.iter().map(MockGraph::call_count).collect();
    let plan = plan(&router, &nw_to_sw()).await;
    let it = plan
        .itineraries
        .iter()
        .find(|i| i.transfers == 1)
        .unwrap_or_else(|| panic!("a bus + rail itinerary: {plan:#?}"));
    let modes: Vec<Mode> = it.legs.iter().map(|l| l.mode).collect();
    assert_eq!(
        modes,
        [Mode::Walk, Mode::Bus, Mode::Walk, Mode::Rail, Mode::Walk]
    );
    let (bus, walk, rail) = (&it.legs[1], &it.legs[2], &it.legs[3]);
    assert_eq!(bus.feed_id.as_deref(), Some("bus-a"));
    assert_eq!(bus.trip_id.as_deref(), Some("BA02"), "06:20 bus");
    assert_eq!(
        bus.route.as_ref().unwrap().agency_name.as_deref(),
        Some("Bus A S.p.A.")
    );
    assert_eq!(rail.feed_id.as_deref(), Some("rail-b"));
    assert_eq!(rail.trip_id.as_deref(), Some("RB02"), "06:26 train");
    let route = rail.route.as_ref().unwrap();
    assert_eq!(
        (route.short_name.as_deref(), route.agency_name.as_deref()),
        (Some("R"), Some("Rail B"))
    );
    // Same stop ids in both graphs; the feed id tells them apart.
    assert_eq!(bus.to.stop_id.as_deref(), Some("2"));
    assert_eq!(bus.to.feed_id.as_deref(), Some("bus-a"));
    assert_eq!(rail.from.stop_id.as_deref(), Some("1"));
    assert_eq!(rail.from.feed_id.as_deref(), Some("rail-b"));
    assert_eq!(rail.to.name, "Stazione Sud Ovest");
    // The interchange walk joins the two graphs.
    assert_eq!(walk.feed_id, None);
    assert_eq!((&walk.from, &walk.to), (&bus.to, &rail.from));
    assert!(walk.distance_m < 100, "{}", walk.distance_m);
    for leg in [&it.legs[0], &it.legs[4]] {
        assert!(leg.feed_id.is_none());
    }
    assert!(it.legs[0].from.feed_id.is_none());

    // Both graphs are endpoints (bus near the origin, rail near the
    // destination); far-c is never called.
    let graphs: Vec<(&str, GraphRole, GraphPlanStatus)> = plan
        .timing
        .graphs
        .iter()
        .map(|g| (g.graph_id.as_str(), g.role, g.status))
        .collect();
    assert_eq!(
        graphs,
        [
            ("bus-a", GraphRole::Endpoint, GraphPlanStatus::Used),
            ("rail-b", GraphRole::Endpoint, GraphPlanStatus::Used),
        ]
    );
    assert!(plan.warnings.is_empty());
    let deltas: Vec<u32> = mocks
        .iter()
        .zip(&before)
        .map(|(m, b)| m.call_count() - b)
        .collect();
    assert_eq!(deltas[2], 0, "far-c cannot matter");
    for (g, delta) in plan.timing.graphs.iter().zip(&deltas) {
        assert_eq!(g.calls, *delta, "{}", g.graph_id);
        // calendar + at most one patterns-by-stops per round + segments.
        assert!(g.calls <= plan.timing.rounds + 2, "{g:?}");
        assert!(g.calls >= 3, "{g:?}");
    }
    assert_eq!(plan.timing.graph_calls, deltas.iter().sum::<u32>());
    assert!(plan.timing.rounds >= 2);
}

#[tokio::test]
async fn calls_to_different_graphs_run_in_parallel() {
    let delay = Duration::from_millis(150);
    let (_mocks, router) = ready(|data| {
        for d in data.iter_mut().take(2) {
            d.delayed_paths = vec![("/v1/calendar".into(), delay)];
        }
    })
    .await;
    let plan = plan(&router, &nw_to_sw()).await;
    let t = &plan.timing;
    // Two calendar calls of 150 ms each, waited for together.
    assert!(t.graph_ms >= 300, "{t:?}");
    assert!(t.graph_wall_ms < 280, "{t:?}");
    assert!(t.total_ms < 280, "{t:?}");
}

#[tokio::test]
async fn bridge_and_unrelated_graphs() {
    // NW -> NE: only bus-a has stops near the ends. rail-b has two stops in
    // the (2 km margin) corridor and an interchange with bus-a: a bridge.
    // far-c has no stop in the corridor and no interchange: never called.
    let (mocks, router) = ready(add_north_line).await;
    let before: Vec<u32> = mocks.iter().map(MockGraph::call_count).collect();
    let plan = plan(&router, &body(grid(3, 0), grid(3, 3))).await;
    let roles: Vec<(&str, GraphRole)> = plan
        .timing
        .graphs
        .iter()
        .map(|g| (g.graph_id.as_str(), g.role))
        .collect();
    assert_eq!(
        roles,
        [
            ("bus-a", GraphRole::Endpoint),
            ("rail-b", GraphRole::Bridge)
        ],
        "{plan:#?}"
    );
    assert!(plan.itineraries.iter().any(|i| i
        .legs
        .iter()
        .any(|l| l.route.as_ref().is_some_and(|r| r.route_id == "B"))));
    assert_eq!(mocks[2].call_count(), before[2]);
}

#[tokio::test]
async fn single_graph_trip_does_not_call_other_graphs() {
    // Same trip with a corridor too narrow for the rail stops (SE and SW
    // corners, ~330 m off the NW -> NE street): only bus-a is called.
    let (mocks, router) = ready_with(add_north_line, |p| {
        p.corridor_detour = 1.0;
        p.corridor_margin_m = 100.0;
    })
    .await;
    let before: Vec<u32> = mocks.iter().map(MockGraph::call_count).collect();
    let plan = plan(&router, &body(grid(3, 0), grid(3, 3))).await;
    let ids: Vec<&str> = plan
        .timing
        .graphs
        .iter()
        .map(|g| g.graph_id.as_str())
        .collect();
    assert_eq!(ids, ["bus-a"], "{plan:#?}");
    assert!(!plan.itineraries.is_empty());
    assert_eq!(mocks[1].call_count(), before[1]);
    assert_eq!(mocks[2].call_count(), before[2]);
}

#[tokio::test]
async fn a_graph_down_at_plan_time_is_a_warning() {
    let (mocks, router) = ready(|_| {}).await;
    mocks[1].set_down(true);
    let plan = plan(&router, &nw_to_sw()).await;
    assert_eq!(plan.warnings.len(), 1, "{plan:#?}");
    let w = &plan.warnings[0];
    assert_eq!(w.code, WarningCode::GraphUnavailable);
    assert_eq!(w.graph_id.as_deref(), Some("rail-b"));
    let rail = plan
        .timing
        .graphs
        .iter()
        .find(|g| g.graph_id == "rail-b")
        .unwrap();
    assert_eq!(rail.status, GraphPlanStatus::Failed);
    for it in &plan.itineraries {
        assert!(it
            .legs
            .iter()
            .all(|l| l.feed_id.as_deref() != Some("rail-b")));
    }
    assert!(!plan.itineraries.is_empty(), "walk or bus options remain");

    // Back up: rail is used again (no state kept from the failure).
    mocks[1].set_down(false);
    let plan2 = plan_ok(&router).await;
    assert!(plan2.warnings.is_empty());
    assert!(plan2
        .itineraries
        .iter()
        .any(|i| i.legs.iter().any(|l| l.mode == Mode::Rail)));
}

#[tokio::test]
async fn graphs_of_other_versions_give_the_same_plan() {
    let (mocks, router) = ready(|_| {}).await;
    let expected = plan_ok(&router).await;
    assert!(expected.itineraries.iter().any(|i| i.transfers == 1));
    // Calls to the two graphs for one more plan, which is the same plan.
    let replan = || async {
        let before = [mocks[0].call_count(), mocks[1].call_count()];
        let plan = plan_ok(&router).await;
        assert_eq!(plan.itineraries, expected.itineraries);
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        [
            mocks[0].call_count() - before[0],
            mocks[1].call_count() - before[1],
        ]
    };
    let usual = replan().await;

    // Both restart under the running core. They refuse the first rkyv body,
    // which the core sends again as JSON; the next plan is JSON from the start.
    mocks[0].set_wire(MockWire::JsonOnly);
    mocks[1].set_wire(MockWire::OtherSchema);
    assert_eq!(replan().await, usual.map(|calls| calls + 1));
    assert_eq!(replan().await, usual);

    // A core that starts against such graphs.
    let ids = ["bus-a", "rail-b", "far-c"];
    let config = config(&mocks.iter().collect::<Vec<_>>(), &ids);
    for wire in [MockWire::JsonOnly, MockWire::OtherSchema] {
        mocks.iter().for_each(|m| m.set_wire(wire));
        let router = app(AppState::ready(Planner::load(&config).await.unwrap()));
        assert_eq!(plan_ok(&router).await.itineraries, expected.itineraries);
    }
}

#[tokio::test]
async fn every_graph_down_is_502() {
    // As with a single graph: nothing left to plan with.
    let (mocks, router) = ready(|_| {}).await;
    mocks[0].set_down(true);
    mocks[1].set_down(true);
    let (status, _, json) = send(&router, post_json("/plan", &nw_to_sw())).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{json}");
    let error: ErrorBody = serde_json::from_value(json).unwrap();
    assert_eq!(error.error.code, ErrorCode::GraphUnavailable);
}

async fn plan_ok(router: &axum::Router) -> PlanResponse {
    plan(router, &nw_to_sw()).await
}

#[tokio::test]
async fn segments_failure_falls_back_to_straight_lines() {
    let (_mocks, router) = ready(|data| {
        data[1].failing_paths = vec!["/v1/trip-segments".into()];
    })
    .await;
    let plan = plan(&router, &nw_to_sw()).await;
    assert_eq!(plan.warnings.len(), 1, "{plan:#?}");
    assert_eq!(plan.warnings[0].graph_id.as_deref(), Some("rail-b"));
    let rail = plan
        .itineraries
        .iter()
        .flat_map(|i| &i.legs)
        .find(|l| l.mode == Mode::Rail)
        .expect("rail leg still offered");
    let tm_contract::Geometry::LineString { coordinates } = &rail.geometry;
    assert_eq!(coordinates.len(), 2);
}

#[tokio::test]
async fn info_reports_coverage_per_graph() {
    let (_mocks, router) = ready(|_| {}).await;
    let (status, _, json) = send(&router, get("/info")).await;
    assert_eq!(status, StatusCode::OK);
    let info: InfoResponse = serde_json::from_value(json).unwrap();
    let ids: Vec<&str> = info.feeds.iter().map(|f| f.feed_id.as_str()).collect();
    assert_eq!(ids, ["bus-a", "rail-b", "far-c"]);
    let (bus, rail, far) = (&info.feeds[0], &info.feeds[1], &info.feeds[2]);
    assert_eq!(bus.bbox, Some([12.24, 45.4899, 12.2442, 45.4931]));
    assert_eq!((bus.stop_count, rail.stop_count, far.stop_count), (2, 2, 0));
    assert_eq!(far.bbox, None, "no stop linked to the street network");
    assert_eq!(rail.modes, [Mode::Rail]);
    assert_eq!(bus.connected_feeds, ["rail-b"]);
    assert_eq!(rail.connected_feeds, ["bus-a"]);
    assert!(far.connected_feeds.is_empty());
    assert_eq!(info.attributions.len(), 4, "OSM + one per feed");
    assert!(info.unavailable_graphs.is_empty());
}

#[tokio::test]
async fn optional_graph_down_at_startup_is_left_out() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let bus = mock_graph::spawn(bus, "127.0.0.1:0").await.unwrap();
    let rail = mock_graph::spawn(rail, "127.0.0.1:0").await.unwrap();
    rail.set_down(true);
    let mut config = config(&[&bus, &rail], &["bus-a", "rail-b"]);
    config.graphs[1].optional = true;
    config.params.graph_retry = Duration::from_millis(50);
    config.params.optional_graph_wait = Duration::from_millis(300);
    let started = std::time::Instant::now();
    let planner = Planner::load(&config).await.expect("loads without rail-b");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(rail.call_count() >= 2, "retried");
    let router = app(AppState::ready(planner));
    let (_, _, json) = send(&router, get("/info")).await;
    let info: InfoResponse = serde_json::from_value(json).unwrap();
    assert_eq!(info.unavailable_graphs, ["rail-b"]);
    assert_eq!(info.feeds.len(), 1);
    let core = Endpoint::from_shared(serve(router.clone()).await).unwrap();
    let mut client = MobilityServiceClient::new(core.connect().await.unwrap());
    let found = client.search_stops(SearchStopsRequest::default()).await.unwrap().into_inner();
    assert_eq!(found.unavailable_feeds, ["rail-b"]);
    let [min_lon, min_lat, max_lon, max_lat] = info.bbox;
    let bbox = Some(BoundingBox { min_lon, min_lat, max_lon, max_lat });
    let area = ListPlacesInBboxRequest { bbox, ..Default::default() };
    let found = client.list_places_in_bbox(area).await.unwrap().into_inner();
    assert_eq!(found.unavailable_feeds, ["rail-b"]);
    let plan = plan(&router, &nw_to_sw()).await;
    assert!(plan
        .itineraries
        .iter()
        .all(|i| i.legs.iter().all(|l| l.mode != Mode::Rail)));
}

#[tokio::test]
async fn wrong_graph_id_fails_startup() {
    let [bus, _, _] = mock_graph::multi_fixture();
    let bus = mock_graph::spawn(bus, "127.0.0.1:0").await.unwrap();
    let error = Planner::load(&config(&[&bus], &["rail-b"]))
        .await
        .unwrap_err();
    assert!(error.contains("expected \"rail-b\""), "{error}");
}
