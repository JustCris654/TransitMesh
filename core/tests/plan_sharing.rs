//! `PlannerService.Plan` with shared vehicles, from GBFS documents and a fake
//! graph to the legs, on a real socket.

mod common;

use std::collections::HashMap;
use std::future::IntoFuture;
use std::path::Path;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use tm_contract::graph::Stop;
use tm_core::mock_graph::{self, MockGraph, MockGraphData};
use tm_core::sharing::parse_catalog;
use tm_core::Config;
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::{Itinerary, LatLon, Leg, Mode, PlanRequest};
use tonic::transport::{Channel, Endpoint};
use tonic::Code;

/// `(lat, lon)` in the town of `fixtures/town.osm`, in blocks of 500 m.
fn at(row: f64, column: f64) -> (f64, f64) {
    (45.49 + 0.0045 * row, 12.24 + 0.0064 * column)
}

/// Kick scooters and a moped without stations. Rides cannot end in the two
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
        ]})),
        ("geofencing_zones", json!({"geofencing_zones": {"type": "FeatureCollection", "features": [
            zone([-1.0, 8.5], [3.0, 11.0], json!({"ride_allowed": false, "ride_through_allowed": true})),
            zone([1.5, 3.5], [3.0, 4.5], json!({"ride_allowed": false, "ride_through_allowed": false})),
        ]}})),
    ]
}

/// Bicycles between stations. The one at column 7 is full, the last one empty.
fn bicycles() -> Vec<(&'static str, Value)> {
    let stations = [
        ("west", at(0.0, 0.4), 5, 5),
        ("full", at(0.0, 7.0), 10, 0),
        ("east", at(1.0, 7.0), 2, 8),
        ("north", at(2.0, 0.0), 0, 10),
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

async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    url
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

/// A graph whose timetable is of these days: what can be rented is known only
/// for now.
fn timetable() -> MockGraphData {
    let (lat, lon) = at(2.0, 6.0);
    let stop = Stop {
        stop_id: "S".into(),
        name: "Fermata".into(),
        lat,
        lon,
        code: None,
        parent_station: None,
    };
    let mut data = mock_graph::data_with_stops(vec![stop]);
    let today = Utc::now().date_naive();
    data.feed.valid_from = today - Duration::days(7);
    data.feed.valid_to = today + Duration::days(7);
    data
}

async fn stack() -> Stack {
    let base = operators(vec![("scooters", scooters()), ("bicycles", bicycles())]).await;
    let system = |id: &str, name: &str| {
        json!({"id": id, "name": name, "url": format!("{base}/{id}/gbfs"), "licence_name": "CC0 1.0",
            "licence_url": "https://example.org", "attribution": name})
    };
    let catalog = json!({"systems": [system("scooters", "Monopattini"), system("bicycles", "Biciclette")]});
    let graph = mock_graph::spawn(timetable(), "127.0.0.1:0").await.unwrap();
    let town = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/town.osm.pbf");
    let mut config = Config::single("127.0.0.1:0", &graph.url(), town);
    config.sharing = parse_catalog(&catalog.to_string()).unwrap();
    let (state, _) = tm_core::start(config);
    let url = serve(tm_core::app(state)).await;
    let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
    let stack = Stack { client: PlannerServiceClient::new(channel), _graph: graph };
    // Both systems are read and linked to the streets.
    for _ in 0..500 {
        let modes = [Mode::Bicycle, Mode::Scooter];
        let plan = stack.try_plan(at(0.0, 0.0), at(0.0, 7.0), &modes, None).await;
        if plan.is_ok_and(|p| rides(&p).len() == 2) {
            return stack;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the shared vehicles are not in the plans after 10 s");
}

impl Stack {
    async fn try_plan(
        &self,
        from: (f64, f64),
        to: (f64, f64),
        modes: &[Mode],
        departure: Option<DateTime<Utc>>,
    ) -> Result<Vec<Itinerary>, tonic::Status> {
        let point = |(lat, lon)| Some(LatLon { lat, lon });
        let request = PlanRequest {
            from: point(from),
            to: point(to),
            departure: departure.map(|d| d.to_rfc3339()).unwrap_or_default(),
            sharing_modes: modes.iter().map(|&m| m as i32).collect(),
            ..Default::default()
        };
        let answer = self.client.clone().plan(request).await?;
        Ok(answer.into_inner().itineraries)
    }

    /// The itineraries, after the checks that hold for all of them.
    async fn plan(
        &self,
        from: (f64, f64),
        to: (f64, f64),
        modes: &[Mode],
        departure: Option<DateTime<Utc>>,
    ) -> Vec<Itinerary> {
        let itineraries = self.try_plan(from, to, modes, departure).await.unwrap();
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
                let is_shared = modes.contains(&leg.mode());
                assert_eq!(leg.rental.is_some(), is_shared);
                assert!(!is_shared || leg.rental.as_ref().unwrap().mode == leg.mode);
            }
            let walks = i.legs.iter().filter(|l| l.mode() == Mode::Walk);
            assert_eq!(i.walk_distance_m, walks.map(|l| l.distance_m).sum::<u32>());
            let rides = i.legs.iter().filter(|l| l.feed_id.is_some()).count();
            assert_eq!(i.transfers as usize, rides.saturating_sub(1));
        }
        itineraries
    }
}

/// The rides on shared vehicles.
fn rides(itineraries: &[Itinerary]) -> Vec<&Leg> {
    itineraries.iter().flat_map(|i| &i.legs).filter(|l| l.rental.is_some()).collect()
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
    let plan = stack.plan(origin, at(0.0, 7.0), &all, None).await;
    let found: Vec<Mode> = plan.iter().map(|i| i.legs[modes(i).len().min(2) - 1].mode()).collect();
    assert_eq!(found, [Mode::Moped, Mode::Scooter, Mode::Bicycle, Mode::Walk]);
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
    assert_eq!(names(ride), ("Monopattini".into(), "Destination".into()));

    // A bicycle goes back to a station with a free dock, which is not the one
    // at the door.
    let bicycle = &plan[2];
    assert_eq!(modes(bicycle), [Mode::Walk, Mode::Bicycle, Mode::Walk]);
    let ride = &bicycle.legs[1];
    let stations = [&ride.from, &ride.to].map(|p| p.clone().unwrap().station_id.unwrap());
    assert_eq!(stations, ["west", "east"]);
    assert_eq!(names(ride), ("Stazione west".into(), "Stazione east".into()));
    assert_eq!(ride.rental.as_ref().unwrap().vehicle_id, None);
    assert!(is_about(bicycle.walk_distance_m, 1.4));

    // Where no ride can end the scooter is left at the last corner before.
    let plan = stack.plan(origin, at(0.0, 9.4), &[Mode::Scooter], None).await;
    let i = plan.iter().find(|i| i.legs.len() == 3).expect("a trip by scooter");
    assert!(is_about(i.legs[1].distance_m, 7.7) && is_about(i.legs[2].distance_m, 1.4), "{i:#?}");
    // Around the closed corner.
    let plan = stack.plan(at(2.0, 0.0), at(2.0, 7.0), &[Mode::Scooter], None).await;
    assert!(is_about(rides(&plan)[0].distance_m, 6.0 + 2.0), "{plan:#?}");

    // Not worth it: two blocks, or somewhere no vehicle is.
    for (from, to) in [(origin, at(0.0, 2.0)), (at(2.0, 10.0), at(2.0, 6.0))] {
        assert!(rides(&stack.plan(from, to, &all, None).await).is_empty());
    }
}

#[tokio::test]
async fn promises_only_stations_for_later() {
    let stack = stack().await;
    let modes = [Mode::Bicycle, Mode::Scooter, Mode::Moped];
    let tomorrow = Some(Utc::now() + Duration::days(1));
    // Neither the scooters of now nor its empty or full stations count.
    let plan = stack.plan(at(2.0, 0.0), at(0.0, 7.0), &modes, tomorrow).await;
    let stations = |plan: &[Itinerary]| -> Vec<[String; 2]> {
        let of = |l: &&Leg| [&l.from, &l.to].map(|p| p.clone().unwrap().station_id.unwrap());
        rides(plan).iter().map(of).collect()
    };
    assert_eq!(stations(&plan), [["north", "full"]]);

    let error = stack.try_plan(at(0.0, 0.0), at(0.0, 7.0), &[Mode::Bus], None).await.unwrap_err();
    assert_eq!(error.code(), Code::InvalidArgument);
    assert!(error.message().contains("sharing_modes"), "{error}");
}
