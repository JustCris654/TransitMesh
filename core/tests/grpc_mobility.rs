//! `MobilityService` on a real socket, over real graph services that load small
//! feeds written by the test.

mod common;

use std::future::{Future, IntoFuture};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::IntoResponse;
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use common::fixture_path;
use tm_core::{Config, GraphSpec, Planner};
use tm_proto::v1::mobility_service_client::MobilityServiceClient;
use tm_proto::v1::*;
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Status};

type Client = MobilityServiceClient<Channel>;

const DAY: &str = "2026-12-16";
/// Id of a stop, a route and a trip of `a-bus`.
const ODD: &str = "a/b ?&#%+è";

/// Rows of `trips.txt` (`route,service,trip,headsign,short name,direction`)
/// with the stop times of each trip.
type Trips<'a> = &'a [(&'a str, &'a [(&'a str, &'a str)])];

/// Stops `(id, lat, lon)` and routes; services `ALL` (every day) and `NEVER`.
fn load_feed(id: &str, stops: &[(&str, f64, f64)], routes: &[&str], trips: Trips) -> tm_graph::Feed {
    static LOADED: AtomicU32 = AtomicU32::new(0);
    let n = LOADED.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("tm-core-mobility-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |file: &str, header: &str, rows: Vec<String>| {
        std::fs::write(dir.join(file), format!("{header}\n{}\n", rows.join("\n"))).unwrap();
    };
    write(
        "agency.txt",
        "agency_id,agency_name,agency_url,agency_timezone",
        vec![format!("1,{id} S.p.A.,https://example.org,Europe/Rome")],
    );
    write(
        "calendar.txt",
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date",
        vec![
            "ALL,1,1,1,1,1,1,1,20260101,20271231".into(),
            "NEVER,0,0,0,0,0,0,0,20260101,20271231".into(),
        ],
    );
    write(
        "stops.txt",
        "stop_id,stop_name,stop_lat,stop_lon",
        stops.iter().map(|(s, lat, lon)| format!("{s},Stop {s},{lat},{lon}")).collect(),
    );
    write(
        "routes.txt",
        "route_id,route_short_name,route_type",
        routes.iter().map(|r| format!("{r},{r},3")).collect(),
    );
    write(
        "trips.txt",
        "route_id,service_id,trip_id,trip_headsign,trip_short_name,direction_id",
        trips.iter().map(|(row, _)| row.to_string()).collect(),
    );
    let times = trips.iter().flat_map(|(row, calls)| {
        let trip = row.split(',').nth(2).unwrap();
        let call = move |(i, (stop, time)): (usize, &(&str, &str))| {
            format!("{trip},{time},{time},{stop},{i}")
        };
        calls.iter().enumerate().map(call)
    });
    write(
        "stop_times.txt",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence",
        times.collect(),
    );
    let feed = tm_graph::Feed::load(&dir, tm_graph::FeedMeta::actv(id));
    std::fs::remove_dir_all(&dir).unwrap();
    feed.unwrap()
}

async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    url
}

struct Stack {
    /// Clients of two cores over the same graphs, configured in opposite order.
    clients: [Client; 2],
    /// While set, graph `z-rail` answers 503.
    rail_is_down: Arc<AtomicBool>,
}

async fn stack() -> Stack {
    let bus = load_feed(
        "a-bus",
        &[("S1", 45.0, 12.0), ("S2", 45.1, 12.1), (ODD, 45.2, 12.2), ("S0", 45.3, 12.3)],
        &["R2", ODD, "R1"],
        &[
            ("R1,ALL,T5,Two,,0", &[("S1", "08:00:00"), ("S2", "08:10:00")]),
            ("R1,ALL,T4,Two,,0", &[("S1", "08:00:00"), ("S2", "08:12:00")]),
            ("R1,ALL,T9,Two,,0", &[("S1", "00:30:00"), ("S2", "00:40:00")]),
            ("R1,ALL,T1,Two,,0", &[("S1", "25:10:00"), ("S2", "25:20:00")]),
            ("R1,ALL,T2,One,,1", &[("S2", "07:00:00"), ("S1", "07:10:00")]),
            ("R1,NEVER,T3,Two,,0", &[("S1", "09:00:00"), ("S2", "09:10:00")]),
            (&format!("{ODD},ALL,{ODD},,,"), &[(ODD, "10:00:00"), ("S1", "10:05:00")]),
        ],
    );
    let idle = load_feed(
        "m-idle",
        &[("S1", 46.0, 13.0), ("S2", 46.1, 13.1)],
        &["R1"],
        &[
            ("R1,NEVER,N1,,,", &[("S1", "08:00:00"), ("S2", "08:10:00")]),
            // A feed without any service does not load.
            ("R1,ALL,N2,,,", &[("S1", "08:00:00"), ("S2", "08:10:00")]),
        ],
    );
    let rail = load_feed(
        "z-rail",
        &[("S1", 45.05, 12.05), ("S2", 47.0, 13.0)],
        &["R1"],
        &[
            ("R1,ALL,T1,,9001,", &[("S1", "06:00:00"), ("S2", "07:00:00")]),
            ("R1,ALL,T2,,9002,", &[("S1", "05:00:00"), ("S2", "06:00:00")]),
        ],
    );
    let rail_is_down = Arc::new(AtomicBool::new(false));
    let down = rail_is_down.clone();
    let rail = tm_graph::app(tm_graph::AppState::ready(rail)).layer(axum::middleware::from_fn(
        move |request, next: axum::middleware::Next| {
            let is_down = down.load(Ordering::SeqCst);
            async move {
                match is_down {
                    true => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                    false => next.run(request).await,
                }
            }
        },
    ));
    let graph = |feed| tm_graph::app(tm_graph::AppState::ready(feed));
    let mut graphs = vec![
        GraphSpec::required(Some("z-rail"), &serve(rail).await),
        GraphSpec::required(Some("a-bus"), &serve(graph(bus)).await),
        GraphSpec::required(Some("m-idle"), &serve(graph(idle)).await),
    ];
    let mut clients = Vec::new();
    for _ in 0..2 {
        let mut config = Config::single("127.0.0.1:0", "http://unused", fixture_path());
        config.graphs = graphs.clone();
        graphs.reverse();
        let planner = Planner::load(&config).await.unwrap();
        let url = serve(tm_core::app(tm_core::AppState::ready(planner))).await;
        let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
        clients.push(MobilityServiceClient::new(channel));
    }
    Stack {
        clients: clients.try_into().unwrap(),
        rail_is_down,
    }
}

/// Follows the page tokens to the end. `call` gets the client and the token;
/// the two cores answer in turn, as if the planner was rebuilt after every page.
async fn all_pages<T, F: Future<Output = Result<(Vec<T>, String), Status>>>(
    stack: &Stack,
    size: i32,
    call: impl Fn(Client, String) -> F,
) -> Vec<T> {
    let (mut items, mut token) = (Vec::new(), String::new());
    for n in 0.. {
        let (page, next) = call(stack.clients[n % 2].clone(), token).await.unwrap();
        items.extend(page);
        if next.is_empty() {
            break;
        }
        assert_eq!(items.len(), (n + 1) * size as usize, "only the last page is short");
        token = next;
    }
    items
}

fn code<T: std::fmt::Debug>(result: Result<T, Status>) -> (Code, String) {
    let error = result.unwrap_err();
    let name = error.metadata().get("tm-error-code").expect("contract code");
    (error.code(), name.to_str().unwrap().to_string())
}

#[tokio::test]
async fn lists_walk_the_mesh_in_feed_order() {
    let stack = stack().await;
    let id = |feed: &str, id: &str| format!("{feed}:{id}");
    for size in [1, 2, 3, 4, 100] {
        let stops = |feed_id: &'static str| {
            all_pages(&stack, size, move |mut client, page_token| async move {
                let request = ListStopsRequest {
                    feed_id: feed_id.into(),
                    page_size: size,
                    page_token,
                };
                let r = client.list_stops(request).await?.into_inner();
                let ids = r.stops.iter().map(|s| id(&s.feed_id, &s.stop_id)).collect();
                Ok((ids, r.next_page_token))
            })
        };
        let odd_stop = id("a-bus", ODD);
        assert_eq!(
            stops("").await,
            [
                "a-bus:S0", "a-bus:S1", "a-bus:S2", &odd_stop, "m-idle:S1", "m-idle:S2",
                "z-rail:S1", "z-rail:S2"
            ]
        );
        assert_eq!(stops("z-rail").await, ["z-rail:S1", "z-rail:S2"]);

        let in_bbox = all_pages(&stack, size, |mut client, page_token| async move {
            let request = ListStopsInBboxRequest {
                bbox: Some(BoundingBox {
                    min_lon: 12.0,
                    min_lat: 45.0,
                    max_lon: 12.1,
                    max_lat: 45.1,
                }),
                feed_id: String::new(),
                page_size: size,
                page_token,
            };
            let r = client.list_stops_in_bbox(request).await?.into_inner();
            let ids = r.stops.iter().map(|s| id(&s.feed_id, &s.stop_id)).collect();
            Ok((ids, r.next_page_token))
        });
        assert_eq!(in_bbox.await, ["a-bus:S1", "a-bus:S2", "z-rail:S1"]);

        let routes = all_pages(&stack, size, |mut client, page_token| async move {
            let request = ListRoutesRequest {
                feed_id: String::new(),
                page_size: size,
                page_token,
            };
            let r = client.list_routes(request).await?.into_inner();
            let ids = r.routes.iter().map(|s| id(&s.feed_id, &s.route_id)).collect();
            Ok((ids, r.next_page_token))
        });
        assert_eq!(
            routes.await,
            ["a-bus:R1", "a-bus:R2", &odd_stop, "m-idle:R1", "z-rail:R1"]
        );

        let trips = |date: &'static str| {
            all_pages(&stack, size, move |mut client, page_token| async move {
                let request = ListTripsRequest {
                    feed_id: String::new(),
                    date: date.into(),
                    page_size: size,
                    page_token,
                };
                let r = client.list_trips(request).await?.into_inner();
                let ids = r.trips.iter().map(|t| id(&t.feed_id, &t.trip_id)).collect();
                Ok((ids, r.next_page_token))
            })
        };
        assert_eq!(
            trips("").await,
            [
                "a-bus:T1", "a-bus:T2", "a-bus:T3", "a-bus:T4", "a-bus:T5", "a-bus:T9", &odd_stop,
                "m-idle:N1", "m-idle:N2", "z-rail:T1", "z-rail:T2"
            ]
        );
        assert_eq!(
            trips(DAY).await,
            [
                "a-bus:T1", "a-bus:T2", "a-bus:T4", "a-bus:T5", "a-bus:T9", &odd_stop,
                "m-idle:N2", "z-rail:T1", "z-rail:T2"
            ]
        );
        assert!(trips("2028-01-01").await.is_empty());

        let route_trips = all_pages(&stack, size, |mut client, page_token| async move {
            let request = ListRouteTripsRequest {
                feed_id: "a-bus".into(),
                route_id: "R1".into(),
                date: DAY.into(),
                direction_id: Some(0),
                page_size: size,
                page_token,
            };
            let r = client.list_route_trips(request).await?.into_inner();
            assert_eq!(r.route.unwrap().route_id, "R1");
            let ids = r.trips.into_iter().map(|t| t.trip_id).collect();
            Ok((ids, r.next_page_token))
        });
        assert_eq!(route_trips.await, ["T9", "T4", "T5", "T1"], "by start time");
    }
}

#[tokio::test]
async fn details_have_absolute_times_on_every_day() {
    let [mut client, _] = stack().await.clients;
    let departures = |date: &str| {
        let request = GetStopRequest {
            feed_id: "a-bus".into(),
            stop_id: "S1".into(),
            date: date.into(),
        };
        let mut client = client.clone();
        async move { client.get_stop(request).await.unwrap().into_inner() }
    };
    let times = |r: &GetStopResponse| -> Vec<String> {
        let line = |d: &StopDeparture| format!("{} {}", d.trip_id, d.departure);
        r.departures.iter().map(line).collect()
    };
    let stop = departures(DAY).await;
    let routes: Vec<_> = stop.routes.iter().map(|r| r.route_id.as_str()).collect();
    assert_eq!(routes, ["R1", ODD]);
    assert_eq!(stop.date, DAY);
    assert_eq!(
        times(&stop),
        [
            "T9 2026-12-16T00:30:00+01:00",
            "T4 2026-12-16T08:00:00+01:00",
            "T5 2026-12-16T08:00:00+01:00",
            "T1 2026-12-17T01:10:00+01:00",
        ],
        "T2 and the trip of the other route end here"
    );
    // The clock goes forward at 02:00: the service day starts at noon minus 12 h.
    assert_eq!(
        times(&departures("2027-03-28").await),
        [
            "T9 2027-03-27T23:30:00+01:00",
            "T4 2027-03-28T08:00:00+02:00",
            "T5 2027-03-28T08:00:00+02:00",
            "T1 2027-03-29T01:10:00+02:00",
        ]
    );
    let today = || {
        let now = chrono::Utc::now().with_timezone(&chrono_tz::Europe::Rome);
        now.date_naive().to_string()
    };
    let (before, stop, after) = (today(), departures("").await, today());
    assert!(stop.date == before || stop.date == after);

    let mut trip = GetTripRequest {
        feed_id: "a-bus".into(),
        trip_id: ODD.into(),
        date: String::new(),
    };
    let detail = client.get_trip(trip.clone()).await.unwrap().into_inner();
    assert_eq!(detail.route.unwrap().route_id, ODD);
    let info = detail.trip.unwrap();
    assert_eq!((info.start_time_s, info.end_time_s), (36_000, 36_300));
    assert_eq!(detail.stop_times[0].stop.as_ref().unwrap().stop_id, ODD);
    assert_eq!(detail.stop_times[0].departure, None);
    // (45.2, 12.2) to (45.0, 12.0).
    assert_eq!(detail.geometry.unwrap().points, "_c{rG_ymiA~`f@~`f@");
    trip.date = "2027-10-31".into();
    let detail = client.get_trip(trip).await.unwrap().into_inner();
    assert_eq!(
        detail.stop_times[1].arrival.as_deref(),
        Some("2027-10-31T10:05:00+01:00")
    );
}

#[tokio::test]
async fn bad_requests_and_graph_failures_are_errors() {
    let stack = stack().await;
    let [mut client, _] = stack.clients.clone();
    let invalid = (Code::InvalidArgument, "invalid_request".to_string());
    let not_found = (Code::NotFound, "not_found".to_string());
    let list = |feed_id: &str, date: &str, page_size, page_token: &str| ListTripsRequest {
        feed_id: feed_id.into(),
        date: date.into(),
        page_size,
        page_token: page_token.into(),
    };
    let first = client.list_trips(list("a-bus", "", 1, "")).await.unwrap();
    let token = first.into_inner().next_page_token;
    let long_id = "x".repeat(1025);
    let long_token = BASE64_URL_SAFE_NO_PAD.encode(format!("a-bus\0{long_id}"));
    for request in [
        list("nope", "", 0, ""),
        list("", "2026-1-5", 0, ""),
        list("", "2026-02-30", 0, ""),
        list("", "", -1, ""),
        list("", "", 1001, ""),
        list("", "", 0, "not a token"),
        list("", "", 0, "bm9wZQ"),
        list("z-rail", "", 0, &token),
        list("", "", 0, &long_token),
    ] {
        assert_eq!(code(client.list_trips(request.clone()).await), invalid, "{request:?}");
    }
    let bbox = |bbox| ListStopsInBboxRequest {
        bbox,
        ..Default::default()
    };
    let inverted = BoundingBox {
        min_lon: 12.0,
        max_lon: 11.0,
        ..Default::default()
    };
    let not_a_number = BoundingBox {
        min_lon: f64::NAN,
        ..Default::default()
    };
    for bad in [None, Some(inverted), Some(not_a_number)] {
        assert_eq!(code(client.list_stops_in_bbox(bbox(bad)).await), invalid);
    }
    let route_trips = |route_id: &str, direction_id, page_token: &str| ListRouteTripsRequest {
        feed_id: "a-bus".into(),
        route_id: route_id.into(),
        direction_id,
        page_token: page_token.into(),
        ..Default::default()
    };
    assert_eq!(code(client.list_route_trips(route_trips("R1", Some(2), "")).await), invalid);
    // The token is of trip T1, which is not on this route.
    assert_eq!(code(client.list_route_trips(route_trips(ODD, None, &token)).await), invalid);
    assert_eq!(code(client.list_route_trips(route_trips("nope", None, "")).await), not_found);

    for (feed, id, date, expected) in [
        ("a-bus", "nope", "", &not_found),
        ("a-bus", "T3", DAY, &not_found),
        ("nope", "T1", "", &invalid),
        ("", "T1", "", &invalid),
        ("a-bus", &long_id, "", &invalid),
    ] {
        let request = GetTripRequest {
            feed_id: feed.into(),
            trip_id: id.into(),
            date: date.into(),
        };
        assert_eq!(code(client.get_trip(request).await), *expected, "{feed} {id} {date}");
    }
    for (id, expected) in [("nope", &not_found), (&long_id, &invalid)] {
        let request = GetStopRequest {
            feed_id: "a-bus".into(),
            stop_id: id.into(),
            date: String::new(),
        };
        assert_eq!(code(client.get_stop(request).await), *expected);
    }

    stack.rail_is_down.store(true, Ordering::SeqCst);
    let page = client.list_trips(list("", "", 8, "")).await.unwrap().into_inner();
    assert_eq!(page.trips.len(), 8, "the page does not need the graph");
    let next = client.list_trips(list("", "", 8, &page.next_page_token)).await;
    assert_eq!(code(next), (Code::Unavailable, "graph_unavailable".to_string()));
}
