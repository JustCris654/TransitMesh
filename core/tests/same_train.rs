//! Two feeds with the same trains, and one with two versions of a train.

mod common;

use std::path::Path;
use std::sync::Arc;

use common::{load_feed, serve};
use tm_core::grpc::{realtime::Realtime, refresh::refresh};
use tm_core::{Config, GraphSpec, Planner};
use tm_graph::realtime::{CallUpdate, Prediction, Snapshot, TripChange, TripRef, TripUpdate};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::*;
use tonic::transport::{Channel, Endpoint};

const DAY: &str = "2026-12-16";

/// `[lon, lat]` of a crossing in the streets of the fixture `town`, 500 m from the
/// next ones.
fn town(row: u32, col: u32) -> [f64; 2] {
    [12.24 + 0.0064 * f64::from(col), 45.49 + 0.0045 * f64::from(row)]
}

/// Trains from A by way of B to C, and to D. `local-rail` ends at B, and its
/// points are a few metres away, that of E 500 m. Then the states of `national-rail`,
/// `local-rail` and the core.
async fn stack() -> (Channel, [tm_graph::AppState; 2], tm_core::AppState) {
    let stop = |id, [lon, lat]: [f64; 2], shift: f64| (id, lat, lon + shift);
    let stops = |shift, e| {
        [
            stop("A", town(0, 0), shift),
            stop("B", town(0, 3), shift),
            stop("C", town(0, 6), shift),
            stop("D", town(2, 10), shift),
            stop("E", e, shift),
            // On the way from A to B, the second one 500 m from B.
            stop("F", town(2, 1), shift),
            stop("G", town(0, 2), shift),
        ]
    };
    let national = load_feed(
        "national-rail",
        &stops(0.0, town(2, 0)),
        &["R"],
        &[
            (
                "R,ALL,N1,C,101,",
                &[
                    ("A", "08:10:00"),
                    ("F", "08:13:00"),
                    ("G", "08:14:00"),
                    ("B", "08:15:00/08:16:00"),
                    ("C", "08:20:00"),
                ],
            ),
            (
                "R,ALL,N1-bis,C,101,",
                &[
                    ("A", "08:11:00"),
                    ("F", "08:13:00"),
                    ("G", "08:14:00"),
                    ("B", "08:15:00/08:16:00"),
                    ("C", "08:20:00"),
                ],
            ),
            // Only the end of the run.
            ("R,ALL,N1-ter,C,101,", &[("B", "08:16:00"), ("C", "08:20:00")]),
            ("R,ALL,N3,D,103,", &[("A", "08:30:00"), ("D", "08:45:00")]),
            ("R,ALL,N5,C,105,", &[("A", "08:40:00"), ("B", "08:45:00"), ("C", "08:50:00")]),
            ("R,ALL,N5-bis,C,105,", &[("A", "08:40:00"), ("B", "08:45:00"), ("C", "08:50:00")]),
            // Two minutes at B.
            (
                "R,ALL,N7,C,107,",
                &[("E", "09:00:00"), ("B", "09:10:00"), ("B", "09:12:00"), ("C", "09:18:00")],
            ),
            ("R,ALL,N9,C,109,", &[("E", "09:30:00"), ("C", "09:48:00")]),
            ("R,ALL,N11,C,111,", &[("E", "10:00:00"), ("C", "10:18:00")]),
        ],
    );
    let local = load_feed(
        "local-rail",
        &stops(0.0005, town(1, 0)),
        &["L", "M"],
        &[
            ("L,ALL,L1,C,101,", &[("A", "08:10:00"), ("F", "08:13:00"), ("B", "08:15:00")]),
            // A number used again, for a train that goes elsewhere.
            ("M,ALL,L3,C,103,", &[("A", "08:30:00"), ("B", "08:35:00")]),
            ("L,ALL,L7,C,107,", &[("E", "09:00:00"), ("B", "09:10:00")]),
        ],
    );
    let graphs = [national, local].map(tm_graph::AppState::ready);
    let [national, local] = graphs.clone().map(tm_graph::app);
    let streets = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/town.osm.pbf");
    let mut config = Config::single("127.0.0.1:0", "http://unused", streets);
    config.graphs = vec![
        GraphSpec::required(Some("national-rail"), &serve(national).await),
        GraphSpec::required(Some("local-rail"), &serve(local).await),
    ];
    let planner = Planner::load(&config).await.unwrap();
    let core = tm_core::AppState::ready(planner);
    let url = serve(tm_core::app(core.clone())).await;
    (Endpoint::from_shared(url).unwrap().connect().await.unwrap(), graphs, core)
}

/// `trip_id` as `change` says, `delay_s` late.
fn set(graph: &tm_graph::AppState, trip_id: &str, change: TripChange, delay_s: i32) {
    let update = TripUpdate {
        trip: TripRef {
            trip_id: Some(trip_id.into()),
            start_date: Some(DAY.parse().unwrap()),
            ..TripRef::default()
        },
        change,
        calls: vec![CallUpdate {
            departure: Some(Prediction::Delay(delay_s)),
            ..CallUpdate::default()
        }],
    };
    let now = format!("{DAY}T07:00:00Z").parse().unwrap();
    graph.set_realtime(&[Arc::new(Snapshot { trips: vec![update], ..Snapshot::default() })], now);
}

#[tokio::test]
async fn departures_have_a_train_once() {
    let (channel, [national, local], _) = stack().await;
    let departures = || {
        let stop = |feed_id: &str| StopRef { feed_id: feed_id.into(), stop_id: "A".into() };
        let request = ListDeparturesRequest {
            stops: vec![stop("national-rail"), stop("local-rail")],
            from: format!("{DAY}T08:00:00"),
            ..Default::default()
        };
        let mut client = MobilityServiceClient::new(channel.clone());
        async move {
            let found = client.list_departures(request).await.unwrap().into_inner();
            let trips = |s: StopDepartures| s.departures.into_iter().map(|d| d.trip_id).collect();
            let trips: Vec<Vec<String>> = found.stops.into_iter().map(trips).collect();
            let routes: Vec<String> = found.routes.into_iter().map(|r| r.route_id).collect();
            (trips, routes)
        }
    };

    // The one that goes on to C stays, and both trains with number 103.
    let (trips, routes) = departures().await;
    assert_eq!(trips, [vec!["N1", "N3", "N5"], vec!["L3"]]);
    assert_eq!(routes, ["M", "R"]);
    // Who knows about the train now comes first, also when it does not run. Its
    // delay does not make it another train.
    for (change, delay_s) in [(TripChange::Updated, 600), (TripChange::Canceled, 0)] {
        set(&local, "L1", change, delay_s);
        let (mut trips, _) = departures().await;
        trips[1].sort();
        assert_eq!(trips, [vec!["N3", "N5"], vec!["L1", "L3"]]);
    }
    // A cancellation hides neither the other version in the same feed nor the train
    // that another feed predicts.
    set(&national, "N5", TripChange::Canceled, 0);
    assert_eq!(departures().await.0[0], ["N3", "N5", "N5-bis"]);
    set(&national, "N1", TripChange::Updated, 60);
    let (mut trips, _) = departures().await;
    trips[1].sort();
    assert_eq!(trips, [vec!["N1", "N3", "N5"], vec!["L1", "L3"]]);
}

#[tokio::test]
async fn plans_have_a_train_once() {
    let (channel, [_, local], core) = stack().await;
    set(&local, "L1", TripChange::Updated, 300);
    let mut client = PlannerServiceClient::new(channel);
    let point = |[lon, lat]: [f64; 2]| Some(LatLon { lat, lon });
    let mut rides = Vec::new();
    for to in [town(0, 3), town(0, 6)] {
        let request = PlanRequest {
            from: point(town(0, 0)),
            to: point(to),
            departure: format!("{DAY}T08:00:00"),
            leg_alternatives: true,
            max_access_m: Some(300),
            ..Default::default()
        };
        let plan = client.plan(request).await.unwrap().into_inner();
        let legs = plan.itineraries.into_iter().flat_map(|i| i.legs);
        rides.push(legs.filter(|l| l.trip_id.is_some()).collect::<Vec<_>>());
    }
    let trips = |legs: &[Leg]| -> Vec<String> { legs.iter().map(|l| l.trip_id().into()).collect() };
    let [to_b, to_c] = &rides[..] else { unreachable!() };
    // To B two feeds have train 101. The search finds it at 08:11 and at 08:15, and
    // the train after it still has its place next to the walk.
    assert_eq!(trips(to_b), ["L1", "L3"]);
    // To C one feed has two versions of it, and of the next one.
    assert_eq!(to_c[0].trip_short_name(), "101");
    let others: Vec<_> = to_c[0].alternatives.iter().map(|a| a.trip_id.as_str()).collect();
    assert_eq!(others, ["N5"]);

    let ride = ItineraryRide {
        feed_id: "national-rail".into(),
        trip_id: "N1".into(),
        service_date: DAY.into(),
        from_index: 0,
        to_index: 4,
        ..Default::default()
    };
    let request = RefreshItineraryRequest {
        rides: vec![ride],
        ready_at: format!("{DAY}T08:00:00"),
        alternatives: true,
        ..Default::default()
    };
    let now = format!("{DAY}T07:00:00Z").parse().unwrap();
    let planner = core.current_planner().unwrap();
    let refreshed = refresh(&planner, &Realtime::new(core), request, now).await.unwrap();
    let others: Vec<_> = refreshed.rides[0].alternatives.iter().map(|a| &*a.trip_id).collect();
    assert_eq!(others, ["N5"]);
}

/// The rides of every itinerary between two points, by trip.
async fn plan(channel: &Channel, time: &str, from: [f64; 2], to: [f64; 2]) -> Vec<Vec<String>> {
    let point = |[lon, lat]: [f64; 2]| Some(LatLon { lat, lon });
    let request = PlanRequest {
        from: point(from),
        to: point(to),
        departure: format!("{DAY}T{time}:00"),
        ..Default::default()
    };
    let plan = PlannerServiceClient::new(channel.clone()).plan(request).await.unwrap();
    let trips = |it: Itinerary| it.legs.into_iter().filter_map(|l| l.trip_id).collect();
    plan.into_inner().itineraries.into_iter().map(trips).collect()
}

/// Nobody walks to the point that another feed gives the station they are at.
#[tokio::test]
async fn the_nearer_copy_stays() {
    let (channel, ..) = stack().await;
    // The destination is next to B of `local-rail`: its train 107 is there first.
    let [lon, lat] = town(0, 3);
    assert_eq!(plan(&channel, "08:45", town(2, 0), [lon + 0.0005, lat]).await, [["N7"]]);
    // The same the other way round, in the last place of the list. The walk has one too.
    let trips = plan(&channel, "08:30", town(1, 0), [lon, lat]).await;
    assert_eq!(trips, [vec!["N5-bis"], vec![], vec!["L7"]]);
}

/// `local-rail` has the nearer point of E, but its train 107 ends at B.
#[tokio::test]
async fn nobody_changes_from_a_train_to_itself() {
    let (channel, ..) = stack().await;
    // The place in the list goes to the train after it.
    assert_eq!(plan(&channel, "08:45", town(1, 0), town(0, 6)).await, [["N7"], ["N9"], ["N11"]]);
}

/// On board of a train of `local-rail` since A: where it goes and with how many
/// transfers, by trip and time.
#[tokio::test]
async fn a_train_goes_on_in_another_feed() {
    let (channel, [_, local], _) = stack().await;
    let ride_on = |trip_id: &str, time: &str, [lon, lat]: [f64; 2]| {
        let on_board = OnBoard {
            feed_id: "local-rail".into(),
            trip_id: trip_id.into(),
            service_date: DAY.into(),
            next_index: 1,
        };
        let request = PlanRequest {
            on_board: Some(on_board),
            to: Some(LatLon { lat, lon }),
            departure: format!("{DAY}T{time}:00"),
            ..Default::default()
        };
        let mut client = PlannerServiceClient::new(channel.clone());
        async move {
            let plan = client.plan(request).await.unwrap().into_inner();
            let ride = |l: Leg| {
                let [from, to] = [&l.departure, &l.arrival].map(|t| t[11..16].to_string());
                l.trip_id.map(|trip| format!("{trip} {from} {to}"))
            };
            let rides = |i: Itinerary| (i.transfers, i.legs.into_iter().filter_map(ride).collect());
            plan.itineraries.into_iter().map(rides).collect::<Vec<(u32, Vec<String>)>>()
        }
    };
    let one = |ride: &str| vec![(0, vec![ride.to_string()])];
    // To B with its own trip, to C with one of `national-rail`.
    assert_eq!(ride_on("L1", "08:12", town(0, 3)).await, one("L1 08:12 08:15"));
    assert_eq!(ride_on("L1", "08:12", town(0, 6)).await, one("N1 08:12 08:20"));
    // Only one of the two feeds knows of the delay.
    set(&local, "L1", TripChange::Updated, 600);
    assert_eq!(ride_on("L1", "08:22", town(0, 6)).await, one("N1 08:22 08:30"));
    // The other train with number 103 goes elsewhere.
    assert_eq!(ride_on("L3", "08:32", town(2, 10)).await, []);
}
