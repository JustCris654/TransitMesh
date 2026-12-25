//! A graph that polls a GTFS Realtime server, from the message to the answers.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Router,
};
use chrono::{NaiveDate, Utc};
use common::{assert_pattern_invariants, get as get_json, hm, load_fixture, post};
use prost::Message;
use serde_json::{json, Value};
use tm_contract::graph::PatternsByStopsResponse;
use tm_graph::{
    app,
    realtime::{
        gtfs_rt::{self, proto},
        poll,
    },
    AppState,
};

use proto::trip_descriptor::ScheduleRelationship as Trip;
use proto::trip_update::stop_time_update::ScheduleRelationship as Stop;

/// The unix time of midnight in Rome on Wednesday 2026-12-02.
const MIDNIGHT: i64 = 1_796_166_000;

#[derive(Default)]
struct Server {
    status: StatusCode,
    body: Vec<u8>,
    polls: u32,
    not_modified: u32,
}

type Shared = Arc<Mutex<Server>>;

async fn serve(State(server): State<Shared>, headers: HeaderMap) -> Response {
    let mut server = server.lock().unwrap();
    server.polls += 1;
    if server.status != StatusCode::OK {
        return server.status.into_response();
    }
    let etag = format!("\"{}\"", server.body.len());
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v == etag.as_str()) {
        server.not_modified += 1;
        return StatusCode::NOT_MODIFIED.into_response();
    }
    ([(header::ETAG, etag)], server.body.clone()).into_response()
}

fn trip(trip_id: &str, start_date: &str, relationship: Trip) -> proto::TripDescriptor {
    proto::TripDescriptor {
        trip_id: Some(trip_id.into()),
        start_date: Some(start_date.into()),
        schedule_relationship: Some(relationship as i32),
        ..Default::default()
    }
}

fn event(time: Option<i32>, delay: Option<i32>) -> Option<proto::trip_update::StopTimeEvent> {
    Some(proto::trip_update::StopTimeEvent {
        time: time.map(|t| MIDNIGHT + i64::from(t)),
        delay,
        ..Default::default()
    })
}

fn call(sequence: u32, delay: i32) -> proto::trip_update::StopTimeUpdate {
    proto::trip_update::StopTimeUpdate {
        stop_sequence: Some(sequence),
        arrival: event(None, Some(delay)),
        ..Default::default()
    }
}

fn message(published: i64, entities: Vec<proto::FeedEntity>) -> Vec<u8> {
    let message = proto::FeedMessage {
        header: proto::FeedHeader {
            gtfs_realtime_version: "2.0".into(),
            timestamp: Some(published as u64),
            ..Default::default()
        },
        entity: entities,
    };
    message.encode_to_vec()
}

fn trip_update(
    trip: proto::TripDescriptor,
    calls: Vec<proto::trip_update::StopTimeUpdate>,
) -> proto::FeedEntity {
    proto::FeedEntity {
        id: format!("update of {}", trip.trip_id()),
        trip_update: Some(Box::new(proto::TripUpdate {
            trip,
            stop_time_update: calls,
            ..Default::default()
        })),
        ..Default::default()
    }
}

/// Added runs count only when they are near.
fn today() -> NaiveDate {
    Utc::now().with_timezone(&chrono_tz::Europe::Rome).date_naive()
}

fn alert(id: &str, about: proto::EntitySelector) -> proto::FeedEntity {
    let texts = [("en", "Stop closed"), ("it", "Fermata chiusa")];
    proto::FeedEntity {
        id: id.into(),
        alert: Some(Box::new(proto::Alert {
            informed_entity: vec![about],
            effect: Some(proto::alert::Effect::ModifiedService as i32),
            header_text: Some(proto::TranslatedString {
                translation: texts
                    .map(|(language, text)| proto::translated_string::Translation {
                        text: text.into(),
                        language: Some(language.into()),
                    })
                    .to_vec(),
            }),
            ..Default::default()
        })),
        ..Default::default()
    }
}

fn entities() -> Vec<proto::FeedEntity> {
    let day = "20261202";
    let now = (Utc::now().timestamp() - MIDNIGHT) as i32;
    let added = |stop: &str, time| proto::trip_update::StopTimeUpdate {
        stop_id: Some(stop.into()),
        departure: event(Some(time), None),
        ..Default::default()
    };
    let mut whole_trip = trip_update(trip("R1_0810_FAST", day, Trip::Scheduled), vec![]);
    whole_trip.trip_update.as_mut().unwrap().delay = Some(120);
    let about_run = |trip| proto::EntitySelector {
        trip: Some(trip),
        ..Default::default()
    };
    vec![
        trip_update(trip("R1_0800", day, Trip::Scheduled), vec![call(2, 900)]),
        trip_update(trip("R1_0805_SLOW", day, Trip::Canceled), vec![]),
        trip_update(
            trip("R1_0900", day, Trip::Scheduled),
            vec![proto::trip_update::StopTimeUpdate {
                stop_sequence: Some(20),
                schedule_relationship: Some(Stop::Skipped as i32),
                ..Default::default()
            }],
        ),
        trip_update(trip("R1_LATE", "20261201", Trip::Scheduled), vec![call(1, 600)]),
        trip_update(
            proto::TripDescriptor {
                route_id: Some("R1".into()),
                ..trip("EXTRA", &today().format("%Y%m%d").to_string(), Trip::New)
            },
            vec![added("A", now), added("C", now + 900)],
        ),
        whole_trip,
        proto::FeedEntity {
            id: "7".into(),
            vehicle: Some(Box::new(proto::VehiclePosition {
                trip: Some(trip("R1_0800", day, Trip::Scheduled)),
                position: Some(proto::Position {
                    latitude: 45.49,
                    longitude: 12.24,
                    ..Default::default()
                }),
                ..Default::default()
            })),
            ..Default::default()
        },
        alert(
            "closed",
            proto::EntitySelector {
                agency_id: Some("TA".into()),
                route_id: Some("R1".into()),
                stop_id: Some("B".into()),
                ..Default::default()
            },
        ),
        alert("one night", about_run(trip("R1_LATE", "20261201", Trip::Scheduled))),
        // Does not say which run.
        alert(
            "no run",
            about_run(proto::TripDescriptor {
                start_time: Some("08:00:00".into()),
                ..Default::default()
            }),
        ),
    ]
}

/// Departures from A on 2026-12-02: trip, service date, times.
async fn departures(app: &Router) -> Vec<Value> {
    let body = json!({"stop_ids": ["A"], "date": "2026-12-02", "from_time": 0, "to_time": hm(12, 0)});
    let (status, body) = post(app, "/v1/patterns-by-stops", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let response: PatternsByStopsResponse = serde_json::from_value(body).unwrap();
    assert_pattern_invariants(&response);
    let mut trips: Vec<_> = response.patterns.iter().flat_map(|p| &p.trips).collect();
    trips.sort_by_key(|t| (t.departures[0], &t.trip_id));
    trips
        .iter()
        .map(|t| json!([t.trip_id, t.service_date, t.departures]))
        .collect()
}

#[tokio::test]
async fn no_data_withdraws_an_earlier_prediction() {
    let now = MIDNIGHT + i64::from(hm(8, 2));
    let state = AppState::ready(load_fixture());
    let report = |at_b| {
        let calls = vec![at_b, call(3, 300)];
        let bus = trip_update(trip("R1_0800", "20261202", Trip::Scheduled), calls);
        let body = message(now, vec![bus]);
        let now = chrono::DateTime::from_timestamp(now, 0).unwrap();
        state.set_realtime(&[Arc::new(gtfs_rt::read(&body, now).unwrap())], now);
    };
    report(call(2, 300));
    report(proto::trip_update::StopTimeUpdate {
        stop_sequence: Some(2),
        schedule_relationship: Some(Stop::NoData as i32),
        ..Default::default()
    });
    let (_, trip) = get_json(&app(state), "/v1/trips/R1_0800?date=2026-12-02").await;
    assert_eq!(trip["stop_times"][1]["realtime_state"], "scheduled");
}

#[tokio::test]
async fn the_assigned_platform_is_also_the_last_stop() {
    use proto::trip_update::stop_time_update::StopTimeProperties;
    let mut feed = load_fixture();
    let last = &mut feed.stops[feed.stop_by_id["C"] as usize].stop;
    last.parent_station = Some("STA".into());
    let state = AppState::ready(feed);
    let first = proto::trip_update::StopTimeUpdate {
        stop_sequence: Some(1),
        schedule_relationship: Some(Stop::NoData as i32),
        stop_time_properties: Some(StopTimeProperties {
            assigned_stop_id: Some("C".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let bus = trip_update(trip("R1_0800", "20261202", Trip::Scheduled), vec![first]);
    let now = chrono::DateTime::from_timestamp(MIDNIGHT, 0).unwrap();
    let snapshot = gtfs_rt::read(&message(MIDNIGHT, vec![bus]), now).unwrap();
    state.set_realtime(&[Arc::new(snapshot)], now);
    let (_, detail) = get_json(&app(state), "/v1/trips/R1_0800?date=2026-12-02").await;
    let first = &detail["stop_times"][0];
    assert_eq!(first["stop"]["stop_id"], "C");
    assert_eq!(first["scheduled_stop_id"], "A");

    // An ordinary stop ID with a wrong sequence is not an assignment.
    let mut feed = load_fixture();
    feed.stops[feed.stop_by_id["B"] as usize]
        .stop
        .parent_station = Some("STA".into());
    let state = AppState::ready(feed);
    let mut at_b = call(1, 300);
    at_b.stop_id = Some("B".into());
    let bus = trip_update(trip("R1_0800", "20261202", Trip::Scheduled), vec![at_b]);
    let snapshot = gtfs_rt::read(&message(MIDNIGHT, vec![bus]), now).unwrap();
    state.set_realtime(&[Arc::new(snapshot)], now);
    let (_, trip) = get_json(&app(state), "/v1/trips/R1_0800?date=2026-12-02").await;
    assert_eq!(trip["stop_times"][0]["stop"]["stop_id"], "A");
    assert_eq!(trip["stop_times"][1]["realtime_departure"], hm(8, 15));
}

/// Returns after the server has answered two more requests: the first answer
/// is in use by then.
async fn two_polls(server: &Shared) {
    let target = server.lock().unwrap().polls + 2;
    while server.lock().unwrap().polls < target {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn polls_a_server_and_answers_with_what_it_says() {
    let server = Shared::default();
    let set = |status, body| {
        let mut server = server.lock().unwrap();
        (server.status, server.body) = (status, body);
    };
    set(StatusCode::OK, message(Utc::now().timestamp(), entities()));
    let router = Router::new()
        .route("/old", get(|| async { Redirect::permanent("/feed") }))
        .route("/feed", get(serve))
        .with_state(server.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });

    let state = AppState::ready(load_fixture());
    let app = app(state.clone());
    let source = format!("gtfs-rt=http://{address}/old").parse().unwrap();
    tokio::spawn(poll::run(state, vec![source], Duration::from_millis(20)));
    two_polls(&server).await;

    let predicted = departures(&app).await;
    let run = |id, date, times: &[(i32, i32)]| {
        json!([id, date, times.iter().map(|&(h, m)| hm(h, m)).collect::<Vec<_>>()])
    };
    assert_eq!(
        predicted,
        [
            run("R1_0035_FAST", "2026-12-02", &[(0, 35), (0, 40), (0, 50)]),
            run("R1_LATE", "2026-12-01", &[(0, 40), (0, 55), (1, 10)]),
            run("R1_0800", "2026-12-02", &[(8, 0), (8, 25), (8, 35)]),
            run("R1_0810_FAST", "2026-12-02", &[(8, 12), (8, 17), (8, 27)]),
            run("R1_0900", "2026-12-02", &[(9, 0), (9, 10), (9, 20)]),
        ]
    );
    let (_, extra) = get_json(&app, &format!("/v1/trips/EXTRA?date={}", today())).await;
    assert_eq!(extra["realtime_state"], "added");
    let (_, alerts) = get_json(&app, "/v1/alerts").await;
    assert_eq!(alerts["alerts"].as_array().unwrap().len(), 1);
    assert_eq!(alerts["alerts"][0]["header"], "Fermata chiusa");
    let target = json!({
        "agency_name": "Tiny Transit", "route_id": "R1", "trip_id": null, "stop_id": "B"
    });
    assert_eq!(alerts["alerts"][0]["targets"], json!([target]));
    // The run of that date leaves at 00:30 of the next one.
    for (date, ids) in [("2026-12-01", json!(["one night"])), ("2026-12-02", json!([]))] {
        let (_, trip) = get_json(&app, &format!("/v1/trips/R1_LATE?date={date}")).await;
        let alerts = trip["alerts"].as_array().unwrap().iter();
        let ids_there: Vec<_> = alerts.map(|a| &a["alert_id"]).filter(|&id| id != "closed").collect();
        assert_eq!(json!(ids_there), ids, "{date}");
    }
    let (_, vehicles) = get_json(&app, "/v1/vehicles").await;
    assert_eq!(vehicles["vehicles"][0]["vehicle_id"], "7");
    assert_eq!(vehicles["vehicles"][0]["route_id"], "R1");
    assert!(server.lock().unwrap().not_modified > 0);

    // An error, a body that is no message and a message that nobody renews
    // leave the last state.
    let old = Utc::now().timestamp() - 3600;
    for (status, body) in [
        (StatusCode::INTERNAL_SERVER_ERROR, vec![]),
        (StatusCode::OK, b"<html>".to_vec()),
        (StatusCode::OK, message(old, entities()[..1].to_vec())),
    ] {
        set(status, body);
        two_polls(&server).await;
        assert_eq!(departures(&app).await, predicted);
    }

    // An empty message leaves the predictions for a while, and nothing else.
    set(StatusCode::OK, message(Utc::now().timestamp(), vec![]));
    two_polls(&server).await;
    let mut left = predicted;
    left.insert(3, run("R1_0805_SLOW", "2026-12-02", &[(8, 5), (8, 20), (8, 40)]));
    assert_eq!(departures(&app).await, left);
    let (_, alerts) = get_json(&app, "/v1/alerts").await;
    assert_eq!(alerts["alerts"], json!([]));
}

#[test]
fn an_empty_message_is_as_old_as_it_says() {
    let now = Utc::now();
    let (at, old) = (now.timestamp(), now.timestamp() - 3600);
    let renewed_at = |published, entities| {
        gtfs_rt::read(&message(published, entities), now).unwrap().renewed_at
    };
    assert_eq!(renewed_at(old, vec![]), old);
    assert_eq!(renewed_at(at + 3600, vec![]), at);
    assert_eq!(renewed_at(0, vec![]), at);
    assert_eq!(renewed_at(old, vec![alert("closed", Default::default())]), at);
}
