//! `SharingService` on a real socket, over GBFS documents served by the test.

mod common;

use std::collections::{BTreeMap, HashMap};
use std::future::IntoFuture;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use common::fixture_path;
use serde_json::{json, Value};
use tm_core::sharing::{parse_catalog, Area, Modes, Polling, ReturnRule, RideRules};
use tm_core::{AppState, Config};
use tm_proto::v1::sharing_service_client::SharingServiceClient;
use tm_proto::v1::*;
use tonic::transport::{Channel, Endpoint};
use tonic::Code;

/// The operators: documents by path, and how often each was read.
#[derive(Default)]
struct Operators {
    documents: HashMap<String, Value>,
    reads: HashMap<String, u32>,
    /// Paths that start with it answer 503.
    down: Option<String>,
}

type Shared = Arc<Mutex<Operators>>;

async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    url
}

fn answer(operators: &Shared, path: &str) -> Response {
    let mut o = operators.lock().unwrap();
    *o.reads.entry(path.to_string()).or_default() += 1;
    if o.down.as_ref().is_some_and(|prefix| path.starts_with(prefix)) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match o.documents.get(path) {
        Some(document) => axum::Json(document.clone()).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// GBFS 2.3 with stations: `old-town` in Verona.
fn bikes_2_3(documents: &mut HashMap<String, Value>, base: &str) {
    let names = [
        "system_information", "vehicle_types", "system_pricing_plans", "geofencing_zones",
        "station_information", "station_status", "free_bike_status",
    ];
    let feeds: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "url": format!("{base}/a/{n}.json")}))
        .collect();
    let mut add = |name: &str, ttl: u32, data: Value| {
        let document = json!({"last_updated": 1797983100, "ttl": ttl, "version": "2.3", "data": data});
        documents.insert(format!("/a/{name}.json"), document);
    };
    add("gbfs", 0, json!({"en": {"feeds": []}, "it": {"feeds": feeds}}));
    // Read once: its `ttl` is longer than the test.
    add("vehicle_types", 3600, json!({"vehicle_types": [
        {"vehicle_type_id": "bike", "form_factor": "bicycle", "propulsion_type": "human",
         "name": "Bici", "default_pricing_plan_id": "basic"},
        {"vehicle_type_id": "ebike", "form_factor": "bicycle", "propulsion_type": "electric_assist",
         "name": "E-bike", "max_range_meters": 60000, "default_pricing_plan_id": "electric"},
        {"vehicle_type_id": "kick", "form_factor": "scooter", "propulsion_type": "electric",
         "max_range_meters": 30000, "return_constraint": "any_station"},
        {"vehicle_type_id": "boat", "form_factor": "other", "propulsion_type": "human"},
    ]}));
    add("system_pricing_plans", 0, json!({"plans": [
        {"plan_id": "basic", "name": "Basic", "currency": "EUR", "price": 0, "is_taxable": false,
         "description": "0,50 € ogni 30 minuti"},
        {"plan_id": "electric", "name": "Electric", "currency": "EUR", "price": 1, "is_taxable": false,
         "description": ""},
    ]}));
    let square = |lon: f64, lat: f64, side: f64| {
        let (a, b, c, d) = (lon, lat, lon + side, lat + side);
        json!({"type": "MultiPolygon", "coordinates": [[[[a, b], [c, b], [c, d], [a, d], [a, b]]]]})
    };
    add("geofencing_zones", 0, json!({"geofencing_zones": {"type": "FeatureCollection", "features": [
        // The first one wins where zones overlap.
        {"type": "Feature", "geometry": square(11.0, 45.0, 0.01),
         "properties": {"rules": [{"vehicle_type_id": ["kick"], "ride_allowed": false, "ride_through_allowed": false}]}},
        {"type": "Feature", "geometry": square(11.0, 45.0, 0.1),
         "properties": {"rules": [{"ride_allowed": true, "ride_through_allowed": true}]}},
        // It ended long ago.
        {"type": "Feature", "geometry": square(12.0, 45.0, 0.1),
         "properties": {"end": 1600000000, "rules": [{"ride_allowed": false, "ride_through_allowed": false}]}},
    ]}}));
    add("station_information", 0, json!({"stations": [
        {"station_id": "s2", "name": "Piazza Bra", "lat": 45.05, "lon": 11.05, "capacity": 20},
        {"station_id": "s1", "name": "Stazione", "lat": 45.06, "lon": 11.06, "capacity": 9},
        {"station_id": "s3", "name": "Chiusa", "lat": 45.07, "lon": 11.07, "is_virtual_station": true},
    ]}));
    add("station_status", 0, json!({"stations": [
        {"station_id": "s1", "num_bikes_available": 5, "num_vehicles_available": 5, "num_docks_available": 4,
         "vehicle_types_available": [{"vehicle_type_id": "bike", "count": 3},
            {"vehicle_type_id": "ebike", "count": 2}, {"vehicle_type_id": "kick", "count": 0}],
         "is_installed": true, "is_renting": true, "is_returning": true, "last_reported": 1797983100},
        {"station_id": "s2", "num_bikes_available": 0, "num_docks_available": 6,
         "vehicle_docks_available": [{"vehicle_type_ids": ["bike", "ebike"], "count": 6}],
         "vehicle_types_available": [{"vehicle_type_id": "bike", "count": 0}],
         "is_installed": true, "is_renting": true, "is_returning": true, "last_reported": 1797983100},
        {"station_id": "s3", "num_bikes_available": 7, "num_docks_available": 1000,
         "is_installed": true, "is_renting": false, "is_returning": false, "last_reported": 1797983100},
        {"station_id": "s4", "num_bikes_available": 7, "is_installed": true, "is_renting": true, "is_returning": true},
    ]}));
    let bike = |id: &str, more: Value| {
        let mut bike = json!({"bike_id": id, "lat": 45.01, "lon": 11.02, "is_reserved": false,
            "is_disabled": false, "vehicle_type_id": "bike"});
        bike.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        bike
    };
    add("free_bike_status", 0, json!({"bikes": [
        bike("v3", json!({"vehicle_type_id": "kick", "lon": 11.03, "current_range_meters": 12500.0,
            "rental_uris": {"android": "https://example.org/a", "web": "https://example.org/w"}})),
        bike("v1", json!({})),
        bike("v2", json!({"vehicle_type_id": "ebike", "lat": 45.09, "pricing_plan_id": "basic"})),
        // No ride starts there.
        bike("in-zone", json!({"vehicle_type_id": "kick", "lat": 45.005, "lon": 11.005})),
        bike("docked", json!({"station_id": "s1"})),
        bike("reserved", json!({"is_reserved": true})),
        bike("broken", json!({"is_disabled": true})),
        bike("boat", json!({"vehicle_type_id": "boat"})),
        bike("nowhere", json!({"lat": null})),
        {"bike_id": 7, "lat": "north"},
    ]}));
}

/// GBFS 3.0 without stations: mopeds and cars in Turin.
fn mopeds_3_0(documents: &mut HashMap<String, Value>, base: &str) {
    let names = ["vehicle_types", "vehicle_status", "geofencing_zones", "system_pricing_plans"];
    let feeds: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "url": format!("{base}/b/{n}")}))
        .collect();
    let mut add = |name: &str, data: Value| {
        let document = json!({"last_updated": "2026-12-22T23:45:11.884567Z", "ttl": 0, "version": "3.0", "data": data});
        documents.insert(format!("/b/{name}"), document);
    };
    let text = |it: &str, en: &str| json!([{"text": en, "language": "en"}, {"text": it, "language": "it"}]);
    add("gbfs.json", json!({"feeds": feeds}));
    add("vehicle_types", json!({"vehicle_types": [
        {"vehicle_type_id": "m", "form_factor": "moped", "propulsion_type": "electric",
         "name": text("Motorino", "Moped"), "default_pricing_plan_id": "p"},
        {"vehicle_type_id": "c", "form_factor": "car", "propulsion_type": "combustion"},
        {"vehicle_type_id": "k", "form_factor": "scooter_seated", "propulsion_type": "electric"},
    ]}));
    add("system_pricing_plans", json!({"plans": [{"plan_id": "p", "name": text("Base", "Basic"),
        "currency": "EUR", "price": 0, "is_taxable": false, "description": text("0,28 € al minuto", "0.28 € per minute")}]}));
    add("vehicle_status", json!({"vehicles": [
        // The type is not described: it is of the `mode` in the catalog.
        {"vehicle_id": "c1", "lat": 45.0, "lon": 7.0, "is_reserved": false, "is_disabled": false, "vehicle_type_id": "new"},
        {"vehicle_id": "m1", "lat": 45.1, "lon": 7.6, "is_reserved": false, "is_disabled": false, "vehicle_type_id": "m",
         "current_range_meters": 16000, "last_reported": "2026-12-22T17:48:20.173199Z"},
        {"vehicle_id": "m2", "lat": 45.1, "lon": 7.6, "is_reserved": true, "is_disabled": false, "vehicle_type_id": "m"},
    ]}));
    add("geofencing_zones", json!({
        "geofencing_zones": {"type": "FeatureCollection", "features": [{"type": "Feature",
            "geometry": {"type": "Polygon", "coordinates": [
                [[7.0, 45.0], [8.0, 45.0, 240.5], [8.0, 46.0], [7.0, 46.0], [7.0, 45.0]],
                [[7.4, 45.4], [7.6, 45.4], [7.6, 45.6], [7.4, 45.6], [7.4, 45.4]]]},
            "properties": {"rules": [{"vehicle_type_ids": ["m"], "ride_start_allowed": true,
                "ride_end_allowed": false, "ride_through_allowed": true}]}}]},
        "global_rules": [{"ride_start_allowed": true, "ride_end_allowed": true, "ride_through_allowed": false}]}));
}

/// GBFS 1.1: flags are numbers and nothing describes the vehicles.
fn bikes_1_1(documents: &mut HashMap<String, Value>, base: &str) {
    let feeds = json!([{"name": "station_information", "url": format!("{base}/c/i")},
        {"name": "station_status", "url": format!("{base}/c/s")}]);
    let mut add = |path: &str, data: Value| {
        documents.insert(format!("/c/{path}"), json!({"last_updated": 1797983100, "ttl": 0, "data": data}));
    };
    add("gbfs.json", json!({"de": {"feeds": feeds}}));
    add("i", json!({"stations": [{"station_id": "x", "name": "X", "lat": 46.5, "lon": 11.3}]}));
    add("s", json!({"stations": [{"station_id": "x", "num_bikes_available": 2, "num_docks_available": 0,
        "is_installed": 1, "is_renting": 1, "is_returning": 0, "last_reported": 1797983100}]}));
}

struct Stack {
    operators: Shared,
    state: AppState,
    client: SharingServiceClient<Channel>,
}

async fn stack() -> Stack {
    let operators = Shared::default();
    let shared = operators.clone();
    let base = serve(axum::Router::new().fallback(move |request: Request| async move {
        answer(&shared, request.uri().path())
    }))
    .await;
    {
        let documents = &mut operators.lock().unwrap().documents;
        bikes_2_3(documents, &base);
        mopeds_3_0(documents, &base);
        bikes_1_1(documents, &base);
    }
    let system = |id: &str, name: &str, path: &str| {
        json!({"id": id, "name": name, "url": format!("{base}/{path}/gbfs.json"),
            "website": "https://example.org", "licence_name": "CC0 1.0",
            "licence_url": "https://creativecommons.org/publicdomain/zero/1.0/",
            "attribution": format!("Dati: {name}"), "notes": "the core does not read this"})
    };
    let mut mopeds = system("b-mopeds", "Torino", "b");
    mopeds["mode"] = json!("car");
    let catalog = json!({"systems": [system("c-old", "Vecchio", "c"), system("a-bikes", "Verona", "a"), mopeds]});
    // No graph ever answers: the shared vehicles do not wait for the planner.
    let mut config = Config::single("127.0.0.1:0", "http://127.0.0.1:1", fixture_path());
    config.sharing = parse_catalog(&catalog.to_string()).unwrap();
    config.sharing_polling = Polling {
        live_interval: Duration::from_millis(50),
        static_interval: Duration::from_millis(50),
        timeout: Duration::from_secs(5),
        max_age: Duration::from_secs(3),
    };
    let (state, _) = tm_core::start(config);
    let url = serve(tm_core::app(state.clone())).await;
    let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
    let stack = Stack { operators, state, client: SharingServiceClient::new(channel) };
    stack.until(|s| s.iter().all(|s| s.vehicle_count + s.station_count > 0)).await;
    stack
}

impl Stack {
    async fn systems(&self) -> Vec<SharingSystem> {
        let answer = self.client.clone().list_sharing_systems(ListSharingSystemsRequest {}).await;
        answer.unwrap().into_inner().systems
    }

    async fn until(&self, holds: impl Fn(&[SharingSystem]) -> bool) -> Vec<SharingSystem> {
        for _ in 0..500 {
            let systems = self.systems().await;
            if holds(&systems) {
                return systems;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("not reached in 10 s: {:#?}", self.systems().await);
    }

    /// Follows the page tokens to the end.
    async fn vehicles(&self, request: ListSharingVehiclesRequest) -> Vec<SharedVehicle> {
        let (mut vehicles, mut request) = (Vec::new(), request);
        loop {
            let r = self.client.clone().list_sharing_vehicles(request.clone()).await;
            let r = r.unwrap().into_inner();
            vehicles.extend(r.vehicles);
            if r.next_page_token.is_empty() {
                return vehicles;
            }
            assert_eq!(vehicles.len() % request.page_size as usize, 0, "only the last page is short");
            request.page_token = r.next_page_token;
        }
    }

    async fn stations(&self, request: ListSharingStationsRequest) -> Vec<SharingStation> {
        let answer = self.client.clone().list_sharing_stations(request).await;
        answer.unwrap().into_inner().stations
    }
}

fn ids(vehicles: &[SharedVehicle]) -> Vec<&str> {
    vehicles.iter().map(|v| v.rental.as_ref().unwrap().vehicle_id.as_deref().unwrap()).collect()
}

fn station_ids(stations: &[SharingStation]) -> Vec<&str> {
    stations.iter().map(|s| &*s.station_id).collect()
}

fn bbox(min_lon: f64, min_lat: f64, max_lon: f64, max_lat: f64) -> Option<BoundingBox> {
    Some(BoundingBox { min_lon, min_lat, max_lon, max_lat })
}

#[tokio::test]
async fn reads_every_version_of_gbfs() {
    let stack = stack().await;
    assert!(stack.state.current_planner().is_none());

    let systems = stack.systems().await;
    let ids: Vec<&str> = systems.iter().map(|s| &*s.system_id).collect();
    assert_eq!(ids, ["a-bikes", "b-mopeds", "c-old"]);
    let verona = &systems[0];
    assert_eq!(verona.modes, [Mode::Bicycle as i32, Mode::Scooter as i32]);
    assert_eq!((verona.vehicle_count, verona.station_count), (3, 3));
    assert_eq!(verona.bbox, bbox(11.02, 45.01, 11.07, 45.09));
    assert_eq!(verona.licence.as_ref().unwrap().attribution, "Dati: Verona");
    // `last_updated` of the operators, older than the reads.
    assert_eq!(verona.updated_at.as_deref(), Some("2026-12-22T23:45:00Z"));
    assert_eq!(systems[1].updated_at.as_deref(), Some("2026-12-22T23:45:11Z"));
    assert_eq!(systems[1].modes, [Mode::Scooter as i32, Mode::Moped as i32, Mode::Car as i32]);
    assert_eq!(systems[2].modes, [Mode::Bicycle as i32]);

    let vehicles = stack.vehicles(ListSharingVehiclesRequest::default()).await;
    let rentals: BTreeMap<&str, &RentalVehicle> = vehicles
        .iter()
        .map(|v| v.rental.as_ref().unwrap())
        .map(|r| (r.vehicle_id.as_deref().unwrap(), r))
        .collect();
    assert_eq!(rentals.keys().copied().collect::<Vec<_>>(), ["c1", "m1", "v1", "v2", "v3"]);
    let price = |id: &str| rentals[id].price.as_deref();
    assert_eq!(price("v1"), Some("0,50 € ogni 30 minuti"));
    assert_eq!(price("v2"), Some("0,50 € ogni 30 minuti"), "its own plan, not that of the type");
    assert_eq!(
        *rentals["v3"],
        RentalVehicle {
            system_id: "a-bikes".into(),
            system_name: "Verona".into(),
            mode: Mode::Scooter as i32,
            vehicle_id: Some("v3".into()),
            motorized: true,
            range_m: Some(12500),
            android_url: Some("https://example.org/a".into()),
            web_url: Some("https://example.org/w".into()),
            ..Default::default()
        }
    );
    assert_eq!(
        *rentals["m1"],
        RentalVehicle {
            system_id: "b-mopeds".into(),
            system_name: "Torino".into(),
            mode: Mode::Moped as i32,
            vehicle_id: Some("m1".into()),
            type_name: Some("Motorino".into()),
            motorized: true,
            range_m: Some(16000),
            price: Some("0,28 € al minuto".into()),
            ..Default::default()
        }
    );

    let stations = stack.stations(ListSharingStationsRequest::default()).await;
    assert_eq!(station_ids(&stations), ["s1", "s2", "s3", "x"]);
    let bicycles = |count| vec![VehicleCount { mode: Mode::Bicycle as i32, count }];
    assert_eq!(
        stations[0],
        SharingStation {
            system_id: "a-bikes".into(),
            station_id: "s1".into(),
            name: "Stazione".into(),
            lat: 45.06,
            lon: 11.06,
            vehicles: bicycles(5),
            free_docks: Some(4),
            is_renting: true,
            is_returning: true,
        }
    );
    assert_eq!((stations[1].vehicles.len(), stations[1].free_docks), (0, Some(6)));
    assert_eq!((stations[2].vehicles.len(), stations[2].is_renting), (0, false));
    assert_eq!((&stations[3].vehicles, stations[3].is_returning), (&bicycles(2), false));
    assert_eq!(stations[2].free_docks, None, "a virtual station has no docks");
    assert_eq!(stations[3].free_docks, None, "0 where no docks are declared");

    let reads = stack.operators.lock().unwrap().reads.clone();
    assert_eq!(reads["/a/vehicle_types.json"], 1, "its ttl is an hour");
    assert!(!reads.contains_key("/a/system_information.json"), "nothing in it is used");
}

#[tokio::test]
async fn lists_by_box_mode_system_and_page() {
    let stack = stack().await;
    let all = ListSharingVehiclesRequest::default;
    for page_size in [1, 2, 3, 5] {
        let vehicles = stack.vehicles(ListSharingVehiclesRequest { page_size, ..all() }).await;
        assert_eq!(ids(&vehicles), ["v1", "v2", "v3", "c1", "m1"], "pages of {page_size}");
        let of_system = ListSharingVehiclesRequest { page_size, system_id: "b-mopeds".into(), ..all() };
        assert_eq!(ids(&stack.vehicles(of_system).await), ["c1", "m1"]);
        let bbox = bbox(7.5, 45.0, 11.02, 45.1);
        let in_box = ListSharingVehiclesRequest { page_size, bbox, ..all() };
        assert_eq!(ids(&stack.vehicles(in_box).await), ["v1", "v2", "m1"], "bounds included");
        let modes = vec![Mode::Scooter as i32, Mode::Car as i32];
        let of_modes = ListSharingVehiclesRequest { page_size, modes, ..all() };
        assert_eq!(ids(&stack.vehicles(of_modes).await), ["v3", "c1"]);
    }

    let modes = vec![Mode::Scooter as i32];
    let scooters = ListSharingStationsRequest { modes, ..Default::default() };
    // s1 has none now; s3 does not say what it holds.
    assert_eq!(station_ids(&stack.stations(scooters).await), ["s1", "s3"]);
    let first = ListSharingStationsRequest { page_size: 2, ..Default::default() };
    let page = stack.client.clone().list_sharing_stations(first.clone()).await.unwrap().into_inner();
    assert_eq!(station_ids(&page.stations), ["s1", "s2"]);
    let next = ListSharingStationsRequest { page_token: page.next_page_token.clone(), ..first };
    assert_eq!(station_ids(&stack.stations(next).await), ["s3", "x"]);

    for (request, message) in [
        (ListSharingVehiclesRequest { bbox: bbox(12.0, 45.0, 11.0, 46.0), ..all() }, "bbox"),
        (ListSharingVehiclesRequest { system_id: "nope".into(), ..all() }, "unknown system_id"),
        (ListSharingVehiclesRequest { modes: vec![Mode::Bus as i32], ..all() }, "MODE_BUS"),
        (ListSharingVehiclesRequest { page_size: 5001, ..all() }, "page_size"),
        (ListSharingVehiclesRequest { page_token: "%".into(), ..all() }, "page_token"),
        (
            ListSharingVehiclesRequest {
                system_id: "b-mopeds".into(),
                page_token: page.next_page_token,
                ..all()
            },
            "another system_id",
        ),
    ] {
        let error = stack.client.clone().list_sharing_vehicles(request).await.unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
        assert!(error.message().contains(message), "{error}");
    }
}

#[tokio::test]
async fn a_system_that_goes_away_is_emptied_and_comes_back() {
    let stack = stack().await;
    let before = stack.systems().await;
    stack.operators.lock().unwrap().down = Some("/a/".into());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stack.systems().await[0].vehicle_count, 3, "the last state is kept for a while");

    let after = stack.until(|s| s[0].vehicle_count + s[0].station_count == 0).await;
    assert_eq!((&after[0].name, &after[0].bbox), (&before[0].name, &None));
    assert!(after[0].updated_at.is_some());
    assert_eq!(after[1].vehicle_count, 2, "the others stay");

    stack.operators.lock().unwrap().down = None;
    stack.until(|s| s[0].vehicle_count == 3 && s[0].station_count == 3).await;
}

/// What the planner reads.
#[tokio::test]
async fn the_snapshot_answers_by_radius_and_knows_zones_and_returns() {
    let stack = stack().await;
    let snapshot = stack.state.sharing().snapshot();
    let system = snapshot.system("a-bikes").unwrap();
    let near = |radius_m| {
        let area = Area::Circle { center: [11.02, 45.01], radius_m };
        let mut near: Vec<&str> =
            system.vehicles_in(area, Modes::ALL).map(|v| &*system.vehicles[v].id).collect();
        near.sort_unstable();
        near
    };
    // One hundredth of a degree of longitude is 786 m here.
    assert_eq!(near(780.0), ["v1"]);
    assert_eq!(near(790.0), ["v1", "v3"]);

    let type_idx = |id: &str| system.types.iter().position(|t| t.id == id).unwrap();
    let returns: Vec<ReturnRule> = system.vehicles.iter().map(|v| v.return_rule).collect();
    assert_eq!(returns, [ReturnRule::Anywhere, ReturnRule::Anywhere, ReturnRule::AnyStation]);
    let [s1, s2, s3] = &system.stations[..] else { panic!("{:?}", system.stations) };
    assert!(s1.vehicles.iter().all(|v| v.return_rule == ReturnRule::AnyStation));
    assert!(s1.takes_back(type_idx("kick")));
    assert!(s2.takes_back(type_idx("ebike")) && !s2.takes_back(type_idx("kick")), "docks for bikes");
    assert!(!s3.takes_back(type_idx("bike")), "it is closed");

    let free = RideRules { start: true, end: true, through: true };
    let zones = system.zones.as_ref().unwrap();
    let forbidden = RideRules { start: false, end: false, through: false };
    assert_eq!(zones.rules_at([11.005, 45.005], "kick"), forbidden);
    assert_eq!(zones.rules_at([11.005, 45.005], "bike"), free);
    assert_eq!(zones.rules_at([11.05, 45.05], "kick"), free);
    let outside = RideRules { end: false, ..free };
    assert_eq!(zones.rules_at([12.05, 45.05], "bike"), outside, "outside the area it serves");

    let zones = snapshot.system("b-mopeds").unwrap().zones.as_ref().unwrap();
    let global = RideRules { through: false, ..free };
    assert_eq!(zones.rules_at([7.2, 45.5], "m"), RideRules { end: false, ..free });
    assert_eq!(zones.rules_at([7.5, 45.5], "m"), global, "in the hole");
    assert_eq!(zones.rules_at([7.2, 45.5], "c"), global);

    // Later polls build new systems over the same zones.
    let later = loop {
        let later = stack.state.sharing().snapshot();
        if !Arc::ptr_eq(later.system("a-bikes").unwrap(), system) {
            break later;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let zones = |s: &tm_core::sharing::Snapshot| s.system("a-bikes").unwrap().zones.clone().unwrap();
    assert!(Arc::ptr_eq(&zones(&later), &zones(&snapshot)));
}

#[tokio::test]
async fn a_zone_starts_before_the_ttl_of_the_document_ends() {
    let stack = stack().await;
    let start = chrono::Utc::now().timestamp() + 3;
    let zones = json!({"last_updated": 1797983100, "ttl": 86400, "version": "2.3", "data": {
        "geofencing_zones": {"type": "FeatureCollection", "features": [{"type": "Feature",
            "geometry": {"type": "Polygon", "coordinates": [[[11.0, 45.0], [11.1, 45.0], [11.1, 45.1], [11.0, 45.0]]]},
            "properties": {"start": start, "rules": [{"ride_allowed": false, "ride_through_allowed": false}]}}]}}});
    stack.operators.lock().unwrap().documents.insert("/a/geofencing_zones.json".into(), zones);
    for active in [0, 1] {
        let count = || {
            let snapshot = stack.state.sharing().snapshot();
            snapshot.system("a-bikes").unwrap().zones.as_ref().unwrap().zones.len()
        };
        stack.until(|_| count() == active).await;
    }
    assert!(chrono::Utc::now().timestamp() >= start);
}
