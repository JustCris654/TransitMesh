//! The gRPC API on a real socket, next to the HTTP API.

mod common;

use std::future::pending;
use std::time::Duration;

use axum::http::StatusCode;
use common::{config, fixture_path, get, post_json, ready_app_with, send, spawn, start_core};
use http_body_util::BodyExt;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use prost::Message;
use serde_json::{json, Value};
use tm_core::mock_graph::{self, MockGraph, MockGraphData};
use tm_core::{app, serve};
use tm_proto::v1::planner_service_client::PlannerServiceClient;
use tm_proto::v1::{self, GetInfoRequest, GetInfoResponse, LatLon, PlanRequest};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tonic::codec::CompressionEncoding::Gzip;
use tonic::transport::Endpoint;
use tonic::Code;

/// The core on a free port over a mock graph, with its router for JSON requests.
async fn start() -> (MockGraph, String, axum::Router) {
    // One bus takes a bicycle.
    let data = MockGraphData { with_bicycles: ["T13".into()].into(), ..mock_graph::fixture() };
    let (mock, router) = ready_app_with(data).await;
    let url = listen(&router).await;
    (mock, url, router)
}

async fn listen(router: &axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve::serve(listener, router.clone(), pending()));
    url
}

fn request(from: (f64, f64), to: (f64, f64)) -> PlanRequest {
    let point = |(lat, lon)| Some(LatLon { lat, lon });
    PlanRequest {
        from: point(from),
        to: point(to),
        departure: "2026-11-30T08:00:00".into(),
        ..Default::default()
    }
}

/// Decodes a precision 5 polyline to `[lon, lat]` points.
fn decode(points: &str) -> Vec<[f64; 2]> {
    let mut bytes = points.bytes().map(|b| (b - 63) as i64);
    let mut next = || {
        let (mut bits, mut shift) = (0, 0);
        loop {
            let b = bytes.next()?;
            bits |= (b & 0x1f) << shift;
            shift += 5;
            if b < 0x20 {
                return Some((bits >> 1) ^ -(bits & 1));
            }
        }
    };
    let (mut lat, mut lon) = (0, 0);
    let mut line = Vec::new();
    while let Some(d) = next() {
        lat += d;
        lon += next().unwrap();
        line.push([lon as f64 / 1e5, lat as f64 / 1e5]);
    }
    line
}

/// The leg as the JSON API writes it, its geometry left out.
fn leg_json(leg: &v1::Leg) -> Value {
    let place = |p: &Option<v1::Place>| {
        let p = p.as_ref().unwrap();
        json!({ "name": p.name, "lat": p.lat, "lon": p.lon, "stop_id": p.stop_id, "feed_id": p.feed_id })
    };
    let state = |state: v1::RealtimeState| match state {
        v1::RealtimeState::Unspecified => "scheduled",
        state => state.as_str_name(),
    };
    let mut json = json!({
        "mode": leg.mode().as_str_name().trim_start_matches("MODE_").to_lowercase(),
        "feed_id": leg.feed_id,
        "from": place(&leg.from),
        "to": place(&leg.to),
        "departure": leg.departure,
        "arrival": leg.arrival,
        "duration_s": leg.duration_s,
        "distance_m": leg.distance_m,
        "route": leg.route.as_ref().map(|r| json!({
            "route_id": r.route_id,
            "agency_name": r.agency_name,
            "short_name": r.short_name,
            "long_name": r.long_name,
            "color": r.color,
            "text_color": r.text_color,
        })),
        "trip_id": leg.trip_id,
        "service_date": leg.service_date,
        "headsign": leg.headsign,
        "intermediate_stops": leg.intermediate_stops.iter().map(|s| json!({
            "stop_id": s.stop_id,
            "name": s.name,
            "lat": s.lat,
            "lon": s.lon,
            "arrival": s.arrival,
            "departure": s.departure,
            "realtime_state": state(s.realtime_state()),
        })).collect::<Vec<_>>(),
        "realtime_state": state(leg.realtime_state()),
        "scheduled_departure": leg.scheduled_departure,
        "scheduled_arrival": leg.scheduled_arrival,
        "alerts": leg.alerts.iter().map(|a| &a.alert_id).collect::<Vec<_>>(),
    });
    if let (Some(from), Some(to)) = (leg.from_index, leg.to_index) {
        json["from_index"] = from.into();
        json["to_index"] = to.into();
    }
    if leg.bicycles {
        json["bicycles"] = true.into();
    }
    json
}

#[tokio::test]
async fn native_client_gets_the_plan_of_the_json_api() {
    let (_mock, url, router) = start().await;
    let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
    let mut client = PlannerServiceClient::new(channel).accept_compressed(Gzip);

    let response = client
        .plan(request((45.4930, 12.2400), (45.4900, 12.2442)))
        .await
        .unwrap();
    assert_eq!(response.metadata().get("grpc-encoding").unwrap(), "gzip");
    let plan = response.into_inner();
    let body = r#"{"from":{"lat":45.4930,"lon":12.2400},"to":{"lat":45.4900,"lon":12.2442},"departure":"2026-11-30T08:00:00"}"#;
    let (status, _, mut expected) = send(&router, post_json("/plan", body)).await;
    assert_eq!(status, StatusCode::OK);

    let legs: Vec<_> = plan.itineraries.iter().flat_map(|i| &i.legs).collect();
    let rides: Vec<_> = legs.iter().filter_map(|l| l.route.as_ref()).collect();
    assert!(!rides.is_empty());
    assert_eq!(legs.iter().filter(|l| l.bicycles).count(), 1);
    assert!(rides
        .iter()
        .all(|r| r.feed_id == "actv-aut" && r.route_type == 3));
    let expected_itineraries = expected["itineraries"].as_array_mut().unwrap();
    let geometries: Vec<Value> = expected_itineraries
        .iter_mut()
        .flat_map(|i| i["legs"].as_array_mut().unwrap())
        .map(|l| l.as_object_mut().unwrap().remove("geometry").unwrap())
        .collect();
    let itineraries: Vec<Value> = plan
        .itineraries
        .iter()
        .map(|i| {
            json!({
                "departure": i.departure,
                "arrival": i.arrival,
                "duration_s": i.duration_s,
                "transfers": i.transfers,
                "walk_distance_m": i.walk_distance_m,
                "legs": i.legs.iter().map(leg_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    assert_eq!(itineraries, *expected_itineraries);
    for (leg, geometry) in legs.iter().zip(&geometries) {
        let line = decode(&leg.geometry.as_ref().unwrap().points);
        let expected: Vec<[f64; 2]> =
            serde_json::from_value(geometry["coordinates"].clone()).unwrap();
        assert_eq!(line.len(), expected.len());
        for (a, b) in line.iter().zip(&expected) {
            assert!((a[0] - b[0]).abs() < 6e-6 && (a[1] - b[1]).abs() < 6e-6);
        }
    }

    // The same trip by the time the first itinerary arrives.
    let latest = plan.itineraries[1].arrival.clone();
    let arrive_by = PlanRequest {
        departure: latest.clone(),
        arrive_by: true,
        ..request((45.4930, 12.2400), (45.4900, 12.2442))
    };
    let back = client.plan(arrive_by).await.unwrap().into_inner();
    assert!(back.itineraries.iter().all(|i| i.arrival <= latest));
    assert!(back.itineraries.contains(&plan.itineraries[1]));
    let departures = back.itineraries.iter().map(|i| &i.departure);
    assert!(departures.is_sorted_by(|a, b| a >= b), "latest first");

    let info = client
        .get_info(GetInfoRequest {})
        .await
        .unwrap()
        .into_inner();
    let (_, _, expected) = send(&router, get("/info")).await;
    let bbox = info.bbox.unwrap();
    assert_eq!(
        json!([bbox.min_lon, bbox.min_lat, bbox.max_lon, bbox.max_lat]),
        expected["bbox"]
    );
    assert_eq!(json!(info.timezone), expected["timezone"]);
    assert_eq!(json!(info.attributions), expected["attributions"]);
    assert_eq!(
        json!(info.feeds[0].valid_from),
        expected["feeds"][0]["valid_from"]
    );
    assert_eq!(json!(info.feeds[0].bicycles), expected["feeds"][0]["bicycles"]);

    // The only lines here are buses: a slow walk is all that is left.
    let no_buses = PlanRequest {
        avoid_modes: vec![v1::Mode::Bus as i32],
        max_transfers: Some(0),
        walk_speed_mps: Some(0.5),
        ..request((45.4930, 12.2400), (45.4900, 12.2442))
    };
    let on_foot = client.plan(no_buses).await.unwrap().into_inner();
    let [walk] = &on_foot.itineraries[..] else {
        panic!("{:?}", on_foot.itineraries);
    };
    assert_eq!(walk.duration_s.div_ceil(2), walk.walk_distance_m);

    // Between two stops there is nothing to walk.
    let stop = |id: &str| Some(v1::StopRef { feed_id: "actv-aut".into(), stop_id: id.into() });
    let places = PlanRequest {
        from_place: stop("S1"),
        to_place: stop("S3"),
        ..request((45.4930, 12.2400), (45.4900, 12.2442))
    };
    let found = client.plan(places).await.unwrap().into_inner().itineraries;
    assert!(found.iter().any(|it| it.legs.len() == 3 && it.walk_distance_m == 0), "{found:?}");

    // Same validation as the JSON API, also for what `u8` cannot hold.
    let near = (45.4930, 12.2400);
    let cases = [
        (request((f64::NAN, 12.24), near), Code::InvalidArgument, "invalid_request"),
        (request((45.49, 190.0), near), Code::InvalidArgument, "invalid_request"),
        (
            PlanRequest {
                avoid_modes: vec![v1::Mode::Walk as i32],
                ..request(near, near)
            },
            Code::InvalidArgument,
            "invalid_request",
        ),
        (
            PlanRequest {
                from: None,
                ..request(near, near)
            },
            Code::InvalidArgument,
            "invalid_request",
        ),
        (
            PlanRequest {
                departure: String::new(),
                arrive_by: true,
                ..request(near, near)
            },
            Code::InvalidArgument,
            "invalid_request",
        ),
        (
            PlanRequest {
                own_vehicle: Some(v1::OwnVehicle {
                    mode: v1::Mode::Moped as i32,
                    uses: vec![v1::own_vehicle::Use::Park as i32],
                    ..Default::default()
                }),
                ..request(near, near)
            },
            Code::InvalidArgument,
            "invalid_request",
        ),
        (
            PlanRequest {
                max_itineraries: Some(259),
                ..request(near, near)
            },
            Code::InvalidArgument,
            "invalid_request",
        ),
        (
            PlanRequest {
                departure: "2027-02-01T08:00:00".into(),
                ..request(near, near)
            },
            Code::FailedPrecondition,
            "date_out_of_range",
        ),
        // The message quotes the value, but must fit in the headers.
        (
            PlanRequest {
                departure: "\u{e8}".repeat(30_000),
                ..request(near, near)
            },
            Code::InvalidArgument,
            "invalid_request",
        ),
    ];
    for (request, code, name) in cases {
        let error = client.plan(request).await.unwrap_err();
        assert_eq!(error.code(), code, "{error}");
        assert_eq!(error.metadata().get("tm-error-code").unwrap(), name);
    }
}

/// The steps of the walks come only when they are asked for, the same in both
/// APIs.
#[tokio::test]
async fn walks_have_steps_on_request() {
    let (_mock, url, router) = start().await;
    let channel = Endpoint::from_shared(url).unwrap().connect().await.unwrap();
    let mut client = PlannerServiceClient::new(channel);
    let mut request = request((45.4930, 12.2400), (45.4900, 12.2442));
    let mut body = json!({
        "from": {"lat": 45.4930, "lon": 12.2400}, "to": {"lat": 45.4900, "lon": 12.2442},
        "departure": "2026-11-30T08:00:00"});

    let without = client.plan(request.clone()).await.unwrap().into_inner();
    assert!(without.itineraries.iter().flat_map(|i| &i.legs).all(|l| l.steps.is_empty()));
    let (_, _, plan) = send(&router, post_json("/plan", &body.to_string())).await;
    assert!(!plan.to_string().contains("steps"));

    request.walk_steps = true;
    body["walk_steps"] = true.into();
    let with = client.plan(request).await.unwrap().into_inner();
    let (_, _, plan) = send(&router, post_json("/plan", &body.to_string())).await;
    let itineraries = plan["itineraries"].as_array().unwrap();
    let legs = itineraries.iter().flat_map(|i| i["legs"].as_array().unwrap());
    let mut walks = 0;
    for (leg, expected) in with.itineraries.iter().flat_map(|i| &i.legs).zip(legs) {
        let is_walk = leg.mode() == v1::Mode::Walk;
        walks += usize::from(is_walk);
        assert_eq!(leg.steps.is_empty(), !is_walk);
        let name = |name: &str, prefix: &str| match name.strip_prefix(prefix).unwrap() {
            "UNSPECIFIED" => Value::Null,
            value => value.to_lowercase().into(),
        };
        let steps = leg.steps.iter().map(|s| {
            let mut step = json!({
                "maneuver": name(s.maneuver().as_str_name(), "MANEUVER_"),
                "direction": name(s.direction().as_str_name(), "DIRECTION_"),
                "start_index": s.start_index,
                "distance_m": s.distance_m,
                "way": name(s.way().as_str_name(), "WAY_KIND_"),
                "name": s.name,
            });
            if s.name.is_some() {
                step["name_source"] = name(s.name_source().as_str_name(), "NAME_SOURCE_");
            }
            step
        });
        let expected = expected["steps"].as_array().cloned().unwrap_or_default();
        assert_eq!(steps.collect::<Vec<_>>(), expected);
    }
    assert!(walks > 1);
}

#[tokio::test]
async fn browser_client_uses_grpc_web() {
    let (_mock, url, router) = start().await;
    let http = Client::builder(TokioExecutor::new()).build_http();
    // A gRPC-web message: flags, length, and here an empty request.
    let call = |method: &str| {
        let request = axum::http::Request::post(format!("{url}/{method}"))
            .header("content-type", "application/grpc-web+proto")
            .header("x-grpc-web", "1")
            .header("origin", "http://localhost:5173")
            .body(axum::body::Body::from(vec![0u8; 5]))
            .unwrap();
        http.request(request)
    };

    let response = call("transitmesh.v1.PlannerService/GetInfo").await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let (len, rest) = body[1..].split_at(4);
    let (message, trailers) = rest.split_at(u32::from_be_bytes(len.try_into().unwrap()) as usize);
    let info = GetInfoResponse::decode(message).unwrap();
    assert_eq!(info.feeds[0].feed_id, "actv-aut");
    assert_eq!(trailers[0], 0x80);
    assert_eq!(&trailers[5..], b"grpc-status:0\r\n");

    let response = call("transitmesh.v1.PlannerService/Plan").await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "application/grpc-web+proto");
    assert_eq!(headers["grpc-status"], "3");
    assert_eq!(headers["tm-error-code"], "invalid_request");
    assert_eq!(headers["access-control-allow-origin"], "*");
    let exposed = headers["access-control-expose-headers"].to_str().unwrap();
    assert!(exposed.contains("tm-error-code"));

    for unknown in ["transitmesh.v1.PlannerService/Nope", "nope.Service/Nope"] {
        let response = call(unknown).await.unwrap();
        assert_eq!(response.headers()["grpc-status"], "12", "{unknown}");
    }
    let (status, _, json) = send(&router, get("/nope.Service/Nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(json["error"]["code"], "not_found");
}

#[tokio::test]
async fn warnings_and_statuses_are_those_of_the_json_api() {
    let [bus, rail, _] = mock_graph::multi_fixture();
    let mut old = rail.clone().with_feed_id("rail-old");
    old.feed.valid_to = old.feed.valid_from;
    let [bus, rail, old] = [spawn(bus).await, spawn(rail).await, spawn(old).await];
    let graphs = [("bus-a", bus.url()), ("rail-b", rail.url()), ("rail-old", old.url())];
    let router = app(start_core(config(&graphs, fixture_path())).await);
    rail.set_down(true);

    let channel = Endpoint::from_shared(listen(&router).await).unwrap();
    let mut client = PlannerServiceClient::new(channel.connect().await.unwrap());
    let request = request((45.4930, 12.2400), (45.4900, 12.2400));
    let plan = client.plan(request).await.unwrap().into_inner();
    let body = r#"{"from":{"lat":45.4930,"lon":12.2400},"to":{"lat":45.4900,"lon":12.2400},"departure":"2026-11-30T08:00:00"}"#;
    let (_, _, expected) = send(&router, post_json("/plan", body)).await;

    let json_name = |name: &str| name.split_once('_').unwrap().1.to_lowercase();
    let warnings: Vec<_> = plan
        .warnings
        .iter()
        .map(|w| json!([json_name(w.code().as_str_name()), w.feed_id]))
        .collect();
    let expected_warnings = expected["warnings"].as_array().unwrap().iter();
    let expected_warnings: Vec<_> = expected_warnings
        .map(|w| json!([w["code"], w["graph_id"]]))
        .collect();
    assert_eq!(warnings, expected_warnings);
    assert_eq!(warnings.len(), 2, "one of each code");

    let graphs = plan.timing.unwrap().graphs;
    let graphs: Vec<_> = graphs
        .iter()
        .map(|g| {
            let status = json_name(g.status().as_str_name());
            json!([g.feed_id, json_name(g.role().as_str_name()), status])
        })
        .collect();
    let expected_graphs = expected["timing"]["graphs"].as_array().unwrap().iter();
    let expected_graphs: Vec<_> = expected_graphs
        .map(|g| json!([g["graph_id"], g["role"], g["status"]]))
        .collect();
    assert_eq!(graphs, expected_graphs);
}

#[tokio::test]
async fn grpc_timeout_ends_the_call() {
    let mut data = mock_graph::fixture();
    data.delayed_paths = vec![("/v1/calendar".into(), Duration::from_millis(500))];
    let (_mock, router) = ready_app_with(data).await;
    let message = request((45.4930, 12.2400), (45.4900, 12.2442)).encode_to_vec();
    let mut body = vec![0];
    body.extend((message.len() as u32).to_be_bytes());
    body.extend(message);
    // Not with the tonic client: it reads the header too and gives up first.
    let call = axum::http::Request::post("/transitmesh.v1.PlannerService/Plan")
        .header("content-type", "application/grpc-web+proto")
        .header("grpc-timeout", "50m")
        .body(axum::body::Body::from(body))
        .unwrap();
    let (_, headers, _) = send(&router, call).await;
    assert_eq!(headers["grpc-status"], "4");
}

/// Without a limit one connection makes the core hold 200 unread answers.
#[tokio::test]
async fn http2_connections_have_a_stream_limit() {
    let (_mock, url, _) = start().await;
    let mut stream = TcpStream::connect(&url["http://".len()..]).await.unwrap();
    // The preface and an empty SETTINGS frame.
    let hello = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n\0\0\0\x04\0\0\0\0\0";
    stream.write_all(hello).await.unwrap();
    // The answer starts with the SETTINGS of the server: a 9 byte header with
    // the length first, then an id (2 bytes) and a value (4 bytes) for each.
    let mut header = [0; 9];
    stream.read_exact(&mut header).await.unwrap();
    let mut settings = vec![0; header[2] as usize];
    stream.read_exact(&mut settings).await.unwrap();
    let max_streams = settings.chunks(6).find(|s| s[1] == 3).expect("a limit");
    assert_eq!(
        max_streams[2..],
        serve::MAX_CONCURRENT_STREAMS.to_be_bytes()
    );
}
