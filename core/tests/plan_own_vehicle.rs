//! Plans with a vehicle of the traveller's own, over real graph services, by gRPC and
//! as JSON.

mod common;

use axum::http::StatusCode;
use chrono::DateTime;
use common::{
    config, connect, graph, load_feed, parking_path, post_json, send, serve, start_core, town_path,
    Trips,
};
use serde_json::{json, Value};
use tm_core::grpc::{realtime::Realtime, refresh::refresh};
use tm_core::mock_graph::{self, MockGraphData};
use tm_core::{AppState, Config};
use tm_proto::v1::own_vehicle::Use::{self, OnBoard, Park, WholeWay};
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::*;
use tonic::transport::Channel;

/// `[lon, lat]` in the streets of the fixture `town`, in blocks of 500 m.
fn town(row: f64, col: f64) -> [f64; 2] {
    [12.24 + 0.0064 * col, 45.49 + 0.0045 * row]
}

/// Those of the fixture `parking`. The station of the town is beside them.
const PARKING: [f64; 2] = [12.243, 45.4901];
/// The far end of the lines, and a place 500 m from it.
const FAR_STOP: [f64; 2] = [12.5464, 45.49];
const FAR: [f64; 2] = [12.5528, 45.49];
/// 3 km farther.
const FARTHER: [f64; 2] = [12.5912, 45.49];

/// 3.5 km from the station.
fn home() -> [f64; 2] {
    town(2.0, 5.5)
}

/// With `,1` they take a bicycle.
const TRAINS: Trips = &[
    ("R,ALL,T1,,101,", &[("Centrale A1", "08:30:00"), ("Lontano", "08:45:00")]),
    ("R,ALL,T2,,102,,1", &[("Centrale A2", "09:00:00"), ("Lontano", "09:15:00")]),
    ("R,ALL,T3,,103,", &[("Centrale A1", "09:30:00"), ("Lontano", "09:45:00")]),
    ("R,ALL,T4,,104,,1", &[("Centrale A1", "10:00:00"), ("Lontano", "10:15:00")]),
    ("R,ALL,T5,,105,", &[("Centrale A1", "12:30:00"), ("Lontano", "12:45:00")]),
    ("R,ALL,T6,,106,", &[("Centrale A1", "14:30:00"), ("Lontano", "14:45:00")]),
    ("R,ALL,U1,,201,,1", &[("Lontano", "18:00:00"), ("Centrale A1", "18:15:00")]),
    ("R,ALL,U2,,202,,1", &[("Lontano", "18:30:00"), ("Centrale A2", "18:45:00")]),
    ("R,ALL,N1,,301,", &[("Nord", "15:30:00"), ("Est", "15:33:58")]),
    ("R,ALL,N2,,302,", &[("Nord", "16:30:00"), ("Est", "16:33:59")]),
    ("R,ALL,N3,,303,,1", &[("Nord", "21:30:00"), ("Est", "21:34:58")]),
    ("R,ALL,N4,,304,,1", &[("Nord", "22:30:00"), ("Est", "22:34:59")]),
    ("R,ALL,C1,,401,", &[("Centrale A1", "17:00:00"), ("Ovest", "17:02:00")]),
    ("R,ALL,M1,,601,", &[("Nord", "06:30:00"), ("Mezzo", "06:32:10"), ("Est", "06:33:58")]),
    ("R,ALL,K1,,501,,1", &[("Lontano", "20:00:00"), ("Est", "20:15:00")]),
    ("R,ALL,K2,,502,", &[("Nord", "20:26:00"), ("Centrale A1", "20:29:00")]),
    ("R,ALL,K3,,503,,1", &[("Nord", "20:27:00"), ("Centrale A1", "20:30:00")]),
    ("R,ALL,K4,,504,,1", &[("Nord", "20:47:00"), ("Centrale A1", "20:50:00")]),
];

/// From a stop close to home.
const BUSES: Trips = &[
    ("B,ALL,B1,,,", &[("Casa", "08:16:00"), ("Lontano bus", "09:20:00")]),
    ("B,ALL,B2,,,", &[("Casa", "12:16:00"), ("Lontano bus", "12:49:59")]),
    ("B,ALL,B3,,,", &[("Casa", "14:16:00"), ("Lontano bus", "14:50:00")]),
    ("B,ALL,B4,,,", &[("Casa", "19:16:00"), ("Lontano bus", "20:00:00")]),
    // Home before every train, without the vehicle that waits at the station.
    ("B,ALL,B5,,,", &[("Lontano bus", "18:01:00"), ("Casa", "18:16:00")]),
    ("B,ALL,B6,,,", &[("Lontano bus", "18:31:00"), ("Casa", "18:46:00")]),
];

struct Stack {
    core: AppState,
    client: PlannerServiceClient<Channel>,
    router: axum::Router,
}

async fn stack(change: impl FnOnce(&mut Config)) -> Stack {
    let stop = |id, [lon, lat]: [f64; 2]| (id, lat, lon);
    let rail = [
        stop("Centrale A1", [12.244, 45.49]),
        stop("Centrale A2", [12.2445, 45.49]),
        stop("Ovest", town(1.8, 0.0)),
        stop("Nord", town(2.0, 8.0)),
        stop("Mezzo", town(1.0, 8.0)),
        stop("Est", town(0.0, 10.0)),
        stop("Lontano", FAR_STOP),
    ];
    let bus = [stop("Casa", town(2.0, 5.8)), stop("Lontano bus", FAR_STOP)];
    let graphs = [
        ("bus", serve(graph(load_feed("bus", &bus, &["B"], BUSES))).await),
        ("rail", serve(graph(load_feed("rail", &rail, &["R"], TRAINS))).await),
    ];
    let mut config = config(&graphs, town_path());
    config.parking_path = Some(parking_path());
    change(&mut config);
    stack_of(config).await
}

async fn stack_of(config: Config) -> Stack {
    let core = start_core(config).await;
    let router = tm_core::app(core.clone());
    let client = PlannerServiceClient::new(connect(router.clone()).await);
    Stack { core, client, router }
}

fn point([lon, lat]: [f64; 2]) -> Option<LatLon> {
    Some(LatLon { lat, lon })
}

fn request(from: [f64; 2], to: [f64; 2], time: &str, own_vehicle: OwnVehicle) -> PlanRequest {
    PlanRequest {
        from: point(from),
        to: point(to),
        departure: format!("2026-12-16T{time}:00"),
        own_vehicle: Some(own_vehicle),
        leg_alternatives: true,
        walk_steps: true,
        ..Default::default()
    }
}

fn own(mode: Mode, uses: &[Use]) -> OwnVehicle {
    let uses = uses.iter().map(|&u| u.into()).collect();
    OwnVehicle { mode: mode.into(), uses, ..Default::default() }
}

fn parked(mode: Mode, uses: &[Use], at: [f64; 2]) -> OwnVehicle {
    let parking_id = Some("node/1".into());
    OwnVehicle { parked_at: point(at), parking_id, ..own(mode, uses) }
}

impl Stack {
    /// The itineraries with the vehicle, after the checks that hold for every plan.
    async fn used(&self, request: PlanRequest) -> Vec<Itinerary> {
        let plan = self.client.clone().plan(request.clone()).await.unwrap().into_inner();
        let is_used = |it: &Itinerary| it.vehicle_use() != Use::Unspecified;
        plan.itineraries.iter().for_each(|it| check(it, &request));

        // The JSON API says the same, and the others are those of a plan without the
        // vehicle.
        let mut asked = json(&request);
        let (others, own): (Vec<Value>, Vec<Value>) =
            self.json(&asked).await.into_iter().partition(|it| it["vehicle_use"].is_null());
        asked.as_object_mut().unwrap().remove("own_vehicle");
        let without = self.json(&asked).await;
        assert_eq!(Value::from(others).to_string(), Value::from(without).to_string());
        let used: Vec<Itinerary> = plan.itineraries.into_iter().filter(is_used).collect();
        assert_eq!(used.len(), own.len());
        for (it, json) in used.iter().zip(&own) {
            assert_eq!(json["vehicle_use"], name(it.vehicle_use().as_str_name()));
            for (leg, json) in it.legs.iter().zip(json["legs"].as_array().unwrap()) {
                assert_eq!([&json["departure"], &json["arrival"]], [&leg.departure, &leg.arrival]);
                assert_eq!(json["own_vehicle"], own_json(leg));
                assert_eq!(json["to"]["parking"], parking_json(leg));
            }
        }
        used
    }

    /// Their [`text`].
    async fn plan(&self, request: PlanRequest) -> Vec<String> {
        self.used(request).await.iter().map(text).collect()
    }

    async fn json(&self, body: &Value) -> Vec<Value> {
        let (status, _, answer) = send(&self.router, post_json("/plan", &body.to_string())).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer["itineraries"].as_array().unwrap().clone()
    }
}

/// `USE_WHOLE_WAY` as the JSON API has it, `whole_way`.
fn name(name: &str) -> String {
    name.split_once('_').unwrap().1.to_lowercase()
}

fn json(request: &PlanRequest) -> Value {
    let point = |p: &Option<LatLon>| p.as_ref().map(|p| json!({ "lat": p.lat, "lon": p.lon }));
    let stop = |s: &Option<StopRef>| {
        s.as_ref().map(|s| json!({ "feed_id": s.feed_id, "stop_id": s.stop_id }))
    };
    let own = request.own_vehicle.as_ref().map(|own| {
        json!({
            "mode": name(own.mode().as_str_name()),
            "uses": own.uses().map(|u| name(u.as_str_name())).collect::<Vec<_>>(),
            "parked_at": point(&own.parked_at),
            "parking_id": own.parking_id,
            "max_ride_s": own.max_ride_s,
        })
    });
    json!({
        "from": point(&request.from),
        "to": point(&request.to),
        "from_place": stop(&request.from_place),
        "to_place": stop(&request.to_place),
        "departure": request.departure,
        "arrive_by": request.arrive_by,
        "search_window_s": request.search_window_s,
        "max_access_m": request.max_access_m,
        "walk_speed_mps": request.walk_speed_mps,
        "walk_steps": true,
        "leg_alternatives": true,
        "own_vehicle": own,
    })
}

fn own_json(leg: &Leg) -> Value {
    leg.own_vehicle.as_ref().map_or(Value::Null, |own| {
        let pushed = own.pushed.iter().map(|s| [s.start_index, s.end_index]);
        json!({ "take_s": own.take_s, "leave_s": own.leave_s, "pushed": pushed.collect::<Vec<_>>() })
    })
}

fn parking_json(leg: &Leg) -> Value {
    leg.to.as_ref().unwrap().parking.as_ref().map_or(Value::Null, |p| {
        json!({
            "parking_id": p.parking_id,
            "kind": name(p.kind().as_str_name()),
            "covered": p.covered,
            "supervised": p.supervised,
            "fee": p.fee,
            "capacity": p.capacity,
            "opening_hours": p.opening_hours,
        })
    })
}

/// What holds for every itinerary.
fn check(it: &Itinerary, request: &PlanRequest) {
    let time = |t: &str| DateTime::parse_from_rfc3339(t).unwrap();
    let last = it.legs.last().unwrap();
    assert_eq!((&it.departure, &it.arrival), (&it.legs[0].departure, &last.arrival));
    for pair in it.legs.windows(2) {
        assert_eq!(pair[0].to, pair[1].from);
        assert!(time(&pair[0].arrival) <= time(&pair[1].departure), "{it:#?}");
    }
    for leg in &it.legs {
        let seconds = (time(&leg.arrival) - time(&leg.departure)).num_seconds();
        assert_eq!(seconds, i64::from(leg.duration_s));
        // An own vehicle, a shared one, a ride or a walk.
        let marks = [leg.own_vehicle.is_some(), leg.rental.is_some(), leg.trip_id.is_some()];
        let is_walk = leg.mode() == Mode::Walk;
        assert_eq!(marks.into_iter().filter(|m| *m).count(), !is_walk as usize, "{leg:#?}");
        let is_own = leg.own_vehicle.is_some();
        let vehicle = request.own_vehicle.as_ref().map(OwnVehicle::mode);
        assert!(!is_own || Some(leg.mode()) == vehicle);
        assert!(!is_own || it.legs.iter().all(|leg| leg.rental.is_none()));
        let has_steps = is_walk || is_own && leg.mode() != Mode::Car;
        assert_eq!(!leg.steps.is_empty(), has_steps, "{leg:#?}");
        let steps_m: u32 = leg.steps.iter().map(|s| s.distance_m).sum();
        assert!(!has_steps || steps_m == leg.distance_m, "{leg:#?}");
    }
    let walks = it.legs.iter().filter(|l| l.mode() == Mode::Walk);
    assert_eq!(it.walk_distance_m, walks.map(|l| l.distance_m).sum::<u32>());
}

/// Use and time of an itinerary, then its legs: a ride by its trip, a walk by its
/// seconds, a way on the vehicle by those before it moves, while and after. `@` is where
/// it is left or waits.
fn text(it: &Itinerary) -> String {
    let legs = it.legs.iter().map(|leg| {
        let text = match (&leg.trip_id, &leg.own_vehicle) {
            (Some(trip), _) => trip.clone(),
            (None, None) => format!("walk {}", leg.duration_s),
            (None, Some(own)) => {
                let moving_s = leg.duration_s - own.take_s - own.leave_s;
                let mode = name(leg.mode().as_str_name());
                format!("{mode} {}+{moving_s}+{}", own.take_s, own.leave_s)
            }
        };
        let parking = leg.to.as_ref().unwrap().parking.as_ref();
        let id = parking.map(|p| p.parking_id.clone().unwrap_or(name(p.kind().as_str_name())));
        text + &id.map_or(String::new(), |id| format!(" @ {id}"))
    });
    let legs: Vec<String> = legs.collect();
    let [departure, arrival] = [&it.departure, &it.arrival].map(|time| &time[11..19]);
    let vehicle_use = name(it.vehicle_use().as_str_name());
    format!("{vehicle_use} {departure}-{arrival}: {}", legs.join(", "))
}

/// Every vehicle to the train and back from it, whenever the traveller wants to leave or
/// to arrive.
#[tokio::test]
async fn leaves_the_vehicle_at_a_parking_place() {
    let stack = stack(|_| {}).await;
    for (mode, there, home_again) in [
        (Mode::Bicycle, ["08:13:39", "08:43:09", "09:13:39"], ["18:31:21", "19:01:51"]),
        (Mode::Scooter, ["08:13:39", "08:43:09", "09:13:39"], ["18:31:21", "19:01:51"]),
        (Mode::Car, ["08:15:55", "08:45:25", "09:15:55"], ["18:27:05", "18:57:35"]),
    ] {
        // Ways of 3.5 km, at 15 and at 24 km/h.
        let (there_by, back_by) = match mode {
            Mode::Car => ("car 60+536+180 @ node/4", "car 120+536+0".to_string()),
            Mode::Bicycle => ("bicycle 0+852+60 @ node/1", "bicycle 60+852+0".to_string()),
            _ => ("scooter 0+852+60 @ node/1", "scooter 60+852+0".to_string()),
        };
        let line = |departure: &str, arrival: &str, walk_s: u32, train: &str| {
            format!("park {departure}-{arrival}: {there_by}, walk {walk_s}, {train}, walk 384")
        };
        let [first, second, third] = [
            line(there[0], "08:51:24", 69, "T1"),
            line(there[1], "09:21:24", 99, "T2"),
            line(there[2], "09:51:24", 69, "T3"),
        ];
        let out = request(home(), FAR, "08:00", own(mode, &[Park]));
        // There is a fourth train in the window.
        assert_eq!(stack.plan(out.clone()).await, [first.clone(), second.clone(), third]);
        let by = |time: &str, request| {
            let departure = format!("2026-12-16T{time}:00");
            PlanRequest { arrive_by: true, departure, ..request }
        };
        assert_eq!(stack.plan(by("09:30", out)).await, [second, first]);

        let line = |departure: &str, arrival: &str, train: &str, walk_s: u32| {
            format!("park {departure}-{arrival}: walk 384, {train}, walk {walk_s} @ node/1, {back_by}")
        };
        let first = line("17:53:36", home_again[0], "U1", 69);
        let second = line("18:23:36", home_again[1], "U2", 99);
        let back = request(FAR, home(), "17:50", parked(mode, &[Park], PARKING));
        assert_eq!(stack.plan(back.clone()).await, [first.clone(), second.clone()]);
        assert_eq!(stack.plan(by("19:30", back)).await, [second, first]);
    }

    // Who walks fast leaves the vehicle later.
    let out = request(home(), FAR, "08:00", own(Mode::Bicycle, &[Park]));
    let fast = stack.plan(PlanRequest { walk_speed_mps: Some(2.0), ..out }).await;
    let expected = "park 08:14:03-08:49:10: bicycle 0+852+60 @ node/1, walk 45, T1, walk 250";
    assert_eq!(fast[0], expected);
    // Who cannot walk far does not get T2, which leaves 128 m from the parking place.
    let out = request(home(), FAR_STOP, "08:00", own(Mode::Bicycle, &[Park]));
    let near = stack.plan(PlanRequest { max_access_m: Some(100), ..out }).await;
    assert_eq!(near.len(), 3, "{near:?}");
    assert!(near.iter().all(|it| !it.contains("T2")), "{near:?}");
}

#[tokio::test]
async fn knows_where_the_vehicle_waits() {
    let stack = stack(|_| {}).await;
    let back = |own| request(FAR, home(), "17:50", own);
    let vehicle = parked(Mode::Bicycle, &[Park], [12.2431, 45.4901]);
    let known = &stack.used(back(vehicle.clone())).await[0];
    // At the position of the request, with what the map says of the place.
    let place = known.legs[3].from.clone().unwrap();
    assert_eq!((&*place.name, place.lon, place.lat), ("Velostazione", 12.2431, 45.4901));
    assert_eq!(place.parking.unwrap().capacity, Some(120));
    for parking_id in [Some("node/99".to_string()), None] {
        let vehicle = OwnVehicle { parking_id, ..vehicle.clone() };
        let unknown = &stack.used(back(vehicle)).await[0];
        let place = unknown.legs[3].from.clone().unwrap();
        assert_eq!((&*place.name, place.lon, place.parking), ("", 12.2431, None));
        assert_eq!(unknown.arrival, known.arrival);
    }

    // Home is farther than one would ride to a train.
    let home_again = stack.plan(request(FAR, town(2.0, 10.0), "17:50", vehicle.clone())).await;
    assert!(home_again[0].ends_with("bicycle 60+1388+0"), "{home_again:?}");

    // 1.7 km from the station: too far to walk, unless the traveller says so.
    let far = back(parked(Mode::Bicycle, &[Park], town(0.0, 4.0)));
    assert!(stack.used(far.clone()).await.is_empty());
    let far = PlanRequest { max_access_m: Some(2000), walk_speed_mps: Some(2.0), ..far };
    let found = &stack.plan(far).await[0];
    assert!(found.ends_with("walk 250, U1, walk 842 @ node/1, bicycle 60+420+0"), "{found}");
    // Too long a way on it.
    let short = OwnVehicle { max_ride_s: Some(800), ..vehicle };
    assert!(stack.used(back(short)).await.is_empty());
    let short = OwnVehicle { max_ride_s: Some(800), ..own(Mode::Bicycle, &[Park]) };
    assert!(stack.used(request(home(), FAR, "08:00", short)).await.is_empty());
}

#[tokio::test]
async fn goes_on_board_with_the_bicycle() {
    let stack = stack(|_| {}).await;
    let bicycle = own(Mode::Bicycle, &[OnBoard]);
    let by = |time: &str, request| {
        let departure = format!("2026-12-16T{time}:00");
        PlanRequest { arrive_by: true, departure, ..request }
    };

    // Not on the first train, nor on the third.
    let out = request(home(), FARTHER, "08:00", bicycle.clone());
    let second = "on_board 08:45:25-09:29:59: bicycle 0+815+60, T2, bicycle 60+839+0";
    let fourth = "on_board 09:45:16-10:29:59: bicycle 0+824+60, T4, bicycle 60+839+0";
    assert_eq!(stack.plan(out.clone()).await, [second, fourth]);
    assert_eq!(stack.plan(by("10:45", out.clone())).await, [fourth, second]);
    let taken = stack.used(out).await;
    let rides = taken.iter().flat_map(|it| &it.legs).filter(|leg| leg.trip_id.is_some());
    assert!(rides.clone().count() > 0 && rides.clone().all(|leg| leg.bicycles));

    // With the bicycle in hand where that is as fast, and nobody runs with it.
    let near = request([12.2435, 45.49], FAR, "08:00", bicycle.clone());
    let near = stack.plan(PlanRequest { walk_speed_mps: Some(2.0), ..near }).await;
    assert_eq!(near[0], "on_board 08:59:00-09:18:00: walk 60, T2, bicycle 60+120+0");

    // Between two stations that are 2 km apart. The earlier train there, K2, takes no bicycle.
    // Who goes on by bicycle from the first station saves the change.
    let change = request(FAR, PARKING, "19:50", bicycle.clone());
    let two = "on_board 19:57:00-20:31:09: bicycle 0+120+60, K1, bicycle 60+480+60, K3, walk 69";
    let one = "on_board 19:57:00-20:35:10: bicycle 0+120+60, K1, bicycle 60+1150+0";
    assert_eq!(stack.plan(change.clone()).await, [two, one]);
    assert_eq!(stack.plan(by("20:33", change.clone())).await[0], two);
    for (max_ride_s, is_there) in [(480, true), (479, false)] {
        let bicycle = OwnVehicle { max_ride_s: Some(max_ride_s), ..bicycle.clone() };
        let found = stack.plan(PlanRequest { own_vehicle: Some(bicycle), ..change.clone() }).await;
        assert_eq!(found.contains(&two.to_string()), is_there, "{found:?}");
    }
}

/// Nobody walks from the stops of one of these graphs to those of the next one, and the
/// stops of the second are too far from both ends.
#[tokio::test]
async fn goes_from_graph_to_graph_by_bicycle() {
    let line = |id, from: [f64; 2], to: [f64; 2], times: [&str; 2]| {
        let stops = [("1", from[1], from[0]), ("2", to[1], to[0])];
        graph(load_feed(id, &stops, &["R"], &[(&format!("R,ALL,{id},,,,1"), &[("1", times[0]), ("2", times[1])])]))
    };
    let graphs = [
        ("east", line("east", FAR_STOP, town(0.0, 10.0), ["08:00:00", "08:15:00"])),
        ("middle", line("middle", town(2.0, 8.0), town(0.0, 6.0), ["08:28:00", "08:30:00"])),
        ("west", line("west", town(2.0, 4.0), town(2.0, 0.0), ["08:43:00", "08:45:00"])),
    ];
    let mut urls = Vec::new();
    for (id, graph) in graphs {
        urls.push((id, serve(graph).await));
    }
    let stack = stack_of(config(&urls, town_path())).await;
    let bicycle = OwnVehicle { max_ride_s: Some(500), ..own(Mode::Bicycle, &[OnBoard]) };
    let found = stack.plan(request(FAR_STOP, town(2.0, 0.0), "07:50", bicycle)).await;
    let expected = "on_board 08:00:00-08:45:00: walk 0, east, bicycle 60+480+60, middle, \
                    bicycle 60+480+60, west, walk 0";
    assert_eq!(found, [expected]);
}

/// A graph that found the ride and then fails is not asked again whether it takes the
/// bicycle.
#[tokio::test]
async fn goes_on_board_without_a_word_of_the_ride() {
    let mut data = MockGraphData {
        with_bicycles: ["T01".into()].into(),
        failing_paths: vec!["/v1/trip-segments".into()],
        ..mock_graph::fixture()
    };
    [data.stops[0].lon, data.stops[0].lat] = PARKING;
    [data.stops[2].lon, data.stops[2].lat] = FAR_STOP;
    let mut closed = MockGraphData { failing_paths: Vec::new(), ..data.clone() };
    closed.no_service_dates.push("2026-11-30".parse().unwrap());
    closed.feed.feed_id = "closed".into();
    let graphs = [common::spawn(data).await, common::spawn(closed).await];
    let urls = [("actv-aut", graphs[0].url()), ("closed", graphs[1].url())];
    let stack = stack_of(config(&urls, town_path())).await;
    let request = PlanRequest {
        departure: "2026-11-30T06:00:00".into(),
        ..request(PARKING, FAR, "", own(Mode::Bicycle, &[OnBoard]))
    };
    let found = stack.used(request).await;
    let expected = "on_board 06:10:00-06:17:00: walk 0, T01, bicycle 60+120+0";
    assert_eq!(found.iter().map(text).collect::<Vec<_>>(), [expected]);
    assert!(found[0].legs[1].bicycles);
}

#[tokio::test]
async fn is_worth_taking_out() {
    let stack = stack(|_| {}).await;
    let soon = |from, to, time, own| PlanRequest {
        search_window_s: Some(1800),
        ..request(from, to, time, own)
    };
    // The bus arrives 299 and 300 s after who takes the bicycle to the train.
    let bicycle = own(Mode::Bicycle, &[Park]);
    assert!(stack.plan(soon(home(), FAR, "12:10", bicycle.clone())).await.is_empty());
    let found = stack.plan(soon(home(), FAR, "14:10", bicycle.clone())).await;
    assert_eq!(found.len(), 1, "{found:?}");

    // To a station without a known place, and by train for a bit less than 4 minutes.
    // Next to the whole way, 13 minutes on the bicycle, this spares 10 minutes of travel
    // and riding, and a second later one second less.
    let est = town(0.0, 10.0);
    let found = stack.used(soon(home(), est, "15:10", bicycle.clone())).await;
    let expected = "park 15:23:00-15:33:58: bicycle 0+300+120 @ none_known, walk 0, N1, walk 0";
    assert_eq!(found.iter().map(text).collect::<Vec<_>>(), [expected]);
    let place = found[0].legs[0].to.as_ref().unwrap();
    assert_eq!((&*place.name, place.stop_id(), place.feed_id()), ("Stop Nord", "Nord", "rail"));
    assert!(stack.plan(soon(home(), est, "16:10", bicycle.clone())).await.is_empty());
    // The latest way to a train goes to Mezzo, 2 minutes more on the bicycle than it is
    // worth. The one to Nord is there all the same.
    let short = OwnVehicle { max_ride_s: Some(840), ..bicycle };
    let expected = "park 06:23:00-06:33:58: bicycle 0+300+120 @ none_known, walk 0, M1, walk 0";
    assert_eq!(stack.plan(soon(home(), est, "06:10", short)).await, [expected]);
    // On board no time goes to lock it, but some to get to the platform.
    let on_board = own(Mode::Bicycle, &[OnBoard]);
    let expected = "on_board 21:24:00-21:34:58: bicycle 0+300+60, N3, walk 0";
    assert_eq!(stack.plan(soon(home(), est, "21:10", on_board.clone())).await, [expected]);
    assert!(stack.plan(soon(home(), est, "22:10", on_board)).await.is_empty());

    // The next train leaves in the morning. That is an answer only after the last bus.
    let tonight = |time| soon(home(), FAR, time, own(Mode::Bicycle, &[Park]));
    assert!(stack.plan(tonight("19:10")).await.is_empty());
    assert!(stack.plan(tonight("19:20")).await[0].starts_with("park 08:13:39-08:51:24"));

    // A car would do more than two thirds of the way, or drive past the destination.
    let car = own(Mode::Car, &[Park]);
    for (row, col, is_there) in [(1.85, 0.0, true), (1.75, 0.0, false), (1.85, 0.2, false)] {
        let found = stack.plan(soon(home(), town(row, col), "16:40", car.clone())).await;
        assert_eq!(!found.is_empty(), is_there, "{found:?}");
    }
}

#[tokio::test]
async fn goes_the_whole_way() {
    let stack = stack(|_| {}).await;
    let whole = |mode| own(mode, &[WholeWay]);
    for mode in [Mode::Bicycle, Mode::Scooter] {
        let way = request(home(), PARKING, "08:00", own(mode, &[WholeWay, Park]));
        let vehicle = name(mode.as_str_name());
        let expected = format!("whole_way 08:00:00-08:14:12: {vehicle} 0+852+0");
        assert_eq!(stack.plan(way.clone()).await, [expected]);
        let expected = format!("whole_way 07:45:48-08:00:00: {vehicle} 0+852+0");
        assert_eq!(stack.plan(PlanRequest { arrive_by: true, ..way }).await, [expected]);
    }

    // 210 m are walked nearly as fast.
    for (cols, is_there) in [(0.42, false), (0.48, true)] {
        let way = request(town(0.0, 0.0), town(0.0, cols), "08:00", whole(Mode::Bicycle));
        assert_eq!(!stack.plan(way).await.is_empty(), is_there);
    }
    // 90 minutes on a bicycle, 45 on a kick scooter.
    for (mode, km, is_there) in [
        (Mode::Bicycle, 22.4, true),
        (Mode::Bicycle, 22.6, false),
        (Mode::Scooter, 11.2, true),
        (Mode::Scooter, 11.3, false),
    ] {
        let to = [FAR[0] + 0.0064 * 2.0 * km, FAR[1]];
        let found = stack.plan(request(FAR, to, "08:00", whole(mode))).await;
        assert_eq!(!found.is_empty(), is_there, "{mode:?} {km} {found:?}");
    }

    // The last 500 m are for pedestrians.
    let way = request([12.54, 45.49], [12.5528, 45.4945], "08:00", whole(Mode::Bicycle));
    let found = stack.used(way.clone()).await;
    let pushed = &found[0].legs[0].own_vehicle.as_ref().unwrap().pushed;
    assert_eq!(pushed[..], [own_ride::Stretch { start_index: 2, end_index: 3 }]);
    let line = &stack.json(&json(&way)).await;
    let ridden = line.iter().find(|it| !it["vehicle_use"].is_null()).unwrap();
    let points = ridden["legs"][0]["geometry"]["coordinates"].as_array().unwrap();
    assert_eq!((points.len(), &points[2]), (4, &json!(FAR)));

    // On foot to where it waits, if that is not too far.
    let way = |max_access_m| PlanRequest {
        max_access_m: Some(max_access_m),
        ..request(town(0.0, 0.0), home(), "08:00", parked(Mode::Bicycle, &[WholeWay], PARKING))
    };
    let expected = "whole_way 08:00:00-08:18:21: walk 189 @ node/1, bicycle 60+852+0";
    assert_eq!(stack.plan(way(300)).await, [expected]);
    assert!(stack.plan(way(200)).await.is_empty());
}

#[tokio::test]
async fn a_bicycle_cannot_be_pushed_through_a_closed_area() {
    // All three streets cross this strip between columns 6 and 7.
    let stack = stack(|config| {
        let ring = [
            [12.28, 45.48],
            [12.283, 45.48],
            [12.283, 45.51],
            [12.28, 45.51],
            [12.28, 45.48],
        ];
        let area = json!({"type": "FeatureCollection", "features": [
            {"geometry": {"type": "Polygon", "coordinates": [ring]}}
        ]});
        config.no_bicycles = tm_core::no_bicycles::NoBicycles::parse(&area.to_string()).unwrap();
    })
    .await;
    let way = request(
        home(),
        town(2.0, 8.0),
        "08:00",
        own(Mode::Bicycle, &[WholeWay]),
    );
    assert!(stack.plan(way).await.is_empty());
}

/// Who goes to fetch the vehicle comes back to where they are.
#[tokio::test]
async fn fetches_the_vehicle() {
    let stack = stack(|_| {}).await;
    let bicycle = parked(Mode::Bicycle, &[Park], PARKING);
    let place = Some(StopRef { feed_id: "rail".into(), stop_id: "Nord".into() });
    let nord = town(2.0, 8.0);
    let from_the_point = request(nord, nord, "20:20", bicycle);
    let from_the_place =
        PlanRequest { from_place: place.clone(), to_place: place, ..from_the_point.clone() };
    for request in [from_the_point, from_the_place] {
        let expected = "park 20:26:00-20:50:20: walk 0, K2, walk 69 @ node/1, bicycle 60+1151+0";
        assert_eq!(stack.plan(request).await[0], expected);
    }
}

/// On foot to a vehicle that is near, and not by a train that takes longer. It does not
/// matter that the traveller would be home earlier without it.
#[tokio::test]
async fn walks_to_a_vehicle_that_is_near() {
    let stack = stack(|_| {}).await;
    let back = |own, to| PlanRequest {
        max_access_m: Some(1400),
        search_window_s: Some(1800),
        ..request(town(2.0, 8.0), to, "15:20", own)
    };
    let car = |col| parked(Mode::Car, &[Park], town(0.0, col));
    let on_foot = "park 15:20:00-15:42:00: walk 847 @ node/1, car 120+353+0";
    assert_eq!(stack.plan(back(car(8.2), home())).await, [on_foot]);
    let farther = [
        "park 15:20:00-15:45:04: walk 1001 @ node/1, car 120+383+0",
        "park 15:30:00-15:51:19: walk 0, N1, walk 538 @ node/1, car 120+383+0",
    ];
    assert_eq!(stack.plan(back(car(8.6), home())).await, farther);

    // A car gets no nearer than 200 m to a place in a pedestrian street.
    for (lat, is_there) in [(45.4917, true), (45.4919, false)] {
        let way = request([12.54, 45.49], [12.5528, lat], "15:20", parked(Mode::Car, &[Park], FAR_STOP));
        assert_eq!(!stack.plan(way).await.is_empty(), is_there);
    }

    // The destination is the vehicle itself, a few metres off the street.
    let waiting = parked(Mode::Bicycle, &[Park], PARKING);
    let at_stand = request(town(0.0, 0.0), PARKING, "15:20", waiting);
    let found = stack.used(at_stand).await;
    let last = found[0].legs.last().unwrap();
    assert_eq!((last.distance_m, last.duration_s), (0, 60));

    // Once, whatever was asked for.
    for (uses, vehicle_use) in [(&[Park][..], "park"), (&[Park, WholeWay], "whole_way")] {
        let bicycle = parked(Mode::Bicycle, uses, town(2.0, 7.0));
        let found = stack.plan(back(bicycle, town(2.0, 8.2))).await;
        let expected = format!("{vehicle_use} 15:20:00-15:29:48: walk 384 @ node/1, bicycle 60+144+0");
        assert_eq!(found, [expected]);
    }
}

/// A stop of the place at an end needs no walk; the way on the vehicle is that from or to
/// the coordinates.
#[tokio::test]
async fn starts_and_ends_at_places() {
    let stack = stack(|_| {}).await;
    let stop = |id: &str| Some(StopRef { feed_id: "rail".into(), stop_id: id.into() });
    let out = PlanRequest {
        to_place: stop("Lontano"),
        ..request(home(), FAR, "08:00", own(Mode::Bicycle, &[Park]))
    };
    let expected = "park 08:13:39-08:45:00: bicycle 0+852+60 @ node/1, walk 69, T1, walk 0";
    assert_eq!(stack.plan(out).await[0], expected);
    let back = PlanRequest {
        from_place: stop("Lontano"),
        ..request(FAR, home(), "17:50", parked(Mode::Bicycle, &[Park], PARKING))
    };
    let expected = "park 18:00:00-18:31:21: walk 0, U1, walk 69 @ node/1, bicycle 60+852+0";
    assert_eq!(stack.plan(back).await[0], expected);
}

/// The other departures of a ride count the way with the vehicle, in a plan and in a
/// refresh. With the bicycle on board they take it too.
#[tokio::test]
async fn knows_what_else_can_be_taken() {
    let stack = stack(|_| {}).await;
    let texts = |others: &[LegAlternative]| -> Vec<String> {
        let others = others.iter();
        others.map(|o| format!("{} {} {}", o.trip_id, o.walk_before_s(), o.walk_after_s())).collect()
    };
    let out = stack.used(request(home(), FAR, "08:00", own(Mode::Bicycle, &[Park]))).await;
    // T2 leaves from another platform.
    let others = texts(&out[0].legs[2].alternatives);
    assert_eq!(others, ["T2 1011 384", "T3 981 384", "T4 981 384"]);

    let planner = stack.core.current_planner().unwrap();
    let live = Realtime::new(stack.core.clone());
    let on_board = own(Mode::Bicycle, &[OnBoard]);
    let bicycle_waits = parked(Mode::Bicycle, &[Park], PARKING);
    for (vehicle, to, time, expected) in [
        (bicycle_waits, home(), "17:50", vec!["U2 384 1011"]),
        (on_board.clone(), home(), "17:50", vec!["U2 180 875"]),
        // The ride after a way by bicycle from another station.
        (on_board, PARKING, "19:50", vec!["K4 600 69"]),
    ] {
        let request = request(FAR, to, time, vehicle);
        let itinerary = &stack.used(request.clone()).await[0];
        let is_ride = |leg: &&Leg| leg.trip_id.is_some();
        let rides: Vec<&Leg> = itinerary.legs.iter().filter(is_ride).collect();
        assert_eq!(texts(&rides[rides.len() - 1].alternatives), expected);

        let mut known: Vec<ItineraryRide> = Vec::new();
        for leg in &itinerary.legs {
            match (&leg.trip_id, known.last_mut()) {
                (Some(trip_id), _) => known.push(ItineraryRide {
                    feed_id: "rail".into(),
                    trip_id: trip_id.clone(),
                    service_date: "2026-12-16".into(),
                    from_index: 0,
                    to_index: 1,
                    ..Default::default()
                }),
                (None, Some(ride)) => ride.walk_after_s += leg.duration_s,
                (None, None) => {}
            }
        }
        let asked = RefreshItineraryRequest {
            rides: known,
            ready_at: rides[0].departure.clone(),
            alternatives: true,
            to: request.to,
            own_vehicle: request.own_vehicle,
            ..Default::default()
        };
        let now = DateTime::parse_from_rfc3339(&itinerary.departure).unwrap().to_utc();
        let refreshed = refresh(&planner, &live, asked, now).await.unwrap();
        assert_eq!(refreshed.arrival(), itinerary.arrival);
        // Of the first ride it does not know the way from the origin.
        let mut others = refreshed.rides.last().unwrap().alternatives.clone();
        if rides.len() == 1 {
            others.iter_mut().for_each(|o| o.walk_before_s = rides[0].alternatives[0].walk_before_s);
        }
        assert_eq!(texts(&others), expected);
    }
}

#[tokio::test]
async fn says_what_the_server_can_do() {
    async fn uses(stack: Stack) -> Vec<(Mode, Vec<Use>)> {
        let info = stack.client.clone().get_info(GetInfoRequest {}).await.unwrap().into_inner();
        info.own_vehicles.iter().map(|own| (own.mode(), own.uses().collect())).collect()
    }
    let known = [
        (Mode::Bicycle, vec![WholeWay, Park, OnBoard]),
        (Mode::Scooter, vec![WholeWay, Park]),
        (Mode::Car, vec![Park]),
    ];
    assert_eq!(uses(stack(|_| {}).await).await, known);
    // Buses only, and nothing known about parking.
    let bare = |config: &mut Config| {
        config.graphs.truncate(1);
        config.parking_path = None;
    };
    let known = [Mode::Bicycle, Mode::Scooter].map(|mode| (mode, vec![WholeWay]));
    assert_eq!(uses(stack(bare).await).await, known);
}

#[tokio::test]
async fn every_round_trip_collects_the_vehicle_it_took_out() {
    let mut stack = stack(|_| {}).await;
    for (mode, id) in [(Mode::Car, "node/4"), (Mode::Bicycle, "node/1"), (Mode::Scooter, "node/1")] {
        let outbound = request(home(), FAR, "08:00", own(mode, &[Park]));
        let asked = PlanRoundTripRequest { outbound: Some(outbound), minimum_stay_s: 8 * 3600 };
        let trip = stack.client.plan_round_trip(asked).await.unwrap().into_inner();
        let mut saw = [false; 2];
        for group in &trip.groups {
            let there = group.outbound.as_ref().unwrap();
            let parked = there.vehicle_use() == Park;
            saw[usize::from(parked)] = true;
            for back in &group.returns {
                assert_eq!(back.vehicle_use(), there.vehicle_use());
                if !parked {
                    assert!(back.legs.iter().all(|l| l.own_vehicle.is_none()));
                    continue;
                }
                // A faster bus would leave the vehicle at the station.
                let spot = there.legs[0].to.as_ref().unwrap();
                assert_eq!(spot.parking.as_ref().unwrap().parking_id(), id);
                let last = back.legs.last().unwrap();
                assert_eq!(last.mode(), mode);
                assert!(last.own_vehicle.is_some());
                assert_eq!(last.from.as_ref().unwrap(), spot);
            }
        }
        assert_eq!(saw, [true, true]);
    }
}

#[tokio::test]
async fn a_round_trip_brings_the_bicycle_home_on_permitted_rides_or_by_street() {
    let mut stack = stack(|_| {}).await;
    for (to, usage) in [(FARTHER, OnBoard), (PARKING, WholeWay)] {
        let outbound = request(home(), to, "08:00", own(Mode::Bicycle, &[usage]));
        let asked = PlanRoundTripRequest { outbound: Some(outbound), minimum_stay_s: 8 * 3600 };
        let trip = stack.client.plan_round_trip(asked).await.unwrap().into_inner();
        let used = |g: &&RoundTripGroup| g.outbound.as_ref().unwrap().vehicle_use() == usage;
        let group = trip.groups.iter().find(used).expect("a round trip by bicycle");
        assert!(!group.returns.is_empty());
        for back in &group.returns {
            assert_eq!(back.vehicle_use(), usage);
            assert!(back.legs.iter().any(|l| l.own_vehicle.is_some()));
            assert!(back.legs.iter().filter(|l| l.trip_id.is_some()).all(|l| l.bicycles));
        }
    }
}

#[tokio::test]
async fn walking_to_the_same_train_beats_a_detour_to_park() {
    let mut stack = stack(|_| {}).await;
    for mode in [Mode::Car, Mode::Bicycle] {
        let outbound = request(town(0.0, 1.0), FAR, "12:00", own(mode, &[Park]));
        let asked = PlanRoundTripRequest { outbound: Some(outbound), minimum_stay_s: 9000 };
        let trip = stack.client.plan_round_trip(asked).await.unwrap().into_inner();
        let best = &trip.groups[0];
        let parked = trip.groups.iter()
            .find(|g| g.outbound.as_ref().unwrap().vehicle_use() == Park)
            .expect("a parking alternative");
        assert_eq!(best.outbound.as_ref().unwrap().vehicle_use(), Use::Unspecified, "{mode:?}");
        let departure = |g: &RoundTripGroup| g.outbound.as_ref().unwrap().departure.clone();
        assert!(departure(best) > departure(parked));
        assert!(best.returns[0].arrival < parked.returns[0].arrival);
    }
}
