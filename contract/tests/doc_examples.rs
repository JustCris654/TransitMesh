//! Every `<!-- example: NAME -->` JSON block in docs/contracts.md must
//! deserialize into its Rust type and serialize back to the same JSON value,
//! so docs and types cannot drift apart.

use tm_contract::{admin, graph, plan, ErrorBody, Health};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

const CONTRACT_DOC: &str = include_str!("../../docs/contracts.md");

const EXPECTED_EXAMPLES: &[&str] = &[
    "common.error",
    "common.health",
    "graph.feed.response",
    "graph.stops.response",
    "graph.routes.response",
    "graph.calendar.response",
    "graph.patterns_by_stops.request",
    "graph.patterns_by_stops.response",
    "graph.trip_segments.request",
    "graph.trip_segments.response",
    "core.info.response",
    "core.stops.response",
    "core.plan.request",
    "core.plan.request_minimal",
    "core.plan.response",
    "core.plan.error",
    "core.admin.register.request",
    "core.admin.register.response",
    "core.admin.graphs.response",
    "core.admin.error",
];

fn extract_examples(doc: &str) -> Vec<(String, String)> {
    let mut examples = Vec::new();
    let mut lines = doc.lines();
    while let Some(line) = lines.next() {
        let Some(name) = line
            .trim()
            .strip_prefix("<!-- example:")
            .and_then(|rest| rest.strip_suffix("-->"))
        else {
            continue;
        };
        let fence = lines.next().unwrap_or_default();
        assert_eq!(
            fence.trim(),
            "```json",
            "example {name} must be followed by a json fence"
        );
        let body: Vec<&str> = lines.by_ref().take_while(|l| l.trim() != "```").collect();
        examples.push((name.trim().to_string(), body.join("\n")));
    }
    examples
}

fn assert_round_trip<T: DeserializeOwned + Serialize>(name: &str, json: &str) {
    let original: Value =
        serde_json::from_str(json).unwrap_or_else(|e| panic!("{name}: invalid JSON: {e}"));
    let typed: T = serde_json::from_value(original.clone())
        .unwrap_or_else(|e| panic!("{name}: does not match its type: {e}"));
    let reserialized = serde_json::to_value(&typed).unwrap();
    assert_eq!(
        reserialized, original,
        "{name}: fields missing from the type or from the example"
    );
}

#[test]
fn doc_examples_match_types() {
    let examples = extract_examples(CONTRACT_DOC);
    let names: Vec<&str> = examples.iter().map(|(n, _)| n.as_str()).collect();
    for expected in EXPECTED_EXAMPLES {
        assert!(names.contains(expected), "missing example {expected}");
    }
    for (name, json) in &examples {
        match name.as_str() {
            "common.error" | "core.plan.error" | "core.admin.error" => {
                assert_round_trip::<ErrorBody>(name, json)
            }
            "common.health" => assert_round_trip::<Health>(name, json),
            "graph.feed.response" => assert_round_trip::<graph::FeedInfo>(name, json),
            "graph.stops.response" => assert_round_trip::<graph::StopsResponse>(name, json),
            "graph.routes.response" => assert_round_trip::<graph::RoutesResponse>(name, json),
            "graph.calendar.response" => assert_round_trip::<graph::CalendarResponse>(name, json),
            "graph.patterns_by_stops.request" => {
                assert_round_trip::<graph::PatternsByStopsRequest>(name, json)
            }
            "graph.patterns_by_stops.response" => {
                assert_round_trip::<graph::PatternsByStopsResponse>(name, json)
            }
            "graph.trip_segments.request" => {
                assert_round_trip::<graph::TripSegmentsRequest>(name, json)
            }
            "graph.trip_segments.response" => {
                assert_round_trip::<graph::TripSegmentsResponse>(name, json)
            }
            "core.info.response" => assert_round_trip::<plan::InfoResponse>(name, json),
            "core.stops.response" => assert_round_trip::<plan::StopsResponse>(name, json),
            "core.plan.request" | "core.plan.request_minimal" => {
                assert_round_trip::<plan::PlanRequest>(name, json)
            }
            "core.plan.response" => assert_round_trip::<plan::PlanResponse>(name, json),
            "core.admin.register.request" => {
                assert_round_trip::<admin::RegisterRequest>(name, json)
            }
            "core.admin.register.response" => {
                assert_round_trip::<admin::RegisterResponse>(name, json)
            }
            "core.admin.graphs.response" => {
                assert_round_trip::<admin::RegistryResponse>(name, json)
            }
            other => panic!("unknown example name {other}; add it to this test"),
        }
    }
}

#[test]
fn pattern_example_arrays_align() {
    let examples = extract_examples(CONTRACT_DOC);
    let (_, json) = examples
        .iter()
        .find(|(n, _)| n == "graph.patterns_by_stops.response")
        .unwrap();
    let response: graph::PatternsByStopsResponse = serde_json::from_str(json).unwrap();
    for pattern in &response.patterns {
        for trip in &pattern.trips {
            assert_eq!(trip.arrivals.len(), pattern.stop_ids.len());
            assert_eq!(trip.departures.len(), pattern.stop_ids.len());
        }
    }
}

#[test]
fn plan_example_is_consistent() {
    let examples = extract_examples(CONTRACT_DOC);
    let (_, json) = examples
        .iter()
        .find(|(n, _)| n == "core.plan.response")
        .unwrap();
    let response: plan::PlanResponse = serde_json::from_str(json).unwrap();
    for itinerary in &response.itineraries {
        let span = (itinerary.arrival - itinerary.departure).num_seconds();
        assert_eq!(span, i64::from(itinerary.duration_s));
        for leg in &itinerary.legs {
            let leg_span = (leg.arrival - leg.departure).num_seconds();
            assert_eq!(leg_span, i64::from(leg.duration_s));
        }
        for pair in itinerary.legs.windows(2) {
            assert_eq!(pair[0].to, pair[1].from);
            assert!(pair[1].departure >= pair[0].arrival);
        }
        let walk: u32 = itinerary
            .legs
            .iter()
            .filter(|l| l.mode == tm_contract::Mode::Walk)
            .map(|l| l.distance_m)
            .sum();
        assert_eq!(walk, itinerary.walk_distance_m);
    }
}
