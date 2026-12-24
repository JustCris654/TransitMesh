//! The parking places of `fixtures/parking.osm.pbf` and the stops near them.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{config, fixture_path, parking_path, post_json, send, spawn, town_path};
use tm_contract::graph::Stop;
use tm_contract::plan::{Parking, ParkingKind, Place};
use tm_contract::Mode;
use tm_core::mock_graph;
use tm_core::parking::{ParkingPlaces, Parkings, Spots};
use tm_core::plan::stop_place;
use tm_core::planner::load_street_graph;
use tm_core::stops::{LinkParams, LinkedStops};
use tm_core::{app, start, Planner, RegisterToken};

fn places() -> ParkingPlaces {
    ParkingPlaces::load(Some(&parking_path()))
}

#[test]
fn reads_the_places_that_everybody_can_use_for_a_day() {
    let places = places();
    let place = |id: &str| places.find(id).unwrap_or_else(|| panic!("{id} is there")).place();
    let parking = |id: &str, kind| Parking {
        parking_id: Some(id.into()),
        kind,
        covered: None,
        supervised: None,
        fee: None,
        capacity: None,
        opening_hours: None,
    };
    let at = |name: &str, lat, lon, parking| Place {
        name: name.into(),
        lat,
        lon,
        stop_id: None,
        feed_id: None,
        station_id: None,
        parking: Some(parking),
    };

    let known = Parking {
        covered: Some(true),
        supervised: Some(true),
        fee: Some(true),
        capacity: Some(120),
        opening_hours: Some("Mo-Sa 06:00-23:00".into()),
        ..parking("node/1", ParkingKind::BicycleParking)
    };
    assert_eq!(place("node/1"), at("Velostazione", 45.4901, 12.243, known));
    // What the map does not say, or says in words, is not a no.
    let unknown = parking("node/2", ParkingKind::BicycleParking);
    assert_eq!(place("node/2"), at("", 45.4901, 12.243, unknown));
    let shed = Parking {
        covered: Some(true),
        supervised: Some(false),
        ..parking("node/3", ParkingKind::BicycleParking)
    };
    assert_eq!(place("node/3"), at("", 45.4901, 12.243, shed));
    let car_park = Parking {
        covered: Some(false),
        fee: Some(false),
        ..parking("node/4", ParkingKind::CarPark)
    };
    assert_eq!(place("node/4"), at("", 45.4901, 12.243, car_park));
    // The middle of an area, also of one made of several ways.
    let park_and_ride =
        Parking { capacity: Some(300), ..parking("way/1", ParkingKind::ParkAndRide) };
    assert_eq!(place("way/1"), at("Parcheggio scambiatore", 45.4903, 12.243, park_and_ride));
    let ring = parking("relation/1", ParkingKind::CarPark);
    assert_eq!(place("relation/1"), at("", 45.4903, 12.2432, ring));

    let left_out = |id: &String| places.find(id).is_none();
    assert!((31..=38).map(|n| format!("node/{n}")).all(|id| left_out(&id)));
    assert!(left_out(&"way/2".into()) && left_out(&"node/99".into()));
}

/// Stops along the street of the places, with the metres to the east of them.
const STOPS: [(&str, f64, Mode); 6] = [
    ("bus", 150.0, Mode::Bus),
    ("train", 250.0, Mode::Rail),
    ("tram", 400.0, Mode::Tram),
    ("far train", 650.0, Mode::Rail),
    ("ferry", 1500.0, Mode::Ferry),
    ("far bus", 2500.0, Mode::Bus),
];

/// `place: stops near it`, where a place is its id or, without one, its stop.
fn lines(spots: &Spots, stops: &LinkedStops) -> Vec<String> {
    let line = |(i, spot): (usize, &tm_core::parking::Spot)| {
        let place = spot.place(|stop| stop_place(stops.stop(stop), "feed"));
        let snap = spots.riding.snap(i as u32).expect("the street is near");
        assert_eq!(snap.query, [place.lon, place.lat], "same index for the ride");
        let parking = place.parking.expect("a parking place");
        assert_eq!(parking.kind == ParkingKind::NoneKnown, parking.parking_id.is_none());
        let id = parking.parking_id.or(place.stop_id).unwrap();
        let near: Vec<&str> =
            spot.stops.iter().map(|w| stops.stop(w.stop).stop_id.as_str()).collect();
        format!("{id} {} s: {}", spot.leave_ms / 1000, near.join(", "))
    };
    spots.spots.iter().enumerate().map(line).collect()
}

/// The places linked to [`STOPS`]: for a bicycle, a kick scooter and a car.
fn linked(places: &ParkingPlaces) -> [Vec<String>; 3] {
    linked_with(places, STOPS.map(|(_, _, mode)| mode), &[])
}

/// With these modes in place of those of [`STOPS`], and some of them one station.
fn linked_with(places: &ParkingPlaces, modes: [Mode; 6], station: &[u32]) -> [Vec<String>; 3] {
    let street = load_street_graph(&town_path()).unwrap();
    let stop = |(id, east_m, _): (&str, f64, Mode)| Stop {
        stop_id: id.into(),
        name: id.into(),
        lat: 45.49,
        lon: 12.243 + east_m / 77_950.0,
        code: None,
        parent_station: None,
    };
    let params = LinkParams {
        stop_snap_radius_m: 500.0,
        max_transfer_m: 1000.0,
        max_cross_transfer_m: 1000.0,
        walk_speed_mps: 1.3,
    };
    let stops = LinkedStops::link_graphs(&street, vec![STOPS.map(stop).into()], params);
    let modes = modes.map(|mode| vec![(mode, 0)]);
    let station_of = |stop| station.contains(&stop).then_some(station[0]);
    let parkings = Parkings::link(&street, &stops, &modes, station_of, places, 1.3);
    [Mode::Bicycle, Mode::Scooter, Mode::Car].map(|mode| lines(parkings.of(mode), &stops))
}

#[test]
fn links_each_kind_of_place_to_the_stops_within_its_walk() {
    let [bicycle, scooter, car] = linked(&places());
    let stations = ["far train 120 s: far train", "ferry 120 s: ferry"];
    let expected = [
        "node/1 60 s: bus",
        "node/2 60 s: bus",
        "node/3 60 s: bus",
        // The nearest place is more than 200 m away.
        "train 120 s: train, bus, tram",
        stations[0],
        stations[1],
    ];
    assert_eq!(bicycle, expected);
    assert_eq!(scooter, expected);
    // A car park only for trains, a park and ride for every stop.
    assert_eq!(
        car,
        ["node/4 180 s: train", "relation/1 180 s: train", "way/1 180 s: bus, train, tram"]
    );
}

/// Each feed has its own point for a station, and only one of them is near the place.
#[test]
fn a_place_near_one_point_of_a_station_is_for_all_of_them() {
    let modes = [Mode::Rail, Mode::Rail, Mode::Tram, Mode::Rail, Mode::Ferry, Mode::Bus];
    let [bicycle, ..] = linked_with(&places(), modes, &[0, 1, 3]);
    let expected = [
        "node/1 60 s: bus, train",
        "node/2 60 s: bus, train",
        "node/3 60 s: bus, train",
        // More than 500 m away.
        "far train 120 s: far train",
        "ferry 120 s: ferry",
    ];
    assert_eq!(bicycle, expected);
}

#[test]
fn without_a_file_bicycles_are_left_at_stations_only() {
    for path in [None, Some(Path::new("missing.osm.pbf"))] {
        let [bicycle, _, car] = linked(&ParkingPlaces::load(path));
        let stations = [
            "train 120 s: train, bus, tram",
            "far train 120 s: far train",
            "ferry 120 s: ferry",
        ];
        assert_eq!(bicycle, stations);
        assert!(car.is_empty());
    }
}

/// The places are read once, but the stops near them are those of the graphs
/// that the core has now.
#[tokio::test]
async fn a_new_graph_brings_places_to_its_stops() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let (bus, rail) = (spawn(bus).await, spawn(rail).await);
    let mut config = config(&[("bus-a", bus.url())], fixture_path());
    config.parking_path = Some(parking_path());
    config.register_token = RegisterToken::new("s3cret");
    let (state, _worker) = start(config);
    let router = app(state.clone());

    let car_places = |planner: &Planner| -> Vec<String> {
        let spots = &planner.parkings.of(Mode::Car).spots;
        let places = spots.iter().map(|spot| spot.place(|_| unreachable!("no car at a stop")));
        places.map(|place| place.parking.unwrap().parking_id.unwrap()).collect()
    };
    let wait_for_graphs = |n: usize| {
        let state = state.clone();
        async move {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                match state.current_planner() {
                    Some(planner) if planner.graphs.len() == n => return planner,
                    _ => assert!(Instant::now() < deadline, "no planner with {n} graphs"),
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    assert_eq!(car_places(&*wait_for_graphs(1).await), ["way/1"]);

    let body = serde_json::json!({
        "feed_id": "rail-b", "url": rail.url(), "feed_version": "mock00000000",
    });
    let mut request = post_json("/admin/graphs", &body.to_string());
    request.headers_mut().insert("authorization", "Bearer s3cret".parse().unwrap());
    assert_eq!(send(&router, request).await.0, 202);
    let planner = wait_for_graphs(2).await;
    assert_eq!(car_places(&planner), ["node/4", "relation/1", "way/1"]);
    assert!(planner.parking_places.find("node/1").is_some());
}
