mod common;

use axum::http::StatusCode;
use common::{get, grid, post_json, ready_app, send};
use tm_contract::plan::{InfoResponse, PlanResponse, StopsResponse};
use tm_contract::{ErrorBody, ErrorCode, Geometry, Mode};
use tm_core::{app, AppState};

fn plan_body(from: [f64; 2], to: [f64; 2], departure: Option<&str>) -> String {
    let mut body = serde_json::json!({
        "from": { "lat": from[1], "lon": from[0] },
        "to": { "lat": to[1], "lon": to[0] },
    });
    if let Some(d) = departure {
        body["departure"] = d.into();
    }
    body.to_string()
}

fn error_code(json: serde_json::Value) -> ErrorCode {
    serde_json::from_value::<ErrorBody>(json)
        .expect("contract error body")
        .error
        .code
}

#[tokio::test]
async fn plan_returns_a_contract_walk_itinerary() {
    let (mock, router) = ready_app().await;
    let calls_after_startup = mock.call_count();
    let from = [12.2401, 45.4899];
    let to = [12.2441, 45.4931];
    let body = plan_body(from, to, Some("2026-11-30T06:15:00"));
    let (status, headers, json) = send(&router, post_json("/plan", &body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(headers["access-control-allow-origin"], "*");

    for key in ["itineraries", "timing"] {
        assert!(json.get(key).is_some(), "{key} present");
    }
    let leg_json = &json["itineraries"][0]["legs"][0];
    for key in ["route", "trip_id", "headsign"] {
        assert!(leg_json[key].is_null(), "{key} is an explicit null");
    }
    assert_eq!(leg_json["intermediate_stops"], serde_json::json!([]));
    assert_eq!(leg_json["from"]["stop_id"], serde_json::Value::Null);

    let plan: PlanResponse = serde_json::from_value(json.clone()).expect("matches the contract");
    // The direct walk arrives first; line 2 options follow it.
    let it = &plan.itineraries[0];
    assert_eq!(it.legs.len(), 1, "{json}");
    assert_eq!(it.departure.to_rfc3339(), "2026-11-30T06:15:00+01:00");
    assert_eq!(it.transfers, 0);
    assert_eq!(it.legs.len(), 1);
    let leg = &it.legs[0];
    assert_eq!(leg.mode, Mode::Walk);
    assert_eq!(
        (leg.from.name.as_str(), leg.to.name.as_str()),
        ("Origin", "Destination")
    );
    assert_eq!((leg.from.lat, leg.from.lon), (from[1], from[0]));
    assert_eq!((leg.to.lat, leg.to.lon), (to[1], to[0]));
    assert_eq!(it.walk_distance_m, leg.distance_m);
    assert_eq!(it.duration_s, leg.duration_s);
    assert_eq!(
        (it.arrival - it.departure).num_seconds(),
        it.duration_s as i64
    );
    assert_eq!(leg.duration_s, (leg.distance_m as f64 / 1.3).round() as u32);
    // Grid walk from near node (0,0) to near node (3,3): 3 + 3 blocks with one diagonal.
    assert!((590..=620).contains(&leg.distance_m), "{}", leg.distance_m);
    let Geometry::LineString { coordinates } = &leg.geometry;
    assert_eq!(coordinates.first(), Some(&from));
    assert_eq!(coordinates.last(), Some(&to));

    assert_eq!(
        mock.call_count() - calls_after_startup,
        plan.timing.graph_calls,
        "timing counts every graph call"
    );
}

#[tokio::test]
async fn plan_with_no_walk_path_is_empty_not_an_error() {
    let (_mock, router) = ready_app().await;
    let island = [12.2471, 45.4920];
    let body = plan_body(grid(0, 0), island, Some("2026-12-01T08:00:00+01:00"));
    let (status, _, json) = send(&router, post_json("/plan", &body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let plan: PlanResponse = serde_json::from_value(json).unwrap();
    assert!(plan.itineraries.is_empty());
}

#[tokio::test]
async fn plan_validation_errors() {
    let (_mock, router) = ready_app().await;
    let ok_dep = Some("2026-11-30T06:15:00+01:00");
    let cases = [
        (
            "not json".to_string(),
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        ),
        (
            r#"{"from":{"lat":45.49}}"#.to_string(),
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        ),
        (
            plan_body(grid(0, 0), grid(1, 1), Some("next tuesday")),
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        ),
        (
            plan_body([12.24, 95.0], grid(1, 1), ok_dep),
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidRequest,
        ),
        (
            plan_body([12.60, 45.30], grid(1, 1), ok_dep),
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::OutsideCoverage,
        ),
        (
            plan_body(grid(0, 0), [12.30, 45.52], ok_dep),
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::OutsideCoverage,
        ),
        (
            plan_body(grid(0, 0), grid(1, 1), Some("2027-02-01T08:00:00")),
            StatusCode::UNPROCESSABLE_ENTITY,
            ErrorCode::DateOutOfRange,
        ),
    ];
    for (body, status, code) in cases {
        let (got_status, headers, json) = send(&router, post_json("/plan", &body)).await;
        assert_eq!(got_status, status, "{body}: {json}");
        assert_eq!(error_code(json), code, "{body}");
        assert_eq!(headers["content-type"], "application/json");
    }

    let mut body: serde_json::Value =
        serde_json::from_str(&plan_body(grid(0, 0), grid(1, 1), ok_dep)).unwrap();
    for (cap, status) in [(2, 400), (3, 200), (5, 200), (6, 400)] {
        body["max_itineraries"] = cap.into();
        let (got, _, _) = send(&router, post_json("/plan", &body.to_string())).await;
        assert_eq!(got.as_u16(), status, "max_itineraries {cap}");
    }
    body["max_itineraries"] = 3.into();
    for (field, values) in [
        ("search_window_s", [1799, 1800, 43_200, 43_201, -1]),
        ("max_access_m", [99, 100, 5000, 5001, -1]),
    ] {
        let mut body = body.clone();
        for (value, status) in values.into_iter().zip([400, 200, 200, 400, 400]) {
            body[field] = value.into();
            let (got, _, json) = send(&router, post_json("/plan", &body.to_string())).await;
            assert_eq!(got.as_u16(), status, "{field} {value}: {json}");
            if status == 400 {
                assert_eq!(error_code(json), ErrorCode::InvalidRequest, "{field}");
            }
        }
    }
    for (field, value, status) in [
        ("max_transfers", serde_json::json!(0), 200),
        ("max_transfers", serde_json::json!(99), 200),
        ("max_transfers", serde_json::json!(-1), 400),
        ("walk_speed_mps", serde_json::json!(0.5), 200),
        ("walk_speed_mps", serde_json::json!(2.1), 400),
        (
            "avoid_modes",
            serde_json::json!(["bus", "tram", "rail", "ferry"]),
            200,
        ),
        ("avoid_modes", serde_json::json!(["walk"]), 400),
        ("avoid_modes", serde_json::json!(["bicycle"]), 400),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "bicycle", "uses": ["whole_way", "park", "on_board"] }),
            200,
        ),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "bicycle", "uses": [] }),
            400,
        ),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "bicycle", "uses": ["fly"] }),
            400,
        ),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "moped", "uses": ["park"] }),
            400,
        ),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "car", "uses": ["whole_way"] }),
            400,
        ),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "scooter", "uses": ["on_board"] }),
            400,
        ),
        (
            "own_vehicle",
            serde_json::json!({ "mode": "car", "uses": ["park"], "max_ride_s": 3601 }),
            400,
        ),
        (
            "own_vehicle",
            serde_json::json!({
                "mode": "car", "uses": ["park"], "parked_at": { "lat": 95.0, "lon": 12.24 }
            }),
            400,
        ),
    ] {
        let mut body = body.clone();
        body[field] = value;
        let (got, _, json) = send(&router, post_json("/plan", &body.to_string())).await;
        assert_eq!(got.as_u16(), status, "{body}: {json}");
    }
    body["unknown_field"] = "ignored".into();
    body["max_itineraries"] = serde_json::Value::Null;
    body["search_window_s"] = serde_json::Value::Null;
    body["max_access_m"] = serde_json::Value::Null;
    body["max_transfers"] = serde_json::Value::Null;
    body["walk_speed_mps"] = serde_json::Value::Null;
    let (got, _, json) = send(&router, post_json("/plan", &body.to_string())).await;
    assert_eq!(got, StatusCode::OK, "{json}");
}

#[tokio::test]
async fn info_health_and_unknown_paths() {
    let (_mock, router) = ready_app().await;
    let (status, _, json) = send(&router, get("/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (json["status"].as_str(), json["service"].as_str()),
        (Some("ok"), Some("core"))
    );

    let (status, _, json) = send(&router, get("/info")).await;
    assert_eq!(status, StatusCode::OK);
    let info: InfoResponse = serde_json::from_value(json).unwrap();
    assert_eq!(info.bbox, [12.238, 45.488, 12.249, 45.495]);
    assert_eq!(info.timezone, "Europe/Rome");
    assert_eq!(info.feeds[0].feed_id, "actv-aut");
    assert_eq!(
        info.attributions,
        [
            "© OpenStreetMap contributors (ODbL)",
            "Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia"
        ]
    );

    let (status, _, json) = send(&router, get("/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error_code(json), ErrorCode::NotFound);
}

const GRID_BBOX: &str = "12.2390,45.4890,12.2450,45.4940";

fn stop_ids(json: &serde_json::Value) -> Vec<&str> {
    json["stops"]
        .as_array()
        .expect("stops array")
        .iter()
        .map(|s| s["stop_id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn stops_in_bbox_lists_loaded_stops_sorted() {
    let (mock, router) = ready_app().await;
    let calls_after_startup = mock.call_count();
    let (status, headers, json) = send(&router, get(&format!("/stops?bbox={GRID_BBOX}"))).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(headers["access-control-allow-origin"], "*");
    let stops: StopsResponse = serde_json::from_value(json.clone()).expect("matches the contract");
    assert_eq!(
        stop_ids(&json),
        ["S1", "S2", "S3", "S4", "S5"],
        "FAR is outside"
    );
    assert!(stops.stops.iter().all(|s| s.feed_id == "actv-aut"));
    let s2 = &stops.stops[1];
    assert_eq!(
        (s2.name.as_str(), s2.lat, s2.lon),
        ("Fixture Centro", 45.4911, 12.2421)
    );
    // Served from memory: no graph call.
    assert_eq!(mock.call_count(), calls_after_startup);

    // Inclusive bounds around the far stop, which is unlinked but listed.
    let (_, _, json) = send(&router, get("/stops?bbox=12.3,45.52,12.3,45.52")).await;
    assert_eq!(stop_ids(&json), ["FAR"]);
}

#[tokio::test]
async fn stops_tight_bbox_returns_one_stop() {
    let (_mock, router) = ready_app().await;
    let (status, _, json) = send(&router, get("/stops?bbox=12.2420,45.4910,12.2422,45.4912")).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(stop_ids(&json), ["S2"]);
}

#[tokio::test]
async fn stops_reject_bad_bbox_and_graph_id() {
    let (_mock, router) = ready_app().await;
    for uri in [
        "/stops",
        "/stops?bbox=1,2,3",
        "/stops?bbox=a,b,c,d",
        "/stops?bbox=12.4,45.6,12.2,45.4",
        &format!("/stops?bbox={GRID_BBOX}&graph_id=nope"),
    ] {
        let (status, _, json) = send(&router, get(uri)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {json}");
        assert_eq!(error_code(json), ErrorCode::InvalidRequest, "{uri}");
    }
}

#[tokio::test]
async fn stops_filter_by_graph_id() {
    let (_mock, router) = ready_app().await;
    let uri = format!("/stops?bbox={GRID_BBOX}&graph_id=actv-aut");
    let (status, _, json) = send(&router, get(&uri)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(stop_ids(&json), ["S1", "S2", "S3", "S4", "S5"]);
}

#[tokio::test]
async fn not_ready_while_loading() {
    let router = app(AppState::loading());
    let (status, _, json) = send(&router, get("/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "loading");
    for request in [
        get("/info"),
        get("/stops?bbox=12.2,45.4,12.4,45.6"),
        post_json("/plan", &plan_body(grid(0, 0), grid(1, 1), None)),
    ] {
        let (status, _, json) = send(&router, request).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(error_code(json), ErrorCode::NotReady);
    }
}

#[tokio::test]
async fn cors_preflight() {
    let router = app(AppState::loading());
    let request = axum::http::Request::builder()
        .method("OPTIONS")
        .uri("/plan")
        .header("origin", "http://localhost:5173")
        .header("access-control-request-method", "POST")
        .body(axum::body::Body::empty())
        .unwrap();
    let (status, headers, _) = send(&router, request).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(headers["access-control-allow-origin"], "*");
    assert!(headers["access-control-allow-methods"]
        .to_str()
        .unwrap()
        .contains("POST"));
    // What gRPC-web clients send.
    let allowed = headers["access-control-allow-headers"].to_str().unwrap();
    for header in ["content-type", "x-grpc-web", "grpc-timeout", "x-user-agent"] {
        assert!(allowed.contains(header), "{header}");
    }
}
