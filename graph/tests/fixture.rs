//! End-to-end tests of every graph endpoint against `tests/fixtures/tiny`.

mod common;

use std::io::Write;

use axum::{body::Body, http::Request, Router};
use chrono::NaiveDate;
use common::*;
use tm_contract::graph::{
    CalendarResponse, FeedInfo, PatternsByStopsRequest, PatternsByStopsResponse, RoutesResponse,
    StopsResponse, TripSegmentsRequest, TripSegmentsResponse,
};
use tm_contract::mobility::{DeparturesRequest, DeparturesResponse};
use tm_contract::realtime::{AlertsResponse, VehiclesResponse};
use tm_contract::wire::{encode, AlignedVec, ValidatedArchive, WireType, RKYV_SCHEMA};
use tm_graph::{app, AppState, Feed, FeedMeta};
use serde_json::{json, Value};
use tower::ServiceExt;

fn date(raw: &str) -> NaiveDate {
    raw.parse().unwrap()
}

#[tokio::test]
async fn feed_credits_follow_the_loaded_edition() {
    let dir = copy_fixture();
    let meta = FeedMeta {
        attribution: Some("Publisher".into()),
        ..FeedMeta::new("tiny")
    };
    for (record, date, colours) in [
        (None, false, false),
        (Some("0,2026-12-30"), true, false),
        (Some("1,"), false, true),
        (Some("1,2026-12-30"), true, true),
    ] {
        if let Some(row) = record {
            std::fs::write(
                dir.join("transitmesh_credits.txt"),
                format!("route_colours_changed,source_updated\n{row}\n"),
            )
            .unwrap();
        }
        let feed = Feed::load(&dir, meta.clone()).unwrap();
        let (_, info) = get(&app(AppState::ready(feed)), "/v1/feed").await;
        let credit = info["licence"]["attribution"].as_str().unwrap();
        assert!(credit.starts_with("Publisher"));
        assert_eq!(credit.contains("30/12/2026"), date);
        assert_eq!(credit.contains("colori delle linee"), colours);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

async fn patterns(body: Value) -> PatternsByStopsResponse {
    let (status, body) = post(&fixture_app(), "/v1/patterns-by-stops", body).await;
    assert_eq!(status, 200, "{body}");
    let response: PatternsByStopsResponse = serde_json::from_value(body).unwrap();
    assert_pattern_invariants(&response);
    response
}

/// `(pattern_id, [(trip_id, service_date)])` for compact assertions.
fn summary(response: &PatternsByStopsResponse) -> Vec<(String, Vec<(String, String)>)> {
    response
        .patterns
        .iter()
        .map(|p| {
            let trips = p
                .trips
                .iter()
                .map(|t| (t.trip_id.clone(), t.service_date.to_string()))
                .collect();
            (p.pattern_id.clone(), trips)
        })
        .collect()
}

fn trips(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(t, d)| (t.to_string(), d.to_string()))
        .collect()
}

#[test]
fn builds_patterns_split_where_trips_overtake() {
    let feed = load_fixture();
    let described: Vec<(&str, Vec<&str>, Vec<&str>)> = feed
        .patterns
        .iter()
        .map(|p| {
            let stops = p.stops.iter().map(|&s| feed.stop_id(s)).collect();
            let trips = p
                .trips
                .iter()
                .map(|&t| feed.trips[t as usize].trip_id.as_str())
                .collect();
            (p.pattern_id.as_str(), stops, trips)
        })
        .collect();
    assert_eq!(
        described,
        vec![
            (
                "R1:0",
                vec!["A", "B", "C"],
                vec![
                    "R1_0035_FAST",
                    "R1_0800",
                    "R1_SA_0800",
                    "R1_0805_SLOW",
                    "R1_0900"
                ]
            ),
            ("R1:1", vec!["A", "B", "C"], vec!["R1_0810_FAST", "R1_LATE"]),
            ("R1:2", vec!["C", "B", "A"], vec!["R1_BACK_0830"]),
            ("T1:0", vec!["D", "E"], vec!["T1_HOL_1000", "T1_SA_1000"]),
            ("X9:0", vec!["A", "B", "C"], vec!["X9_0700", "X9_0730"]),
            ("X9:1", vec!["A", "B", "C"], vec!["X9_0800", "X9_0900"]),
            ("X9:2", vec!["A", "B", "C"], vec!["X9_0830"]),
        ]
    );
    assert_eq!(feed.stats.stop_sequences, 6);
    assert_eq!(feed.stats.dropped_trips, 2, "X9_BROKEN and X9_GARBLED");
    assert_eq!(feed.stats.repaired_times, 1, "X9_0900");

    let r1_0900 = &feed.trips[feed.trip_by_id["R1_0900"] as usize];
    let pattern = &feed.patterns[r1_0900.pattern as usize];
    assert_eq!(
        pattern.departures(r1_0900.row as usize),
        [hm(9, 0), hm(9, 10), hm(9, 20)],
        "missing time at B is interpolated"
    );
}

#[tokio::test]
async fn health_and_feed_metadata() {
    let app = fixture_app();
    let (status, health) = get(&app, "/health").await;
    assert_eq!(status, 200);
    assert_eq!(
        health,
        json!({"status": "ok", "service": "graph", "version": "0.1.0"})
    );

    let (status, feed) = get(&app, "/v1/feed").await;
    assert_eq!(status, 200);
    assert_eq!(feed["feed_id"], "tiny");
    assert_eq!(
        feed["publisher_name"], "Tiny Transit",
        "falls back to agency.txt"
    );
    assert_eq!(feed["publisher_url"], "https://tiny.example");
    assert_eq!(feed["timezone"], "Europe/Rome");
    assert_eq!(feed["lang"], "it");
    assert_eq!(
        feed["bbox"],
        json!([12.2316, 45.44, 12.33, 45.5]),
        "F is unserved"
    );
    assert_eq!(feed["valid_from"], "2026-11-16");
    assert_eq!(feed["valid_to"], "2027-01-02");
    assert_eq!(
        feed["counts"],
        json!({"stops": 6, "routes": 3, "trips": 15, "patterns": 7})
    );
    let version = feed["feed_version"].as_str().unwrap();
    assert_eq!(version.len(), 12);
    assert!(version.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(feed["licence"]["attribution"].is_string());
}

#[tokio::test]
async fn while_loading_health_is_loading_and_v1_is_503() {
    let state = AppState::loading();
    let app = app(state.clone());
    let (status, health) = get(&app, "/health").await;
    assert_eq!(
        (status.as_u16(), health["status"].as_str()),
        (200, Some("loading"))
    );
    for uri in [
        "/v1/feed",
        "/v1/stops",
        "/v1/routes",
        "/v1/calendar?from=2026-11-30",
    ] {
        let (status, body) = get(&app, uri).await;
        assert_eq!(
            (status.as_u16(), error_code(&body)),
            (503, "not_ready"),
            "{uri}"
        );
    }
    let (status, body) = post(&app, "/v1/patterns-by-stops", json!({})).await;
    assert_eq!((status.as_u16(), error_code(&body)), (503, "not_ready"));

    state.set_feed(load_fixture());
    let (_, health) = get(&app, "/health").await;
    assert_eq!(health["status"], "ok");
}

#[tokio::test]
async fn stops_skip_stations_and_filter_by_bbox() {
    let app = fixture_app();
    let (status, body) = get(&app, "/v1/stops").await;
    assert_eq!(status, 200);
    let ids: Vec<&str> = body["stops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["stop_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["A", "B", "C", "D", "E", "F"]);
    assert_eq!(
        body["stops"][0],
        json!({"stop_id": "A", "name": "Station A", "lat": 45.4826, "lon": 12.2316, "code": "A1", "parent_station": "STA"})
    );
    assert_eq!(body["stops"][1]["code"], Value::Null);
    assert_eq!(body["stop_routes"], json!([[0, 2], [0, 2], [0, 2], [1], [1], []]));

    let (status, body) = get(&app, "/v1/stops?bbox=12.23,45.48,12.245,45.495").await;
    assert_eq!(status, 200);
    let ids: Vec<&str> = body["stops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["stop_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["A", "B"], "STA is inside but is a station");

    let (_, body) = get(&app, "/v1/stops?bbox=0,0,1,1").await;
    assert_eq!(body, json!({"stops": [], "stop_routes": []}));

    for bad in ["1,2,3", "a,b,c,d", "12.3,45,12.2,46", "0,0,200,1"] {
        let (status, body) = get(&app, &format!("/v1/stops?bbox={bad}")).await;
        assert_eq!(
            (status.as_u16(), error_code(&body)),
            (400, "invalid_request"),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn stops_say_where_their_timezone_is_not_that_of_the_feed() {
    // `A` is in the station `STA`; the feed is in Europe/Rome.
    let zone = |line: &str| match line.split(',').next().unwrap() {
        "STA" | "E" => "Europe/Zurich",
        "B" => "Europe/Ljubljana",
        "C" => "Europe/Rome",
        "D" => "Europe/Mestre",
        "F" | "A" => "",
        _ => "stop_timezone",
    };
    let edit = |text: String| -> String {
        text.lines().map(|line| format!("{line},{}\n", zone(line))).collect()
    };
    let app = app(AppState::ready(load_edited(&[("stops.txt", &edit)])));
    let (_, body) = get(&app, "/v1/stops").await;
    assert_eq!(
        body["stop_timezones"],
        json!([
            {"timezone": "Europe/Ljubljana", "stops": [1]},
            {"timezone": "Europe/Zurich", "stops": [0, 4]},
        ])
    );
}

#[tokio::test]
async fn routes_are_sorted_with_normalised_colours() {
    let (status, body) = get(&fixture_app(), "/v1/routes").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"routes": [
            {"route_id": "R1", "agency_id": "TA", "agency_name": "Tiny Transit", "short_name": "1", "long_name": "Station A - Charlie",
             "route_type": 3, "mode": "bus", "color": "#AA0000", "text_color": "#FFFFFF", "bicycles": true},
            {"route_id": "T1", "agency_id": "TA", "agency_name": "Tiny Transit", "short_name": "T1", "long_name": "Delta - Echo",
             "route_type": 0, "mode": "tram", "color": null, "text_color": null, "bicycles": true},
            {"route_id": "X9", "agency_id": "TA", "agency_name": "Tiny Transit", "short_name": "X9", "long_name": "Express",
             "route_type": 700, "mode": "bus", "color": null, "text_color": null}
        ]})
    );
}

#[tokio::test]
async fn calendar_resolves_weekdays_and_exceptions() {
    let app = fixture_app();
    let (status, body) = get(&app, "/v1/calendar?from=2026-11-28&to=2026-11-30").await;
    assert_eq!(status, 200);
    assert_eq!(
        body,
        json!({"days": [
            {"date": "2026-11-28", "in_feed_range": true, "service_ids": ["SA"], "trip_count": 2},
            {"date": "2026-11-29", "in_feed_range": true, "service_ids": [], "trip_count": 0},
            {"date": "2026-11-30", "in_feed_range": true, "service_ids": ["WK"], "trip_count": 7}
        ]})
    );

    let (_, body) = get(&app, "/v1/calendar?from=2026-12-08").await;
    assert_eq!(
        body["days"],
        json!([{"date": "2026-12-08", "in_feed_range": true, "service_ids": ["HOL"], "trip_count": 1}])
    );

    let (_, body) = get(&app, "/v1/calendar?from=2026-11-15&to=2026-11-16").await;
    assert_eq!(
        body["days"][0]["in_feed_range"], false,
        "before the first active day"
    );
    assert_eq!(body["days"][1]["in_feed_range"], true);

    let (_, body) = get(&app, "/v1/calendar?from=2027-01-02&to=2027-01-03").await;
    assert_eq!(body["days"][0]["service_ids"], json!(["HOL"]));
    assert_eq!(body["days"][1]["in_feed_range"], false);

    let (status, body) = get(&app, "/v1/calendar?from=2026-12-01&to=2027-01-01").await;
    assert_eq!(status, 200, "31 days after from is allowed");
    assert_eq!(body["days"].as_array().unwrap().len(), 32);

    for bad in [
        "/v1/calendar",
        "/v1/calendar?from=2026-13-01",
        "/v1/calendar?from=20261130",
        "/v1/calendar?from=2026-12-01&to=2027-01-02",
        "/v1/calendar?from=2026-12-02&to=2026-12-01",
    ] {
        let (status, body) = get(&app, bad).await;
        assert_eq!(
            (status.as_u16(), error_code(&body)),
            (400, "invalid_request"),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn patterns_by_stops_selects_trips_in_window() {
    let body = |stop: &str| {
        json!({
            "stop_ids": [stop], "date": "2026-11-30", "from_time": hm(8, 0), "to_time": hm(8, 30)
        })
    };
    let at_a = patterns(body("A")).await;
    let ids: Vec<&str> = at_a
        .patterns
        .iter()
        .map(|p| p.pattern_id.as_str())
        .collect();
    assert_eq!(ids, ["R1:0", "R1:1"], "R1:2 ends at A: no use boarding it");

    let response = patterns(body("B")).await;
    assert_eq!(response.date, date("2026-11-30"));
    assert_eq!(response.feed_version.len(), 12);
    assert_eq!(
        summary(&response),
        vec![
            (
                "R1:0".into(),
                trips(&[("R1_0800", "2026-11-30"), ("R1_0805_SLOW", "2026-11-30")])
            ),
            ("R1:1".into(), trips(&[("R1_0810_FAST", "2026-11-30")])),
            ("R1:2".into(), trips(&[("R1_BACK_0830", "2026-11-30")])),
        ],
        "Saturday trip excluded; BACK ends at A at 08:50 but starts at 08:30, inside the window"
    );
    let pattern = &response.patterns[0];
    assert_eq!(pattern.route_id, "R1");
    assert_eq!(pattern.direction_id, Some(0));
    assert_eq!(pattern.stop_ids, ["A", "B", "C"]);
    let trip = &pattern.trips[0];
    assert_eq!(trip.headsign.as_deref(), Some("Charlie"));
    assert_eq!(trip.departures, [hm(8, 0), hm(8, 10), hm(8, 20)]);
    assert_eq!(response.routes.len(), 1);
    assert_eq!(response.routes[0].color.as_deref(), Some("#AA0000"));
    assert!(response.unknown_stop_ids.is_empty());
}

#[tokio::test]
async fn window_bounds_are_inclusive_on_trip_span() {
    // R1_0800 spans 08:00-08:20: a window ending at 08:00 or starting at 08:20 touches it.
    for (from, to) in [(hm(7, 0), hm(8, 0)), (hm(8, 20), hm(8, 20))] {
        let response = patterns(json!({
            "stop_ids": ["B"], "date": "2026-11-30", "from_time": from, "to_time": to
        }))
        .await;
        let ids: Vec<&str> = response.patterns[0]
            .trips
            .iter()
            .map(|t| t.trip_id.as_str())
            .collect();
        assert!(ids.contains(&"R1_0800"), "{from}-{to}: {ids:?}");
    }
    let response = patterns(json!({
        "stop_ids": ["A"], "date": "2026-11-30", "from_time": hm(10, 0), "to_time": hm(11, 0)
    }))
    .await;
    assert!(
        response.patterns.is_empty(),
        "patterns without selected trips are omitted"
    );
    assert!(response.routes.is_empty());
}

#[tokio::test]
async fn overnight_trips_shift_between_service_dates() {
    // Tue 00:00-01:30: Monday's 24:30 trip shifted -24 h, and Tuesday's own 00:35 trip.
    let response = patterns(json!({
        "stop_ids": ["B"], "date": "2026-12-01", "from_time": 0, "to_time": hm(1, 30)
    }))
    .await;
    assert_eq!(
        summary(&response),
        vec![
            ("R1:0".into(), trips(&[("R1_0035_FAST", "2026-12-01")])),
            ("R1:1".into(), trips(&[("R1_LATE", "2026-11-30")])),
        ]
    );
    assert_eq!(
        response.patterns[1].trips[0].departures,
        [hm(0, 30), hm(0, 45), hm(1, 0)]
    );

    // The same trips seen from Monday: times past 24 h.
    let response = patterns(json!({
        "stop_ids": ["B"], "date": "2026-11-30", "from_time": hm(24, 0), "to_time": hm(25, 30)
    }))
    .await;
    assert_eq!(
        summary(&response),
        vec![
            ("R1:0".into(), trips(&[("R1_0035_FAST", "2026-12-01")])),
            ("R1:1".into(), trips(&[("R1_LATE", "2026-11-30")])),
        ]
    );
    assert_eq!(
        response.patterns[0].trips[0].arrivals,
        [hm(24, 35), hm(24, 40), hm(24, 50)]
    );
    assert_eq!(
        response.patterns[1].trips[0].arrivals,
        [hm(24, 30), hm(24, 45), hm(25, 0)]
    );

    // Negative times: Monday morning seen from Tuesday.
    let response = patterns(json!({
        "stop_ids": ["A"], "date": "2026-12-01", "from_time": hm(8, 0) - 86_400, "to_time": hm(8, 5) - 86_400
    }))
    .await;
    assert_eq!(
        summary(&response),
        vec![(
            "R1:0".into(),
            trips(&[("R1_0800", "2026-11-30"), ("R1_0805_SLOW", "2026-11-30")])
        )]
    );
    assert_eq!(
        response.patterns[0].trips[0].departures[0],
        hm(8, 0) - 86_400
    );
}

#[tokio::test]
async fn the_previous_and_next_service_dates_can_have_the_same_departure() {
    let extra = |s: String| s + "R1,WK,EARLIER,Charlie,0,,\n";
    let times = |s: String| {
        s + "EARLIER,56:00:00,56:00:00,A,1\nEARLIER,56:10:00,56:10:00,B,2\n\
             EARLIER,56:20:00,56:20:00,C,3\n"
    };
    let feed = load_edited(&[("trips.txt", &extra), ("stop_times.txt", &times)]);
    let at = hm(32, 0);
    let response = patterns_of(&feed, vec!["A".into()], date("2026-12-01"), (at, at));
    let runs = response.patterns.iter().flat_map(|p| &p.trips);
    let ids: Vec<_> = runs.map(|t| t.trip_id.as_str()).collect();
    assert_eq!(ids, ["EARLIER"]);

    let app = app(AppState::ready(feed));
    let from = chrono::DateTime::parse_from_rfc3339("2026-12-02T08:00:00+01:00")
        .unwrap()
        .timestamp();
    let request = json!({"stop_ids": ["A"], "from": from, "to": from + 1});
    let (_, board) = post(&app, "/v1/departures", request).await;
    let calls = board["departures"][0].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["trip_id"], "EARLIER");
}

#[tokio::test]
async fn one_trip_can_appear_once_per_service_date() {
    // A 36 h window on Tuesday sees R1_0800 of Monday (shifted), Tuesday and Wednesday.
    let response = patterns(json!({
        "stop_ids": ["A"], "date": "2026-12-01", "from_time": hm(8, 0) - 86_400, "to_time": hm(8, 0) - 86_400 + 129_600
    }))
    .await;
    let r1_0800: Vec<String> = response.patterns[0]
        .trips
        .iter()
        .filter(|t| t.trip_id == "R1_0800")
        .map(|t| t.service_date.to_string())
        .collect();
    assert_eq!(r1_0800, ["2026-11-30", "2026-12-01"]);
}

#[tokio::test]
async fn holiday_and_saturday_services() {
    let tuesday_holiday = patterns(json!({
        "stop_ids": ["D"], "date": "2026-12-08", "from_time": hm(9, 0), "to_time": hm(11, 0)
    }))
    .await;
    assert_eq!(
        summary(&tuesday_holiday),
        vec![("T1:0".into(), trips(&[("T1_HOL_1000", "2026-12-08")]))]
    );
    assert_eq!(tuesday_holiday.patterns[0].trips[0].headsign.as_deref(), Some("Echo"), "its last stop");
    assert_eq!(tuesday_holiday.routes[0].route_id, "T1");

    let holiday_on_rail = patterns(json!({
        "stop_ids": ["A"], "date": "2026-12-08", "from_time": hm(7, 0), "to_time": hm(10, 0)
    }))
    .await;
    assert!(
        holiday_on_rail.patterns.is_empty(),
        "WK is removed on 2026-12-08"
    );

    let saturday = patterns(json!({
        "stop_ids": ["D", "A"], "date": "2026-12-05", "from_time": hm(7, 0), "to_time": hm(11, 0)
    }))
    .await;
    assert_eq!(
        summary(&saturday),
        vec![
            ("R1:0".into(), trips(&[("R1_SA_0800", "2026-12-05")])),
            ("T1:0".into(), trips(&[("T1_SA_1000", "2026-12-05")])),
        ]
    );
    let routes: Vec<&str> = saturday
        .routes
        .iter()
        .map(|r| r.route_id.as_str())
        .collect();
    assert_eq!(routes, ["R1", "T1"]);
}

#[tokio::test]
async fn boarding_and_alighting_restrictions_split_patterns() {
    let body = json!({
        "stop_ids": ["A"], "date": "2026-12-20", "from_time": hm(7, 0), "to_time": hm(9, 0)
    });
    let response = patterns(body.clone()).await;
    let restrictions: Vec<(&str, &[u32], &[u32])> = response
        .patterns
        .iter()
        .map(|p| (p.pattern_id.as_str(), &p.no_pickup[..], &p.no_drop_off[..]))
        .collect();
    assert_eq!(
        restrictions,
        [
            ("X9:0", &[1][..], &[][..]),
            ("X9:1", &[], &[]),
            ("X9:2", &[], &[1]),
        ]
    );
    let at_b = json!({
        "stop_ids": ["B"], "date": "2026-12-20", "from_time": hm(7, 0), "to_time": hm(9, 0)
    });
    let ids = |r: &PatternsByStopsResponse| -> Vec<String> {
        r.patterns.iter().map(|p| p.pattern_id.clone()).collect()
    };
    assert_eq!(ids(&patterns(at_b.clone()).await), ["X9:1", "X9:2"]);
    let mut leaving_at_b = at_b;
    leaving_at_b["alighting"] = true.into();
    assert_eq!(ids(&patterns(leaving_at_b).await), ["X9:0", "X9:1"]);
    let headsigns = response.patterns[1].trips.iter().map(|t| &t.headsign);
    assert!(
        headsigns.eq(&["Charlie", "Bravo - Charlie"].map(|h| Some(h.to_string()))),
        "the last stop when the stop_headsign changes, else the stop_headsign"
    );
    let (_, raw) = post(&fixture_app(), "/v1/patterns-by-stops", body).await;
    assert!(
        raw["patterns"][1].get("no_pickup").is_none(),
        "empty lists are left out"
    );
}

#[tokio::test]
async fn a_request_with_a_bicycle_gets_only_the_trips_that_take_it() {
    let from_b = |bicycles: bool| {
        patterns(json!({
            "stop_ids": ["B"], "date": "2026-11-30", "from_time": hm(8, 0), "to_time": hm(9, 0),
            "bicycles": bicycles
        }))
    };
    assert_eq!(
        summary(&from_b(true).await),
        [
            ("R1:0".into(), trips(&[("R1_0800", "2026-11-30")])),
            ("R1:1".into(), trips(&[("R1_0810_FAST", "2026-11-30")])),
        ],
        "not R1_0900, of which nobody says it, nor R1:2 with a trip that takes none"
    );
    assert_eq!(from_b(false).await.patterns.len(), 3);
}

#[tokio::test]
async fn exclusions_and_unknown_stops() {
    let response = patterns(json!({
        "stop_ids": ["A", "NOPE", "STA", "F", "NOPE", "B"],
        "date": "2026-11-30", "from_time": hm(8, 0), "to_time": hm(8, 30),
        "exclude_pattern_ids": ["R1:1", "not-a-pattern"]
    }))
    .await;
    let ids: Vec<&str> = response
        .patterns
        .iter()
        .map(|p| p.pattern_id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["R1:0", "R1:2"],
        "each pattern once, excluded one left out"
    );
    assert_eq!(
        response.unknown_stop_ids,
        ["NOPE"],
        "stations and unserved stops are known"
    );

    let (status, _) = post(
        &fixture_app(),
        "/v1/patterns-by-stops",
        json!({"stop_ids": ["A"], "date": "2026-11-30", "from_time": 0, "to_time": 0, "extra": true}),
    )
    .await;
    assert_eq!(status, 200, "unknown request fields are ignored");
}

#[tokio::test]
async fn patterns_by_stops_rejects_bad_requests() {
    let app = fixture_app();
    let base = |patch: Value| {
        let mut body =
            json!({"stop_ids": ["A"], "date": "2026-11-30", "from_time": 0, "to_time": 3600});
        for (k, v) in patch.as_object().unwrap() {
            body[k] = v.clone();
        }
        body
    };
    let cases = [
        (base(json!({"stop_ids": []})), 400, "invalid_request"),
        (base(json!({"to_time": -1})), 400, "invalid_request"),
        (base(json!({"to_time": 129_601})), 400, "invalid_request"),
        (base(json!({"date": "30/11/2026"})), 400, "invalid_request"),
        (base(json!({"from_time": "08:00"})), 400, "invalid_request"),
        (
            json!({"stop_ids": ["A"], "date": "2026-11-30", "from_time": 0}),
            400,
            "invalid_request",
        ),
        (
            base(json!({"stop_ids": vec!["A"; 10_001]})),
            413,
            "payload_too_large",
        ),
    ];
    for (body, status, code) in cases {
        let (got, response) = post(&app, "/v1/patterns-by-stops", body.clone()).await;
        assert_eq!(
            (got.as_u16(), error_code(&response)),
            (status, code),
            "{body}"
        );
    }
    let (status, body) = post(
        &app,
        "/v1/patterns-by-stops",
        base(json!({"to_time": 129_600})),
    )
    .await;
    assert_eq!(status, 200, "a 36 h window is allowed: {body}");
    let (status, body) = post(
        &app,
        "/v1/patterns-by-stops",
        base(json!({"stop_ids": vec!["A"; 10_000]})),
    )
    .await;
    assert_eq!(status, 200, "10 000 stop ids are allowed: {body}");

    let (status, body) = post_raw(&app, "/v1/patterns-by-stops", "{not json").await;
    assert_eq!(
        (status.as_u16(), error_code(&body)),
        (400, "invalid_request")
    );

    let request = axum::http::Request::post("/v1/patterns-by-stops")
        .body(axum::body::Body::from(base(json!({})).to_string()))
        .unwrap();
    let (status, _) = send(&app, request).await;
    assert_eq!(status, 200, "a missing Content-Type is tolerated");
}

#[tokio::test]
async fn trip_segments_cut_shapes_between_stops() {
    let app = fixture_app();
    let (status, body) = post(
        &app,
        "/v1/trip-segments",
        json!({"segments": [
            {"trip_id": "R1_0800", "from_index": 0, "to_index": 2},
            {"trip_id": "R1_0805_SLOW", "from_index": 0, "to_index": 1},
            {"trip_id": "R1_0805_SLOW", "from_index": 1, "to_index": 2},
            {"trip_id": "R1_BACK_0830", "from_index": 0, "to_index": 2},
            {"trip_id": "T1_SA_1000", "from_index": 0, "to_index": 1},
            {"trip_id": "X9_0800", "from_index": 1, "to_index": 2}
        ]}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let response: TripSegmentsResponse = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(response.segments.len(), 6);
    let (a, mid1, b, mid2, c) = (
        [12.2316, 45.4826],
        [12.235, 45.486],
        [12.24, 45.49],
        [12.245, 45.495],
        [12.25, 45.5],
    );
    assert_eq!(
        body["segments"][0],
        json!({
            "trip_id": "R1_0800", "from_index": 0, "to_index": 2, "stop_ids": ["A", "B", "C"],
            "geometry": {"type": "LineString", "coordinates": [a, mid1, b, mid2, c]},
            "from_shape": true,
            "realtime_state": "scheduled", "scheduled_departure": null, "scheduled_arrival": null,
            "stop_states": ["scheduled", "scheduled", "scheduled"], "alerts": [],
            "bicycles": true
        }),
        "cut by shape_dist_traveled"
    );
    assert_eq!(
        body["segments"][1]["geometry"]["coordinates"],
        json!([a, mid1, b]),
        "projected"
    );
    assert_eq!(
        body["segments"][2]["geometry"]["coordinates"],
        json!([b, mid2, c])
    );
    assert_eq!(body["segments"][2]["stop_ids"], json!(["B", "C"]));
    assert_eq!(
        body["segments"][3]["geometry"]["coordinates"],
        json!([c, b, a])
    );
    assert_eq!(body["segments"][3]["from_shape"], false);
    assert_eq!(body["segments"][4]["from_shape"], false);
    assert_eq!(
        body["segments"][5]["geometry"]["coordinates"],
        json!([b, mid2, c]),
        "distances in another unit than the shape's are not used"
    );

    let (status, body) = post(&app, "/v1/trip-segments", json!({"segments": []})).await;
    assert_eq!((status.as_u16(), body), (200, json!({"segments": []})));
}

#[tokio::test]
async fn a_later_stop_can_show_that_the_shape_uses_other_units() {
    // At B the wrong cut is still within 500 m. At C it is far away.
    let near = |s: String| {
        s.replace("45.4900,12.2400", "45.4850,12.2330")
            .replace("45.4860,12.2350", "45.4835,12.2322")
    };
    let feed = load_edited(&[("stops.txt", &near), ("shapes.txt", &near)]);
    let request = json!({"segments": [{"trip_id": "X9_0800", "from_index": 0, "to_index": 1}]});
    let (_, body) = post(&app(AppState::ready(feed)), "/v1/trip-segments", request).await;
    assert_eq!(
        body["segments"][0]["geometry"]["coordinates"][1],
        json!([12.2322, 45.4835])
    );
}

#[tokio::test]
async fn a_shape_that_misses_an_intermediate_stop_cannot_describe_the_ride() {
    let move_b = |s: String| s.replace("B,Bravo,45.4900", "B,Bravo,45.5900");
    let feed = load_edited(&[("stops.txt", &move_b)]);
    let request = json!({"segments": [{"trip_id": "R1_0800", "from_index": 0, "to_index": 2}]});
    let (_, body) = post(&app(AppState::ready(feed)), "/v1/trip-segments", request).await;
    let ride = &body["segments"][0];
    assert_eq!(ride["from_shape"], false);
    assert_eq!(ride["geometry"]["coordinates"][1], json!([12.24, 45.59]));
}

#[tokio::test]
async fn trip_segments_reject_bad_requests() {
    let app = fixture_app();
    let segment = |trip: &str, from: u32, to: u32| json!({"trip_id": trip, "from_index": from, "to_index": to});
    let cases = [
        (
            vec![segment("R1_0800", 0, 1), segment("NOPE", 0, 1)],
            404,
            "not_found",
        ),
        (vec![segment("R1_0800", 1, 1)], 400, "invalid_request"),
        (vec![segment("R1_0800", 2, 1)], 400, "invalid_request"),
        (vec![segment("R1_0800", 0, 3)], 400, "invalid_request"),
        (
            vec![segment("R1_0800", 0, 1); 201],
            413,
            "payload_too_large",
        ),
    ];
    for (segments, status, code) in cases {
        let (got, body) = post(&app, "/v1/trip-segments", json!({ "segments": segments })).await;
        assert_eq!((got.as_u16(), error_code(&body)), (status, code));
    }
    let (status, body) = post(
        &app,
        "/v1/trip-segments",
        json!({"segments": [{"trip_id": "R1_0800"}]}),
    )
    .await;
    assert_eq!(
        (status.as_u16(), error_code(&body)),
        (400, "invalid_request")
    );
    let (status, _) = post(
        &app,
        "/v1/trip-segments",
        json!({"segments": vec![segment("R1_0800", 0, 1); 200]}),
    )
    .await;
    assert_eq!(status, 200);
}

/// Content type and body of the 200 answer to a request with these headers.
async fn negotiated(
    app: &Router,
    uri: &str,
    headers: &[(&str, &str)],
    body: Option<Vec<u8>>,
) -> (String, Vec<u8>) {
    let mut request = match body {
        Some(_) => Request::post(uri),
        None => Request::get(uri),
    };
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::from(body.unwrap_or_default())).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200, "{uri}");
    let content_type = response.headers()["content-type"].to_str().unwrap().into();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX);
    (content_type, bytes.await.unwrap().to_vec())
}

/// The same question in every negotiation of contract 1.3: JSON unless the
/// client asks for rkyv of our schema, and the same value either way.
async fn assert_negotiates<B, T>(app: &Router, uri: &str, body: Option<B>)
where
    B: WireType,
    T: WireType + PartialEq + std::fmt::Debug,
{
    let rkyv = "application/x-rkyv";
    let json_body = body.as_ref().map(|b| serde_json::to_vec(b).unwrap());
    let (content_type, plain) = negotiated(app, uri, &[], json_body.clone()).await;
    assert_eq!(content_type, "application/json", "{uri}");
    let expected: T = serde_json::from_slice(&plain).unwrap();
    for headers in [
        &[("accept", "application/json")][..],
        &[("accept", "*/*"), ("x-tm-rkyv-schema", RKYV_SCHEMA)],
        &[("accept", rkyv)],
        &[("accept", rkyv), ("x-tm-rkyv-schema", "other")],
    ] {
        let answer = negotiated(app, uri, headers, json_body.clone()).await;
        assert_eq!(answer, (content_type.clone(), plain.clone()), "{headers:?}");
    }
    let binary = [
        ("accept", "application/x-rkyv, application/json;q=0.9"),
        ("x-tm-rkyv-schema", RKYV_SCHEMA),
        ("content-type", rkyv),
    ];
    let rkyv_body = body.as_ref().map(|b| encode(b).unwrap().to_vec());
    for (headers, body) in [(&binary[..2], json_body), (&binary[..], rkyv_body)] {
        let (content_type, bytes) = negotiated(app, uri, headers, body).await;
        assert_eq!(content_type, rkyv, "{uri}");
        let mut aligned = AlignedVec::new();
        aligned.extend_from_slice(&bytes);
        let archive = ValidatedArchive::<T>::new(aligned).unwrap();
        assert_eq!(archive.to_value().unwrap(), expected, "{uri}");
    }
}

#[tokio::test]
async fn every_endpoint_negotiates_rkyv() {
    let app = fixture_app();
    assert_negotiates::<(), FeedInfo>(&app, "/v1/feed", None).await;
    assert_negotiates::<(), StopsResponse>(&app, "/v1/stops", None).await;
    assert_negotiates::<(), RoutesResponse>(&app, "/v1/routes", None).await;
    let calendar = "/v1/calendar?from=2026-11-30&to=2026-12-25";
    assert_negotiates::<(), CalendarResponse>(&app, calendar, None).await;
    assert_negotiates::<(), AlertsResponse>(&app, "/v1/alerts", None).await;
    assert_negotiates::<(), VehiclesResponse>(&app, "/v1/vehicles", None).await;
    let request = PatternsByStopsRequest {
        stop_ids: vec!["A".into(), "D".into(), "NOPE".into()],
        date: date("2026-12-05"),
        from_time: hm(-1, 0),
        to_time: hm(12, 0),
        exclude_pattern_ids: vec!["R1:2".into()],
        alighting: false,
        realtime_version: None,
        bicycles: false,
    };
    assert_negotiates::<_, PatternsByStopsResponse>(&app, "/v1/patterns-by-stops", Some(request))
        .await;
    let segments: TripSegmentsRequest = serde_json::from_value(json!({"segments": [
        {"trip_id": "R1_0800", "from_index": 0, "to_index": 2},
    ]}))
    .unwrap();
    assert_negotiates::<_, TripSegmentsResponse>(&app, "/v1/trip-segments", Some(segments)).await;
    // The night to 2026-12-01, with trips of two service days.
    let next = DeparturesRequest {
        stop_ids: vec!["A".into(), "NOPE".into()],
        from: 1_796_079_600,
        to: 1_796_079_600 + 7200,
        max_per_line: None,
    };
    assert_negotiates::<_, DeparturesResponse>(&app, "/v1/departures", Some(next)).await;
}

#[tokio::test]
async fn bad_rkyv_bodies_are_json_errors() {
    let app = fixture_app();
    let too_large = vec![0; 2 * 1024 * 1024 + 1];
    for (schema, body, status, code) in [
        (RKYV_SCHEMA, vec![], 400, "invalid_request"),
        (RKYV_SCHEMA, b"{}".to_vec(), 400, "invalid_request"),
        ("other", vec![0; 64], 400, "invalid_request"),
        (RKYV_SCHEMA, too_large, 413, "payload_too_large"),
    ] {
        let request = Request::post("/v1/patterns-by-stops")
            .header("accept", "application/x-rkyv")
            .header("content-type", "application/x-rkyv")
            .header("x-tm-rkyv-schema", schema)
            .body(Body::from(body))
            .unwrap();
        let (got, body) = send(&app, request).await;
        assert_eq!((got.as_u16(), error_code(&body)), (status, code));
    }
}

#[tokio::test]
async fn unknown_paths_and_methods_are_json_404() {
    let app = fixture_app();
    for uri in ["/nope", "/v1", "/v1/routes/R1"] {
        let (status, body) = get(&app, uri).await;
        assert_eq!(
            (status.as_u16(), error_code(&body)),
            (404, "not_found"),
            "{uri}"
        );
    }
    let (status, body) = post(&app, "/v1/feed", json!({})).await;
    assert_eq!((status.as_u16(), error_code(&body)), (404, "not_found"));
    let (status, body) = get(&app, "/v1/patterns-by-stops").await;
    assert_eq!((status.as_u16(), error_code(&body)), (404, "not_found"));
}

#[test]
fn loads_the_same_feed_from_a_zip() {
    let dir = fixture_dir();
    let zip_path = std::env::temp_dir().join(format!("tm-graph-tiny-{}.zip", std::process::id()));
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".txt"))
        .collect();
    names.sort();
    for name in names {
        writer.start_file(format!("gtfs/{name}"), options).unwrap();
        writer
            .write_all(&std::fs::read(dir.join(&name)).unwrap())
            .unwrap();
    }
    writer.finish().unwrap();

    let from_zip = Feed::load(&zip_path, FeedMeta::new("tiny")).unwrap();
    let from_dir = load_fixture();
    std::fs::remove_file(&zip_path).unwrap();
    assert_eq!(from_zip.info.counts, from_dir.info.counts);
    assert_ne!(from_zip.info.feed_version, from_dir.info.feed_version);
    let ids = |feed: &Feed| {
        feed.patterns
            .iter()
            .map(|p| p.pattern_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&from_zip), ids(&from_dir));
}

#[test]
fn reports_missing_files_and_columns() {
    let error = |path: &std::path::Path| Feed::load(path, FeedMeta::new("x")).err().unwrap().0;
    let missing = error(std::path::Path::new("/nonexistent/gtfs.zip"));
    assert!(missing.starts_with("cannot read GTFS /nonexistent/gtfs.zip: "));
    assert!(missing.contains("scripts/fetch-data.sh"), "{missing}");

    let dir = copy_fixture();
    std::fs::write(dir.join("routes.txt"), "route_id,route_short_name\nR1,1\n").unwrap();
    let message = error(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(message, "routes.txt: missing required column route_type");
}

/// MOM Treviso ships only `calendar_dates.txt`: services must come from the
/// exceptions alone, and the validity from the added dates.
#[test]
fn loads_a_feed_with_only_calendar_dates() {
    let dir = copy_fixture();
    std::fs::remove_file(dir.join("calendar.txt")).unwrap();
    std::fs::write(
        dir.join("calendar_dates.txt"),
        "service_id,date,exception_type\nWK,20261130,1\nWK,20261201,1\nSA,20261205,1\nHOL,19700101,1\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("feed_info.txt"),
        "feed_publisher_name,feed_publisher_url,feed_lang,feed_start_date\nP,http://p,it,20261101\n",
    )
    .unwrap();
    let feed = Feed::load(&dir, FeedMeta::new("mom-treviso"));
    std::fs::remove_dir_all(&dir).unwrap();
    let feed = feed.expect("loads without calendar.txt");
    assert_eq!(feed.info.feed_id, "mom-treviso");
    assert_eq!(
        (
            feed.info.valid_from.to_string(),
            feed.info.valid_to.to_string()
        ),
        ("2026-11-30".into(), "2026-12-05".into()),
        "the 1970 placeholder of HOL lies before feed_start_date"
    );
    let days = tm_graph::query::calendar_days(
        &feed,
        "2026-11-30".parse().unwrap(),
        Some("2026-12-02".parse().unwrap()),
    )
    .unwrap();
    let services: Vec<Vec<String>> = days.days.iter().map(|d| d.service_ids.clone()).collect();
    assert_eq!(
        services,
        [vec!["WK".to_string()], vec!["WK".into()], vec![]]
    );
    assert_eq!(days.days[0].trip_count, 7);
}
