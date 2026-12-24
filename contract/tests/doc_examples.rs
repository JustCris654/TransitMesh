//! Every `<!-- example: NAME -->` JSON block in docs/contracts.md must
//! deserialize into its Rust type and serialize back to the same JSON value,
//! so docs and types cannot drift apart. The graph API examples also go
//! through their rkyv archives, whose bytes pin `RKYV_SCHEMA`.

use std::fmt::Debug;

use tm_contract::wire::{encode, AlignedVec, ValidatedArchive, WireType, RKYV_SCHEMA};
use tm_contract::{
    admin, graph, mobility, plan, realtime, BicycleState, ErrorBody, Health, Mode,
};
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
    "graph.trips.response",
    "graph.trip.response",
    "graph.stop.response",
    "graph.alerts.response",
    "graph.vehicles.response",
    "graph.departures.request",
    "graph.departures.response",
    "core.info.response",
    "core.stops.response",
    "core.plan.request",
    "core.plan.request_minimal",
    "core.plan.request_to_place",
    "core.plan.request_on_board",
    "core.plan.request_own_vehicle",
    "core.plan.request_way_back",
    "core.plan.response",
    "core.plan.response_own_vehicle",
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

/// [`assert_round_trip`], then through the archive of the same value. Adds the
/// archived bytes to `layout` and damages them in every way that one wrong
/// byte or a short read can: that must give an error or some other value.
fn assert_wire_round_trip<T>(name: &str, json: &str, layout: &mut Vec<u8>)
where
    T: WireType + PartialEq + Debug,
{
    assert_round_trip::<T>(name, json);
    let value: T = serde_json::from_str(json).unwrap();
    let archive = ValidatedArchive::from_value(&value).unwrap();
    assert_eq!(archive.to_value().unwrap(), value, "{name}");

    let bytes = archive.as_bytes();
    layout.extend_from_slice(bytes);
    let read = |damaged: &[u8]| {
        let mut aligned = AlignedVec::new();
        aligned.extend_from_slice(damaged);
        ValidatedArchive::<T>::new(aligned).and_then(|a| a.to_value())
    };
    assert!(read(&[]).is_err(), "{name}: empty body");
    for i in 0..bytes.len() {
        let _ = read(&bytes[..i]);
        for flip in [0x01, 0x80, 0xff] {
            let mut damaged = bytes.to_vec();
            damaged[i] ^= flip;
            let _ = read(&damaged);
        }
    }
}

/// 32-bit FNV-1a.
fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    });
    format!("{hash:08x}")
}

#[test]
fn doc_examples_match_types() {
    let mut layout = Vec::new();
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
            "graph.feed.response" => {
                assert_wire_round_trip::<graph::FeedInfo>(name, json, &mut layout)
            }
            "graph.stops.response" => {
                assert_wire_round_trip::<graph::StopsResponse>(name, json, &mut layout)
            }
            "graph.routes.response" => {
                assert_wire_round_trip::<graph::RoutesResponse>(name, json, &mut layout)
            }
            "graph.calendar.response" => {
                assert_wire_round_trip::<graph::CalendarResponse>(name, json, &mut layout)
            }
            "graph.patterns_by_stops.request" => {
                assert_wire_round_trip::<graph::PatternsByStopsRequest>(name, json, &mut layout)
            }
            "graph.patterns_by_stops.response" => {
                assert_wire_round_trip::<graph::PatternsByStopsResponse>(name, json, &mut layout)
            }
            "graph.trip_segments.request" => {
                assert_wire_round_trip::<graph::TripSegmentsRequest>(name, json, &mut layout)
            }
            "graph.trip_segments.response" => {
                assert_wire_round_trip::<graph::TripSegmentsResponse>(name, json, &mut layout)
            }
            "graph.trips.response" => {
                assert_wire_round_trip::<mobility::TripsResponse>(name, json, &mut layout)
            }
            "graph.trip.response" => {
                assert_wire_round_trip::<mobility::TripDetail>(name, json, &mut layout)
            }
            "graph.stop.response" => {
                assert_wire_round_trip::<mobility::StopDetail>(name, json, &mut layout)
            }
            "graph.alerts.response" => {
                assert_wire_round_trip::<realtime::AlertsResponse>(name, json, &mut layout)
            }
            "graph.vehicles.response" => {
                assert_wire_round_trip::<realtime::VehiclesResponse>(name, json, &mut layout)
            }
            "graph.departures.request" => {
                assert_wire_round_trip::<mobility::DeparturesRequest>(name, json, &mut layout)
            }
            "graph.departures.response" => {
                assert_wire_round_trip::<mobility::DeparturesResponse>(name, json, &mut layout)
            }
            "core.info.response" => assert_round_trip::<plan::InfoResponse>(name, json),
            "core.stops.response" => assert_round_trip::<plan::StopsResponse>(name, json),
            "core.plan.request"
            | "core.plan.request_minimal"
            | "core.plan.request_to_place"
            | "core.plan.request_on_board"
            | "core.plan.request_own_vehicle"
            | "core.plan.request_way_back" => {
                assert_round_trip::<plan::PlanRequest>(name, json)
            }
            "core.plan.response" | "core.plan.response_own_vehicle" => {
                assert_round_trip::<plan::PlanResponse>(name, json)
            }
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
    // The examples do not have every mode and state.
    let modes = vec![Mode::Walk, Mode::Bus, Mode::Tram, Mode::Rail, Mode::Ferry];
    layout.extend_from_slice(&encode(&modes).unwrap());
    let states = vec![BicycleState::Unknown, BicycleState::Allowed, BicycleState::NotAllowed];
    layout.extend_from_slice(&encode(&states).unwrap());
    assert_eq!(
        fingerprint(&layout),
        RKYV_SCHEMA,
        "the archives of the graph API examples changed: set RKYV_SCHEMA to the left value"
    );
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
fn plan_examples_are_consistent() {
    let examples = extract_examples(CONTRACT_DOC);
    let answers = examples.iter().filter(|(name, _)| name.starts_with("core.plan.response"));
    let itineraries = answers.flat_map(|(_, json)| {
        serde_json::from_str::<plan::PlanResponse>(json).unwrap().itineraries
    });
    for itinerary in itineraries {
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
