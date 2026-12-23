//! `MobilityService.SearchStops` on a real socket, over three fake graphs.

mod common;

use std::future::IntoFuture;

use common::fixture_path;
use tm_contract::graph::{Pattern, Route, Stop};
use tm_core::mock_graph::{self, MockGraphData};
use tm_core::{Config, GraphSpec, Planner};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::{LatLon, Mode, SearchStopsRequest, StopPlace};
use tonic::transport::{Channel, Endpoint};
use tonic::Code;

/// `(stop_id, name, metres to the north, metres to the east, routes)`.
type Row = (
    &'static str,
    &'static str,
    f64,
    f64,
    &'static [&'static str],
);

const RAIL: &[Row] = &[
    ("ME1", "VENEZIA MESTRE", 0.0, 0.0, &["R1", "R2", "R3"]),
    // Too far for its name: the station holds it.
    ("ME9", "Binario 9", 0.0, 600.0, &["R1"]),
    ("SL", "VENEZIA S.LUCIA", 0.0, 8_000.0, &["R1", "R2"]),
    ("PD", "PADOVA", 0.0, -20_000.0, &["R1", "R2"]),
    ("PDL", "PADOVA S. LAZZARO", 0.0, -18_000.0, &["R3"]),
    ("VI", "VICENZA", 0.0, -30_000.0, &["R1", "R2", "R3"]),
];
const OTHER_RAIL: &[Row] = &[(
    "M",
    "Mestre, Stazione di Venezia Mestre",
    60.0,
    0.0,
    &["R9"],
)];
const BUS: &[Row] = &[
    ("c4", "Stazione MESTRE FS C4", 100.0, 50.0, &["B1"]),
    ("pv", "Venezia Mestre Via Piave", 80.0, -80.0, &["B1", "B2"]),
    ("depot", "Mestre Deposito", 900.0, 0.0, &[]),
    (
        "vv",
        "VICENZA FS VIALE VENEZIA",
        50.0,
        -30_000.0,
        &["B1", "B2"],
    ),
    ("fe", "Ferrovia \"A\"", 80.0, 8_000.0, &["F1"]),
    ("sl1", "S. Lucia", 30_000.0, 0.0, &["B1", "B2", "B3"]),
    ("sl2", "Santa Lucia", 30_030.0, 0.0, &["B1", "B2", "B3"]),
    // Two towns, and two sides of the road in the first.
    ("vr1", "Via Roma", 5_000.0, 0.0, &["B1"]),
    ("vr2", "VIA ROMA", 5_020.0, 0.0, &["B1"]),
    ("vr3", "Via Roma", 6_000.0, 0.0, &["B1", "B2"]),
    // One name along a road.
    ("vn1", "Via Nazionale", 10_000.0, 0.0, &["B1", "B2"]),
    ("vn2", "Via Nazionale", 10_250.0, 0.0, &["B1"]),
    ("vn3", "Via Nazionale", 10_500.0, 0.0, &["B1", "B2"]),
    ("vn4", "Via Nazionale", 10_750.0, 0.0, &["B1"]),
    ("un", "P.le Università", 12_000.0, 0.0, &["B1"]),
    ("ca1", "Cà\u{a0}Nova", 13_000.0, 0.0, &["B1"]),
    ("ca2", "Cà\u{a0}Nova", 13_015.0, 0.0, &["B1"]),
    ("a1", "Autostrada A1", 15_000.0, 0.0, &["B1"]),
    ("a2", "Autostrada A1", 15_020.0, 0.0, &["B1"]),
    ("in1", "Case I.N.A.", 14_000.0, 0.0, &["B1"]),
    ("in2", "Case I.N.A.", 14_020.0, 0.0, &["B1"]),
];

fn at(north_m: f64, east_m: f64) -> LatLon {
    LatLon {
        lat: 45.49 + north_m / 111_195.0,
        lon: 12.24 + east_m / 77_950.0,
    }
}

fn feed(id: &str, rows: &[Row]) -> MockGraphData {
    let stop = |&(stop_id, name, north, east, _): &Row| Stop {
        stop_id: stop_id.into(),
        name: name.into(),
        lat: at(north, east).lat,
        lon: at(north, east).lon,
        code: None,
        parent_station: stop_id.starts_with("ME").then(|| "MESTRE".into()),
    };
    let mut data = mock_graph::data_with_stops(rows.iter().map(stop).collect()).with_feed_id(id);
    let mut routes: Vec<&str> = rows.iter().flat_map(|r| r.4).copied().collect();
    routes.sort();
    routes.dedup();
    for route_id in routes {
        let route_type = match &route_id[..1] {
            "R" => 2,
            "F" => 4,
            _ => 3,
        };
        data.routes.push(Route {
            route_id: route_id.into(),
            agency_id: None,
            agency_name: None,
            short_name: None,
            long_name: None,
            route_type,
            mode: tm_contract::Mode::from_gtfs_route_type(route_type),
            color: None,
            text_color: None,
        });
        let calls = rows.iter().filter(|r| r.4.contains(&route_id));
        data.patterns.push(Pattern {
            pattern_id: format!("{route_id}:0"),
            route_id: route_id.into(),
            direction_id: None,
            stop_ids: calls.map(|r| r.0.into()).collect(),
            no_pickup: vec![],
            no_drop_off: vec![],
            trips: vec![],
        });
    }
    data.with_derived_feed_fields()
}

async fn client() -> MobilityServiceClient<Channel> {
    let mut config = Config::single("127.0.0.1:0", "http://unused", fixture_path());
    config.graphs.clear();
    for (id, rows) in [("rail", RAIL), ("other-rail", OTHER_RAIL), ("bus", BUS)] {
        let graph = mock_graph::spawn(feed(id, rows), "127.0.0.1:0")
            .await
            .unwrap();
        config
            .graphs
            .push(GraphSpec::required(Some(id), &graph.url()));
        // The graph stops when its handle is dropped.
        std::mem::forget(graph);
    }
    // The stops are far from the small street grid of the fixture.
    config.params.stop_snap_radius_m = 50_000.0;
    let planner = Planner::load(&config).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let core = tm_core::app(tm_core::AppState::ready(planner));
    tokio::spawn(axum::serve(listener, core).into_future());
    let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
    MobilityServiceClient::new(channel)
}

fn request(query: &str) -> SearchStopsRequest {
    SearchStopsRequest {
        query: query.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn finds_places_by_name() {
    let client = client().await;
    let search = |request: SearchStopsRequest| {
        let mut client = client.clone();
        async move {
            client
                .search_stops(request)
                .await
                .unwrap()
                .into_inner()
                .places
        }
    };
    // `name: stop ids`.
    let line = |p: &StopPlace| {
        let ids: Vec<&str> = p.stops.iter().map(|s| s.stop_id.as_str()).collect();
        format!("{}: {}", p.name, ids.join(" "))
    };

    // One station from three feeds. The street next to it, whose name holds
    // the whole name of the station, is another place.
    let mestre = search(request("venezia mestre")).await;
    let lines: Vec<String> = mestre.iter().map(line).collect();
    assert_eq!(
        lines,
        [
            "VENEZIA MESTRE: ME1 ME9 M c4",
            "Venezia Mestre Via Piave: pv"
        ]
    );
    assert_eq!(mestre[0].position, Some(at(0.0, 0.0)));
    assert_eq!(mestre[0].modes, [Mode::Bus as i32, Mode::Rail as i32]);
    let feeds: Vec<&str> = mestre[0].stops.iter().map(|s| s.feed_id.as_str()).collect();
    assert_eq!(feeds, ["rail", "rail", "other-rail", "bus"]);

    let santa_lucia = "VENEZIA S.LUCIA: SL fe";
    let padova = ["PADOVA: PD", "PADOVA S. LAZZARO: PDL"];
    for (query, expected) in [
        ("mestre staz", &["VENEZIA MESTRE: ME1 ME9 M c4"][..]),
        ("Venezia Santa Lucia", &[santa_lucia]),
        // Rail before the stop with this very name and more routes.
        ("s lucia", &[santa_lucia, "S. Lucia: sl1 sl2"]),
        ("LUCIA, SANTA", &[santa_lucia, "S. Lucia: sl1 sl2"]),
        ("ferrovia", &[santa_lucia]),
        // Vicenza has more routes than Santa Lucia, but only its bus stop is
        // called Venezia.
        (
            "venezia",
            &[
                "VENEZIA MESTRE: ME1 ME9 M c4",
                santa_lucia,
                "VICENZA: VI vv",
                "Venezia Mestre Via Piave: pv",
            ],
        ),
        ("autostrada", &["Autostrada A1: a1 a2"]),
        ("padova", &padova),
        ("pad", &padova),
        ("stazione di padova f.s.", &padova),
        ("piazzale universita", &["P.le Università: un"]),
        ("P.LE UNIVERSITA\u{300}", &["P.le Università: un"]),
        ("via roma", &["Via Roma: vr3", "Via Roma: vr1 vr2"]),
        (
            "nazionale",
            &["Via Nazionale: vn1 vn2", "Via Nazionale: vn3 vn4"],
        ),
        ("ca nova", &["Cà\u{a0}Nova: ca1 ca2"]),
        // Initials are no platform code.
        ("case", &["Case I.N.A.: in1 in2"]),
        ("deposito", &[]),
        ("mestre roma", &[]),
        (" .", &[]),
        ("", &[]),
    ] {
        let found: Vec<String> = search(request(query)).await.iter().map(line).collect();
        assert_eq!(found, expected, "{query:?}");
    }

    // `near` decides between places alike, and `limit` keeps the best.
    let nearest = SearchStopsRequest {
        near: Some(at(5_000.0, 0.0)),
        limit: 1,
        ..request("via roma")
    };
    assert_eq!(line(&search(nearest).await[0]), "Via Roma: vr1 vr2");

    for bad in [
        SearchStopsRequest {
            limit: 51,
            ..request("a")
        },
        SearchStopsRequest {
            limit: -1,
            ..request("a")
        },
        SearchStopsRequest {
            near: Some(LatLon {
                lat: f64::NAN,
                lon: 0.0,
            }),
            ..request("a")
        },
        request(&"a".repeat(201)),
    ] {
        let error = client.clone().search_stops(bad.clone()).await.unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument, "{bad:?}");
    }
}
