//! Real time from a graph service to the clients of the gRPC API.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use common::*;
use tm_graph::realtime::{
    Alert, AlertTarget, CallUpdate, Effect, Prediction, Snapshot, TripChange, TripRef, Vehicle,
};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::realtime_service_client::RealtimeServiceClient;
use tm_proto::v1::{self, *};
use tonic::transport::Channel;
use tonic::Code;

const DAY: &str = "2026-12-16";
const DAY_BEFORE: &str = "2026-12-15";
/// Unix time of midnight in Rome on [`DAY`].
const MIDNIGHT: i64 = 1_797_375_600;

struct Stack {
    channel: Channel,
    /// The graph `live`, whose real-time state the test sets.
    live: tm_graph::AppState,
    /// While set, graph `quiet` answers 503.
    quiet_is_down: Arc<AtomicBool>,
}

/// Three stops in the corners of the street grid: `express` and `local` go from
/// A to C, `local` by way of B.
async fn stack() -> Stack {
    let stop = |id, [lon, lat]: [f64; 2]| (id, lat, lon);
    let live = load_feed(
        "live",
        &[stop("A", grid(0, 0)), stop("B", grid(0, 3)), stop("C", grid(3, 3))],
        &["express", "local"],
        &[
            ("express,ALL,E1,C,,", &[("A", "08:02:00"), ("C", "08:04:00")]),
            ("express,ALL,E2,C,,", &[("A", "08:32:00"), ("C", "08:34:00")]),
            ("express,ALL,N1,C,,", &[("A", "24:30:00"), ("C", "24:32:00")]),
            ("local,ALL,L1,C,,", &[("A", "08:10:00"), ("B", "08:11:00"), ("C", "08:14:00")]),
        ],
    );
    let quiet = load_feed(
        "quiet",
        &[("Q1", 45.6, 12.4), ("Q2", 45.7, 12.5)],
        &["Q"],
        &[("Q,ALL,Q1,,,", &[("Q1", "08:00:00"), ("Q2", "08:10:00")])],
    );
    let live = tm_graph::AppState::ready(live);
    let (quiet, quiet_is_down) = with_switch(graph(quiet));
    let served = serve(tm_graph::app(live.clone())).await;
    let feeds = [("quiet", serve(quiet).await), ("live", served)];
    let core = start_core(config(&feeds, fixture_path())).await;
    Stack { channel: connect(tm_core::app(core)).await, live, quiet_is_down }
}

fn alert(alert_id: &str, from: i64, target: AlertTarget) -> Alert {
    Alert {
        alert_id: alert_id.into(),
        header: alert_id.into(),
        description: String::new(),
        url: None,
        effect: Effect::Detour,
        active: vec![(Some(from), None)],
        targets: vec![target],
    }
}

/// `E1` is 25 minutes late, `L1` does not stop at B.
fn disrupted() -> Snapshot {
    let updated = |trip_id: &str, date: &str, call: CallUpdate| {
        trip_update(trip_id, date, TripChange::Updated, vec![call])
    };
    // A source can give the delay of the whole trip at an arrival or a departure.
    let arrives_late = CallUpdate {
        arrival: Some(Prediction::Delay(1500)),
        ..CallUpdate::default()
    };
    let leaves_late = CallUpdate {
        departure: Some(Prediction::Delay(300)),
        ..CallUpdate::default()
    };
    let skips_b = CallUpdate {
        stop_id: Some("B".into()),
        skipped: true,
        ..CallUpdate::default()
    };
    let at_a = || AlertTarget {
        stop_id: Some("A".into()),
        ..AlertTarget::default()
    };
    let local = AlertTarget {
        route_id: Some("local".into()),
        ..AlertTarget::default()
    };
    let vehicle = |id: &str, trip: Option<&str>, [lon, lat]: [f64; 2]| Vehicle {
        vehicle_id: id.into(),
        label: None,
        lat,
        lon,
        bearing: None,
        trip: trip.map(|t| TripRef {
            trip_id: Some(t.into()),
            ..TripRef::default()
        }),
        stop_id: None,
        stop_sequence: None,
        measured_at: MIDNIGHT + 8 * 3600,
    };
    Snapshot {
        at: 0,
        renewed_at: 0,
        trips: vec![
            updated("E1", DAY, arrives_late),
            updated("L1", DAY, skips_b),
            trip_update("E2", DAY, TripChange::Canceled, vec![]),
            updated("N1", DAY_BEFORE, leaves_late),
        ],
        vehicles: vec![
            vehicle("7", Some("E1"), grid(0, 0)),
            vehicle("8", None, [11.0, 44.0]),
        ],
        alerts: vec![
            alert("works", MIDNIGHT, local),
            alert("tomorrow", MIDNIGHT + 86_400, at_a()),
            alert("one day", 4_000_000_000, at_a()),
        ],
    }
}

/// The rides of a plan from A to C, that leaves or arrives at `time`.
async fn rides(stack: &Stack, time: &str, arrive_by: bool) -> Vec<Leg> {
    let point = |[lon, lat]: [f64; 2]| Some(LatLon { lat, lon });
    let request = PlanRequest {
        from: point(grid(0, 0)),
        to: point(grid(3, 3)),
        departure: format!("{DAY}T{time}"),
        arrive_by,
        max_itineraries: Some(5),
        leg_alternatives: true,
        ..Default::default()
    };
    let mut client = PlannerServiceClient::new(stack.channel.clone());
    let plan = client.plan(request).await.unwrap().into_inner();
    let legs = plan.itineraries.into_iter().flat_map(|i| i.legs);
    legs.filter(|l| l.trip_id.is_some()).collect()
}

async fn trip(stack: &Stack, trip_id: &str, date: &str) -> GetTripResponse {
    let request = GetTripRequest {
        feed_id: "live".into(),
        trip_id: trip_id.into(),
        date: date.into(),
    };
    let mut client = MobilityServiceClient::new(stack.channel.clone());
    client.get_trip(request).await.unwrap().into_inner()
}

#[tokio::test]
async fn a_delay_changes_the_plan() {
    let stack = stack().await;
    let line = |l: &Leg| format!("{} {}", l.trip_id(), &l.departure[11..16]);
    let planned = rides(&stack, "08:00:00", false).await;
    assert_eq!(
        planned.iter().map(line).collect::<Vec<_>>(),
        ["E1 08:02", "L1 08:10", "E2 08:32"]
    );
    let others = |l: &Leg| -> Vec<String> {
        let others = l.alternatives.iter();
        others.map(|a| format!("{} {}", a.trip_id, &a.departure[11..16])).collect()
    };
    assert_eq!(others(&planned[0]), ["L1 08:10", "E2 08:32"]);
    assert_eq!(planned[0].realtime_state(), v1::RealtimeState::Unspecified);
    assert_eq!(planned[1].intermediate_stops.len(), 1);

    set_realtime(&stack.live, disrupted());
    let live = rides(&stack, "08:00:00", false).await;
    assert_eq!(live.iter().map(line).collect::<Vec<_>>(), ["L1 08:10", "E1 08:27"]);
    let [local, express] = &live[..] else { unreachable!() };
    // The canceled E2 is no alternative any more, and E1 is one at its new time.
    assert_eq!(others(local), ["E1 08:27"]);
    let late = &local.alternatives[0];
    assert_eq!(late.realtime_state(), v1::RealtimeState::Updated);
    assert_eq!(late.scheduled_departure(), "2026-12-16T08:02:00+01:00");
    assert_eq!(late.scheduled_arrival(), "2026-12-16T08:04:00+01:00");
    assert_eq!(local.service_date(), DAY);
    let skipped = &local.intermediate_stops[0];
    assert_eq!(skipped.realtime_state(), v1::RealtimeState::Canceled);
    assert_eq!(local.alerts.len(), 1);
    assert_eq!(local.alerts[0].alert_id, "works");
    assert_eq!(local.alerts[0].effect(), v1::alert::Effect::Detour);
    assert_eq!(local.alerts[0].starts_at(), "2026-12-16T00:00:00+01:00");
    assert_eq!(express.realtime_state(), v1::RealtimeState::Updated);
    assert_eq!(express.arrival, "2026-12-16T08:29:00+01:00");
    assert_eq!(express.scheduled_departure(), "2026-12-16T08:02:00+01:00");
    assert_eq!(express.scheduled_arrival(), "2026-12-16T08:04:00+01:00");

    // Back in time from an arrival, over the same predictions.
    let back = rides(&stack, "08:30:00", true).await;
    assert_eq!(back.iter().map(line).collect::<Vec<_>>(), ["E1 08:27", "L1 08:10"]);
    assert_eq!(back[0].arrival, express.arrival);

    // The run of the evening before, by the date that its leg names.
    let night = &rides(&stack, "00:20:00", false).await[0];
    assert_eq!(night.trip_id(), "N1");
    assert_eq!(night.departure, "2026-12-16T00:35:00+01:00");
    assert_eq!(night.scheduled_departure(), "2026-12-16T00:30:00+01:00");
    assert_eq!(night.service_date(), DAY_BEFORE);
    let run = trip(&stack, "N1", night.service_date()).await;
    assert_eq!(run.stop_times[0].departure(), night.departure);
}

#[tokio::test]
async fn stops_and_trips_tell_their_state() {
    let stack = stack().await;
    set_realtime(&stack.live, disrupted());
    let mut client = MobilityServiceClient::new(stack.channel.clone());
    let stop = client
        .get_stop(GetStopRequest {
            feed_id: "live".into(),
            stop_id: "A".into(),
            date: DAY.into(),
        })
        .await
        .unwrap()
        .into_inner();
    let line = |d: &StopDeparture| {
        let state = d.realtime_state().as_str_name();
        let state = state.trim_start_matches("REALTIME_STATE_");
        format!("{} {} {} {state}", d.trip_id, &d.departure[11..16], &d.scheduled_departure()[11..16])
    };
    assert_eq!(
        stop.departures.iter().map(line).collect::<Vec<_>>(),
        [
            "L1 08:10 08:10 UNSPECIFIED",
            "E1 08:27 08:02 UPDATED",
            "E2 08:32 08:32 CANCELED",
            "N1 00:30 00:30 UNSPECIFIED",
        ]
    );
    // From midnight on: the end of a day is the start of the next one.
    assert_eq!(stop.alerts.len(), 1);
    assert_eq!(stop.alerts[0].alert_id, "tomorrow");

    // At 08:05 the express of 08:02 is still to come. The run of the day before
    // leaves at 00:35, that of this day a day later.
    let next = |from: &str| {
        let request = ListDeparturesRequest {
            stops: vec![StopRef { feed_id: "live".into(), stop_id: "A".into() }],
            from: format!("{DAY}T{from}"),
            window_s: Some(3600),
            max_per_line: None,
        };
        let mut client = client.clone();
        async move { client.list_departures(request).await.unwrap().into_inner() }
    };
    let morning = next("08:05").await;
    assert_eq!(morning.stops[0].departures, stop.departures[..3]);
    let alert_ids = |r: &ListDeparturesResponse| -> Vec<String> {
        r.alerts.iter().map(|a| a.alert_id.clone()).collect()
    };
    assert_eq!(alert_ids(&morning), ["works"], "about the route local");
    let night = next("00:32").await;
    let lines: Vec<_> = night.stops[0].departures.iter().map(line).collect();
    assert_eq!(lines, ["N1 00:35 00:30 UPDATED"]);
    assert_eq!(night.stops[0].departures[0].service_date(), DAY_BEFORE);
    assert!(night.alerts.is_empty());

    let express = trip(&stack, "E1", DAY).await;
    assert_eq!(express.realtime_state(), v1::RealtimeState::Updated);
    let first = &express.stop_times[0];
    assert_eq!(first.departure_s, 8 * 3600 + 120);
    assert_eq!(first.departure(), "2026-12-16T08:27:00+01:00");
    assert_eq!(first.scheduled_departure(), "2026-12-16T08:02:00+01:00");
    let local = trip(&stack, "L1", DAY).await;
    assert_eq!(local.stop_times[1].realtime_state(), v1::RealtimeState::Canceled);
    assert_eq!(local.alerts[0].alert_id, "works");
    let undated = trip(&stack, "E1", "").await;
    assert_eq!(undated.realtime_state(), v1::RealtimeState::Unspecified);
    assert_eq!(undated.stop_times[0].scheduled_departure, None);
}

#[tokio::test]
async fn alerts_and_vehicles_come_from_every_graph_that_answers() {
    let stack = stack().await;
    set_realtime(&stack.live, disrupted());
    stack.quiet_is_down.store(true, Ordering::SeqCst);
    let mut client = RealtimeServiceClient::new(stack.channel.clone());

    let alerts = client.list_alerts(ListAlertsRequest::default()).await;
    let alerts = alerts.unwrap().into_inner().alerts;
    let ids: Vec<_> = alerts.iter().map(|a| (&*a.feed_id, &*a.alert_id)).collect();
    assert!(ids.contains(&("live", "works")) && !ids.contains(&("live", "one day")), "{ids:?}");
    assert_eq!(alerts.last().unwrap().targets[0].route_id(), "local");

    let vehicles = |feed_id: &str, route_id: &str, bbox: Option<BoundingBox>| {
        let request = ListVehiclePositionsRequest {
            feed_id: feed_id.into(),
            route_id: route_id.into(),
            bbox,
            ..Default::default()
        };
        let mut client = client.clone();
        async move {
            let found = client.list_vehicle_positions(request).await?.into_inner();
            Ok::<_, tonic::Status>(found.vehicles)
        }
    };
    let ids = |found: Vec<VehiclePosition>| -> Vec<String> {
        found.into_iter().map(|v| v.vehicle_id).collect()
    };
    let all = vehicles("", "", None).await.unwrap();
    assert_eq!(all[0].route_id(), "express");
    assert_eq!(all[0].service_date(), DAY);
    assert_eq!(all[0].measured_at, "2026-12-16T08:00:00+01:00");
    assert_eq!(ids(all), ["7", "8"]);
    assert_eq!(ids(vehicles("live", "express", None).await.unwrap()), ["7"]);
    let around_b = BoundingBox {
        min_lon: 12.0,
        min_lat: 45.0,
        max_lon: 13.0,
        max_lat: 46.0,
    };
    assert_eq!(ids(vehicles("", "", Some(around_b)).await.unwrap()), ["7"]);

    let mut request = ListVehiclePositionsRequest {
        page_size: 1,
        ..Default::default()
    };
    for (id, has_more) in [("7", true), ("8", false)] {
        let page = client.clone().list_vehicle_positions(request.clone()).await;
        let page = page.unwrap().into_inner();
        assert_eq!(ids(page.vehicles), [id]);
        assert_eq!(!page.next_page_token.is_empty(), has_more);
        request.page_token = page.next_page_token;
    }

    let code = |r: Result<Vec<VehiclePosition>, tonic::Status>| r.unwrap_err().code();
    assert_eq!(code(vehicles("", "express", None).await), Code::InvalidArgument);
    assert_eq!(code(vehicles("nope", "", None).await), Code::InvalidArgument);
    assert_eq!(code(vehicles("quiet", "", None).await), Code::Unavailable);
}

#[tokio::test]
async fn the_next_page_uses_the_new_timetable_at_the_same_url() {
    use std::time::Duration;
    use tower::ServiceExt;

    let timetable = |version: &str| {
        let mut feed = load_feed(
            "bus",
            &[("A", 45.49, 12.24), ("B", 45.49, 12.2414)],
            &["R"],
            &[("R,ALL,B1,,,", &[("A", "08:00:00"), ("B", "08:10:00")])],
        );
        feed.info.feed_version = version.into();
        let state = tm_graph::AppState::ready(feed);
        let alerts = ["first", version].map(|id| alert(id, 0, AlertTarget::default()));
        set_realtime(
            &state,
            Snapshot {
                alerts: alerts.into(),
                ..Snapshot::default()
            },
        );
        tm_graph::app(state)
    };
    let (old, new) = (timetable("old"), timetable("new"));
    let changed = Arc::new(AtomicBool::new(false));
    let switch = changed.clone();
    let service = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let app = if switch.load(Ordering::Relaxed) {
            &new
        } else {
            &old
        };
        app.clone().oneshot(request)
    });
    let mut config = config(&[("bus", serve(service).await)], fixture_path());
    config.params.graph_check = Duration::from_millis(30);
    let core = start_core(config).await;
    let mut client = RealtimeServiceClient::new(connect(tm_core::app(core.clone())).await);
    let mut request = ListAlertsRequest {
        page_size: 1,
        ..Default::default()
    };
    let first = client
        .list_alerts(request.clone())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(first.alerts[0].alert_id, "first");
    request.page_token = first.next_page_token;
    changed.store(true, Ordering::Relaxed);
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.current_planner().unwrap().graphs[0].feed.feed_version != "new" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let second = client.list_alerts(request).await.unwrap().into_inner();
    assert_eq!(second.alerts[0].alert_id, "new");
}
