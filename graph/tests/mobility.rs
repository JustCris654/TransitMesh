//! The endpoints behind the public mobility API, over HTTP, on
//! `tests/fixtures/tiny` with one more route whose ids need percent-encoding.

mod common;

use std::sync::OnceLock;

use common::*;
use serde_json::{json, Value};
use tm_contract::mobility::TripsResponse;
use tm_graph::{app, AppState, Feed, FeedMeta};

const ODD_STOP: &str = "S/1 ?&#%+è";
const ODD_STOP_PATH: &str = "S%2F1%20%3F%26%23%25%2B%C3%A8";
const ODD_TRIP: &str = "X9/a b?&#%+è";
const ODD_TRIP_PATH: &str = "X9%2Fa%20b%3F%26%23%25%2B%C3%A8";

/// The fixture plus trip [`ODD_TRIP`]: a loop [`ODD_STOP`] -> B -> [`ODD_STOP`].
fn mobility_app() -> axum::Router {
    static APP: OnceLock<axum::Router> = OnceLock::new();
    APP.get_or_init(load_mobility_app).clone()
}

fn load_mobility_app() -> axum::Router {
    let dir = copy_fixture("mobility");
    let append = |file: &str, rows: &str| {
        let path = dir.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{}\n{rows}", text.trim_end())).unwrap();
    };
    append("stops.txt", &format!("{ODD_STOP},Odd,45.49,12.25,,,\n"));
    append(
        "stop_times.txt",
        &format!(
            "{ODD_TRIP},07:00:00,07:01:00,{ODD_STOP},1,\n{ODD_TRIP},07:10:00,07:10:00,B,2,\n\
             {ODD_TRIP},07:20:00,07:20:00,{ODD_STOP},3,\n"
        ),
    );
    let trips = std::fs::read_to_string(dir.join("trips.txt")).unwrap();
    let mut trips: Vec<String> = trips.lines().map(|l| format!("{l},")).collect();
    trips[0] += "trip_short_name";
    trips.push(format!("X9,WK,{ODD_TRIP},Loop,,,9001"));
    std::fs::write(dir.join("trips.txt"), trips.join("\n")).unwrap();
    let feed = Feed::load(&dir, FeedMeta::actv("tiny"));
    std::fs::remove_dir_all(&dir).unwrap();
    app(AppState::ready(feed.unwrap()))
}

/// Follows the `after` cursor to the end, `limit` trips at a time.
async fn all_trips(app: &axum::Router, filters: &str, limit: usize) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    loop {
        let after = ids.last().map_or(String::new(), |id| {
            format!("&after={}", if id == ODD_TRIP { ODD_TRIP_PATH } else { id })
        });
        let uri = format!("/v1/trips?limit={limit}{filters}{after}");
        let (status, body) = get(app, &uri).await;
        assert_eq!(status, 200, "{uri}: {body}");
        let page: TripsResponse = serde_json::from_value(body).unwrap();
        ids.extend(page.trips.iter().map(|t| t.trip_id.clone()));
        if page.trips.len() < limit {
            return ids;
        }
    }
}

#[tokio::test]
async fn trips_are_listed_in_pages_with_filters() {
    let app = mobility_app();
    let by_id = [
        "R1_0035_FAST",
        "R1_0800",
        "R1_0805_SLOW",
        "R1_0810_FAST",
        "R1_0900",
        "R1_BACK_0830",
        "R1_LATE",
        "R1_SA_0800",
        "T1_HOL_1000",
        "T1_SA_1000",
        ODD_TRIP,
        "X9_0700",
        "X9_0730",
        "X9_0800",
        "X9_0830",
        "X9_0900",
    ];
    let by_start = [
        "R1_0035_FAST",
        "R1_0800",
        "R1_SA_0800",
        "R1_0805_SLOW",
        "R1_0810_FAST",
        "R1_BACK_0830",
        "R1_0900",
        "R1_LATE",
    ];
    for limit in [1, 2, 3, 16, 100] {
        assert_eq!(all_trips(&app, "", limit).await, by_id);
        assert_eq!(all_trips(&app, "&route_id=R1", limit).await, by_start);
        assert_eq!(
            all_trips(&app, "&date=2026-12-05", limit).await,
            ["R1_SA_0800", "T1_SA_1000"]
        );
        assert_eq!(
            all_trips(&app, "&route_id=R1&date=2026-11-30&direction_id=1", limit).await,
            ["R1_BACK_0830"]
        );
    }

    let (_, body) = get(&app, "/v1/trips?limit=1&route_id=X9&date=2026-11-30").await;
    assert_eq!(
        body["trips"],
        json!([{
            "trip_id": ODD_TRIP, "route_id": "X9", "headsign": "Loop", "short_name": "9001",
            "direction_id": null, "service_id": "WK", "start_time": hm(7, 1), "end_time": hm(7, 20)
        }])
    );

    for (query, status, code) in [
        ("", 400, "invalid_request"),
        ("limit=0", 400, "invalid_request"),
        ("limit=5001", 400, "invalid_request"),
        ("limit=1&date=20261130", 400, "invalid_request"),
        ("limit=1&direction_id=2", 400, "invalid_request"),
        ("limit=1&route_id=R1&after=T1_SA_1000", 400, "invalid_request"),
        ("limit=1&route_id=NOPE", 404, "not_found"),
    ] {
        let (got, body) = get(&app, &format!("/v1/trips?{query}")).await;
        assert_eq!((got.as_u16(), error_code(&body)), (status, code), "{query}");
    }
}

#[tokio::test]
async fn trip_detail_has_stop_times_and_geometry() {
    let app = mobility_app();
    let (status, body) = get(&app, "/v1/trips/R1_0800?date=2026-11-30").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["trip"]["trip_id"], "R1_0800");
    assert_eq!(body["route"]["route_id"], "R1");
    let calls: Vec<Value> = body["stop_times"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| json!([s["stop"]["stop_id"], s["arrival"], s["departure"]]))
        .collect();
    assert_eq!(
        calls,
        [
            json!(["A", hm(8, 0), hm(8, 0)]),
            json!(["B", hm(8, 10), hm(8, 10)]),
            json!(["C", hm(8, 20), hm(8, 20)])
        ]
    );
    assert_eq!(
        body["geometry"]["coordinates"].as_array().unwrap().len(),
        5,
        "the whole shape"
    );

    let (status, body) = get(&app, &format!("/v1/trips/{ODD_TRIP_PATH}")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["stop_times"][2]["stop"]["stop_id"], ODD_STOP);

    for path in ["/v1/trips/NOPE", "/v1/trips/R1_0800?date=2026-12-05"] {
        let (status, body) = get(&app, path).await;
        assert_eq!((status.as_u16(), error_code(&body)), (404, "not_found"));
    }
}

#[tokio::test]
async fn stop_detail_has_routes_and_departures_of_the_day() {
    let app = mobility_app();
    let departures = |body: &Value| -> Vec<(String, i64)> {
        body["departures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| {
                let id = d["trip_id"].as_str().unwrap().to_string();
                (id, d["departure"].as_i64().unwrap())
            })
            .collect()
    };
    let expected = |list: &[(&str, i32)]| -> Vec<(String, i64)> {
        list.iter().map(|(id, t)| (id.to_string(), i64::from(*t))).collect()
    };
    let (status, body) = get(&app, "/v1/stops/A?date=2026-11-30").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["stop"]["parent_station"], "STA");
    assert_eq!(body["routes"].as_array().unwrap().len(), 2);
    assert_eq!(
        departures(&body),
        expected(&[
            ("R1_0035_FAST", hm(0, 35)),
            ("R1_0800", hm(8, 0)),
            ("R1_0805_SLOW", hm(8, 5)),
            ("R1_0810_FAST", hm(8, 10)),
            ("R1_0900", hm(9, 0)),
            ("R1_LATE", hm(24, 30)),
        ]),
        "R1_BACK_0830 ends here; R1_LATE is a trip of this service day"
    );

    let (_, body) = get(&app, "/v1/stops/B?date=2026-12-05").await;
    let routes: Vec<&str> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["route_id"].as_str().unwrap())
        .collect();
    assert_eq!(routes, ["R1", "X9"], "on any day");
    assert_eq!(departures(&body), expected(&[("R1_SA_0800", hm(8, 10))]));

    let (_, body) = get(&app, "/v1/stops/B?date=2026-12-20").await;
    assert_eq!(
        departures(&body),
        expected(&[("X9_0800", hm(8, 10)), ("X9_0830", hm(8, 40)), ("X9_0900", hm(9, 12))]),
        "X9_0700 and X9_0730 only set down here"
    );

    let (status, body) =
        get(&app, &format!("/v1/stops/{ODD_STOP_PATH}?date=2026-11-30")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["departures"],
        json!([{
            "trip_id": ODD_TRIP, "route_id": "X9", "headsign": "Loop", "trip_short_name": null,
            "arrival": hm(7, 0), "departure": hm(7, 1),
            "scheduled_arrival": hm(7, 0), "scheduled_departure": hm(7, 1),
            "realtime_state": "scheduled"
        }]),
        "the loop leaves once and ends at the same stop, and 9001 is no train"
    );

    for (path, status, code) in [
        ("/v1/stops/NOPE?date=2026-11-30", 404, "not_found"),
        ("/v1/stops/STA?date=2026-11-30", 404, "not_found"),
        ("/v1/stops/A", 400, "invalid_request"),
    ] {
        let (got, body) = get(&app, path).await;
        assert_eq!((got.as_u16(), error_code(&body)), (status, code), "{path}");
    }
}

#[tokio::test]
async fn a_bus_that_stands_at_a_stop_leaves_it_once() {
    let dir = copy_fixture("standing");
    let path = dir.join("stop_times.txt");
    let text = std::fs::read_to_string(&path).unwrap();
    // After B at 08:10, B twice again, then B only to get off. C, the end, twice.
    let end = "R1_SA_0800,08:20:00,08:20:00,C,3,\n";
    let stands = "R1_SA_0800,08:11:00,08:11:00,B,3,\nR1_SA_0800,08:12:00,08:12:00,B,4,\n\
                  R1_SA_0800,08:13:00,08:13:00,B,5,,1\nR1_SA_0800,08:20:00,08:20:00,C,6,\n\
                  R1_SA_0800,08:20:00,08:20:00,C,7,\n";
    assert!(text.contains(end));
    std::fs::write(&path, text.replace(end, stands)).unwrap();
    let feed = Feed::load(&dir, FeedMeta::actv("tiny"));
    std::fs::remove_dir_all(&dir).unwrap();
    let app = app(AppState::ready(feed.unwrap()));

    for (stop, expected) in [("B", vec![hm(8, 12)]), ("C", vec![])] {
        let (_, body) = get(&app, &format!("/v1/stops/{stop}?date=2026-12-05")).await;
        let departures = body["departures"].as_array().unwrap().iter();
        let times: Vec<_> = departures.map(|d| &d["departure"]).collect();
        assert_eq!(times, expected, "{stop}");
    }
    assert_departures_are_those_of_the_stops(&app, "2026-12-05", 1_796_425_200, &["B", "C"]).await;
}

#[tokio::test]
async fn next_departures_cross_the_service_days() {
    let app = mobility_app();
    // A Monday after a day of service XP only, the night from a Monday on, and
    // the night to a Saturday.
    for (date, midnight) in [
        ("2026-12-21", 1_797_807_600),
        ("2026-12-01", 1_796_079_600),
        ("2026-12-05", 1_796_425_200),
    ] {
        let stops = ["A", "B", "D", ODD_STOP];
        assert_departures_are_those_of_the_stops(&app, date, midnight, &stops).await;
    }

    // Tuesday from 00:30, of two service days. The last trip of a line and the
    // unknown stops count for nothing; a stop can come twice.
    let midnight = 1_796_079_600;
    let night = json!({
        "stop_ids": ["A", "NOPE", "STA", "A", "C"],
        "from": midnight + i64::from(hm(0, 30)),
        "to": midnight + i64::from(hm(8, 10)),
        "max_per_line": 3
    });
    let (_, body) = post(&app, "/v1/departures", night).await;
    let lists = body["departures"].as_array().unwrap().iter();
    let lists: Vec<Vec<_>> = lists
        .map(|list| {
            let line = |d: &Value| {
                format!("{} {} {}", d["service_date"], d["trip_id"], d["departure"]).replace('"', "")
            };
            list.as_array().unwrap().iter().map(line).collect()
        })
        .collect();
    let at_a = [
        format!("2026-11-30 R1_LATE {}", hm(24, 30)),
        format!("2026-12-01 R1_0035_FAST {}", hm(0, 35)),
        format!("2026-12-01 R1_0800 {}", hm(8, 0)),
    ];
    assert_eq!(lists, [&at_a[..], &[], &[], &at_a, &[]]);

    let request = |stop_ids: Vec<&str>, to: i64, max: u32| {
        json!({"stop_ids": stop_ids, "from": 0, "to": to, "max_per_line": max})
    };
    for (body, status, code) in [
        (request(vec![], 0, 1), 400, "invalid_request"),
        (request(vec!["A"; 201], 0, 1), 413, "payload_too_large"),
        (request(vec!["A"], -1, 1), 400, "invalid_request"),
        (request(vec!["A"], 129_601, 1), 400, "invalid_request"),
        (request(vec!["A"], 0, 0), 400, "invalid_request"),
        (json!({"stop_ids": ["A"], "from": i64::MAX, "to": i64::MAX}), 400, "invalid_request"),
    ] {
        let (got, answer) = post(&app, "/v1/departures", body.clone()).await;
        assert_eq!((got.as_u16(), error_code(&answer)), (status, code), "{body}");
    }
}
