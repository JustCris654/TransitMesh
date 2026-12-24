//! The places of `MobilityService` (`SearchStops`, `ListPlacesInBbox`,
//! `GetPlaces`) on a real socket, over three fake graphs.

mod common;

use std::future::IntoFuture;
use std::path::PathBuf;

use common::{boundaries_path, fixture_path};
use tm_contract::graph::{Pattern, Route, Stop};
use tm_core::mock_graph::{self, MockGraphData};
use tm_core::{Config, GraphSpec, Planner};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::{
    BoundingBox, GetPlacesRequest, LatLon, ListPlacesInBboxRequest, ListStopsRequest, Mode,
    SearchStopsRequest, StopPlace, StopRef,
};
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
    ("in3", "Bolzano Case I.N.A.", 19_000.0, 0.0, &["B1"]),
    ("vx", "Via Padova Incrocio Via Roma", 17_000.0, 0.0, &["B1", "B2"]),
    ("lg", "Padova L.go L. Romanin", 18_000.0, 0.0, &["B1"]),
];
const BOLZANO: &[Row] = &[
    // One station, as two railways call it.
    ("BZ", "BOLZANO", 7_000.0, 0.0, &["R1", "R2"]),
    ("BZC", "Bolzano Centrale", 7_000.0, 0.0, &["R3"]),
    ("bvc", "Bolzano Via Centrale", 7_100.0, 0.0, &["B1"]),
    ("BZO", "BOLZANO OSPEDALE", 9_000.0, 0.0, &["R3"]),
    // More than 10 km from the others, and in the same town.
    ("BZS", "BOLZANO SUD", 13_500.0, -9_000.0, &["R1", "R2"]),
    // Only its bus stop has the name of the town.
    ("PA", "PONTE ADIGE", 8_000.0, 0.0, &["R3"]),
    ("pa", "Bolzano Ponte Adige FS", 8_050.0, 0.0, &["B1"]),
    ("vpa", "Bolzano Via Ponte Adige", 8_100.0, 0.0, &["B1", "B2"]),
];

/// Places that every operator names in its own way.
const NAMES: &[Row] = &[
    // A metro station and its bus stop, and the stops of two others on one street.
    ("m", "LAMPUGNANO", 0.0, 0.0, &["R1"]),
    ("m1", "Lampugnano Metro M1", 350.0, 0.0, &["B1", "B2", "B3"]),
    ("me", "Lampugnano Via Meda", 700.0, 0.0, &["B1"]),
    ("f1", "FORIA - M1", 5_000.0, 0.0, &["B1"]),
    ("f2", "FORIA - M2", 5_350.0, 0.0, &["B1"]),
    ("s", "SANTA SOFIA", 2_000.0, 0.0, &["R1"]),
    ("s4", "s.sofia m4", 2_050.0, 0.0, &["B1"]),
    // An airport, a street with its name, and two terminals with a bus between them.
    ("a1", "Venice (Marco Polo Airport)", 10_000.0, 0.0, &["B1", "B2", "B3"]),
    ("a2", "TESSERA (AEROPORTO M. POLO)", 10_200.0, 0.0, &["B1", "B2"]),
    ("a3", "Aeroporto MARCO POLO", 10_050.0, 0.0, &["B1"]),
    ("a4", "Aeroporto MARCO POLO", 10_100.0, 0.0, &["B1"]),
    ("a5", "VENEZIA AEROPORTO", 10_450.0, 0.0, &["B1"]),
    ("a6", "Via Aeroporto 2", 10_020.0, 0.0, &["B1"]),
    ("t1", "Malpensa Aeroporto T1", 15_000.0, 0.0, &["R1"]),
    ("t2", "Malpensa Aeroporto T2", 17_600.0, 0.0, &["R1"]),
    // Two bus stations and a railway station, 200 m from each other.
    ("b1", "Brescia - North Bus Station", 20_000.0, 0.0, &["B1", "B2"]),
    ("b2", "Brescia Autostazione", 20_050.0, 0.0, &["B1"]),
    ("b3", "Terminal Via Togni", 20_200.0, 0.0, &["B1"]),
    ("b4", "BRESCIA", 20_000.0, 200.0, &["R1"]),
    // Stops with the name of the bus station, and a railway station next to one.
    ("c1", "Garda Autostazione", 25_000.0, 0.0, &["B1", "B2"]),
    ("c2", "Garda", 25_050.0, 0.0, &["B1"]),
    ("c3", "Garda", 25_060.0, 0.0, &["B1"]),
    ("c4", "Garda Via Roma", 25_050.0, 50.0, &["B1"]),
    ("d1", "NUORO", 30_000.0, 0.0, &["R1"]),
    ("d2", "Nuoro Centro Intermodale", 30_050.0, 0.0, &["B1", "B2"]),
    ("d3", "Autostazione", 30_060.0, 0.0, &["B1"]),
    // Both stops of a name stay together when one is too far from the hub.
    ("e1", "Carpi Terminal Peruzzi", 35_000.0, 0.0, &["B1", "B2", "B3"]),
    ("e2", "Carpi Autostazione", 35_100.0, 0.0, &["B1", "B2"]),
    ("e3", "Carpi Autostazione", 35_200.0, 0.0, &["B1"]),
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
            bicycles: Default::default(),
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

/// A core over the feeds with these ids, in this order.
async fn client(feeds: &[&str]) -> MobilityServiceClient<Channel> {
    client_with(feeds, None).await
}

async fn client_with(feeds: &[&str], boundaries: Option<PathBuf>) -> MobilityServiceClient<Channel> {
    let mut config = Config::single("127.0.0.1:0", "http://unused", fixture_path());
    config.boundaries_path = boundaries;
    config.graphs.clear();
    for &id in feeds {
        let rows = match id {
            "rail" => RAIL,
            "other-rail" => OTHER_RAIL,
            "bolzano" => BOLZANO,
            "names" => NAMES,
            _ => BUS,
        };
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

/// `name: stop ids`.
fn line(p: &StopPlace) -> String {
    let ids: Vec<&str> = p.stops.iter().map(|s| s.stop_id.as_str()).collect();
    format!("{}: {}", p.name, ids.join(" "))
}

#[tokio::test]
async fn finds_places_by_name() {
    let client = client(&["rail", "other-rail", "bus"]).await;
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
    let padova_stations = ["PADOVA: PD", "PADOVA S. LAZZARO: PDL"];
    let padova_stops = ["Via Padova Incrocio Via Roma: vx", "Padova L.go L. Romanin: lg"];
    let padova = [padova_stations, padova_stops].concat();
    for (query, expected) in [
        ("mestre staz", &["VENEZIA MESTRE: ME1 ME9 M c4"][..]),
        ("Venezia Santa Lucia", &[santa_lucia]),
        // Rail before the stop with this very name and more routes.
        ("s lucia", &[santa_lucia, "S. Lucia: sl1 sl2"]),
        ("LUCIA, SANTA", &[santa_lucia, "S. Lucia: sl1 sl2"]),
        ("lucia sa", &[santa_lucia, "S. Lucia: sl1 sl2"]),
        ("ferrovia", &[santa_lucia]),
        // Vicenza has more routes than Santa Lucia, but only its bus stop is
        // called Venezia.
        (
            "venezia",
            &[
                "VENEZIA MESTRE: ME1 ME9 M c4",
                santa_lucia,
                "Venezia Mestre Via Piave: pv",
                "VICENZA: VI vv",
            ],
        ),
        ("autostrada", &["Autostrada A1: a1 a2"]),
        ("padova", &padova),
        ("pad", &padova),
        ("stazione di padova f.s.", &padova_stations),
        ("piazzale universita", &["P.le Università: un"]),
        ("P.LE UNIVERSITA\u{300}", &["P.le Università: un"]),
        ("largo romanin padova", &["Padova L.go L. Romanin: lg"]),
        // The `l` of a half typed Lazzaro is no whole word.
        ("padova l", &["PADOVA S. LAZZARO: PDL", "Padova L.go L. Romanin: lg"]),
        ("via roma", &["Via Roma: vr3", "Via Roma: vr1 vr2", "Via Padova Incrocio Via Roma: vx"]),
        (
            "nazionale",
            &["Via Nazionale: vn1 vn2", "Via Nazionale: vn3 vn4"],
        ),
        ("ca nova", &["Cà\u{a0}Nova: ca1 ca2"]),
        // Initials are no platform code.
        ("case", &["Case I.N.A.: in1 in2", "Bolzano Case I.N.A.: in3"]),
        ("deposito", &[]),
        ("mestre roma", &[]),
        (" .", &[]),
        ("", &[]),
    ] {
        let found: Vec<String> = search(request(query)).await.iter().map(line).collect();
        assert_eq!(found, expected, "{query:?}");
    }

    // `near` decides between places alike, and before a station that is far
    // away. `limit` keeps the best.
    for (query, north_m, expected) in [
        ("via roma", 5_000.0, "Via Roma: vr1 vr2"),
        ("santa lucia", 30_000.0, "S. Lucia: sl1 sl2"),
    ] {
        let near = Some(at(north_m, 0.0));
        let nearest = SearchStopsRequest { near, limit: 1, ..request(query) };
        assert_eq!(line(&search(nearest).await[0]), expected);
    }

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

#[tokio::test]
async fn finds_places_by_town() {
    let client = client_with(&["rail", "bus", "bolzano"], Some(boundaries_path())).await;
    let search = |request: SearchStopsRequest| {
        let mut client = client.clone();
        async move {
            let places = client.search_stops(request).await.unwrap().into_inner().places;
            let town = |p: &StopPlace| p.locality.clone().unwrap_or_default();
            places.iter().map(|p| format!("{} ({})", line(p), town(p))).collect::<Vec<_>>()
        }
    };
    let via_roma = "Via Roma: vr1 vr2 (Padova)";
    let largo_romanin = "Padova L.go L. Romanin: lg ()";
    for (query, expected) in [
        // On both sides of a border.
        ("via roma", &["Via Roma: vr3 (Bolzano)", via_roma, "Via Padova Incrocio Via Roma: vx ()"][..]),
        // First a place of the town, then all that has the name, then the rest
        // of the town. The university is in an enclave.
        (
            "padova",
            &[
                "P.le Università: un (Padova)",
                "PADOVA: PD ()",
                "PADOVA S. LAZZARO: PDL ()",
                "Via Padova Incrocio Via Roma: vx ()",
                largo_romanin,
                via_roma,
            ],
        ),
        // The whole name and the town, before a longer name that holds it all.
        ("via roma padova", &[via_roma, "Via Padova Incrocio Via Roma: vx ()"]),
        ("padova rom", &["Via Padova Incrocio Via Roma: vx ()", largo_romanin, via_roma]),
        // The town in the name counts more than a word that happens to be whole.
        ("padova roma", &["Via Padova Incrocio Via Roma: vx ()", largo_romanin, via_roma]),
        // A name that has the town, before the same name in the town.
        (
            "Bolzano case I.N.A.",
            &["Bolzano Case I.N.A.: in3 ()", "Case I.N.A.: in1 in2 (Bolzano)"],
        ),
        ("roma bozen", &["Via Roma: vr3 (Bolzano)"]),
        (
            "bolzano centrale",
            &["BOLZANO: BZ BZC (Bolzano)", "Bolzano Via Centrale: bvc (Bolzano)"],
        ),
        (
            "ponte adige bolzano",
            &["PONTE ADIGE: PA pa (Bolzano)", "Bolzano Via Ponte Adige: vpa (Bolzano)"],
        ),
        // In a municipality that the extract cuts, in a province, and abroad.
        ("autostrada", &["Autostrada A1: a1 a2 ()"]),
        ("santa lucia", &["VENEZIA S.LUCIA: SL fe ()", "S. Lucia: sl1 sl2 ()"]),
        ("cut", &[]),
        ("abroad", &[]),
        ("province", &[]),
    ] {
        assert_eq!(search(request(query)).await, expected, "{query:?}");
    }

    // The place of the town is there although others have the name, but for
    // somebody next to a station of that name the station comes first.
    let one = SearchStopsRequest { limit: 1, ..request("padova") };
    assert_eq!(search(one.clone()).await, ["P.le Università: un (Padova)"]);
    let at_station = SearchStopsRequest { near: Some(at(0.0, -20_000.0)), ..one };
    assert_eq!(search(at_station).await, ["PADOVA: PD ()"]);
    // All stations of the town, not only those near the first.
    let stations = SearchStopsRequest { limit: 3, ..request("bolzano") };
    let expected = ["BOLZANO: BZ BZC", "BOLZANO SUD: BZS", "BOLZANO OSPEDALE: BZO"]
        .map(|place| format!("{place} (Bolzano)"));
    assert_eq!(search(stations.clone()).await, expected);
    // The same from another town, although the last is nearer than the second.
    let from_afar = SearchStopsRequest { near: Some(at(9_000.0, 20_000.0)), ..stations };
    assert_eq!(search(from_afar).await, expected);

    // Without the file there are no towns, and everything else is there.
    let missing = Some(PathBuf::from("no-such-file.osm.pbf"));
    let mut client = client_with(&["bus"], missing).await;
    let found = client.search_stops(request("via roma")).await.unwrap().into_inner();
    assert_eq!((found.places.len(), &found.places[0].locality), (3, &None));
}

#[tokio::test]
async fn joins_what_operators_name_differently() {
    let bbox = BoundingBox { min_lon: 12.0, min_lat: 45.0, max_lon: 13.0, max_lat: 46.0 };
    let all = ListPlacesInBboxRequest { bbox: Some(bbox), ..Default::default() };
    let found = client(&["names"]).await.list_places_in_bbox(all).await.unwrap().into_inner();
    let mut lines: Vec<String> = found.places.iter().map(line).collect();
    lines.sort();
    assert_eq!(
        lines,
        [
            "Aeroporto MARCO POLO: a1 a2 a3 a4 a5",
            "BRESCIA: b4",
            "Brescia Autostazione: b1 b2",
            "Carpi Autostazione: e1 e2 e3",
            "FORIA - M1: f1",
            "FORIA - M2: f2",
            "Garda Via Roma: c4",
            "Garda: c1 c2 c3",
            "LAMPUGNANO: m m1",
            "Lampugnano Via Meda: me",
            "Malpensa Aeroporto T1: t1",
            "Malpensa Aeroporto T2: t2",
            "NUORO: d1 d2 d3",
            "SANTA SOFIA: s s4",
            "Terminal Via Togni: b3",
            "Via Aeroporto 2: a6",
        ]
    );

    let mut client = client(&["rail", "names"]).await;
    for (query, near, first) in [
        // The larger station is only called `Metro`.
        ("me", None, "VENEZIA MESTRE: ME1 ME9"),
        ("lampugnano me", None, "LAMPUGNANO: m m1"),
        // Not all stops of the place say so, and its name neither.
        ("terminal", Some(at(35_000.0, 0.0)), "Carpi Autostazione: e1 e2 e3"),
    ] {
        let search = SearchStopsRequest { near, ..request(query) };
        let found = client.search_stops(search).await.unwrap().into_inner().places;
        assert_eq!(line(&found[0]), first, "{query:?}");
    }
}

#[tokio::test]
async fn finds_places_by_area_and_by_stop() {
    let everywhere = BoundingBox {
        min_lon: 11.0,
        min_lat: 45.0,
        max_lon: 13.0,
        max_lat: 46.0,
    };
    let list = |bbox, page_size, page_token: &str| ListPlacesInBboxRequest {
        bbox: Some(bbox),
        page_size,
        page_token: page_token.into(),
    };
    // The numbers of the stops, and so of the places, differ between the two.
    let mut cores = [
        client(&["rail", "other-rail", "bus"]).await,
        client(&["bus", "other-rail", "rail"]).await,
    ];
    let all = cores[0].list_places_in_bbox(list(everywhere, 1000, "")).await;
    let all = all.unwrap().into_inner();
    assert_eq!(all.next_page_token, "");
    let all = all.places;
    let ranks: Vec<String> = all.iter().take(8).map(|p| format!("{} {}", p.route_count, line(p))).collect();
    assert_eq!(
        ranks,
        [
            "5 VENEZIA MESTRE: ME1 ME9 M c4",
            "5 VICENZA: VI vv",
            "3 VENEZIA S.LUCIA: SL fe",
            "2 PADOVA: PD",
            "1 PADOVA S. LAZZARO: PDL",
            "3 S. Lucia: sl1 sl2",
            "2 Venezia Mestre Via Piave: pv",
            "2 Via Nazionale: vn1 vn2",
        ],
        "rail first, then the number of routes"
    );
    let (mut paged, mut token) = (Vec::new(), String::new());
    for n in 0.. {
        let page = cores[n % 2].list_places_in_bbox(list(everywhere, 3, &token)).await;
        let page = page.unwrap().into_inner();
        paged.extend(page.places);
        token = page.next_page_token;
        if token.is_empty() {
            break;
        }
        assert_eq!(paged.len(), 3 * (n + 1), "only the last page is short");
    }
    assert_eq!(paged, all, "each place once, whichever generation answers");

    // The place of the token, Vicenza, is not in this core, and nothing has rail.
    let second = cores[0].list_places_in_bbox(list(everywhere, 2, "")).await.unwrap();
    let token = second.into_inner().next_page_token;
    let mut buses = client(&["bus"]).await;
    let rest = buses.list_places_in_bbox(list(everywhere, 1, &token)).await.unwrap();
    assert_eq!(line(&rest.into_inner().places[0]), "S. Lucia: sl1 sl2");

    // The position of the place counts, bounds included: `vr2` is outside.
    let LatLon { lat, lon } = at(5_000.0, 0.0);
    let point = BoundingBox {
        min_lon: lon,
        min_lat: lat,
        max_lon: lon,
        max_lat: lat,
    };
    let found = cores[0].list_places_in_bbox(list(point, 0, "")).await.unwrap().into_inner();
    assert_eq!(found.places.iter().map(line).collect::<Vec<_>>(), ["Via Roma: vr1 vr2"]);

    let stop = |(feed_id, stop_id): (&str, &str)| StopRef {
        feed_id: feed_id.into(),
        stop_id: stop_id.into(),
    };
    let places = |stops: Vec<StopRef>| GetPlacesRequest { stops };
    let wanted = [
        ("bus", "sl2"),
        ("rail", "ME9"),
        ("bus", "nope"),
        ("bus", "c4"),
        // No trip uses it.
        ("bus", "depot"),
        ("nope", "sl2"),
        ("other-rail", "M"),
    ];
    let found = cores[0].get_places(places(wanted.map(stop).into())).await;
    let mut expected = vec![StopPlace::default(); wanted.len()];
    expected[0] = all[5].clone();
    for mestre in [1, 3, 6] {
        expected[mestre] = all[0].clone();
    }
    assert_eq!(found.unwrap().into_inner().places, expected);
    // The main stop comes first whatever its number.
    let found = cores[1].get_places(places(vec![stop(("bus", "c4"))])).await;
    assert_eq!(line(&found.unwrap().into_inner().places[0]), "VENEZIA MESTRE: ME1 c4 M ME9");

    let core = &mut cores[0];
    let stops = core.list_stops(ListStopsRequest { page_size: 1, ..Default::default() }).await;
    let other_token = stops.unwrap().into_inner().next_page_token;
    let no_box = ListPlacesInBboxRequest::default();
    for bad in [list(everywhere, 1001, ""), list(everywhere, 0, &other_token), no_box] {
        let error = core.list_places_in_bbox(bad.clone()).await.unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument, "{bad:?}");
    }
    for bad in [vec![], vec![stop(("bus", "sl2")); 201], vec![stop(("bus", ""))]] {
        let error = core.get_places(places(bad)).await.unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }
}
