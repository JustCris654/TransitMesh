//! `PlannerService.Plan` with shared vehicles, from GBFS documents and a fake
//! graph to the legs, on a real socket.

mod common;

use std::collections::HashMap;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, Timelike, Utc};
use common::{config, connect, serve, spawn, town_path};
use serde_json::{json, Value};
use tm_contract::graph::{Pattern, PatternTrip, Stop};
use tm_core::mock_graph::{self, MockGraph, MockGraphData};
use tm_core::sharing::parse_catalog;
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::{Itinerary, LatLon, Leg, Mode, PlanRequest};
use tonic::transport::Channel;
use tonic::Code;

/// `(lat, lon)` in the town of `fixtures/town.osm`, in blocks of 500 m.
fn at(row: f64, column: f64) -> (f64, f64) {
    (45.49 + 0.0045 * row, 12.24 + 0.0064 * column)
}

/// Kick scooters, a moped and a car without stations. Rides cannot end in the two
/// blocks at the east end, and nobody can cross the north street in the middle.
fn scooters() -> Vec<(&'static str, Value)> {
    let zone = |[south, west]: [f64; 2], [north, east]: [f64; 2], rule: Value| {
        let ((a, b), (c, d)) = (at(south, west), at(north, east));
        json!({"type": "Feature", "properties": {"rules": [rule]}, "geometry": {
            "type": "MultiPolygon", "coordinates": [[[[b, a], [d, a], [d, c], [b, c], [b, a]]]]}})
    };
    let vehicle = |id: &str, kind: &str, (lat, lon): (f64, f64), range_m: u32| {
        json!({"bike_id": id, "lat": lat, "lon": lon, "is_reserved": false, "is_disabled": false,
            "vehicle_type_id": kind, "current_range_meters": range_m,
            "rental_uris": {"web": format!("https://example.org/{id}")}})
    };
    vec![
        ("vehicle_types", json!({"vehicle_types": [
            {"vehicle_type_id": "k", "form_factor": "scooter", "propulsion_type": "electric",
             "name": "Kick", "max_range_meters": 30000, "default_pricing_plan_id": "p"},
            {"vehicle_type_id": "c", "form_factor": "car", "propulsion_type": "electric", "max_range_meters": 300000},
            {"vehicle_type_id": "m", "form_factor": "moped", "propulsion_type": "electric", "max_range_meters": 60000},
        ]})),
        ("system_pricing_plans", json!({"plans": [{"plan_id": "p", "name": "P", "currency": "EUR",
            "price": 1, "is_taxable": false, "description": "0,20 € al minuto"}]})),
        ("free_bike_status", json!({"bikes": [
            vehicle("empty", "k", at(0.0, 0.1), 900),
            vehicle("full", "k", at(0.0, 0.3), 20_000),
            vehicle("north", "k", at(2.0, 1.0), 20_000),
            vehicle("east", "k", at(2.0, 8.0), 20_000),
            vehicle("moped", "m", at(0.2, 0.0), 30_000),
            vehicle("car", "c", at(0.0, 0.5), 200_000),
        ]})),
        ("geofencing_zones", json!({"geofencing_zones": {"type": "FeatureCollection", "features": [
            zone([-1.0, 8.5], [3.0, 11.0], json!({"ride_allowed": false, "ride_through_allowed": true})),
            zone([1.5, 3.5], [3.0, 4.5], json!({"ride_allowed": false, "ride_through_allowed": false})),
        ]}})),
    ]
}

/// Bicycles between stations. The one at column 7 is full, the last one empty,
/// and one is at the coach stop.
fn bicycles() -> Vec<(&'static str, Value)> {
    let stations = [
        ("west", at(0.0, 0.4), 5, 5),
        ("full", at(0.0, 7.0), 10, 0),
        ("east", at(1.0, 7.0), 2, 8),
        ("north", at(2.0, 0.0), 0, 10),
        ("coaches", at(1.0, 4.2), 5, 5),
    ];
    let information = stations.map(|(id, (lat, lon), _, _)| {
        json!({"station_id": id, "name": format!("Stazione {id}"), "lat": lat, "lon": lon, "capacity": 10})
    });
    let status = stations.map(|(id, _, bicycles, docks)| {
        json!({"station_id": id, "num_bikes_available": bicycles, "num_docks_available": docks,
            "is_installed": true, "is_renting": true, "is_returning": true, "last_reported": 1797983100})
    });
    vec![
        ("station_information", json!({"stations": information})),
        ("station_status", json!({"stations": status})),
    ]
}

/// The operators: `/<system>/<document>`.
async fn operators(systems: Vec<(&str, Vec<(&str, Value)>)>) -> String {
    let mut documents = HashMap::new();
    for (system, list) in systems {
        let feed = |name: &str| json!({"name": name, "url": format!("{{base}}/{system}/{name}")});
        let feeds: Vec<Value> = list.iter().map(|(name, _)| feed(name)).collect();
        let discovery = json!({"en": {"feeds": feeds}});
        for (name, data) in list.into_iter().chain([("gbfs", discovery)]) {
            let document = json!({"last_updated": 1797983100, "ttl": 0, "version": "2.3", "data": data});
            documents.insert(format!("/{system}/{name}"), document.to_string());
        }
    }
    let answer = move |request: Request| async move {
        let host = request.headers()["host"].to_str().unwrap();
        match documents.get(request.uri().path()) {
            Some(d) => d.replace("{base}", &format!("http://{host}")).into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        }
    };
    serve(axum::Router::new().fallback(answer)).await
}

struct Stack {
    client: PlannerServiceClient<Channel>,
    _graph: MockGraph,
}

/// The far end of the coach line: the stop, and a place 500 m from it.
const FAR_STOP: (f64, f64) = (45.49, 12.5464);
const FAR: (f64, f64) = (45.49, 12.5528);

/// A coach both ways at `departures`, in seconds. The timetable is of these days:
/// what can be rented is known only for now.
fn timetable(departures: Vec<i32>) -> MockGraphData {
    let stop = |id: &str, name: &str, (lat, lon): (f64, f64)| Stop {
        stop_id: id.into(),
        name: name.into(),
        lat,
        lon,
        code: None,
        parent_station: None,
    };
    let line = |id: &str, stops: [&str; 2]| Pattern {
        pattern_id: id.into(),
        route_id: "R".into(),
        direction_id: None,
        stop_ids: stops.map(String::from).to_vec(),
        no_pickup: vec![],
        no_drop_off: vec![],
        trips: departures
            .iter()
            .map(|&t| PatternTrip {
                trip_id: format!("{id}{t}"),
                service_date: Default::default(),
                headsign: None,
                trip_short_name: None,
                arrivals: vec![t, t + 900],
                departures: vec![t, t + 900],
            })
            .collect(),
    };
    let today = Utc::now().date_naive();
    let stops = vec![stop("A", "Centrale", at(1.0, 4.0)), stop("B", "Lontano", FAR_STOP)];
    let mut data = mock_graph::data_with_stops(stops);
    data.patterns = vec![line("there", ["A", "B"]), line("back", ["B", "A"])];
    data.feed.valid_from = today - Duration::days(3650);
    data.feed.valid_to = today + Duration::days(3650);
    data
}

/// With a coach every 10 minutes, day and night.
async fn stack() -> Stack {
    stack_with(timetable((0..144).map(|i| 600 * i).collect())).await
}

async fn stack_with(timetable: MockGraphData) -> Stack {
    let base = operators(vec![("scooters", scooters()), ("bicycles", bicycles())]).await;
    let system = |id: &str, name: &str| {
        json!({"id": id, "name": name, "url": format!("{base}/{id}/gbfs"), "licence_name": "CC0 1.0",
            "licence_url": "https://example.org", "attribution": name})
    };
    let catalog = json!({"systems": [system("scooters", "Monopattini"), system("bicycles", "Biciclette")]});
    let feed_id = timetable.feed.feed_id.clone();
    let graph = spawn(timetable).await;
    let mut config = config(&[(&feed_id, graph.url())], town_path());
    config.sharing = parse_catalog(&catalog.to_string()).unwrap();
    let (state, _) = tm_core::start(config);
    let client = PlannerServiceClient::new(connect(tm_core::app(state)).await);
    let stack = Stack { client, _graph: graph };
    // Both systems are read and linked to the streets.
    for _ in 0..500 {
        let modes = [Mode::Bicycle, Mode::Scooter];
        let plan = stack.try_plan(request(at(0.0, 0.0), at(0.0, 7.0), &modes)).await;
        if plan.is_ok_and(|p| rides(&p).len() == 2) {
            return stack;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the shared vehicles are not in the plans after 10 s");
}

impl Stack {
    async fn try_plan(&self, request: PlanRequest) -> Result<Vec<Itinerary>, tonic::Status> {
        let answer = self.client.clone().plan(request).await?;
        Ok(answer.into_inner().itineraries)
    }

    /// The itineraries, after the checks that hold for all of them.
    async fn plan(&self, mut request: PlanRequest) -> Vec<Itinerary> {
        request.walk_steps = true;
        let modes: Vec<Mode> = request.sharing_modes().collect();
        let itineraries = self.try_plan(request).await.unwrap();
        let time = |t: &str| DateTime::parse_from_rfc3339(t).unwrap();
        for i in &itineraries {
            assert_eq!(i.departure, i.legs[0].departure);
            assert_eq!(i.arrival, i.legs.last().unwrap().arrival);
            for pair in i.legs.windows(2) {
                assert_eq!(pair[0].to, pair[1].from);
                assert!(time(&pair[0].arrival) <= time(&pair[1].departure), "{i:#?}");
            }
            for leg in &i.legs {
                let seconds = (time(&leg.arrival) - time(&leg.departure)).num_seconds();
                assert_eq!(seconds, i64::from(leg.duration_s));
                for t in [&leg.departure, &leg.arrival] {
                    assert_eq!(time(t).with_timezone(&chrono_tz::Europe::Rome).to_rfc3339(), *t);
                }
                let is_shared = modes.contains(&leg.mode());
                assert_eq!(leg.rental.is_some(), is_shared);
                assert!(!is_shared || leg.rental.as_ref().unwrap().mode == leg.mode);
                let steps = &leg.steps;
                assert_eq!(!steps.is_empty(), leg.mode() == Mode::Walk);
                if let Some(last) = steps.last() {
                    assert_eq!(steps.iter().map(|s| s.distance_m).sum::<u32>(), leg.distance_m);
                    // The last byte of every coordinate has no continuation bit.
                    let line = &leg.geometry.as_ref().unwrap().points;
                    let points = line.bytes().filter(|b| b - 63 < 0x20).count() / 2;
                    // At most one point follows: the place, off the street.
                    let end = last.start_index as usize;
                    assert!(points == end + 1 || points == end + 2, "{leg:#?}");
                }
            }
            let walks = i.legs.iter().filter(|l| l.mode() == Mode::Walk);
            assert_eq!(i.walk_distance_m, walks.map(|l| l.distance_m).sum::<u32>());
            let rides = i.legs.iter().filter(|l| l.feed_id.is_some()).count();
            assert_eq!(i.transfers as usize, rides.saturating_sub(1));
        }
        itineraries
    }
}

/// A plan that leaves now.
fn request(from: (f64, f64), to: (f64, f64), modes: &[Mode]) -> PlanRequest {
    let point = |(lat, lon)| Some(LatLon { lat, lon });
    PlanRequest {
        from: point(from),
        to: point(to),
        sharing_modes: modes.iter().map(|&m| m as i32).collect(),
        ..Default::default()
    }
}

/// The rides on shared vehicles.
fn rides(itineraries: &[Itinerary]) -> Vec<&Leg> {
    itineraries.iter().flat_map(|i| &i.legs).filter(|l| l.rental.is_some()).collect()
}

/// The stations between which each ride goes.
fn stations(itineraries: &[Itinerary]) -> Vec<[String; 2]> {
    let of = |l: &&Leg| [&l.from, &l.to].map(|p| p.clone().unwrap().station_id.unwrap());
    rides(itineraries).iter().map(of).collect()
}

fn modes(itinerary: &Itinerary) -> Vec<Mode> {
    itinerary.legs.iter().map(|l| l.mode()).collect()
}

/// Metres along the grid.
fn is_about(metres: u32, blocks: f64) -> bool {
    (f64::from(metres) - 500.0 * blocks).abs() < 25.0
}

#[tokio::test]
async fn rides_from_door_to_door() {
    let stack = stack().await;
    let origin = at(0.0, 0.0);
    let all = [Mode::Bicycle, Mode::Scooter, Mode::Moped, Mode::Car];

    // The best trip of every mode that has one, and the walk. The first moped
    // is a block away, the first scooter cannot go that far.
    let plan = stack.plan(request(origin, at(0.0, 7.0), &all)).await;
    let found: Vec<Mode> = plan.iter().map(|i| i.legs[modes(i).len().min(2) - 1].mode()).collect();
    assert_eq!(found, [Mode::Moped, Mode::Scooter, Mode::Car, Mode::Bicycle, Mode::Walk]);
    let scooter = &plan[1];
    assert_eq!(modes(scooter), [Mode::Walk, Mode::Scooter]);
    let [walk, ride] = &scooter.legs[..] else { unreachable!() };
    assert!(is_about(walk.distance_m, 0.3) && is_about(ride.distance_m, 6.7), "{scooter:#?}");
    // 3350 m at 15 km/h, 60 s to take it and 30 s to leave it.
    assert!((ride.duration_s as i32 - 894).abs() < 10, "{}", ride.duration_s);
    let vehicle = ride.rental.as_ref().unwrap();
    assert_eq!((&*vehicle.system_id, vehicle.vehicle_id.as_deref()), ("scooters", Some("full")));
    assert_eq!((vehicle.range_m, vehicle.price.as_deref()), (Some(20_000), Some("0,20 € al minuto")));
    assert_eq!(vehicle.web_url.as_deref(), Some("https://example.org/full"));
    assert_eq!((vehicle.type_name.as_deref(), vehicle.motorized), (Some("Kick"), true));
    let names = |l: &Leg| (l.from.clone().unwrap().name, l.to.clone().unwrap().name);
    assert_eq!(names(ride), ("".into(), "Destination".into()));

    // A bicycle goes back to a station with a free dock, which is not the one
    // at the door.
    let bicycle = &plan[3];
    assert_eq!(modes(bicycle), [Mode::Walk, Mode::Bicycle, Mode::Walk]);
    let ride = &bicycle.legs[1];
    let stations = [&ride.from, &ride.to].map(|p| p.clone().unwrap().station_id.unwrap());
    assert_eq!(stations, ["west", "east"]);
    assert_eq!(names(ride), ("Stazione west".into(), "Stazione east".into()));
    assert_eq!(ride.rental.as_ref().unwrap().vehicle_id, None);
    assert!(is_about(bicycle.walk_distance_m, 1.4));

    // Where no ride can end the scooter is left at the last corner before.
    let plan = stack.plan(request(origin, at(0.0, 9.4), &[Mode::Scooter])).await;
    let i = plan.iter().find(|i| i.legs.len() == 3).expect("a trip by scooter");
    assert!(is_about(i.legs[1].distance_m, 7.7) && is_about(i.legs[2].distance_m, 1.4), "{i:#?}");
    // Just inside the no-return zone, before the next junction.
    let plan = stack
        .plan(request(origin, at(0.0, 8.7), &[Mode::Scooter]))
        .await;
    let ride = rides(&plan)[0];
    assert!(
        ride.to.as_ref().unwrap().lon < at(0.0, 8.5).1,
        "returned in the zone"
    );
    // Around the closed corner.
    let plan = stack.plan(request(at(2.0, 0.0), at(2.0, 7.0), &[Mode::Scooter])).await;
    assert!(is_about(rides(&plan)[0].distance_m, 6.0 + 2.0), "{plan:#?}");

    // Not worth it: two blocks, or somewhere no vehicle is.
    for (from, to) in [(origin, at(0.0, 2.0)), (at(2.0, 10.0), at(2.0, 6.0))] {
        assert!(rides(&stack.plan(request(from, to, &all)).await).is_empty());
    }
}

#[tokio::test]
async fn promises_only_stations_for_later() {
    let stack = stack().await;
    let modes = [Mode::Bicycle, Mode::Scooter, Mode::Moped];
    let tomorrow = Utc::now() + Duration::days(1);
    // Neither the scooters of now nor its empty or full stations count.
    let request = |from, to, modes: &[Mode]| PlanRequest {
        departure: tomorrow.to_rfc3339(),
        ..request(from, to, modes)
    };
    let plan = stack.plan(request(at(2.0, 0.0), at(0.0, 7.0), &modes)).await;
    assert_eq!(stations(&plan), [["north", "full"]]);

    let error = stack.try_plan(request(at(0.0, 0.0), at(0.0, 7.0), &[Mode::Bus])).await.unwrap_err();
    assert_eq!(error.code(), Code::InvalidArgument);
    assert!(error.message().contains("sharing_modes"), "{error}");
}

#[tokio::test]
async fn feeds_public_transport() {
    use Mode::{Bicycle, Bus, Scooter, Walk};
    let stack = stack().await;
    // 2.3 km from the coaches.
    let home = at(0.0, 0.5);
    let now = Utc::now();
    let arrive_by = |time: DateTime<Utc>, request| PlanRequest {
        arrive_by: true,
        departure: time.to_rfc3339(),
        ..request
    };

    // To the first stop. A scooter saves a walk of half an hour.
    let on_foot = PlanRequest { max_access_m: Some(3000), ..request(home, FAR, &[Scooter]) };
    let plan = stack.plan(on_foot).await;
    let found: Vec<_> = plan.iter().map(modes).collect();
    assert_eq!(found[0], [Walk, Scooter, Bus, Walk], "{plan:#?}");
    assert!(found[1..].iter().all(|m| *m == [Walk, Bus, Walk]) && found.len() > 1);
    let [_, ride, coach, _] = &plan[0].legs[..] else { unreachable!() };
    assert!(is_about(ride.distance_m, 4.7), "{ride:#?}");
    assert_eq!(ride.rental.as_ref().unwrap().vehicle_id.as_deref(), Some("full"));
    assert_eq!(ride.to.as_ref().unwrap().stop_id.as_deref(), Some("A"));
    assert_eq!(coach.from, ride.to);
    // Without a stop in reach on foot it is the only way.
    let plan = stack.plan(request(home, FAR, &[Scooter])).await;
    assert_eq!(plan.iter().map(modes).collect::<Vec<_>>(), [[Walk, Scooter, Bus, Walk]]);
    assert!(stack.plan(request(home, FAR, &[])).await.is_empty());

    // From the last stop.
    let plan = stack.plan(request(FAR, home, &[Bicycle, Scooter])).await;
    assert_eq!(modes(&plan[0]), [Walk, Bus, Walk, Bicycle, Walk], "{plan:#?}");
    assert_eq!(stations(&plan), [["coaches", "west"]]);

    // The same, to be there on time: the scooters of now help who leaves soon.
    let time = |t: &str| DateTime::parse_from_rfc3339(t).unwrap().to_utc();
    for (minutes, mode) in [(45, Scooter), (180, Bicycle)] {
        let latest = now + Duration::minutes(minutes);
        let request = request(home, FAR, &[Bicycle, Scooter]);
        let plan = stack.plan(arrive_by(latest, request)).await;
        assert!(modes(&plan[0]).contains(&mode), "{plan:#?}");
        assert!((0..600).contains(&(latest - time(&plan[0].arrival)).num_seconds()));
    }
    let latest = now + Duration::minutes(40);
    let request = request(at(0.0, 0.0), at(0.0, 7.0), &[Scooter]);
    let plan = stack.plan(arrive_by(latest, request)).await;
    assert_eq!(modes(&plan[0]), [Walk, Scooter]);
    assert_eq!(time(&plan[0].arrival).timestamp(), latest.timestamp());
}

/// `Stack::plan` checks the offset of every time.
#[tokio::test]
async fn rides_while_the_clocks_change() {
    let stack = stack().await;
    let home = at(0.0, 0.5);
    for (from, to) in [(home, at(0.0, 7.0)), (home, FAR), (FAR, home)] {
        // In March and in October, 10 minutes before.
        for departure in ["2027-03-28T01:50:00+01:00", "2027-10-31T02:50:00+02:00"] {
            let request = request(from, to, &[Mode::Bicycle]);
            let plan = stack.plan(PlanRequest { departure: departure.into(), ..request }).await;
            assert!(!rides(&plan).is_empty(), "{plan:#?}");
        }
    }
}

/// What is at a stop counts when the journey is there, not when it starts or
/// when it was expected there.
#[tokio::test]
async fn takes_what_is_there_then() {
    use Mode::{Bicycle, Bus, Car, Scooter, Walk};
    let stack = stack().await;
    let home = at(0.0, 0.5);

    // The car is faster than the bicycle, on a ride too short to take one from
    // door to door.
    let plan = stack.plan(request(home, FAR, &[Bicycle, Car])).await;
    assert_eq!(plan.iter().map(modes).collect::<Vec<_>>(), [[Car, Bus, Walk]], "{plan:#?}");

    // 20 km away, but within 25 minutes at the station, where the one at the
    // door is full. Who leaves 20 minutes later cannot know.
    for (minutes, station) in [(0, "east"), (20, "full")] {
        let departure = (Utc::now() + Duration::minutes(minutes)).to_rfc3339();
        let request = PlanRequest { departure, ..request(FAR_STOP, at(0.0, 7.0), &[Bicycle]) };
        let plan = stack.plan(request).await;
        assert_eq!(stations(&plan), [["coaches", station]], "{plan:#?}");
    }

    // The next coach leaves in 100 minutes, long after the scooter can be counted
    // on, and when a station without bicycles may have some again.
    let now = Utc::now().with_timezone(&chrono_tz::Europe::Rome);
    let stack = stack_with(timetable(vec![now.num_seconds_from_midnight() as i32 + 6000])).await;
    for (from, station) in [(home, "west"), (at(2.0, 0.0), "north")] {
        for modes in [&[Bicycle][..], &[Bicycle, Scooter]] {
            let plan = stack.plan(request(from, FAR, modes)).await;
            assert_eq!(stations(&plan), [[station, "coaches"]], "{plan:#?}");
        }
    }
    assert!(stack.plan(request(home, FAR, &[Scooter])).await.is_empty());
}

#[tokio::test]
async fn a_round_trip_checks_shared_vehicles_at_the_time_of_each_journey() {
    let mut stack = stack().await;
    let modes = [Mode::Bicycle, Mode::Scooter];
    let outbound = request(at(0.0, 0.0), at(0.0, 7.0), &modes);
    let trip = tm_proto::v1::PlanRoundTripRequest { outbound: Some(outbound), minimum_stay_s: 9000 };
    let answer = stack.client.plan_round_trip(trip).await.unwrap().into_inner();
    let mut scooter = false;
    for group in &answer.groups {
        let there = group.outbound.as_ref().unwrap();
        scooter |= there.legs.iter().any(|l| l.mode() == Mode::Scooter);
        // Only station rentals qualify this far from now.
        assert_eq!(stations(&group.returns), [["full", "west"]]);
        let ready = DateTime::parse_from_rfc3339(&there.arrival).unwrap() + Duration::seconds(9000);
        for back in &group.returns {
            assert_eq!(DateTime::parse_from_rfc3339(&back.departure).unwrap(), ready);
            assert_eq!(back.legs[0].departure, back.departure);
            assert_eq!(back.legs.last().unwrap().arrival, back.arrival);
        }
    }
    assert!(scooter);
}
