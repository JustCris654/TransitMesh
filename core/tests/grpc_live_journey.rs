//! A journey while it runs, over real graph services with prepared real-time
//! data: how `RefreshItinerary` sees its rides and changes, and plans that start
//! on board. `plan_oracle.rs` has the rest about these plans.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;
use axum::middleware::{from_fn, Next};
use common::*;
use tm_core::grpc::{realtime::Realtime, refresh::refresh};
use tm_graph::realtime::{
    Alert, AlertTarget, CallUpdate, Effect, Prediction, Snapshot, TripChange, TripUpdate, Vehicle,
};
use tm_proto::v1::change::Verdict::{self, Lost, Safe, Tight};
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::ride_update::State::{self, Canceled, Live, Scheduled, Unavailable, Unknown};
use tm_proto::v1::*;
use tonic::transport::Channel;
use tonic::Code;

const DAY: &str = "2026-12-16";
const DAY_BEFORE: &str = "2026-12-15";
/// Unix time of midnight in Rome on [`DAY`].
const MIDNIGHT: i64 = 1_797_375_600;

struct Stack {
    core: tm_core::AppState,
    live: Realtime,
    client: PlannerServiceClient<Channel>,
    router: axum::Router,
    /// The graph `city`, whose real-time state the test sets.
    city: tm_graph::AppState,
    rail: tm_graph::AppState,
    /// While set, graph `rail` answers 503.
    rail_is_down: Arc<AtomicBool>,
    /// What the graph `city` hears after its next answers on these paths, one
    /// after the other.
    news: Arc<Mutex<Vec<(&'static str, Vec<TripUpdate>)>>>,
}

/// The place that is so many metres east of a crossing.
fn east(m: f64, [lon, lat]: [f64; 2]) -> [f64; 2] {
    [lon + m * 0.0064 / 500.0, lat]
}

/// `city` has buses: `bus` goes 3 km from A to C, and `ring` calls at A and B
/// twice. From R, close to C, the trains of `rail` go to S, and two to Z, far away.
/// In the afternoon `mill` goes from D to one stop of Mill, and from the other one,
/// 200 m east of it, to Dock. Some of its buses use the other stops of both places.
async fn stack() -> Stack {
    let stop = |id, [lon, lat]: [f64; 2]| (id, lat, lon);
    let ring = [("A", "08:00:00"), ("B", "08:05:00"), ("C", "08:10:00"), ("D", "08:15:00")];
    let ring = [&ring[..], &[("A", "08:20:00"), ("B", "08:23:00")]].concat();
    let city = load_feed(
        "city",
        &[
            stop("A", town(0, 0)),
            stop("B", town(0, 3)),
            stop("C", town(0, 6)),
            stop("D", town(2, 0)),
            stop("Mill A1", town(2, 4)),
            stop("Mill A2", east(200.0, town(2, 4))),
            stop("Dock A1", town(2, 8)),
            stop("Dock A2", east(200.0, town(2, 8))),
        ],
        &["bus", "ring", "mill"],
        &[
            ("bus,ALL,B1,C,18365364,", &[("A", "08:00:00"), ("B", "08:06:00"), ("C", "08:10:00")]),
            ("bus,ALL,B2,C,,", &[("A", "08:30:00"), ("B", "08:36:00"), ("C", "08:40:00")]),
            ("bus,ALL,N1,C,,", &[("A", "24:30:00"), ("B", "24:36:00"), ("C", "24:40:00")]),
            ("ring,ALL,L1,,17,", &ring),
            ("mill,ALL,F1,,,", &[("D", "14:00:00"), ("Mill A1", "14:10:00")]),
            ("mill,ALL,M1,,,", &[("Mill A1", "14:13:00"), ("Dock A2", "14:20:00")]),
            ("mill,ALL,M2,,,", &[("Mill A2", "14:14:00"), ("Dock A1", "14:24:00")]),
            ("mill,ALL,M3,,,", &[("Mill A2", "14:25:00"), ("Dock A2", "14:35:00")]),
            ("mill,ALL,M4,,,", &[("Mill A2", "14:35:00"), ("Dock A1", "14:45:00")]),
        ],
    );
    let rail = load_feed(
        "rail",
        &[stop("R", [town(0, 6)[0] + 0.0005, town(0, 6)[1]]), stop("S", town(2, 10)), ("Z", 45.9, 12.9)],
        &["R"],
        &[
            ("R,ALL,T1,S,2201,", &[("R", "08:20:00"), ("S", "08:50:00")]),
            ("R,ALL,T2,S,RE_80 - 2203,", &[("R", "09:20:00"), ("S", "09:50:00")]),
            ("R,ALL,Z1,Z,9201,", &[("R", "08:14:30"), ("Z", "10:14:30")]),
            ("R,ALL,Z2,Z,9203,", &[("R", "10:05:00"), ("Z", "12:05:00")]),
        ],
    );
    let (city, rail) = (tm_graph::AppState::ready(city), tm_graph::AppState::ready(rail));
    let (rail_app, rail_is_down) = with_switch(tm_graph::app(rail.clone()));
    let news: Arc<Mutex<Vec<(&str, Vec<TripUpdate>)>>> = Arc::default();
    let (pending, state) = (news.clone(), city.clone());
    let city_app = tm_graph::app(city.clone()).layer(from_fn(move |request, next: Next| {
        let (pending, state) = (pending.clone(), state.clone());
        let request: axum::extract::Request = request;
        async move {
            let path = request.uri().path().to_string();
            let answer = next.run(request).await;
            let mut pending = pending.lock().unwrap();
            if pending.first().is_some_and(|(after, _)| path.starts_with(after)) {
                set_realtime(&state, Snapshot { trips: pending.remove(0).1, ..Snapshot::default() });
            }
            answer
        }
    }));
    let feeds = [("city", serve(city_app).await), ("rail", serve(rail_app).await)];
    let core = start_core(config(&feeds, town_path())).await;
    let live = Realtime::new(core.clone());
    let router = tm_core::app(core.clone());
    let client = PlannerServiceClient::new(connect(router.clone()).await);
    Stack { core, live, client, router, city, rail, rail_is_down, news }
}

/// From `stop_id` on the trip is `delay_s` late.
fn late(trip_id: &str, date: &str, stop_id: &str, delay_s: i32) -> TripUpdate {
    let call = CallUpdate {
        stop_id: Some(stop_id.into()),
        arrival: Some(Prediction::Delay(delay_s)),
        ..CallUpdate::default()
    };
    trip_update(trip_id, date, TripChange::Updated, vec![call])
}

/// The same from its first stop, A.
fn late_by(trip_id: &str, delay_s: i32) -> TripUpdate {
    late(trip_id, DAY, "A", delay_s)
}

fn skips(trip_id: &str, stop_id: &str) -> TripUpdate {
    let call = CallUpdate {
        stop_id: Some(stop_id.into()),
        skipped: true,
        ..CallUpdate::default()
    };
    trip_update(trip_id, DAY, TripChange::Updated, vec![call])
}

impl Stack {
    fn set(&self, trips: Vec<TripUpdate>) {
        set_realtime(&self.city, Snapshot { trips, ..Snapshot::default() });
    }

    /// What the call answers at `now`, a time of [`DAY`].
    async fn ask(&self, request: RefreshItineraryRequest, now: &str) -> RefreshItineraryResponse {
        let now = chrono::DateTime::parse_from_rfc3339(&format!("{}+01:00", at(now))).unwrap();
        let planner = self.core.current_planner().unwrap();
        refresh(&planner, &self.live, request, now.to_utc()).await.unwrap()
    }

    async fn refresh(&self, ready_at: &str, rides: &[ItineraryRide]) -> RefreshItineraryResponse {
        self.ask(asked(ready_at, rides), "00:00").await
    }

    /// Plans from on board of a trip, one text per itinerary.
    async fn plan(&self, on_board: OnBoard, time: &str, to: [f64; 2]) -> Vec<String> {
        let request = PlanRequest {
            departure: at(time),
            on_board: Some(on_board),
            to: point(to),
            leg_alternatives: true,
            walk_steps: true,
            ..Default::default()
        };
        let plan = self.client.clone().plan(request).await.unwrap().into_inner();
        for leg in plan.itineraries.iter().flat_map(|it| &it.legs) {
            assert_eq!(leg.steps.is_empty(), leg.trip_id.is_some(), "{leg:#?}");
        }
        plan.itineraries.iter().map(|it| rides(&it.legs)).collect()
    }
}

/// `B1 0-2 08:01 08:10`, a comma, and the next ride.
fn rides(legs: &[Leg]) -> String {
    let rides = legs.iter().filter(|l| l.trip_id.is_some());
    let text = |l: &Leg| {
        let times = [&l.departure, &l.arrival].map(|t| t[11..16].to_string()).join(" ");
        format!("{} {}-{} {times}", l.trip_id(), l.from_index(), l.to_index())
    };
    rides.map(text).collect::<Vec<_>>().join(", ")
}

fn point([lon, lat]: [f64; 2]) -> Option<LatLon> {
    Some(LatLon { lat, lon })
}

fn on(trip_id: &str, next_index: u32) -> OnBoard {
    OnBoard {
        feed_id: "city".into(),
        trip_id: trip_id.into(),
        service_date: DAY.into(),
        next_index,
    }
}

/// `08:00` as a request has it, `""` as it is.
fn at(time: &str) -> String {
    match time {
        "" => String::new(),
        time => format!("{DAY}T{time}:00"),
    }
}

fn asked(ready_at: &str, rides: &[ItineraryRide]) -> RefreshItineraryRequest {
    RefreshItineraryRequest {
        rides: rides.to_vec(),
        ready_at: at(ready_at),
        alternatives: true,
        ..Default::default()
    }
}

fn ride(feed_id: &str, trip_id: &str, stops: [u32; 2], walk_after_s: u32) -> ItineraryRide {
    ItineraryRide {
        feed_id: feed_id.into(),
        trip_id: trip_id.into(),
        service_date: DAY.into(),
        from_index: stops[0],
        to_index: stops[1],
        walk_after_s,
        from_stop_id: None,
        to_stop_id: None,
    }
}

/// Bus from A to C, two minutes on foot to R, train to S and one more minute.
fn journey() -> [ItineraryRide; 2] {
    [ride("city", "B1", [0, 2], 120), ride("rail", "T1", [0, 1], 60)]
}

/// State and times of a ride: `Live 08:05 08:15`.
fn line(ride: &RideUpdate) -> (State, String) {
    let times = [ride.departure(), ride.arrival()].map(|t| t.get(11..16).unwrap_or("-").to_string());
    (ride.state(), times.join(" "))
}

fn change(ride: &RideUpdate) -> Option<(i32, Verdict)> {
    ride.change.map(|c| (c.spare_s, c.verdict()))
}

fn others(ride: &RideUpdate) -> Vec<String> {
    let others = ride.alternatives.iter();
    others.map(|a| format!("{} {} {}", a.trip_id, &a.departure[11..16], a.keeps_connections)).collect()
}

#[tokio::test]
async fn a_refresh_follows_the_journey() {
    let stack = stack().await;
    let rides = journey();

    // The timetable alone is taken as it is.
    let planned = stack.refresh("07:55", &rides).await;
    let [bus, train] = &planned.rides[..] else { panic!("{planned:?}") };
    assert_eq!(line(bus), (Scheduled, "08:00 08:10".into()));
    assert_eq!(line(train), (Scheduled, "08:20 08:50".into()));
    assert_eq!((change(bus), change(train)), (Some((300, Safe)), Some((480, Safe))));
    assert_eq!(planned.arrival(), "2026-12-16T08:51:00+01:00");
    assert_eq!((planned.realtime_age_s, &bus.scheduled_departure), (None, &None));
    let stops: Vec<_> = bus.stops.iter().map(|s| (&*s.stop_id, &s.arrival[11..16])).collect();
    assert_eq!(stops, [("A", "08:00"), ("B", "08:06"), ("C", "08:10")]);
    // The ring line also goes from A to C; the next bus is too late for the train.
    assert_eq!(others(bus), ["L1 08:00 true", "B2 08:30 false"]);
    assert_eq!(others(train), ["T2 09:20 true"]);

    // The bus is late by more and more: the next train is an hour later.
    for (delay_s, expected) in [
        (300, (180, Safe)),
        (360, (120, Tight)),
        (450, (30, Tight)),
        (510, (-30, Lost)),
    ] {
        stack.set(vec![late_by("B1", delay_s)]);
        let answer = stack.refresh("07:55", &rides).await;
        let [bus, train] = &answer.rides[..] else { panic!("{answer:?}") };
        assert_eq!((bus.state(), change(train)), (Live, Some(expected)), "{delay_s} s late");
        assert_eq!(answer.arrival.is_some(), expected.1 != Lost);
        assert_eq!(&bus.scheduled_departure()[11..16], "08:00");
        assert_eq!(train.state(), Scheduled);
    }

    // The next train to Z leaves before this one is there, but arrives much later.
    stack.set(vec![]);
    let far = [rides[0].clone(), ride("rail", "Z1", [0, 1], 60)];
    assert_eq!(change(&stack.refresh("07:55", &far).await.rides[1]), Some((150, Tight)));

    // On board after B: the stops behind keep their last prediction, and nothing
    // is to be caught before the train.
    stack.set(vec![late_by("B1", 60)]);
    stack.set(vec![late("B1", DAY, "C", 300)]);
    let answer = stack.refresh("", &rides).await;
    let [bus, train] = &answer.rides[..] else { panic!("{answer:?}") };
    assert_eq!(line(bus), (Live, "08:01 08:15".into()));
    assert_eq!((change(bus), change(train)), (None, Some((180, Safe))));
    assert_eq!((others(bus), others(train)), (vec![], vec!["T2 09:20 true".into()]));

    // Too late for the bus: what comes next is there to be taken.
    let missed = &stack.refresh("08:02", &rides).await.rides[0];
    assert_eq!(change(missed), Some((-60, Lost)));
    assert_eq!(others(missed), ["B2 08:30 false"]);
    assert_eq!(missed.alternatives[0].realtime_state(), RealtimeState::Unspecified);
    // Hours too late the two hours count from when the traveller is there.
    let night = &stack.refresh("22:45", &rides[..1]).await.rides[0];
    assert_eq!(others(night), ["N1 00:30 true"]);
    stack.set(vec![late_by("B2", 120)]);
    let next = &stack.refresh("08:02", &rides).await.rides[0].alternatives[0];
    assert_eq!((next.realtime_state(), &next.departure[11..16]), (RealtimeState::Updated, "08:32"));
    assert_eq!(&next.scheduled_departure()[11..16], "08:30");

    // Of the next bus the source predicts only the stop in between.
    let mut middle = late("B2", DAY, "B", 120);
    middle.calls.push(CallUpdate { stop_id: Some("C".into()), ..CallUpdate::default() });
    stack.set(vec![middle]);
    let next = &stack.refresh("08:25", &[ride("city", "B2", [0, 2], 0)]).await.rides[0];
    assert_eq!(line(next), (Live, "08:30 08:40".into()));
    assert_eq!(&next.stops[1].arrival[11..16], "08:38");
}

/// Somebody waits at the stop since 07:55 for a bus that may just be late.
#[tokio::test]
async fn no_alternative_has_left() {
    let stack = stack().await;
    let request = asked("07:55", &journey());
    let (ring, next) = ("L1 08:00 true".to_string(), "B2 08:30 false".to_string());
    for (now, expected) in [("07:50", vec![ring, next.clone()]), ("08:02", vec![next]), ("08:31", vec![])] {
        let answer = stack.ask(request.clone(), now).await;
        assert_eq!(others(&answer.rides[0]), expected, "{now}");
        assert_eq!(change(&answer.rides[0]), Some((300, Safe)), "{now}");
        assert_eq!(others(&answer.rides[1]), ["T2 09:20 true"], "{now}");
    }
    // The clock of the server is past that day.
    let answer = stack.client.clone().refresh_itinerary(request).await.unwrap().into_inner();
    assert_eq!((change(&answer.rides[0]), others(&answer.rides[0])), (Some((300, Safe)), vec![]));
}

/// Trip, walk before and walk after: `M1 0 385`.
fn walks(ride: &RideUpdate) -> Vec<String> {
    let others = ride.alternatives.iter();
    others.map(|a| format!("{} {} {}", a.trip_id, a.walk_before_s(), a.walk_after_s())).collect()
}

/// The first bus ends at one stop of Mill, and the next one leaves from the other.
#[tokio::test]
async fn walks_to_and_from_other_stops_of_a_place() {
    let stack = stack().await;
    let rides = [ride("city", "F1", [0, 1], 154), ride("city", "M2", [0, 1], 231)];

    // M1 leaves where the first bus ends, sooner than anybody is at the other stop. A
    // minute after that bus should be there it is a minute back to it, a minute later too
    // far, and in the end the traveller waits for what still leaves. Who is on board of a
    // bus that is late has the whole way before them. The change is as tight as before.
    for (ready_at, now, expected) in [
        ("13:55", "14:10", &["M1 0 385", "M3 154 385", "M4 154 231"][..]),
        ("13:55", "14:11", &["M1 60 385", "M3 94 385", "M4 94 231"]),
        ("13:55", "14:12", &["M3 34 385", "M4 34 231"]),
        ("13:55", "14:25", &["M3 0 385", "M4 0 231"]),
        ("13:55", "14:26", &["M4 0 231"]),
        ("13:55", "14:36", &[]),
        ("", "14:22", &["M4 154 231"]),
    ] {
        let answer = stack.ask(asked(ready_at, &rides), now).await;
        assert_eq!(walks(&answer.rides[1]), expected, "{now}");
        assert_eq!(change(&answer.rides[1]), Some((86, Safe)));
    }
    // Who is at the stop of M2 has to walk back for it.
    for (ready_at, expected) in [
        ("14:10", &["M1 154 385", "M3 0 385", "M4 0 231"][..]),
        ("14:12", &["M3 0 385", "M4 0 231"]),
    ] {
        let answer = stack.refresh(ready_at, &rides[1..]).await;
        assert_eq!(walks(&answer.rides[0]), expected, "{ready_at}");
    }
}

/// With the destination the walks of a refresh are those of the plan, and without it the
/// ones after the last ride go by way of its stop.
#[tokio::test]
async fn a_refresh_lists_the_departures_of_the_plan() {
    let stack = stack().await;
    let dock = StopRef { feed_id: "city".into(), stop_id: "Dock A1".into() };
    for (to_place, expected) in [
        (None, ["M2 154 231", "M3 154 77", "M4 154 231"]),
        (Some(dock), ["M2 154 0", "M3 154 0", "M4 154 0"]),
    ] {
        let request = PlanRequest {
            from: point(town(2, 0)),
            to: point(east(300.0, town(2, 8))),
            to_place,
            departure: at("13:55"),
            leg_alternatives: true,
            ..Default::default()
        };
        let plan = stack.client.clone().plan(request.clone()).await.unwrap().into_inner();
        let [_, first, last, egress] = &plan.itineraries[0].legs[..] else { panic!("{plan:#?}") };
        assert_eq!([first.trip_id(), last.trip_id()], ["F1", "M1"]);
        let rides = [
            ride("city", "F1", [0, 1], 0),
            ride("city", "M1", [0, 1], egress.duration_s),
        ];
        let known = asked("13:55", &rides);
        let known =
            RefreshItineraryRequest { to: request.to, to_place: request.to_place, ..known };
        let refreshed = stack.ask(known.clone(), "13:55").await;
        assert_eq!(walks(&refreshed.rides[1]), expected);
        assert_eq!(refreshed.rides[1].alternatives, last.alternatives);
        assert_eq!(refreshed.arrival(), plan.itineraries[0].arrival);

        let far = RefreshItineraryRequest { to: point([12.9, 45.9]), ..known };
        let refused = stack.client.clone().refresh_itinerary(far).await;
        assert_eq!(refused.unwrap_err().code(), Code::FailedPrecondition);
    }

    // A bicycle at the stop of the ride is worth the way to it.
    let rides = [ride("city", "F1", [0, 1], 0), ride("city", "M1", [0, 1], 10)];
    let to = point(east(300.0, town(2, 8)));
    let known = RefreshItineraryRequest { to, ..asked("13:55", &rides) };
    let refreshed = stack.ask(known, "13:55").await;
    assert_eq!(walks(&refreshed.rides[1]), ["M2 154 164", "M3 154 10", "M4 154 164"]);
}

#[tokio::test]
async fn a_refresh_survives_what_goes_wrong() {
    let stack = stack().await;
    let rides = journey();

    // A canceled bus has its timetable, and others in its place.
    stack.set(vec![trip_update("B1", DAY, TripChange::Canceled, vec![])]);
    let answer = stack.refresh("07:55", &rides).await;
    let [bus, train] = &answer.rides[..] else { panic!("{answer:?}") };
    assert_eq!(line(bus), (Canceled, "08:00 08:10".into()));
    assert_eq!((change(bus), change(train), &answer.arrival), (None, None, &None));
    assert_eq!(others(bus), ["L1 08:00 true", "B2 08:30 false"]);
    // When the traveller is at the train depends on what they take instead.
    assert_eq!((line(train), others(train)), ((Scheduled, "08:20 08:50".into()), vec![]));

    // It runs, but does not stop where the traveller wants to get off.
    stack.set(vec![skips("B1", "C")]);
    let answer = stack.refresh("07:55", &rides).await;
    let states: Vec<_> = answer.rides[0].stops.iter().map(|s| s.realtime_state()).collect();
    assert_eq!(answer.rides[0].state(), Scheduled);
    assert_eq!(states[2], RealtimeState::Canceled);
    assert_eq!((change(&answer.rides[1]), &answer.arrival), (None, &None));
    // Who is on board does not care about the stop where they got on.
    stack.set(vec![skips("B1", "A")]);
    assert!(stack.refresh("", &rides).await.arrival.is_some());
    assert!(stack.refresh("07:55", &rides).await.arrival.is_none());

    stack.set(vec![]);
    // A trip that is gone, or has other stops now, and a feed that is not there.
    let named = |from: &str| ItineraryRide { from_stop_id: Some(from.into()), ..rides[0].clone() };
    let gone = [
        ride("city", "B0", [0, 2], 0),
        ride("city", "B1", [0, 9], 0),
        named("D"),
        named("A"),
        ride("elsewhere", "B1", [0, 2], 0),
    ];
    let answer = stack.refresh("07:55", &gone).await;
    let states: Vec<_> = answer.rides.iter().map(|r| r.state()).collect();
    assert_eq!(states, [Unknown, Unknown, Unknown, Scheduled, Unavailable]);
    assert_eq!(answer.arrival, None);
    stack.rail_is_down.store(true, Ordering::SeqCst);
    let answer = stack.refresh("07:55", &rides).await;
    let [bus, train] = &answer.rides[..] else { panic!("{answer:?}") };
    assert_eq!((bus.state(), change(bus)), (Scheduled, Some((300, Safe))));
    assert_eq!((train.state(), change(train), &answer.arrival), (Unavailable, None, &None));
    // Whether another bus is there for the train is not known.
    assert_eq!(others(bus), ["L1 08:00 false", "B2 08:30 false"]);

    // Who avoids buses is not offered one, and stays on the one they chose.
    let good = asked("07:55", &rides);
    let no_bus = RefreshItineraryRequest { avoid_modes: vec![Mode::Bus.into()], ..good.clone() };
    let bus = &stack.ask(no_bus, "00:00").await.rides[0];
    assert_eq!((bus.state(), others(bus)), (Scheduled, vec![]));

    let undated = ItineraryRide { service_date: String::new(), ..rides[0].clone() };
    let whole_way = OwnVehicle {
        mode: Mode::Bicycle.into(),
        uses: vec![own_vehicle::Use::WholeWay.into()],
        ..Default::default()
    };
    for bad in [
        asked("", &[]),
        asked("", &[undated]),
        asked("", &[ride("city", "B1", [2, 2], 0)]),
        RefreshItineraryRequest { ready_at: "soon".into(), ..good.clone() },
        RefreshItineraryRequest { avoid_modes: vec![Mode::Walk.into()], ..good.clone() },
        RefreshItineraryRequest { walk_speed_mps: Some(5.0), ..good.clone() },
        // This use has no rides to refresh.
        RefreshItineraryRequest { own_vehicle: Some(whole_way), ..good.clone() },
    ] {
        let answer = stack.client.clone().refresh_itinerary(bad.clone()).await;
        assert_eq!(answer.unwrap_err().code(), Code::InvalidArgument, "{bad:?}");
    }
}

#[tokio::test]
async fn a_bus_waiting_at_the_first_stop_has_one_departure_everywhere() {
    let stack = stack().await;
    let [lon, lat] = town(0, 0);
    let measured_at = MIDNIGHT + 8 * 3600 + 20 * 60;
    let bus = Vehicle {
        vehicle_id: "7".into(),
        label: None,
        lat,
        lon,
        bearing: None,
        trip: Some(late_by("B1", 0).trip),
        stop_id: Some("A".into()),
        stop_sequence: None,
        measured_at,
    };
    let snapshot = Snapshot {
        at: measured_at,
        vehicles: vec![bus],
        ..Snapshot::default()
    };
    let now = chrono::DateTime::from_timestamp(measured_at, 0).unwrap();
    stack.city.set_realtime(&[Arc::new(snapshot)], now);
    let request = PlanRequest {
        from: point(town(0, 0)),
        to: point(town(0, 6)),
        departure: at("08:20"),
        ..Default::default()
    };
    let plan = stack
        .client
        .clone()
        .plan(request)
        .await
        .unwrap()
        .into_inner();
    let mut legs = plan.itineraries.iter().flat_map(|it| &it.legs);
    let leg = legs.find(|l| l.trip_id() == "B1").unwrap();
    assert_eq!(&leg.departure[11..16], "08:21");
    let answer = stack.ask(asked("08:20", &journey()[..1]), "08:20").await;
    let bus = &answer.rides[0];
    assert_eq!(
        (bus.departure(), bus.arrival()),
        (leg.departure.as_str(), leg.arrival.as_str())
    );
    assert_eq!(change(bus), Some((60, Safe)));
    assert_eq!(bus.state(), Live);
    assert_eq!(leg.realtime_state(), RealtimeState::Updated);

    let mut client =
        mobility_service_client::MobilityServiceClient::new(connect(stack.router).await);
    let trip = GetTripRequest {
        feed_id: "city".into(),
        trip_id: "B1".into(),
        date: DAY.into(),
    };
    let detail = client.get_trip(trip).await.unwrap().into_inner();
    assert_eq!(detail.stop_times[0].departure(), leg.departure);
    assert_eq!(detail.stop_times[2].arrival(), leg.arrival);
    assert_eq!(detail.realtime_state(), RealtimeState::Updated);
    let board = ListDeparturesRequest {
        stops: vec![StopRef {
            feed_id: "city".into(),
            stop_id: "A".into(),
        }],
        from: at("08:20"),
        ..Default::default()
    };
    let listed = client.list_departures(board).await.unwrap().into_inner();
    let bus = listed.stops[0]
        .departures
        .iter()
        .find(|d| d.trip_id == "B1")
        .unwrap();
    assert_eq!(bus.departure, leg.departure);
    assert_eq!(bus.realtime_state(), RealtimeState::Updated);
}

#[tokio::test]
async fn a_refresh_names_the_right_call_run_and_vehicle() {
    let stack = stack().await;
    // The run of the evening before is late, the one of the day is not.
    let vehicle = Vehicle {
        vehicle_id: "7".into(),
        label: None,
        lat: 45.49,
        lon: 12.24,
        bearing: None,
        trip: Some(late("N1", DAY_BEFORE, "A", 0).trip),
        stop_id: None,
        stop_sequence: None,
        measured_at: MIDNIGHT + 1800,
    };
    // A newer position names the trip but no run in this timetable.
    let unmatched = Vehicle {
        vehicle_id: "8".into(),
        trip: Some(late("N1", "2025-12-15", "A", 0).trip),
        measured_at: vehicle.measured_at + 1,
        ..vehicle.clone()
    };
    let alert = |alert_id: &str, from: i64, stop_id: &str| Alert {
        alert_id: alert_id.into(),
        header: alert_id.into(),
        description: String::new(),
        url: None,
        effect: Effect::StopMoved,
        active: vec![(Some(from), None)],
        targets: vec![AlertTarget { stop_id: Some(stop_id.into()), ..AlertTarget::default() }],
    };
    set_realtime(
        &stack.city,
        Snapshot {
            trips: vec![late("N1", DAY_BEFORE, "A", 120)],
            vehicles: vec![vehicle, unmatched],
            alerts: vec![
                alert("moved", 0, "C"),
                alert("elsewhere", 0, "B"),
                alert("late", 1 << 40, "C"),
            ],
            ..Snapshot::default()
        },
    );
    let night = ride("city", "N1", [0, 2], 0);
    let before = ItineraryRide { service_date: DAY_BEFORE.into(), ..night.clone() };
    for (ride, expected, has_vehicle) in [
        (before, (Live, "00:32 00:42".to_string()), true),
        (night, (Scheduled, "00:30 00:40".to_string()), false),
    ] {
        let answer = stack.refresh("00:20", &[ride]).await;
        let [night] = &answer.rides[..] else { panic!("{answer:?}") };
        assert_eq!(line(night), expected);
        let id = night.vehicle.as_ref().map(|v| v.vehicle_id.as_str());
        assert_eq!(id, has_vehicle.then_some("7"));
        assert_eq!(answer.realtime_age_s.is_some(), has_vehicle);
        assert_eq!(night.arrival()[..10] == *DAY, has_vehicle);
        // The alert at B is about a stop where the bus only passes.
        let ids: Vec<_> = night.alerts.iter().map(|a| &*a.alert_id).collect();
        assert_eq!(ids, ["moved"]);
    }

    // The ring line at A for the second time, in a plan and in its refresh.
    let request = PlanRequest {
        from: point(town(2, 0)),
        to: point(town(0, 3)),
        departure: at("08:14"),
        ..Default::default()
    };
    let plan = stack.client.clone().plan(request).await.unwrap().into_inner();
    let legs = plan.itineraries.iter().flat_map(|i| &i.legs);
    let ring = legs.clone().find(|l| l.trip_id() == "L1").expect("the ring line is offered");
    assert_eq!((ring.from_index, ring.to_index), (Some(3), Some(5)));
    let answer = stack.refresh("", &[ride("city", "L1", [3, 5], 0)]).await;
    assert_eq!(line(&answer.rides[0]).1, "08:15 08:23");
    assert_eq!(answer.rides[0].arrival, Some(ring.arrival.clone()));
}

#[tokio::test]
async fn a_plan_starts_on_board() {
    let stack = stack().await;
    let (c, s) = (town(0, 6), town(2, 10));

    // Stay on to C, change to the train. The first leg starts at the stop before.
    let planned = "B1 0-2 08:01 08:10, T1 0-1 08:20 08:50";
    assert_eq!(stack.plan(on("B1", 1), "08:01", s).await, [planned]);
    let body = format!(
        r#"{{"on_board":{{"feed_id":"city","trip_id":"B1","service_date":"{DAY}","next_index":1}},
            "to":{{"lat":{},"lon":{}}},"departure":"{}","leg_alternatives":true}}"#,
        s[1],
        s[0],
        at("08:01")
    );
    let (status, _, json) = send(&stack.router, post_json("/plan", &body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let plan: tm_contract::plan::PlanResponse = serde_json::from_value(json).unwrap();
    let [bus, walk, train, _] = &plan.itineraries[0].legs[..] else { panic!("{plan:?}") };
    assert_eq!((bus.from.name.as_str(), bus.to.name.as_str()), ("Stop A", "Stop C"));
    assert_eq!((walk.from.name.as_str(), train.from.name.as_str()), ("Stop C", "Stop R"));
    // There is no other departure of the vehicle one is on.
    assert!(bus.alternatives.is_empty());
    let others: Vec<_> = train.alternatives.iter().map(|a| &*a.trip_id).collect();
    assert_eq!(others, ["T2"]);
    assert_eq!(plan.itineraries[0].transfers, 1);

    // Without real time the bus is still at least as late as the traveller sees.
    let late = "B1 0-2 08:08 08:12, T1 0-1 08:20 08:50";
    assert_eq!(stack.plan(on("B1", 1), "08:08", s).await, [late]);
    let after_the_end = "B1 1-2 08:19 08:19, T2 0-1 09:20 09:50";
    assert_eq!(stack.plan(on("B1", 2), "08:19", s).await, [after_the_end]);

    // With it the bus is so late that the train is gone.
    stack.set(vec![late_by("B1", 720)]);
    let missed = "B1 0-2 08:13 08:22, T2 0-1 09:20 09:50";
    assert_eq!(stack.plan(on("B1", 1), "08:13", s).await, [missed]);
    // It does not stop at C: another bus goes there from B.
    stack.set(vec![skips("B1", "C")]);
    let detour = "B1 0-1 08:01 08:06, B2 1-2 08:36 08:40, T2 0-1 09:20 09:50";
    assert_eq!(stack.plan(on("B1", 1), "08:01", s).await, [detour]);
    // It is said not to run, but somebody is on it.
    stack.set(vec![trip_update("B1", DAY, TripChange::Canceled, vec![])]);
    assert_eq!(stack.plan(on("B1", 1), "08:01", s).await, [planned]);
    stack.set(vec![]);

    // The second call of the ring line at A, and the run of the evening before.
    assert_eq!(stack.plan(on("L1", 4), "08:17", town(0, 3)).await, ["L1 3-5 08:17 08:23"]);
    let night = OnBoard { service_date: DAY_BEFORE.into(), ..on("N1", 1) };
    assert_eq!(stack.plan(night, "00:31", c).await, ["N1 0-2 00:31 00:40"]);

    let bad = |change: &dyn Fn(&mut PlanRequest)| {
        let mut request = PlanRequest {
            departure: at("08:01"),
            on_board: Some(on("B1", 1)),
            to: point(s),
            ..Default::default()
        };
        change(&mut request);
        let mut client = stack.client.clone();
        async move { client.plan(request).await.unwrap_err().code() }
    };
    assert_eq!(bad(&|r| r.on_board = Some(on("B1", 0))).await, Code::InvalidArgument);
    assert_eq!(bad(&|r| r.on_board = Some(on("B1", 3))).await, Code::InvalidArgument);
    assert_eq!(bad(&|r| r.on_board = Some(on("B0", 1))).await, Code::NotFound);
    assert_eq!(bad(&|r| r.arrive_by = true).await, Code::InvalidArgument);
    assert_eq!(bad(&|r| r.on_board = None).await, Code::InvalidArgument);
}

/// Of a bus the same field of the feed is a code, which nobody should see.
#[tokio::test]
async fn only_trains_have_a_number() {
    let stack = stack().await;
    let request = PlanRequest {
        departure: at("08:01"),
        on_board: Some(on("B1", 1)),
        to: point(town(2, 10)),
        leg_alternatives: true,
        ..Default::default()
    };
    for departure in ["08:20", "08:21"] {
        let plan = stack.client.clone().plan(request.clone()).await.unwrap().into_inner();
        let legs = plan.itineraries[0].legs.iter().filter(|l| l.trip_id.is_some());
        let [bus, train] = &legs.collect::<Vec<_>>()[..] else { panic!("{plan:?}") };
        assert_eq!((&bus.trip_short_name, train.trip_short_name()), (&None, "2201"));
        assert_eq!(&train.departure[11..16], departure);
        assert_eq!(train.alternatives[0].trip_short_name(), "2203");
        let refreshed = stack.refresh("07:55", &journey()).await.rides;
        assert_eq!(refreshed[0].alternatives[0].trip_short_name, None);
        assert_eq!(refreshed[1].alternatives[0].trip_short_name(), "2203");
        // Then the train is a run of the real-time data.
        let trips = vec![late("T1", DAY, "R", 60)];
        set_realtime(&stack.rail, Snapshot { trips, ..Snapshot::default() });
    }
}

/// The real-time state changes twice while a plan is made. The plan goes on with
/// the one of its first patterns, also for the vehicle under way.
#[tokio::test]
async fn a_plan_from_on_board_sees_one_state() {
    let stack = stack().await;
    stack.set(vec![]);
    // B1 does not stop at C, so B2 is needed after it.
    let state = |delay_s: i32| {
        let mut bus = late_by("B1", delay_s);
        bus.calls.extend(skips("B1", "C").calls);
        vec![bus, late_by("B2", delay_s)]
    };
    *stack.news.lock().unwrap() =
        vec![("/v1/trips/", state(120)), ("/v1/patterns-by-stops", state(240))];
    let planned = stack.plan(on("B1", 1), "08:01", town(0, 6)).await;
    assert_eq!(planned, ["B1 0-1 08:02 08:08, B2 1-2 08:38 08:42"]);
    assert!(stack.news.lock().unwrap().is_empty());
}
