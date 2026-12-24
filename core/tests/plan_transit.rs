//! `/plan` with RAPTOR against the mock graph (`tm_core::mock_graph::fixture`).

mod common;

use axum::http::StatusCode;
use chrono::{DateTime, FixedOffset};
use common::{grid, post_json, ready_app, ready_app_with, send};
use tm_contract::plan::{Itinerary, Leg, PlanResponse};
use tm_contract::{ErrorBody, ErrorCode, Geometry, Mode};
use tm_core::mock_graph::{self, MockGraphData};

/// Near stop S1 (NW corner) and S3 (SE corner), S4 (NE corner).
const NEAR_S1: [f64; 2] = [12.2400, 45.4930];
const NEAR_S3: [f64; 2] = [12.2442, 45.4900];
const NEAR_S4: [f64; 2] = [12.2442, 45.4930];

fn body(from: [f64; 2], to: [f64; 2], departure: &str, max: u8) -> String {
    serde_json::json!({
        "from": { "lat": from[1], "lon": from[0] },
        "to": { "lat": to[1], "lon": to[0] },
        "departure": departure,
        "max_itineraries": max,
    })
    .to_string()
}

/// The fixture with a line 3 from S1 to S5, which now has the name of S3 and is one
/// place with it, as S2 is with S1.
fn place_fixture() -> MockGraphData {
    let mut data = mock_graph::fixture();
    for stop in &mut data.stops {
        match &*stop.stop_id {
            "S2" => stop.name = "Fixture Nord".into(),
            "S5" => stop.name = "Fixture Sud".into(),
            _ => {}
        }
    }
    let mut line3 = data.patterns[0].clone();
    line3.pattern_id = "R3:0".into();
    line3.route_id = "R3".into();
    line3.stop_ids = vec!["S1".into(), "S5".into()];
    line3.trips.truncate(18);
    for trip in &mut line3.trips {
        trip.trip_id = trip.trip_id.replace('T', "X");
        // A minute after line 1, 4 minutes to S5.
        let start = trip.departures[0] + 60;
        trip.departures = vec![start, start + 240];
        trip.arrivals.clone_from(&trip.departures);
    }
    data.patterns.push(line3);
    let mut route3 = data.routes[0].clone();
    (route3.route_id, route3.short_name) = ("R3".into(), Some("3".into()));
    data.routes.push(route3);
    data.with_derived_feed_fields()
}

#[tokio::test]
async fn alternatives_of_a_ride() {
    let mut data = place_fixture();
    // Line 2 leaves S5 a minute later.
    for trip in &mut data.patterns[1].trips {
        for time in trip.arrivals.iter_mut().chain(&mut trip.departures) {
            *time += 60;
        }
    }
    let (_mock, router) = ready_app_with(data).await;

    let mut request: serde_json::Value =
        serde_json::from_str(&body(NEAR_S1, NEAR_S4, "2026-11-30T06:15:00+01:00", 3)).unwrap();
    // Too far to walk from S5: line 2 is needed.
    request["max_access_m"] = 100.into();
    let without = plan(&router, &request.to_string()).await;
    request["leg_alternatives"] = true.into();
    let with = plan(&router, &request.to_string()).await;
    assert_eq!(with.timing.graph_calls + 1, without.timing.graph_calls);

    let list = |leg: &Leg| -> Vec<(String, String, bool)> {
        let others = leg.alternatives.iter();
        others
            .map(|a| {
                let line = a.route.short_name.clone().unwrap();
                (
                    format!("{line} {}", a.departure.format("%H:%M")),
                    a.to.stop_id.clone().unwrap(),
                    a.keeps_connections,
                )
            })
            .collect()
    };
    let expected = |others: &[(&str, &str, bool)]| -> Vec<(String, String, bool)> {
        let own = |&(ride, to, fits): &(&str, &str, bool)| (ride.into(), to.into(), fits);
        others.iter().map(own).collect()
    };
    let ride = &transit(&with)[0].legs;
    assert_eq!(ride[1].trip_id.as_deref(), Some("X02"), "{ride:#?}");
    // Line 1 leaves a minute earlier for the other platform and is in time for
    // line 2 too. The bus after this one is not.
    assert_eq!(
        list(&ride[1]),
        expected(&[("1 06:20", "S3", true), ("3 06:31", "S5", false)])
    );
    // It is a walk from there to line 2. Both are from the stop of the ride.
    let walks = |leg: &Leg| -> Vec<_> {
        leg.alternatives.iter().map(|a| (a.walk_before_s, a.walk_after_s)).collect()
    };
    assert_eq!(walks(&ride[1]), [(ride[0].duration_s, 101), (ride[0].duration_s, 0)]);
    // To the destination all of them are in time.
    assert_eq!(ride[2].trip_id.as_deref(), Some("U02"));
    assert_eq!(
        list(&ride[2]),
        expected(&[
            ("2 06:37", "S4", true),
            ("2 06:47", "S4", true),
            ("2 06:57", "S4", true)
        ])
    );
    assert!(without
        .itineraries
        .iter()
        .flat_map(|i| &i.legs)
        .all(|l| l.alternatives.is_empty()));

    // Nobody walks to S2 for a bus that comes by S1.
    let mut request: serde_json::Value =
        serde_json::from_str(&body(NEAR_S1, NEAR_S3, "2026-11-30T06:05:00+01:00", 3)).unwrap();
    request["leg_alternatives"] = true.into();
    let near = plan(&router, &request.to_string()).await;
    let others: Vec<_> = transit(&near).iter().flat_map(|i| &i.legs[1].alternatives).collect();
    assert!(others.len() > 3);
    assert!(others.iter().all(|a| a.from.stop_id.as_deref() == Some("S1")), "{others:#?}");
}

#[tokio::test]
async fn a_tight_change_is_marked() {
    let departure = "2026-11-30T06:15:00+01:00";
    let mut request: serde_json::Value =
        serde_json::from_str(&body(NEAR_S1, NEAR_S4, departure, 3)).unwrap();
    request["max_access_m"] = 100.into();
    // Line 3 is at S5 at 06:25, 100 s before a line 2. Without the three after
    // it the next one is 40 minutes later.
    for (left_out, is_tight) in [(0, false), (3, true)] {
        let mut data = place_fixture();
        data.patterns[1].trips.drain(3..3 + left_out);
        let (_mock, router) = ready_app_with(data).await;
        let plan = plan(&router, &request.to_string()).await;
        let legs = &transit(&plan)[0].legs;
        let marks: Vec<_> = legs
            .iter()
            .map(|l| (l.trip_id.as_deref(), l.tight_change))
            .collect();
        let expected = [
            (None, false),
            (Some("X02"), false),
            (Some("U02"), is_tight),
            (None, false),
        ];
        assert_eq!(marks, expected);

        // Also when the search goes back in time and on to earlier departures.
        let mut back = request.clone();
        back["departure"] = "2026-11-30T07:15:00+01:00".into();
        back["arrive_by"] = true.into();
        back["max_itineraries"] = 4.into();
        let plan = self::plan(&router, &back.to_string()).await;
        let legs = transit(&plan).into_iter().flat_map(|i| &i.legs);
        let marks: Vec<_> = legs
            .filter(|l| l.trip_id.as_deref() == Some("U02"))
            .map(|l| l.tight_change)
            .collect();
        assert_eq!(marks, if is_tight { vec![true] } else { vec![] });
    }

    // Ten minutes before the requested arrival. The line 2 after it leaves in time
    // too, and is there two hours later.
    let mut data = place_fixture();
    let line2 = &mut data.patterns[1].trips;
    line2.truncate(4);
    (line2[3].arrivals[1], line2[3].departures[1]) = (31_000, 31_000);
    let (_mock, router) = ready_app_with(data).await;
    request["departure"] = "2026-11-30T06:38:00+01:00".into();
    request["arrive_by"] = true.into();
    let plan = plan(&router, &request.to_string()).await;
    let ride = &transit(&plan)[0].legs[2];
    assert_eq!((ride.trip_id.as_deref(), ride.tight_change), (Some("U02"), true));
}

/// Every stop of a place is the end itself, also one that is too far to walk to, and
/// has the walk of 0 m of a point that is exactly there.
#[tokio::test]
async fn an_end_can_be_a_place() {
    let (_mock, router) = ready_app_with(place_fixture()).await;
    let (s3, s5) = ([12.2442, 45.4899], [12.2443, 45.4910]);
    let stop = |id: &str| serde_json::json!({ "feed_id": "actv-aut", "stop_id": id });
    let ask = |from, to, places: &[(&str, serde_json::Value)]| {
        let body = body(from, to, "2026-11-30T06:15:00+01:00", 3);
        let mut body: serde_json::Value = serde_json::from_str(&body).unwrap();
        (body["max_access_m"], body["walk_steps"]) = (100.into(), true.into());
        for (field, stop) in places {
            body[*field] = stop.clone();
        }
        let router = router.clone();
        async move { plan(&router, &body.to_string()).await.itineraries }
    };

    // Line 3 goes to S5, and line 1 to the other platform.
    let to_point = ask(NEAR_S1, s5, &[]).await;
    let to_place = ask(NEAR_S1, s5, &[("to_place", stop("S5"))]).await;
    let exactly_there = ask(NEAR_S1, s3, &[]).await;
    assert_eq!(to_point[1].legs[1].trip_id.as_deref(), Some("X02"), "{to_point:#?}");
    assert_eq!(to_place[1].legs[1].trip_id.as_deref(), Some("T02"), "{to_place:#?}");
    assert_eq!(to_place[1].arrival, to_place[1].legs[1].arrival);
    assert_eq!(to_place[1].legs[2], exactly_there[1].legs[2]);

    // Line 2 leaves from S5 only.
    let from_place = ask(s3, NEAR_S4, &[("from_place", stop("S3"))]).await;
    let exactly_there = ask(s5, NEAR_S4, &[]).await;
    let line2 = |found: &[Itinerary]| found.iter().find(|it| it.legs.len() == 3).cloned();
    assert_eq!(line2(&from_place).unwrap(), line2(&exactly_there).unwrap());

    // Within a place there is only the way on foot.
    let ends = [("from_place", stop("S3")), ("to_place", stop("S5"))];
    let within = ask(s3, s5, &ends).await;
    assert_eq!(within.iter().map(|it| it.legs.len()).collect::<Vec<_>>(), [1]);

    // Not of the feed, of no feed, and without a vehicle.
    let nowhere = serde_json::json!({ "feed_id": "gone", "stop_id": "S5" });
    for unknown in [stop("gone"), nowhere, stop("FAR")] {
        assert_eq!(ask(NEAR_S1, s5, &[("to_place", unknown)]).await, to_point);
    }
}

async fn plan(router: &axum::Router, body: &str) -> PlanResponse {
    let (status, _, json) = send(router, post_json("/plan", body)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    serde_json::from_value(json).expect("matches the contract")
}

fn time(raw: &str) -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339(raw).unwrap()
}

/// Contract 3.3 invariants of every itinerary.
fn check_invariants(plan: &PlanResponse, departure: &str, max: usize) {
    let requested = time(departure);
    assert!(plan.itineraries.len() <= max);
    for it in &plan.itineraries {
        assert!(it.departure >= requested, "{it:#?}");
        assert_eq!(it.departure, it.legs[0].departure);
        assert_eq!(it.arrival, it.legs.last().unwrap().arrival);
        assert_eq!(
            it.duration_s as i64,
            (it.arrival - it.departure).num_seconds()
        );
        let transit = it.legs.iter().filter(|l| l.mode != Mode::Walk).count() as u32;
        assert_eq!(it.transfers, transit.saturating_sub(1));
        let walked: u32 = it
            .legs
            .iter()
            .filter(|l| l.mode == Mode::Walk)
            .map(|l| l.distance_m)
            .sum();
        assert_eq!(it.walk_distance_m, walked);
        assert_eq!(it.legs[0].from.name, "Origin");
        assert_eq!(it.legs.last().unwrap().to.name, "Destination");
        for pair in it.legs.windows(2) {
            assert_eq!(pair[1].from, pair[0].to, "legs are contiguous");
            assert!(pair[1].departure >= pair[0].arrival, "{it:#?}");
            assert!(
                !(pair[0].mode == Mode::Walk && pair[1].mode == Mode::Walk),
                "no two walks in a row"
            );
        }
        for leg in &it.legs {
            assert_eq!(
                leg.duration_s as i64,
                (leg.arrival - leg.departure).num_seconds()
            );
            let Geometry::LineString { coordinates } = &leg.geometry;
            assert!(coordinates.len() >= 2);
            if leg.mode == Mode::Walk {
                assert!(leg.route.is_none() && leg.trip_id.is_none());
                assert!(leg.intermediate_stops.is_empty());
            } else {
                assert!(leg.route.is_some() && leg.trip_id.is_some());
                assert!(leg.from.stop_id.is_some() && leg.to.stop_id.is_some());
            }
        }
    }
    let keys: Vec<_> = plan
        .itineraries
        .iter()
        .map(|i| (i.arrival, i.transfers))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "sorted by arrival then transfers");
}

fn transit(plan: &PlanResponse) -> Vec<&Itinerary> {
    plan.itineraries
        .iter()
        .filter(|i| i.legs.iter().any(|l| l.mode != Mode::Walk))
        .collect()
}

#[tokio::test]
async fn single_ride() {
    let (mock, router) = ready_app().await;
    let before = mock.call_count();
    let dep = "2026-11-30T06:15:00+01:00";
    let plan1 = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 3)).await;
    check_invariants(&plan1, dep, 3);
    assert_eq!(plan1.itineraries.len(), 3, "{plan1:#?}");
    let rides = transit(&plan1);
    assert!(!rides.is_empty());
    let first = rides[0];
    assert_eq!(first.transfers, 0);
    let modes: Vec<Mode> = first.legs.iter().map(|l| l.mode).collect();
    assert_eq!(modes, [Mode::Walk, Mode::Bus, Mode::Walk]);
    let bus = &first.legs[1];
    assert_eq!(bus.trip_id.as_deref(), Some("T02"), "06:20 from S1");
    assert_eq!(bus.departure, time("2026-11-30T06:20:00+01:00"));
    assert_eq!(bus.arrival, time("2026-11-30T06:24:00+01:00"));
    assert_eq!(bus.from.stop_id.as_deref(), Some("S1"));
    assert_eq!(bus.to.stop_id.as_deref(), Some("S3"));
    assert_eq!(bus.headsign.as_deref(), Some("Fixture Sud"));
    let route = bus.route.as_ref().unwrap();
    assert_eq!(
        (route.short_name.as_deref(), route.color.as_deref()),
        (Some("1"), Some("#5B5B5B"))
    );
    assert_eq!(bus.intermediate_stops.len(), 1);
    assert_eq!(bus.intermediate_stops[0].stop_id, "S2");
    let Geometry::LineString { coordinates } = &bus.geometry;
    assert_eq!(coordinates.len(), 3, "mock segment: straight lines via S2");
    assert!(bus.distance_m > 400);
    // The first walk is delayed so the traveller does not wait at S1.
    assert_eq!(first.legs[0].arrival, bus.departure);
    // Later departures fill the remaining slots; the direct walk (< 2 km) is included.
    assert!(plan1.itineraries.iter().any(|i| i.legs.len() == 1));
    assert!(rides
        .iter()
        .any(|i| i.legs[1].trip_id.as_deref() == Some("T03")));

    // calendar + two rounds (the stops of the later departures are asked for
    // with those of the second one) + segments.
    assert_eq!(plan1.timing.graph_calls, 4);
    assert_eq!(mock.call_count() - before, 4);

    // The calendar answer is cached across requests and not counted.
    let before = mock.call_count();
    let plan2 = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 5)).await;
    check_invariants(&plan2, dep, 5);
    assert_eq!(plan2.timing.graph_calls, 3);
    assert_eq!(mock.call_count() - before, 3);
    assert_eq!(plan2.itineraries.len(), 5);
}

#[tokio::test]
async fn one_transfer_with_a_walk_between_lines() {
    let (_mock, router) = ready_app().await;
    let dep = "2026-11-30T06:15:00+01:00";
    let plan = plan(&router, &body(NEAR_S1, NEAR_S4, dep, 3)).await;
    check_invariants(&plan, dep, 3);
    let it = transit(&plan)
        .into_iter()
        .find(|i| i.transfers == 1)
        .unwrap_or_else(|| panic!("a one-transfer itinerary: {plan:#?}"));
    let modes: Vec<Mode> = it.legs.iter().map(|l| l.mode).collect();
    assert_eq!(
        modes,
        [Mode::Walk, Mode::Bus, Mode::Walk, Mode::Bus, Mode::Walk]
    );
    assert_eq!(it.legs[1].trip_id.as_deref(), Some("T02"));
    // Getting off at S2 and walking ~170 m to S5 beats riding on to S3.
    assert_eq!(
        (
            it.legs[2].from.stop_id.as_deref(),
            it.legs[2].to.stop_id.as_deref()
        ),
        (Some("S2"), Some("S5"))
    );
    assert!(
        (100..250).contains(&it.legs[2].distance_m),
        "{:?}",
        it.legs[2].distance_m
    );
    assert_eq!(it.legs[3].trip_id.as_deref(), Some("U02"));
    assert_eq!(
        it.legs[3].route.as_ref().unwrap().color.as_deref(),
        Some("#E31E24")
    );
    // Slower than the ~330 m direct walk along the north street, but offered
    // because it walks less.
    assert!(it.walk_distance_m < 330, "{}", it.walk_distance_m);
}

#[tokio::test]
async fn boarding_and_alighting_restrictions() {
    let dep = "2026-11-30T06:15:00+01:00";
    // Without restrictions the rider boards line 1 at S1 and leaves it at S2
    // (previous test).
    let mut data = mock_graph::fixture();
    data.patterns[0].no_drop_off = vec![1];
    let (_mock, router) = ready_app_with(data).await;
    let restricted = plan(&router, &body(NEAR_S1, NEAR_S4, dep, 3)).await;
    check_invariants(&restricted, dep, 3);
    let rides = transit(&restricted);
    assert!(!rides.is_empty(), "{restricted:#?}");
    for it in rides {
        assert_eq!(it.legs[1].to.stop_id.as_deref(), Some("S3"), "{it:#?}");
    }

    let mut data = mock_graph::fixture();
    data.patterns[0].no_pickup = vec![0];
    let (_mock, router) = ready_app_with(data).await;
    let restricted = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 3)).await;
    check_invariants(&restricted, dep, 3);
    let rides = transit(&restricted);
    assert!(!rides.is_empty(), "{restricted:#?}");
    for it in rides {
        assert_eq!(it.legs[1].from.stop_id.as_deref(), Some("S2"), "{it:#?}");
    }
}

#[tokio::test]
async fn no_service_day_is_walk_only() {
    let mut data = mock_graph::fixture();
    data.no_service_dates = vec!["2026-12-24".parse().unwrap(), "2026-12-25".parse().unwrap()];
    let (mock, router) = ready_app_with(data).await;
    let dep = "2026-12-25T06:15:00+01:00";
    let before = mock.call_count();
    let plan1 = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 3)).await;
    check_invariants(&plan1, dep, 3);
    assert!(transit(&plan1).is_empty(), "{plan1:#?}");
    assert_eq!(plan1.itineraries.len(), 1, "the direct walk");
    assert_eq!(plan1.timing.graph_calls, 1, "only the calendar");
    assert_eq!(mock.call_count() - before, 1);
    let plan2 = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 3)).await;
    assert_eq!(plan2.timing.graph_calls, 0, "calendar cached");

    // The next day runs again.
    let dep = "2026-12-26T06:15:00+01:00";
    let plan3 = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 3)).await;
    assert!(!transit(&plan3).is_empty());
}

#[tokio::test]
async fn after_midnight_trip_of_the_previous_service_day() {
    let (_mock, router) = ready_app().await;
    let dep = "2026-12-01T00:20:00+01:00";
    let plan = plan(&router, &body(NEAR_S1, NEAR_S3, dep, 3)).await;
    check_invariants(&plan, dep, 3);
    let rides = transit(&plan);
    assert_eq!(rides.len(), 1, "{plan:#?}");
    let bus = &rides[0].legs[1];
    assert_eq!(bus.trip_id.as_deref(), Some("TN"));
    assert_eq!(bus.departure, time("2026-12-01T00:30:00+01:00"));
    assert_eq!(bus.arrival, time("2026-12-01T00:34:00+01:00"));
    assert_eq!(
        bus.intermediate_stops[0].arrival,
        time("2026-12-01T00:32:00+01:00")
    );
}

#[tokio::test]
async fn search_window_per_request() {
    let (_mock, router) = ready_app().await;
    // Line 1 starts at 06:00: four hours after the departure.
    let dep = "2026-11-30T02:00:00+01:00";
    let with_window = |window: Option<u32>| {
        let mut b: serde_json::Value =
            serde_json::from_str(&body(NEAR_S1, NEAR_S3, dep, 3)).unwrap();
        if let Some(w) = window {
            b["search_window_s"] = w.into();
        }
        b.to_string()
    };
    for window in [Some(1800), None, Some(10_800)] {
        let plan = plan(&router, &with_window(window)).await;
        check_invariants(&plan, dep, 3);
        assert!(transit(&plan).is_empty(), "{window:?}: {plan:#?}");
    }
    let plan = plan(&router, &with_window(Some(5 * 3600))).await;
    check_invariants(&plan, dep, 3);
    let rides = transit(&plan);
    assert!(!rides.is_empty(), "{plan:#?}");
    assert_eq!(rides[0].legs[1].trip_id.as_deref(), Some("T00"), "06:00");
}

#[tokio::test]
async fn max_access_per_request() {
    let (_mock, router) = ready_app().await;
    let dep = "2026-11-30T06:15:00+01:00";
    // About 110 m from the nearest stop (S1 for the origin, S3 for the
    // destination), the other end next to a stop.
    for (from, to) in [(grid(3, 1), NEAR_S3), (NEAR_S1, grid(0, 2))] {
        let with_access = |access: Option<u32>| {
            let mut b: serde_json::Value = serde_json::from_str(&body(from, to, dep, 3)).unwrap();
            if let Some(m) = access {
                b["max_access_m"] = m.into();
            }
            b.to_string()
        };
        let near = plan(&router, &with_access(Some(100))).await;
        check_invariants(&near, dep, 3);
        assert!(transit(&near).is_empty(), "{from:?} {to:?}: {near:#?}");
        assert!(!near.itineraries.is_empty(), "the direct walk");
        for access in [None, Some(200)] {
            let far = plan(&router, &with_access(access)).await;
            check_invariants(&far, dep, 3);
            assert!(
                !transit(&far).is_empty(),
                "{from:?} {to:?} {access:?}: {far:#?}"
            );
        }
    }
}

#[tokio::test]
async fn origin_equals_destination() {
    let (mock, router) = ready_app().await;
    let dep = "2026-11-30T06:15:00+01:00";
    let before = mock.call_count();
    let plan = plan(&router, &body(grid(1, 1), grid(1, 1), dep, 3)).await;
    check_invariants(&plan, dep, 3);
    assert_eq!(plan.itineraries.len(), 1);
    let it = &plan.itineraries[0];
    assert_eq!(
        (it.legs.len(), it.duration_s, it.walk_distance_m),
        (1, 0, 0)
    );
    assert_eq!(plan.timing.graph_calls, 0, "no transit search");
    assert_eq!(mock.call_count(), before);
}

#[tokio::test]
async fn graph_failures_are_502() {
    for path in ["/v1/calendar", "/v1/patterns-by-stops", "/v1/trip-segments"] {
        let mut data = mock_graph::fixture();
        data.failing_paths = vec![path.into()];
        let (_mock, router) = ready_app_with(data).await;
        let request = body(NEAR_S1, NEAR_S3, "2026-11-30T06:15:00+01:00", 3);
        let (status, _, json) = send(&router, post_json("/plan", &request)).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{path}: {json}");
        let error: ErrorBody = serde_json::from_value(json).unwrap();
        assert_eq!(error.error.code, ErrorCode::GraphUnavailable);
        assert!(
            error.error.message.contains(path),
            "{}",
            error.error.message
        );
    }
}
