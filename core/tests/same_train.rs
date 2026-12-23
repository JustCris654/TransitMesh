//! Two feeds with the same trains, and one with two versions of a train.

mod common;

use std::path::Path;
use std::sync::Arc;

use common::{load_feed, serve};
use tm_core::{Config, GraphSpec, Planner};
use tm_graph::realtime::{CallUpdate, Prediction, Snapshot, TripChange, TripRef, TripUpdate};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::*;
use tonic::transport::{Channel, Endpoint};

const DAY: &str = "2026-12-16";

/// `[lon, lat]` of a crossing in the streets of the fixture `town`, 500 m from the
/// next ones.
fn town(row: u32, col: u32) -> [f64; 2] {
    [12.24 + 0.0064 * f64::from(col), 45.49 + 0.0045 * f64::from(row)]
}

/// Trains from A by way of B to C, and to D. `local-rail` ends at B, and its
/// points are a few metres away. The real-time state is the one of `local-rail`.
async fn stack() -> (Channel, tm_graph::AppState) {
    let stop = |id, [lon, lat]: [f64; 2], shift: f64| (id, lat, lon + shift);
    let stops = |shift| {
        [
            stop("A", town(0, 0), shift),
            stop("B", town(0, 3), shift),
            stop("C", town(0, 6), shift),
            stop("D", town(2, 10), shift),
        ]
    };
    let national = load_feed(
        "national-rail",
        &stops(0.0),
        &["R"],
        &[
            ("R,ALL,N1,C,101,", &[("A", "08:10:00"), ("B", "08:15:00"), ("C", "08:20:00")]),
            ("R,ALL,N1-bis,C,101,", &[("A", "08:11:00"), ("B", "08:15:00"), ("C", "08:20:00")]),
            ("R,ALL,N3,D,103,", &[("A", "08:30:00"), ("D", "08:45:00")]),
            ("R,ALL,N5,C,105,", &[("A", "08:40:00"), ("B", "08:45:00"), ("C", "08:50:00")]),
            ("R,ALL,N5-bis,C,105,", &[("A", "08:40:00"), ("B", "08:45:00"), ("C", "08:50:00")]),
        ],
    );
    let local = load_feed(
        "local-rail",
        &stops(0.0005),
        &["L", "M"],
        &[
            ("L,ALL,L1,C,101,", &[("A", "08:10:00"), ("B", "08:15:00")]),
            // A number used again, for a train that goes elsewhere.
            ("M,ALL,L3,C,103,", &[("A", "08:30:00"), ("B", "08:35:00")]),
        ],
    );
    let local = tm_graph::AppState::ready(local);
    let national = tm_graph::app(tm_graph::AppState::ready(national));
    let streets = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/town.osm.pbf");
    let mut config = Config::single("127.0.0.1:0", "http://unused", streets);
    config.graphs = vec![
        GraphSpec::required(Some("national-rail"), &serve(national).await),
        GraphSpec::required(Some("local-rail"), &serve(tm_graph::app(local.clone())).await),
    ];
    let planner = Planner::load(&config).await.unwrap();
    let url = serve(tm_core::app(tm_core::AppState::ready(planner))).await;
    (Endpoint::from_shared(url).unwrap().connect().await.unwrap(), local)
}

/// `L1` as `change` says, `delay_s` late.
fn set(local: &tm_graph::AppState, change: TripChange, delay_s: i32) {
    let update = TripUpdate {
        trip: TripRef {
            trip_id: Some("L1".into()),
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
    local.set_realtime(&[Arc::new(Snapshot { trips: vec![update], ..Snapshot::default() })], now);
}

#[tokio::test]
async fn departures_have_a_train_once() {
    let (channel, local) = stack().await;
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
        set(&local, change, delay_s);
        let (mut trips, _) = departures().await;
        trips[1].sort();
        assert_eq!(trips, [vec!["N3", "N5"], vec!["L1", "L3"]]);
    }
}
