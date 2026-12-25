//! Real-time state over the tiny fixture, through the HTTP API.

mod common;

use std::sync::Arc;

use axum::{http::StatusCode, Router};
use chrono::{DateTime, NaiveDate, Utc};
use common::*;
use serde_json::{json, Value};
use tm_contract::graph::{PatternTrip, PatternsByStopsResponse};
use tm_contract::Mode;
use tm_graph::{
    app,
    realtime::{
        Alert, AlertTarget, CallUpdate, Effect, Prediction, Snapshot, TripChange, TripRef, TripUpdate,
        Vehicle,
    },
    AppState, Feed,
};

/// A Wednesday on which `WK` runs, and the unix time of its midnight in Rome.
const DATE: &str = "2026-12-02";
const MIDNIGHT: i64 = 1_796_166_000;

fn date(raw: &str) -> NaiveDate {
    raw.parse().unwrap()
}

fn at(seconds: i32) -> Option<Prediction> {
    Some(Prediction::At(MIDNIGHT + i64::from(seconds)))
}

fn call(stop_sequence: u32, arrival: Option<Prediction>) -> CallUpdate {
    CallUpdate {
        stop_sequence: Some(stop_sequence),
        arrival,
        ..CallUpdate::default()
    }
}

fn update(trip_id: &str, start_date: Option<&str>, calls: Vec<CallUpdate>) -> TripUpdate {
    TripUpdate {
        trip: TripRef {
            trip_id: Some(trip_id.into()),
            start_date: start_date.map(date),
            ..TripRef::default()
        },
        change: TripChange::Updated,
        calls,
    }
}

/// In force as long as it is published.
fn alert(alert_id: &str, targets: Vec<AlertTarget>) -> Alert {
    Alert {
        alert_id: alert_id.into(),
        header: alert_id.into(),
        description: String::new(),
        url: None,
        effect: Effect::Other,
        active: vec![],
        targets,
    }
}

fn alert_ids(answer: &Value) -> Vec<&str> {
    let alerts = answer["alerts"].as_array().unwrap();
    alerts.iter().map(|a| a["alert_id"].as_str().unwrap()).collect()
}

fn apply(state: &AppState, now: i32, snapshot: Snapshot) {
    let now = DateTime::<Utc>::from_timestamp(MIDNIGHT + i64::from(now), 0).unwrap();
    state.set_realtime(&[Arc::new(snapshot)], now);
}

/// A state that has every kind of change on [`DATE`].
fn busy_day() -> Snapshot {
    let added = |stop: &str, time| CallUpdate {
        stop_id: Some(stop.into()),
        arrival: at(time),
        ..CallUpdate::default()
    };
    Snapshot {
        at: 0,
        renewed_at: 0,
        trips: vec![
            // 15 minutes late from B on: the trips behind it are faster now.
            update("R1_0800", Some(DATE), vec![call(2, at(hm(8, 25)))]),
            TripUpdate {
                change: TripChange::Canceled,
                ..update("R1_0805_SLOW", Some(DATE), vec![])
            },
            // B has the sequence number 20.
            update(
                "R1_0900",
                Some(DATE),
                vec![CallUpdate {
                    skipped: true,
                    ..call(20, None)
                }],
            ),
            // Began the evening before and leaves A at 00:30.
            update(
                "R1_LATE",
                Some("2026-12-01"),
                vec![call(1, Some(Prediction::Delay(600)))],
            ),
            TripUpdate {
                trip: TripRef {
                    trip_id: Some("EXTRA".into()),
                    route_id: Some("R1".into()),
                    ..TripRef::default()
                },
                change: TripChange::Added,
                calls: vec![added("A", hm(8, 50)), added("C", hm(9, 5))],
            },
            update("UNKNOWN", Some(DATE), vec![call(1, at(hm(8, 0)))]),
        ],
        vehicles: vec![Vehicle {
            vehicle_id: "bus 7".into(),
            label: Some("7".into()),
            lat: 45.49,
            lon: 12.24,
            bearing: Some(90.0),
            trip: Some(TripRef {
                trip_id: Some("R1_0800".into()),
                ..TripRef::default()
            }),
            stop_id: Some("B".into()),
            stop_sequence: None,
            measured_at: MIDNIGHT + i64::from(hm(8, 20)),
        }],
        alerts: vec![
            Alert {
                active: vec![(
                    Some(MIDNIGHT + i64::from(hm(9, 0))),
                    Some(MIDNIGHT + i64::from(hm(24, 0))),
                )],
                ..alert("strike", vec![AlertTarget {
                    agency_id: Some("TA".into()),
                    ..AlertTarget::default()
                }])
            },
            alert("station", vec![AlertTarget {
                stop_id: Some("STA".into()),
                ..AlertTarget::default()
            }]),
            alert("closed", vec![
                AlertTarget {
                    route_id: Some("R1".into()),
                    stop_id: Some("B".into()),
                    ..AlertTarget::default()
                },
                AlertTarget {
                    trip_id: Some("R1_0900".into()),
                    stop_id: Some("C".into()),
                    ..AlertTarget::default()
                },
            ]),
            alert("trams", vec![AlertTarget {
                route_type: Some(0),
                ..AlertTarget::default()
            }]),
            // The feed has none.
            alert("ferries", vec![AlertTarget {
                route_type: Some(4),
                ..AlertTarget::default()
            }]),
        ],
    }
}

async fn patterns(app: &Router, body: Value) -> PatternsByStopsResponse {
    let (status, body) = post(app, "/v1/patterns-by-stops", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let response = serde_json::from_value(body).unwrap();
    assert_pattern_invariants(&response);
    response
}

/// The whole of [`DATE`] and the night after it, from stop A.
fn all_day() -> Value {
    json!({"stop_ids": ["A"], "date": DATE, "from_time": 0, "to_time": hm(30, 0)})
}

/// Every run of a trip in the answer.
fn runs<'a>(response: &'a PatternsByStopsResponse, trip_id: &str) -> Vec<&'a PatternTrip> {
    let trips = response.patterns.iter().flat_map(|p| &p.trips);
    trips.filter(|t| t.trip_id == trip_id).collect()
}

#[tokio::test]
async fn patterns_have_the_best_known_times() {
    let (state, app) = start(load_fixture());
    let timetable = patterns(&app, all_day()).await;
    assert_eq!(timetable.realtime_version, None);
    apply(&state, hm(8, 0), busy_day());

    let response = patterns(&app, all_day()).await;
    assert!(response.realtime_version.is_some());
    let one = |trip_id| match runs(&response, trip_id)[..] {
        [run] => run,
        ref runs => panic!("{trip_id}: {} runs", runs.len()),
    };
    // The delay goes on to C, and does not touch A.
    let times = [hm(8, 0), hm(8, 25), hm(8, 35)];
    assert_eq!(one("R1_0800").departures, times);
    assert_eq!(one("R1_0800").arrivals, times);
    assert_eq!(one("R1_0810_FAST").arrivals, [hm(8, 10), hm(8, 15), hm(8, 25)]);
    assert!(runs(&response, "R1_0805_SLOW").is_empty());
    assert_eq!(one("EXTRA").departures, [hm(8, 50), hm(9, 5)]);
    assert_eq!(one("EXTRA").headsign.as_deref(), Some("Charlie"));

    // The stops keep their positions when one is skipped.
    let express = response.patterns.iter();
    let express = express
        .filter(|p| p.trips[0].trip_id == "R1_0900")
        .collect::<Vec<_>>();
    assert_eq!(express.len(), 1);
    assert_eq!(express[0].stop_ids, ["A", "B", "C"]);
    assert_eq!((&express[0].no_pickup[..], &express[0].no_drop_off[..]), (&[1][..], &[1][..]));

    // Only the run of the evening before is late.
    let late: Vec<_> = runs(&response, "R1_LATE")
        .iter()
        .map(|r| (r.service_date.to_string(), r.departures[0]))
        .collect();
    assert_eq!(late.len(), 2, "{late:?}");
    assert!(late.contains(&("2026-12-01".into(), hm(0, 40))));
    assert!(late.contains(&(DATE.into(), hm(24, 30))));

    // From B nothing takes the run that skips it. The window is about the new
    // times: at 08:20 the delayed trip can still be boarded.
    let body = json!({"stop_ids": ["B"], "date": DATE, "from_time": hm(8, 30), "to_time": hm(9, 30)});
    let from_b = patterns(&app, body).await;
    assert_eq!(runs(&from_b, "R1_0800").len(), 1);
    assert!(runs(&from_b, "R1_0900").is_empty());

    // A search back in time from C asks for what can be left there.
    let body = json!({
        "stop_ids": ["C"], "date": DATE, "from_time": hm(8, 0), "to_time": hm(8, 30), "alighting": true
    });
    let to_c = patterns(&app, body).await;
    assert_eq!(runs(&to_c, "R1_0800")[0].arrivals, times);
    assert_eq!(runs(&to_c, "R1_0810_FAST").len(), 1);
    assert!(runs(&to_c, "R1_BACK_0830").is_empty());

    // Another day has its timetable.
    let next = json!({"stop_ids": ["A"], "date": "2026-12-09", "from_time": 0, "to_time": hm(24, 0)});
    let next = patterns(&app, next).await;
    assert_eq!(runs(&next, "R1_0800")[0].departures, [hm(8, 0), hm(8, 10), hm(8, 20)]);
    assert_eq!(runs(&next, "R1_0805_SLOW").len(), 1);
}

#[tokio::test]
async fn a_search_keeps_the_state_it_began_with() {
    let (state, app) = start(load_fixture());
    let late = |minutes| Snapshot {
        trips: vec![update(
            "R1_0800",
            Some(DATE),
            vec![call(1, Some(Prediction::Delay(minutes * 60)))],
        )],
        ..Snapshot::default()
    };
    apply(&state, hm(8, 0), late(5));
    let first = patterns(&app, all_day()).await;
    apply(&state, hm(8, 1), late(30));

    let mut round = all_day();
    round["realtime_version"] = json!(first.realtime_version);
    let same = patterns(&app, round.clone()).await;
    assert_eq!(same, first);
    let held: Vec<_> = first.patterns.iter().map(|p| &p.pattern_id).collect();
    round["exclude_pattern_ids"] = json!(held);
    assert_eq!(patterns(&app, round.clone()).await.patterns, []);

    // Two states later the graph has forgotten it, and answers all the same.
    apply(&state, hm(8, 2), late(40));
    let current = patterns(&app, round).await;
    assert_ne!(current.realtime_version, first.realtime_version);
    assert_eq!(runs(&current, "R1_0800")[0].departures[0], hm(8, 40));
}

#[tokio::test]
async fn predictions_follow_the_specification() {
    let (state, app) = start(load_fixture());
    let delay = |s| Some(Prediction::Delay(s));
    apply(
        &state,
        hm(0, 20),
        Snapshot {
            trips: vec![
                // Without a date: of the runs of 12-01, 12-02 and 12-03 the one
                // that leaves in ten minutes.
                update("R1_LATE", None, vec![call(1, delay(60))]),
                // At B before it leaves A.
                update("R1_0800", Some(DATE), vec![call(2, at(hm(7, 50)))]),
                // C before B, and no data from C on.
                update("R1_0810_FAST", Some(DATE), vec![call(2, at(hm(8, 50))), call(3, None)]),
                // Late at A, nothing for B, nearly on time at C.
                update("R1_0805_SLOW", Some(DATE), vec![call(1, delay(1500)), call(3, delay(120))]),
                // An impossible time at B does not end the delay from A.
                update(
                    "R1_0900",
                    Some(DATE),
                    vec![call(10, delay(300)), call(20, at(hm(33, 10)))],
                ),
                // By route and start, as the feed does not have the id. By
                // stop, with one stop left to serve.
                TripUpdate {
                    trip: TripRef {
                        trip_id: Some("V2_BACK_0830".into()),
                        route_id: Some("R1".into()),
                        direction_id: Some(1),
                        start_date: Some(date(DATE)),
                        start_time: Some(hm(8, 30)),
                        ..TripRef::default()
                    },
                    change: TripChange::Updated,
                    calls: ["B", "A"]
                        .map(|stop| CallUpdate {
                            stop_id: Some(stop.into()),
                            skipped: true,
                            ..CallUpdate::default()
                        })
                        .to_vec(),
                },
            ],
            ..Snapshot::default()
        },
    );
    let mut body = all_day();
    body["stop_ids"] = json!(["A", "C"]);
    let response = patterns(&app, body).await;
    let late: Vec<_> = runs(&response, "R1_LATE")
        .iter()
        .map(|r| r.departures[0])
        .collect();
    assert!(late.contains(&hm(0, 31)) && late.contains(&hm(24, 30)), "{late:?}");
    let departures = |trip_id| &runs(&response, trip_id)[0].departures;
    assert_eq!(departures("R1_0800"), &[hm(8, 0), hm(8, 0), hm(8, 10)]);
    assert_eq!(departures("R1_0810_FAST"), &[hm(8, 10), hm(8, 50), hm(8, 50)]);
    assert_eq!(departures("R1_0805_SLOW"), &[hm(8, 30), hm(8, 42), hm(8, 42)]);
    assert_eq!(departures("R1_0900"), &[hm(9, 5), hm(9, 15), hm(9, 25)]);
    assert!(runs(&response, "R1_BACK_0830").is_empty());
}

/// What a source says about `R1_0800`: A 8:00, B 8:10, C 8:20. The vehicle names the stop
/// `named`, and is `way` stops from A.
fn seen(calls: &[(u32, i32)], place: Option<(u32, f64)>) -> Snapshot {
    let calls = calls.iter().map(|&(sequence, time)| call(sequence, at(time)));
    let run = update("R1_0800", Some(DATE), calls.collect());
    let vehicle = |(named, way): (u32, f64)| {
        let stops = [(45.4826, 12.2316), (45.49, 12.24), (45.5, 12.25)];
        let (from, to) = (stops[(way as usize).min(1)], stops[(way as usize).min(1) + 1]);
        let part = way - (way as usize).min(1) as f64;
        Vehicle {
            trip: Some(run.trip.clone()),
            stop_id: None,
            stop_sequence: Some(named),
            lat: from.0 + part * (to.0 - from.0),
            lon: from.1 + part * (to.1 - from.1),
            // A clock that is ahead: seen now.
            measured_at: MIDNIGHT + i64::from(hm(24, 0)),
            ..busy_day().vehicles.remove(0)
        }
    };
    Snapshot {
        vehicles: place.map(vehicle).into_iter().collect(),
        trips: vec![run],
        ..Snapshot::default()
    }
}

/// The fixture with one part of `stop_times.txt` replaced.
fn feed_with(old: &str, new: &str) -> Feed {
    load_edited(&[("stop_times.txt", &|text| text.replace(old, new))])
}

fn start(feed: Feed) -> (AppState, Router) {
    let state = AppState::ready(feed);
    (state.clone(), app(state))
}

/// The departures of `R1_0800`.
async fn departures(app: &Router) -> Vec<i32> {
    let response = patterns(app, all_day()).await;
    runs(&response, "R1_0800")[0].departures.clone()
}

#[tokio::test]
async fn a_stop_that_was_passed_keeps_its_time() {
    // It leaves A early, which only its position tells, and B comes later in every answer.
    // For ten minutes the source does not have the run.
    let (state, app) = start(load_fixture());
    apply(&state, hm(7, 50), seen(&[(1, hm(7, 53)), (2, hm(7, 55))], Some((1, 0.0))));
    assert_eq!(departures(&app).await, [hm(8, 0), hm(8, 2), hm(8, 12)]);
    apply(&state, hm(7, 54), seen(&[(2, hm(7, 56))], Some((2, 0.5))));
    assert_eq!(departures(&app).await[0], hm(7, 54));
    for now in [hm(7, 55), hm(8, 5)] {
        apply(&state, now, Snapshot::default());
    }
    apply(&state, hm(8, 6), seen(&[(2, hm(8, 7))], Some((2, 0.5))));
    assert_eq!(departures(&app).await[0], hm(7, 54));
    // After midnight a source can put a time that has gone by a day too late.
    apply(&state, hm(8, 7), seen(&[(2, hm(32, 6))], Some((2, 0.5))));
    assert_eq!(departures(&app).await[0], hm(7, 54));
    // The source brings the stop back: it was not passed.
    apply(&state, hm(8, 8), seen(&[(1, hm(8, 9)), (2, hm(8, 12))], Some((1, 0.0))));
    assert_eq!(departures(&app).await[0], hm(8, 9));

    // The graph has just started: only the position tells that it has left A.
    let (state, app) = start(load_fixture());
    apply(&state, hm(7, 54), seen(&[(3, hm(8, 6))], Some((2, 0.5))));
    assert_eq!(departures(&app).await[0], hm(7, 54));
    apply(&state, hm(7, 56), seen(&[(3, hm(8, 9))], Some((2, 0.5))));
    assert_eq!(departures(&app).await[0], hm(7, 54));

    // B left the board early. NO_DATA behind the bus cannot put it back.
    let (state, app) = start(load_fixture());
    apply(&state, hm(8, 6), seen(&[(2, hm(8, 7))], None));
    let mut withdrawn = seen(&[(3, hm(8, 17))], None);
    withdrawn.trips[0].calls.insert(0, call(2, None));
    apply(&state, hm(8, 8), withdrawn);
    assert_eq!(departures(&app).await[1], hm(8, 7));

    // The positions fail while the bus is at A, and then it passes B.
    let (state, app) = start(load_fixture());
    let failing = |calls: &[(u32, i32)]| {
        let mut answer = seen(calls, Some((1, 0.0)));
        answer.vehicles[0].measured_at = MIDNIGHT + i64::from(hm(8, 1));
        answer
    };
    apply(&state, hm(8, 1), failing(&[(2, hm(8, 11)), (3, hm(8, 21))]));
    apply(&state, hm(8, 13), failing(&[(3, hm(8, 22))]));
    assert_eq!(departures(&app).await[1], hm(8, 11));

    // In the end the source has only one delay for the run.
    let (state, app) = start(load_fixture());
    apply(&state, hm(7, 52), seen(&[(1, hm(7, 53)), (2, hm(8, 3))], Some((1, 0.0))));
    let one_delay = |place| {
        let mut answer = seen(&[], place);
        answer.trips[0].calls = vec![CallUpdate {
            arrival: Some(Prediction::Delay(-240)),
            ..CallUpdate::default()
        }];
        answer
    };
    // Then its position is gone too.
    for (now, place) in [(hm(8, 1), Some((3, 1.5))), (hm(8, 17), None)] {
        apply(&state, now, one_delay(place));
        assert_eq!(departures(&app).await, [hm(8, 0), hm(8, 1), hm(8, 16)]);
    }

    // It left A when planned: that was a prediction too.
    let (state, app) = start(load_fixture());
    apply(&state, hm(7, 59), seen(&[(1, hm(8, 0)), (2, hm(8, 10))], Some((1, 0.0))));
    apply(&state, hm(8, 1), seen(&[(2, hm(8, 10))], Some((2, 0.5))));
    let (_, trip) = get(&app, &format!("/v1/trips/R1_0800?date={DATE}")).await;
    assert_eq!(trip["stop_times"][0]["realtime_state"], "updated");
}

/// Whatever the source predicts, and whichever stop the position names.
#[tokio::test]
async fn the_place_of_the_vehicle_tells_which_stops_it_has_left() {
    // Half-way to B, with an old prediction for A.
    for named in [1, 2] {
        let (state, app) = start(load_fixture());
        apply(&state, hm(8, 4), seen(&[(1, hm(8, 9)), (2, hm(8, 16))], Some((named, 0.5))));
        assert_eq!(departures(&app).await, [hm(8, 0), hm(8, 16), hm(8, 26)]);
    }
    // Still at A, and still at B.
    for named in [1, 2] {
        let (state, app) = start(load_fixture());
        apply(&state, hm(8, 3), seen(&[(1, hm(8, 1)), (2, hm(8, 13))], Some((named, 0.0))));
        assert_eq!(departures(&app).await[0], hm(8, 4));
        apply(&state, hm(8, 14), seen(&[(3, hm(8, 25))], Some((named + 1, 1.0))));
        assert_eq!(departures(&app).await, [hm(8, 4), hm(8, 14), hm(8, 25)]);
        let (_, trip) = get(&app, &format!("/v1/trips/R1_0800?date={DATE}")).await;
        assert_eq!(trip["stop_times"][1]["realtime_arrival"], hm(8, 13), "it is there");
    }
    // It is not yet at B when the source predicts, half-way and just before, and stands there.
    let (state, app) = start(load_fixture());
    for (now, way, earliest) in [(hm(8, 15), 0.5, 75), (hm(8, 18), 0.95, 45)] {
        apply(&state, now, seen(&[(2, hm(8, 14)), (3, hm(8, 26))], Some((1, way))));
        let times = departures(&app).await;
        assert!((earliest - 3..=earliest).contains(&(times[1] - now)), "{way} {times:?}");
        assert_eq!(times[2], hm(8, 26));
    }
    // It comes from two kilometres before A, whatever the source predicts, and then stands.
    let (state, app) = start(load_fixture());
    for (now, way) in [(1, -3.0), (2, -2.0)] {
        apply(&state, hm(8, now), seen(&[(2, hm(8, 3))], Some((1, way))));
    }
    let times = departures(&app).await;
    assert!((hm(8, 4)..hm(8, 5)).contains(&times[0]) && times[1] >= times[0], "{times:?}");
    apply(&state, hm(8, 6), seen(&[], Some((1, -2.0))));
    assert_eq!(departures(&app).await[0], hm(8, 6));
    // The source still names A when the bus has gone by B, and then no stop.
    let (state, app) = start(load_fixture());
    for (now, named, way) in [(16, Some(1), 0.8), (18, Some(1), 1.2), (20, None, 1.5)] {
        let mut answer = seen(&[(3, hm(8, 19))], Some((1, way)));
        answer.vehicles[0].stop_sequence = named;
        apply(&state, hm(8, now), answer);
    }
    let times = departures(&app).await;
    assert!(times[1] <= hm(8, 18) && times[2] > hm(8, 20), "{times:?}");
    // It is not yet at B, but beside the straight way, and so nearer to C than to A.
    let (state, app) = start(load_fixture());
    apply(&state, hm(8, 16), seen(&[], Some((1, 0.8))));
    let mut aside = seen(&[], Some((1, 1.0)));
    (aside.vehicles[0].lat, aside.vehicles[0].lon) = (45.4895, 12.244);
    apply(&state, hm(8, 17), aside);
    assert!(departures(&app).await[1] > hm(8, 17));
    // A position without a trip update also tells that the bus has left A.
    for known in [true, false] {
        let (state, app) = start(load_fixture());
        let at = MIDNIGHT + i64::from(hm(7, 57));
        if known {
            apply(
                &state,
                hm(7, 57),
                Snapshot {
                    at,
                    ..seen(&[(1, hm(8, 1))], None)
                },
            );
        }
        let position = Snapshot {
            at: at + 60,
            trips: vec![],
            ..seen(&[], Some((2, 0.5)))
        };
        apply(&state, hm(7, 58), position);
        assert!(
            board(&app, "A", hm(7, 59), hm(8, 2)).await.is_empty(),
            "{known}"
        );
    }

    // The position changes only the departure from A, and at 08:04 none.
    let feed = load_fixture();
    let position = Arc::new(Snapshot {
        trips: vec![],
        ..seen(&[], Some((2, 0.5)))
    });
    let overlay = |minutes| {
        let now = DateTime::from_timestamp(MIDNIGHT + i64::from(hm(8, minutes)), 0).unwrap();
        tm_graph::realtime::overlay::Overlay::build(
            &feed,
            std::slice::from_ref(&position),
            None,
            1,
            now,
        )
    };
    assert!(overlay(4).runs.is_empty());
    let early = overlay(-2);
    let run = early.run("R1_0800", date(DATE)).unwrap();
    use tm_contract::realtime::RealtimeState::{Scheduled, Updated};
    assert_eq!(run.state, Updated);
    assert_eq!(run.stop_states, [Updated, Scheduled, Scheduled]);

    // Halfway to B and late, the bus still needs the ride from B to C.
    let (state, app) = start(load_fixture());
    let position = Snapshot {
        trips: vec![],
        ..seen(&[], Some((2, 0.5)))
    };
    apply(&state, hm(8, 27), position);
    let times = departures(&app).await;
    assert!(times[1] > hm(8, 27));
    assert!(times[2] - times[1] >= 600 - 15, "{times:?}");

    // An hour after the last stop, the bus parked at A will not run again.
    let (state, app) = start(load_fixture());
    let parked = Snapshot {
        trips: vec![],
        ..seen(&[], Some((1, 0.0)))
    };
    apply(&state, hm(9, 20), parked);
    assert!(board(&app, "A", hm(9, 20), hm(9, 30)).await.is_empty());

    // Another bus of the run stands at A.
    let (state, app) = start(load_fixture());
    let mut both = seen(&[(2, hm(8, 12))], Some((1, 0.0)));
    both.vehicles.push(Vehicle {
        vehicle_id: "bus 8".into(),
        ..seen(&[], Some((1, 0.5))).vehicles.remove(0)
    });
    apply(&state, hm(8, 4), both);
    assert!(departures(&app).await[0] <= hm(8, 4));
    // On its way to A before the start, from the side of B.
    let (state, app) = start(load_fixture());
    apply(&state, hm(7, 55), seen(&[(1, hm(8, 0))], Some((1, 0.5))));
    assert_eq!(departures(&app).await[0], hm(8, 0));
    // The source names the last stop before the bus has left the first one.
    let (state, app) = start(load_fixture());
    apply(&state, hm(7, 59), seen(&[(1, hm(8, 2)), (3, hm(8, 23))], Some((3, 2.0))));
    assert_eq!(departures(&app).await, [hm(8, 2), hm(8, 12), hm(8, 23)]);
    // A bus that waits at its first stop is late at the others too, also at those that
    // had a prediction.
    let (state, app) = start(load_fixture());
    apply(&state, hm(8, 1), seen(&[(2, hm(8, 12))], Some((1, 0.0))));
    apply(&state, hm(8, 5), seen(&[], Some((1, 0.0))));
    assert_eq!(departures(&app).await, [hm(8, 6), hm(8, 16), hm(8, 26)]);
    // Also when the second stop is just round the corner, and predicted for now.
    let near = ("R1_0800,08:10:00,08:10:00", "R1_0800,08:00:00,08:00:00");
    let (state, app) = start(feed_with(near.0, near.1));
    apply(&state, hm(8, 3), seen(&[(2, hm(8, 3))], Some((1, 0.0))));
    assert_eq!(departures(&app).await[..2], [hm(8, 4), hm(8, 4) + 15]);
    // An early ferry waits at B for its planned departure, and a late one for a while.
    let mut ferries = load_fixture();
    ferries.routes.iter_mut().for_each(|r| r.mode = Mode::Ferry);
    let (state, app) = start(ferries);
    apply(&state, hm(8, 4), seen(&[(2, hm(8, 5)), (3, hm(8, 21))], Some((1, 0.5))));
    assert_eq!(departures(&app).await[1], hm(8, 9), "a minute early at most");
    for (now, departure) in [(hm(8, 6), hm(8, 9)), (hm(8, 13), hm(8, 14))] {
        apply(&state, now, seen(&[(3, hm(8, 21))], Some((2, 1.0))));
        assert_eq!(departures(&app).await[1], departure);
    }
}

/// A run that ends at its first stop: `R1_0800` goes back from C to A, 8:40.
#[tokio::test]
async fn a_round_ends_where_it_began() {
    let end = "R1_0800,08:20:00,08:20:00,C,3,2500\n";
    let round = format!("{end}R1_0800,08:40:00,08:40:00,A,4,\n");
    let load = || feed_with(end, &round);
    let (state, app) = start(load());
    // The position has no number of the stop.
    let at_a = |calls: &[(u32, i32)]| {
        let mut answer = seen(calls, Some((1, 0.0)));
        answer.vehicles[0].stop_id = Some("A".into());
        answer.vehicles[0].stop_sequence = None;
        answer
    };

    apply(&state, hm(8, 30), seen(&[(4, hm(8, 44))], Some((4, 1.5))));
    apply(&state, hm(8, 43), at_a(&[]));
    let round = departures(&app).await;
    assert_eq!(round[..3], [hm(8, 0), hm(8, 10), hm(8, 20)]);
    // The bus goes on with the next round, and the source has the same trip for it.
    let again = &[(1, hm(8, 56)), (2, hm(9, 6)), (3, hm(9, 16)), (4, hm(9, 36))];
    for place in [None, Some((1, 0.0)), Some((2, 0.5))] {
        apply(&state, hm(8, 55), seen(again, place));
        assert_eq!(departures(&app).await, round);
    }

    // First seen at its start, and later than half a round: one answer is wrong.
    let (state, app) = start(load());
    for now in [hm(8, 21), hm(8, 22)] {
        apply(&state, now, at_a(&[(1, hm(8, 23)), (4, hm(9, 3))]));
    }
    assert_eq!(departures(&app).await[..3], [hm(8, 23), hm(8, 33), hm(8, 43)]);

    // The bus goes on from C to B. It is late, still before its first visit there, and an
    // old prediction has the second one now.
    let (state, app) = start(feed_with(end, &format!("{end}R1_0800,08:30:00,08:30:00,B,4,\n")));
    apply(&state, hm(8, 26), seen(&[(4, hm(8, 28))], Some((2, 0.5))));
    let mut at_b = seen(&[], Some((2, 0.9)));
    at_b.vehicles[0].stop_id = Some("B".into());
    at_b.vehicles[0].stop_sequence = None;
    apply(&state, hm(8, 28), at_b);
    assert!(departures(&app).await[1] > hm(8, 28));

    // Before the start some sources name a stop too far ahead.
    let far = "R1_0800,08:20:00,08:20:00";
    let (state, app) = start(feed_with(far, "R1_0800,08:12:00,08:12:00"));
    for now in [hm(7, 54), hm(7, 55)] {
        apply(&state, now, seen(&[(1, hm(8, 0))], Some((3, 0.5))));
    }
    for (now, departure) in [(hm(8, 6), hm(8, 9)), (hm(8, 12), hm(8, 13))] {
        apply(&state, now, seen(&[(1, departure)], Some((1, 0.0))));
        assert_eq!(departures(&app).await[0], departure);
    }
}

/// `R1_LATE` leaves A at 24:30.
#[tokio::test]
async fn a_run_after_midnight_keeps_its_service_date() {
    let (state, app) = start(load_fixture());
    let one = |trips| Snapshot {
        trips: vec![trips],
        ..Snapshot::default()
    };
    let departures = |response: &PatternsByStopsResponse| {
        let mut late: Vec<_> = runs(response, "R1_LATE")
            .iter()
            .map(|r| (r.service_date.to_string(), r.departures[0]))
            .collect();
        late.sort();
        late
    };
    let nights = |last, next| vec![("2026-12-01".to_string(), last), (DATE.to_string(), next)];

    // The run that left on this day at 00:30, with the date of the calendar.
    let delay = Some(Prediction::Delay(60));
    let late = one(update("R1_LATE", Some(DATE), vec![call(1, delay)]));
    apply(&state, hm(0, 40), late.clone());
    let response = patterns(&app, all_day()).await;
    assert_eq!(departures(&response), nights(hm(0, 31), hm(24, 30)));
    // The next night, when the source is sure of its date.
    let mut next = late.clone();
    next.trips[0].trip.is_date_exact = true;
    apply(&state, hm(0, 40), next);
    let response = patterns(&app, all_day()).await;
    assert_eq!(departures(&response), nights(hm(0, 30), hm(24, 31)));
    // Still published in the morning, it is not about the next night. In the
    // evening it is.
    apply(&state, hm(8, 0), late.clone());
    let response = patterns(&app, all_day()).await;
    assert_eq!(departures(&response), nights(hm(0, 30), hm(24, 30)));
    apply(&state, hm(23, 0), late);
    let response = patterns(&app, all_day()).await;
    assert_eq!(departures(&response), nights(hm(0, 30), hm(24, 31)));

    // A replacement without a date.
    let calls = [("A", hm(0, 35)), ("C", hm(1, 0))].map(|(stop, time)| CallUpdate {
        stop_id: Some(stop.into()),
        arrival: at(time),
        ..CallUpdate::default()
    });
    let replacement = TripUpdate {
        change: TripChange::Added,
        ..update("R1_LATE", None, calls.to_vec())
    };
    apply(&state, hm(0, 20), one(replacement));
    let response = patterns(&app, all_day()).await;
    assert_eq!(departures(&response), nights(hm(0, 35), hm(24, 30)));
}

#[tokio::test]
async fn sources_of_different_versions() {
    let (state, app) = start(load_fixture());
    let delay = Some(Prediction::Delay(300));
    let old_id = TripUpdate {
        trip: TripRef {
            trip_id: Some("V2_0900".into()),
            route_id: Some("R1".into()),
            direction_id: Some(0),
            start_date: Some(date(DATE)),
            start_time: Some(hm(9, 0)),
            ..TripRef::default()
        },
        change: TripChange::Canceled,
        calls: vec![],
    };
    // The second stop of the trip is not D in this feed.
    let other_stop = CallUpdate {
        stop_id: Some("D".into()),
        ..call(2, delay)
    };
    let snapshot = Snapshot {
        trips: vec![
            update("R1_0900", Some(DATE), vec![call(10, delay)]),
            old_id,
            update("R1_0800", Some(DATE), vec![other_stop]),
        ],
        alerts: vec![alert("1", vec![]), alert("1", vec![])],
        ..Snapshot::default()
    };
    apply(&state, hm(8, 0), snapshot);
    let response = patterns(&app, all_day()).await;
    assert_eq!(runs(&response, "R1_0900")[0].departures[0], hm(9, 5));
    assert_eq!(runs(&response, "R1_0800")[0].departures, [hm(8, 0), hm(8, 10), hm(8, 20)]);
    let (_, alerts) = get(&app, "/v1/alerts").await;
    assert_eq!(alert_ids(&alerts), ["1", "1#2"]);
}

#[tokio::test]
async fn legs_trips_and_stops_tell_their_state() {
    let (state, app) = start(load_fixture());
    apply(&state, hm(8, 0), busy_day());

    let ride = |trip_id, date, to| json!({"trip_id": trip_id, "service_date": date, "from_index": 0, "to_index": to});
    let body = json!({"segments": [
        ride("R1_0800", json!(DATE), 2),
        ride("R1_0900", json!(DATE), 2),
        ride("EXTRA", json!(DATE), 1),
        ride("R1_0805_SLOW", json!(DATE), 2),
        ride("R1_0800", json!("2026-12-03"), 2),
        ride("R1_0800", Value::Null, 2),
    ]});
    let (status, body) = post(&app, "/v1/trip-segments", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let segment = |i: usize| &body["segments"][i];
    let states: Vec<_> = (0..6).map(|i| segment(i)["realtime_state"].clone()).collect();
    assert_eq!(
        json!(states),
        json!(["updated", "scheduled", "added", "canceled", "scheduled", "scheduled"])
    );
    assert_eq!(segment(0)["scheduled_departure"], hm(8, 0));
    assert_eq!(segment(0)["scheduled_arrival"], hm(8, 20));
    assert_eq!(segment(1)["stop_states"], json!(["scheduled", "canceled", "scheduled"]));
    assert_eq!(segment(2)["scheduled_arrival"], Value::Null);
    assert_eq!(segment(2)["stop_ids"], json!(["A", "C"]));
    // The strike begins at 9. Every ride is from A, which is in STA, to C:
    // that R1 does not stop at B says nothing about it.
    assert_eq!(alert_ids(segment(0)), ["station"]);
    assert_eq!(alert_ids(segment(1)), ["closed", "station", "strike"]);
    assert_eq!(alert_ids(segment(5)), [""; 0]);

    let (_, trip) = get(&app, &format!("/v1/trips/R1_0800?date={DATE}")).await;
    assert_eq!(trip["realtime_state"], "updated");
    assert_eq!(alert_ids(&trip), ["closed"]);
    let calls: Vec<_> = trip["stop_times"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["arrival"].clone(), s["realtime_arrival"].clone(), s["realtime_state"].clone()))
        .collect();
    assert_eq!(
        json!(calls),
        json!([
            [hm(8, 0), null, "scheduled"],
            [hm(8, 10), hm(8, 25), "updated"],
            [hm(8, 20), hm(8, 35), "updated"],
        ])
    );
    let (_, trip) = get(&app, &format!("/v1/trips/EXTRA?date={DATE}")).await;
    assert_eq!(trip["realtime_state"], "added");
    assert_eq!(trip["trip"]["start_time"], hm(8, 50));
    assert_eq!(get(&app, "/v1/trips/EXTRA").await.0, StatusCode::NOT_FOUND);
    let (status, trip) = get(&app, &format!("/v1/trips/R1_0805_SLOW?date={DATE}")).await;
    assert_eq!((status, &trip["realtime_state"]), (StatusCode::OK, &json!("canceled")));

    let (_, stop) = get(&app, &format!("/v1/stops/B?date={DATE}")).await;
    let departures: Vec<_> = stop["departures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["trip_id"].clone(), d["departure"].clone(), d["scheduled_departure"].clone(), d["realtime_state"].clone()))
        .collect();
    assert_eq!(
        json!(departures),
        json!([
            ["R1_0035_FAST", hm(0, 40), hm(0, 40), "scheduled"],
            ["R1_0810_FAST", hm(8, 15), hm(8, 15), "scheduled"],
            ["R1_0805_SLOW", hm(8, 20), hm(8, 20), "canceled"],
            ["R1_0800", hm(8, 25), hm(8, 10), "updated"],
            ["R1_BACK_0830", hm(8, 40), hm(8, 40), "scheduled"],
            ["R1_0900", hm(9, 10), hm(9, 10), "canceled"],
            ["R1_LATE", hm(24, 45), hm(24, 45), "scheduled"],
        ])
    );
    assert_eq!(alert_ids(&stop), ["closed", "strike"]);
    let (_, stop) = get(&app, &format!("/v1/stops/A?date={DATE}")).await;
    assert_eq!(alert_ids(&stop), ["station", "strike"]);

    let (_, vehicles) = get(&app, "/v1/vehicles").await;
    assert_eq!(vehicles["vehicles"][0]["vehicle_id"], "bus 7");
    assert_eq!(vehicles["vehicles"][0]["route_id"], "R1");
    assert_eq!(vehicles["vehicles"][0]["service_date"], DATE);
    // The strike is over.
    let (_, alerts) = get(&app, "/v1/alerts").await;
    assert_eq!(alert_ids(&alerts), ["closed", "station", "trams"]);
    let target = |agency: Value, route: Value, trip: Value, stop: Value| {
        json!({"agency_name": agency, "route_id": route, "trip_id": trip, "stop_id": stop})
    };
    let null = Value::Null;
    assert_eq!(
        alerts["alerts"][0]["targets"],
        json!([
            target(null.clone(), json!("R1"), null.clone(), json!("B")),
            target(null.clone(), null.clone(), json!("R1_0900"), json!("C")),
        ])
    );
    assert_eq!(
        alerts["alerts"][2]["targets"],
        json!([target(null.clone(), json!("T1"), null.clone(), null)])
    );
}

#[tokio::test]
async fn next_departures_have_the_best_known_times() {
    let (state, app) = start(load_fixture());
    apply(&state, hm(8, 0), busy_day());
    assert_departures_are_those_of_the_stops(&app, DATE, MIDNIGHT, &["A", "B", "C", "D"]).await;

    let departures = |stop: &'static str, midnight: i64, from: i32, to: i32| {
        let request = json!({
            "stop_ids": [stop], "from": midnight + i64::from(from), "to": midnight + i64::from(to)
        });
        let app = app.clone();
        async move { post(&app, "/v1/departures", request).await.1 }
    };
    // R1_0800 should have left B at 08:10 and is to come at 08:25.
    let late = departures("B", MIDNIGHT, hm(8, 21), hm(8, 30)).await;
    let trips = late["departures"][0].as_array().unwrap();
    assert_eq!(trips.len(), 1);
    assert_eq!((&trips[0]["trip_id"], &trips[0]["departure"]), (&json!("R1_0800"), &json!(hm(8, 25))));
    assert_eq!(alert_ids(&late), ["closed"], "the strike starts at 9");
    let strike = departures("A", MIDNIGHT, hm(8, 0), hm(9, 1)).await;
    assert_eq!(alert_ids(&strike), ["station", "strike"]);
    // On R1 to Charlie, from 01:00 on, B has a trip at 08:15, a canceled one at
    // 08:20, one at 08:25 and a skipped stop at 09:10. The canceled ones take no
    // place, and none is listed once the limit is reached.
    for (max, expected) in [
        (1, &["R1_0810_FAST"][..]),
        (2, &["R1_0810_FAST", "R1_0805_SLOW", "R1_0800"]),
        (3, &["R1_0810_FAST", "R1_0805_SLOW", "R1_0800", "R1_0900"]),
    ] {
        let request = json!({
            "stop_ids": ["B"], "from": MIDNIGHT + 3600, "to": MIDNIGHT + 86_400, "max_per_line": max
        });
        let (_, body) = post(&app, "/v1/departures", request).await;
        let trips = body["departures"][0].as_array().unwrap().iter();
        let trips: Vec<&str> = trips
            .filter(|d| d["headsign"] == "Charlie")
            .map(|d| d["trip_id"].as_str().unwrap())
            .collect();
        assert_eq!(trips, expected, "{max}");
    }
    // About a whole route: only when one of its trips is listed.
    let saturday = MIDNIGHT + 3 * 86_400;
    let trams = departures("D", saturday, hm(9, 0), hm(11, 0)).await;
    assert_eq!(alert_ids(&trams), ["trams"]);
    let none = departures("D", saturday, hm(11, 0), hm(12, 0)).await;
    assert_eq!(none, json!({"departures": [[]], "routes": [], "alerts": []}));
}

/// Sources lose a run for some minutes, with its vehicle on its way all the time.
#[tokio::test]
async fn a_run_that_its_source_loses_keeps_its_times_for_a_while() {
    let (state, app) = start(load_fixture());
    let answer = |now: i32, trips: Vec<TripUpdate>| {
        let at = MIDNIGHT + i64::from(now);
        apply(&state, now, Snapshot { at, renewed_at: at, trips, ..Snapshot::default() });
    };
    let late = update("R1_0900", Some(DATE), vec![call(10, Some(Prediction::Delay(120)))]);
    let extra = busy_day().trips.remove(4);
    let canceled = TripUpdate { change: TripChange::Canceled, calls: vec![], ..late.clone() };
    let from_a = || board(&app, "A", hm(8, 45), hm(9, 5));

    answer(hm(8, 40), vec![late.clone(), extra]);
    assert_eq!(from_a().await, ["EXTRA added", "R1_0900 updated"]);
    for lost in [hm(8, 41), hm(8, 50)] {
        answer(lost, vec![]);
        assert_eq!(from_a().await, ["R1_0900 updated"]);
    }
    answer(hm(8, 51), vec![]);
    assert_eq!(from_a().await, ["R1_0900 scheduled"]);
    // A new word counts at once, also for a run that was lost.
    answer(hm(8, 52), vec![late.clone()]);
    answer(hm(8, 53), vec![]);
    answer(hm(8, 54), vec![canceled]);
    assert_eq!(from_a().await, ["R1_0900 canceled"]);
    // It runs after all.
    answer(hm(8, 55), vec![]);
    assert_eq!(from_a().await, ["R1_0900 scheduled"]);
    // No source answers any more.
    answer(hm(8, 56), vec![late.clone()]);
    // A cached empty message is no sign of life either.
    let at = MIDNIGHT + i64::from(hm(9, 2));
    apply(
        &state,
        hm(9, 2),
        Snapshot {
            at,
            renewed_at: at - 360,
            ..Snapshot::default()
        },
    );
    assert_eq!(from_a().await, ["R1_0900 scheduled"]);
    answer(hm(9, 3), vec![late]);
    apply(&state, hm(9, 4), Snapshot::default());
    assert_eq!(from_a().await, ["R1_0900 scheduled"]);

    // The source loses the run after the vehicle reached C. It returns to A
    // for the next round under the same trip ID.
    let (state, app) = start(load_fixture());
    for (minute, stop, way) in [(12, 2, 1.0), (18, 3, 2.0)] {
        let at = MIDNIGHT + i64::from(hm(8, minute));
        let report = seen(&[(3, hm(8, 21))], Some((stop, way)));
        apply(&state, hm(8, minute), Snapshot { at, ..report });
    }
    let last = departures(&app).await;
    let at = MIDNIGHT + i64::from(hm(8, 22));
    let back = Snapshot {
        at,
        trips: vec![],
        ..seen(&[], Some((1, 0.0)))
    };
    apply(&state, hm(8, 22), back);
    assert_eq!(departures(&app).await, last);

    // Lost while it waits at its first stop, the bus is still there: until the source has
    // given it up.
    let known = seen(&[(1, hm(8, 13)), (2, hm(8, 23)), (3, hm(8, 33))], Some((1, 0.0)));
    let lost = Snapshot::default();
    let given_up = [(14, 15, &lost), (20, 21, &lost), (21, 21, &lost)];
    // Or its position tells that it has left.
    let gone = Snapshot { trips: vec![], ..seen(&[], Some((1, 0.5))) };
    for later in [&given_up[..], &[(14, 15, &lost), (15, 15, &gone), (16, 15, &gone)]] {
        let (state, app) = start(load_fixture());
        for (now, departure, answer) in [&[(12, 13, &known)], later].concat() {
            let at = MIDNIGHT + i64::from(hm(8, now));
            apply(&state, hm(8, now), Snapshot { at, ..answer.clone() });
            assert_eq!(departures(&app).await, [0, 10, 20].map(|way| hm(8, departure + way)));
        }
    }
}

/// A cancellation does not get old while its source is silent, whoever else answers.
#[tokio::test]
async fn only_its_own_source_takes_a_cancellation_back() {
    let (state, app) = start(load_fixture());
    let said = |now: i32, trips| {
        let at = MIDNIGHT + i64::from(now);
        Arc::new(Snapshot { at, renewed_at: at, trips, ..Snapshot::default() })
    };
    let silent = Arc::new(Snapshot::default());
    let answer = |now: i32, sources: [Arc<Snapshot>; 2]| {
        let now = DateTime::<Utc>::from_timestamp(MIDNIGHT + i64::from(now), 0).unwrap();
        state.set_realtime(&sources, now);
    };
    let from_a = || board(&app, "A", hm(8, 1), hm(8, 51));
    let timetable = ["R1_0805_SLOW scheduled", "R1_0810_FAST scheduled"];
    let known = ["R1_0805_SLOW canceled", "R1_0810_FAST scheduled", "EXTRA added"];

    let mut trips = busy_day().trips;
    trips.retain(|t| t.change != TripChange::Updated);
    answer(hm(8, 0), [said(hm(8, 0), trips), said(hm(8, 0), vec![])]);
    assert_eq!(from_a().await, known);
    answer(hm(8, 20), [silent.clone(), said(hm(8, 20), vec![])]);
    assert_eq!(from_a().await, known);
    answer(hm(8, 21), [silent.clone(), silent.clone()]);
    assert_eq!(from_a().await, known);
    // It answers, but with an old message without anything.
    let mut stopped = said(hm(8, 0), vec![]);
    Arc::make_mut(&mut stopped).at = MIDNIGHT + i64::from(hm(8, 21));
    answer(hm(8, 21), [stopped, silent.clone()]);
    assert_eq!(from_a().await, known);
    // It is back without them, and then silent again.
    answer(hm(8, 22), [said(hm(8, 22), vec![]), silent.clone()]);
    assert_eq!(from_a().await, timetable);
    answer(hm(8, 28), [silent.clone(), said(hm(8, 28), vec![])]);
    assert_eq!(from_a().await, timetable);
}

/// Some sources have a boat on the run an hour before its own.
#[tokio::test]
async fn a_boat_far_from_its_timetable_is_on_another_run() {
    for (mode, is_believed) in [(Mode::Ferry, false), (Mode::Bus, true)] {
        let mut feed = load_fixture();
        feed.routes.iter_mut().for_each(|r| r.mode = mode);
        let (state, app) = start(feed);
        // It waits at A, also when it is early.
        for (now, late) in [(hm(7, 20), -31), (hm(7, 21), -29), (hm(8, 0), 29), (hm(8, 1), 31)] {
            let calls = [(1, hm(8, late)), (2, hm(8, 10 + late)), (3, hm(8, 20 + late))];
            let at = MIDNIGHT + i64::from(now);
            apply(&state, now, Snapshot { at, ..seen(&calls, Some((1, 0.0))) });
            let is_its_run = late.abs() == 29 || is_believed;
            let expected = if is_its_run { hm(8, late.max(0)) } else { hm(8, 0) };
            assert_eq!(departures(&app).await[0], expected);
            let (_, vehicles) = get(&app, "/v1/vehicles").await;
            let vehicle = &vehicles["vehicles"][0];
            assert_eq!(vehicle["trip_id"], if is_its_run { json!("R1_0800") } else { Value::Null });
        }
        // Its last predicted time has gone by.
        apply(&state, hm(8, 52), seen(&[(1, hm(8, 31)), (3, hm(8, 51))], None));
        assert_eq!(departures(&app).await[2], if is_believed { hm(8, 51) } else { hm(8, 20) });
    }
}

/// The trips on the board of `stop_id` from `from` to `to`, on the clock of
/// [`DATE`], with their states.
async fn board(app: &Router, stop_id: &str, from: i32, to: i32) -> Vec<String> {
    let at = |time| MIDNIGHT + i64::from(time);
    let request = json!({"stop_ids": [stop_id], "from": at(from), "to": at(to)});
    let (_, body) = post(app, "/v1/departures", request).await;
    let departures = body["departures"][0].as_array().unwrap().iter();
    let line = |d: &Value| format!("{} {}", d["trip_id"], d["realtime_state"]).replace('"', "");
    departures.map(line).collect()
}

#[tokio::test]
async fn a_run_cut_short_does_not_leave_where_it_ends() {
    let (state, app) = start(load_fixture());
    let skip = |stop_sequence| CallUpdate { skipped: true, ..call(stop_sequence, None) };
    let trips = vec![
        update("R1_0800", Some(DATE), vec![call(1, Some(Prediction::Delay(60))), skip(3)]),
        TripUpdate {
            change: TripChange::Canceled,
            ..update("R1_0805_SLOW", Some(DATE), vec![])
        },
    ];
    apply(&state, hm(8, 0), Snapshot { trips, ..Snapshot::default() });
    assert_departures_are_those_of_the_stops(&app, DATE, MIDNIGHT, &["A", "B", "C"]).await;
    let from_a = board(&app, "A", hm(8, 0), hm(8, 6)).await;
    assert_eq!(from_a, ["R1_0800 updated", "R1_0805_SLOW canceled"]);
    let from_b = board(&app, "B", hm(8, 10), hm(8, 21)).await;
    assert_eq!(from_b, ["R1_0810_FAST scheduled", "R1_0805_SLOW canceled"]);
}

#[tokio::test]
async fn an_added_run_of_the_evening_before_is_still_to_come() {
    let (state, app) = start(load_fixture());
    // No trip of the timetable calls at F.
    let calls = [("F", hm(0, 25)), ("C", hm(0, 40))].map(|(stop, time)| CallUpdate {
        stop_id: Some(stop.into()),
        arrival: at(time),
        ..CallUpdate::default()
    });
    let mut extra = TripUpdate {
        change: TripChange::Added,
        ..update("EXTRA", Some("2026-12-01"), calls.to_vec())
    };
    extra.trip.route_id = Some("R1".into());
    apply(&state, hm(0, 5), Snapshot { trips: vec![extra], ..Snapshot::default() });
    for from in [-hm(0, 10), hm(0, 5)] {
        assert_eq!(board(&app, "F", from, hm(1, 0)).await, ["EXTRA added"], "{from}");
    }
}

#[tokio::test]
async fn a_run_that_two_trips_have_is_listed_once() {
    // After midnight by the timetable of the evening before and by that of the day,
    // and a second bus at 8. Only the one of the day takes a bicycle.
    let copies = [("NIGHT", hm(28, 36)), ("MORNING", hm(4, 36)), ("R1_0800_BIS", hm(8, 0))];
    let trips = |mut text: String| {
        for (trip_id, _) in copies {
            let bikes_allowed = u8::from(trip_id == "MORNING");
            text += &format!("R1,WK,{trip_id},Charlie,0,SH1,{bikes_allowed}\n");
        }
        text
    };
    let times = |mut text: String| {
        for (trip_id, start) in copies {
            for (stop, sequence, after) in [("A", 1, 0), ("B", 2, 600), ("C", 3, 1200)] {
                let minutes = (start + after) / 60;
                let time = format!("{:02}:{:02}:00", minutes / 60, minutes % 60);
                text += &format!("{trip_id},{time},{time},{stop},{sequence},\n");
            }
        }
        text
    };
    let changes =
        |text: String| text + "WK,20270327,1\nWK,20270328,1\nWK,20271030,1\nWK,20271031,1\n";
    let (state, app) = start(load_edited(&[
        ("trips.txt", &trips),
        ("stop_times.txt", &times),
        ("calendar_dates.txt", &changes),
    ]));

    let night = |days: i32| (hm(4 + 24 * days, 0), hm(5 + 24 * days, 0));
    let from_a = |(from, to)| board(&app, "A", from, to);
    assert_eq!(from_a(night(0)).await, ["NIGHT scheduled"]);
    // Across a change of the clock 28:36 and 04:36 are an hour apart.
    let mut changes = Vec::new();
    for day in ["2027-03-28", "2027-10-31"] {
        let start = DateTime::parse_from_rfc3339(&format!("{day}T01:00:00Z"))
            .unwrap()
            .timestamp();
        let body = json!({"stop_ids": ["A"], "from": start, "to": start + 4 * 3600});
        let (_, board) = post(&app, "/v1/departures", body).await;
        let calls = board["departures"][0].as_array().unwrap();
        changes.push(
            calls
                .iter()
                .map(|d| d["trip_id"].clone())
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(
        json!(changes),
        json!([["MORNING", "NIGHT"], ["NIGHT", "MORNING"]])
    );
    // Nothing runs on a Sunday, so the Monday has only its own one.
    assert_eq!(from_a(night(-2)).await, ["MORNING scheduled"]);
    let eight = (hm(8, 0), hm(8, 4));
    assert_eq!(from_a(eight).await, ["R1_0800 scheduled"]);
    let response = patterns(&app, all_day()).await;
    let dates: Vec<_> = runs(&response, "NIGHT").iter().map(|r| r.service_date).collect();
    assert_eq!(dates, [date("2026-12-01"), date(DATE)]);
    assert!(runs(&response, "MORNING").is_empty());
    assert!(runs(&response, "R1_0800_BIS").is_empty());
    // The other one is of no use to who has a bicycle.
    let mut request = all_day();
    request["bicycles"] = true.into();
    assert!(!runs(&patterns(&app, request).await, "MORNING").is_empty());
    assert_departures_are_those_of_the_stops(&app, DATE, MIDNIGHT, &["A", "B", "C"]).await;

    // The one that real time knows stands for both, whichever it is.
    let late = |trip_id, date| update(trip_id, Some(date), vec![call(1, Some(Prediction::Delay(180)))]);
    for run in [("NIGHT", "2026-12-01"), ("MORNING", DATE)] {
        apply(&state, hm(4, 30), Snapshot { trips: vec![late(run.0, run.1)], ..Snapshot::default() });
        assert_eq!(from_a(night(0)).await, [format!("{} updated", run.0)]);
        let response = patterns(&app, all_day()).await;
        let found = ["NIGHT", "MORNING"].map(|id| runs(&response, id));
        let mut times: Vec<_> = found.iter().flatten().map(|r| r.departures[0]).collect();
        times.sort();
        assert_eq!(times, [hm(4, 39), hm(28, 36)]);
    }
    // Both editions report the same delay for the same departure.
    let trips = vec![late("NIGHT", "2026-12-01"), late("MORNING", DATE)];
    apply(
        &state,
        hm(4, 30),
        Snapshot {
            trips,
            ..Snapshot::default()
        },
    );
    let response = patterns(&app, all_day()).await;
    assert!(runs(&response, "MORNING").is_empty());
    assert_eq!(from_a(night(0)).await, ["NIGHT updated"]);

    // A position alone can rule out boarding both copies.
    let mut position = seen(&[], Some((2, 0.5)));
    position.trips.clear();
    position.vehicles[0].trip.as_mut().unwrap().trip_id = Some("R1_0800_BIS".into());
    apply(&state, hm(7, 58), position);
    assert!(from_a(eight).await.is_empty());

    // Once their predictions differ, both departures belong on the board.
    let mut later = late("MORNING", DATE);
    later.calls[0].arrival = Some(Prediction::Delay(240));
    let trips = vec![late("NIGHT", "2026-12-01"), later];
    apply(
        &state,
        hm(4, 30),
        Snapshot {
            trips,
            ..Snapshot::default()
        },
    );
    assert_eq!(from_a(night(0)).await, ["NIGHT updated", "MORNING updated"]);

    // One bus of a day may run without the other.
    let canceled = |trip_id, date| TripUpdate {
        change: TripChange::Canceled,
        ..update(trip_id, Some(date), vec![])
    };
    let trips = vec![canceled("NIGHT", "2026-12-01"), canceled("R1_0800", DATE)];
    apply(&state, hm(4, 30), Snapshot { trips, ..Snapshot::default() });
    assert_eq!(from_a(night(0)).await, ["NIGHT canceled"]);
    assert_eq!(from_a(eight).await, ["R1_0800 canceled", "R1_0800_BIS scheduled"]);
    // Or stop where the other does not.
    let skip = CallUpdate { skipped: true, ..call(2, None) };
    let trips = vec![update("R1_0800", Some(DATE), vec![skip])];
    apply(&state, hm(4, 30), Snapshot { trips, ..Snapshot::default() });
    let from_b = board(&app, "B", hm(8, 10), hm(8, 14)).await;
    assert_eq!(from_b, ["R1_0800 canceled", "R1_0800_BIS scheduled"]);
}

#[tokio::test]
async fn a_bicycle_goes_on_the_runs_of_real_time() {
    let state = AppState::ready(load_fixture());
    let app = app(state.clone());
    apply(&state, hm(8, 0), busy_day());
    let mut request = all_day();
    request["bicycles"] = true.into();
    let response = patterns(&app, request).await;
    // `R1_0900` skips a stop, `EXTRA` is only in real time: nobody says it of them.
    let found = ["R1_0800", "R1_0900", "EXTRA"].map(|id| runs(&response, id).len());
    assert_eq!(found, [1, 0, 0]);

    let segment = |id| json!({"trip_id": id, "service_date": DATE, "from_index": 0, "to_index": 1});
    let segments = ["R1_0800", "EXTRA"].map(segment);
    let (_, body) = post(&app, "/v1/trip-segments", json!({ "segments": segments })).await;
    let bicycles = [0, 1].map(|i| body["segments"][i].get("bicycles").is_some());
    assert_eq!(bicycles, [true, false]);
}

#[tokio::test]
async fn departures_have_the_number_of_a_train() {
    // The same trips as a train, a regional train of Trenord and a metro.
    for (route_type, name, number) in [
        ("2", "3571", json!("3571")),
        ("106", "RE_80 - 25528", json!("25528")),
        ("1", "3571", Value::Null),
    ] {
        let routes = |t: String| t.replace("Charlie,3,", &format!("Charlie,{route_type},"));
        let trips = |t: String| {
            let number = |line: &str| match line {
                _ if line.starts_with("route_id") => "trip_short_name",
                _ if line.contains(",R1_0800,") => name,
                _ => "",
            };
            t.lines().map(|line| format!("{line},{}\n", number(line))).collect()
        };
        let (state, app) = start(load_edited(&[("routes.txt", &routes), ("trips.txt", &trips)]));
        apply(&state, hm(8, 0), busy_day());
        assert_departures_are_those_of_the_stops(&app, DATE, MIDNIGHT, &["A", "B"]).await;

        let (_, stop) = get(&app, &format!("/v1/stops/A?date={DATE}")).await;
        let of = |trip_id: &str| {
            let departures = stop["departures"].as_array().unwrap();
            departures.iter().find(|d| d["trip_id"] == trip_id).unwrap()
        };
        let delayed = of("R1_0800");
        assert_eq!(delayed["realtime_state"], "scheduled", "late from B on");
        assert_eq!(delayed["trip_short_name"], number, "{route_type}");
        assert_eq!(of("EXTRA")["trip_short_name"], Value::Null, "added");
        let (_, trip) = get(&app, "/v1/trips/R1_0800").await;
        assert_eq!(trip["trip"]["short_name"], number);

        let from = MIDNIGHT + i64::from(hm(8, 0));
        let request = json!({"stop_ids": ["A"], "from": from, "to": from + 1});
        let (_, next) = post(&app, "/v1/departures", request).await;
        let onward = if number.is_null() { Value::Null } else { json!(["B", "C"]) };
        assert_eq!(next["departures"][0][0]["onward_stop_ids"], onward);
    }
}
