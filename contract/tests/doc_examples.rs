//! Every `<!-- example: NAME -->` JSON block in docs/contracts.md must
//! deserialize into its Rust type and serialize back to the same JSON value,
//! so docs and types cannot drift apart. The graph API examples also go
//! through their rkyv archives, whose bytes pin `RKYV_SCHEMA`.

use std::fmt::Debug;

use tm_contract::wire::{encode, AlignedVec, ValidatedArchive, WireType, RKYV_SCHEMA};
use tm_contract::{admin, graph, mobility, plan, realtime, ErrorBody, Health, Mode};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

const CONTRACT_DOC: &str = include_str!("../../docs/contracts.md");

/// How to check an example: its name, its JSON and the archives so far.
type Check = fn(&str, &str, &mut Vec<u8>);

const CHECKS: &[(&str, Check)] = &[
    ("common.error", json_round_trip::<ErrorBody>),
    ("common.health", json_round_trip::<Health>),
    ("graph.feed.response", wire_round_trip::<graph::FeedInfo>),
    ("graph.stops.response", wire_round_trip::<graph::StopsResponse>),
    ("graph.routes.response", wire_round_trip::<graph::RoutesResponse>),
    ("graph.calendar.response", wire_round_trip::<graph::CalendarResponse>),
    ("graph.patterns_by_stops.request", wire_round_trip::<graph::PatternsByStopsRequest>),
    ("graph.patterns_by_stops.response", wire_round_trip::<graph::PatternsByStopsResponse>),
    ("graph.trip_segments.request", wire_round_trip::<graph::TripSegmentsRequest>),
    ("graph.trip_segments.response", wire_round_trip::<graph::TripSegmentsResponse>),
    ("graph.trips.response", wire_round_trip::<mobility::TripsResponse>),
    ("graph.trip.response", wire_round_trip::<mobility::TripDetail>),
    ("graph.stop.response", wire_round_trip::<mobility::StopDetail>),
    ("graph.alerts.response", wire_round_trip::<realtime::AlertsResponse>),
    ("graph.vehicles.response", wire_round_trip::<realtime::VehiclesResponse>),
    ("graph.departures.request", wire_round_trip::<mobility::DeparturesRequest>),
    ("graph.departures.response", wire_round_trip::<mobility::DeparturesResponse>),
    ("core.info.response", json_round_trip::<plan::InfoResponse>),
    ("core.stops.response", json_round_trip::<plan::StopsResponse>),
    ("core.plan.request", json_round_trip::<plan::PlanRequest>),
    ("core.plan.request_minimal", json_round_trip::<plan::PlanRequest>),
    ("core.plan.request_to_place", json_round_trip::<plan::PlanRequest>),
    ("core.plan.request_on_board", json_round_trip::<plan::PlanRequest>),
    ("core.plan.request_own_vehicle", json_round_trip::<plan::PlanRequest>),
    ("core.plan.request_way_back", json_round_trip::<plan::PlanRequest>),
    ("core.plan.response", json_round_trip::<plan::PlanResponse>),
    ("core.plan.response_own_vehicle", json_round_trip::<plan::PlanResponse>),
    ("core.plan.error", json_round_trip::<ErrorBody>),
    ("core.admin.register.request", json_round_trip::<admin::RegisterRequest>),
    ("core.admin.register.response", json_round_trip::<admin::RegisterResponse>),
    ("core.admin.graphs.response", json_round_trip::<admin::RegistryResponse>),
    ("core.admin.error", json_round_trip::<ErrorBody>),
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

/// The same JSON after a way through the type.
fn json_round_trip<T: DeserializeOwned + Serialize>(name: &str, json: &str, _: &mut Vec<u8>) {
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

/// [`json_round_trip`], then through the archive of the same value. Adds the archived bytes
/// to `layout` and damages them in every way that one wrong byte or a short read
/// can: that must give an error or some other value.
fn wire_round_trip<T>(name: &str, json: &str, layout: &mut Vec<u8>)
where
    T: WireType + PartialEq + Debug,
{
    json_round_trip::<T>(name, json, layout);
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
    for (name, _) in CHECKS {
        assert!(examples.iter().any(|(n, _)| n == name), "missing example {name}");
    }
    for (name, json) in &examples {
        let check = CHECKS.iter().find(|(n, _)| n == name);
        let (_, check) = check.unwrap_or_else(|| panic!("unknown example name {name}; add it to this test"));
        check(name, json, &mut layout);
    }
    // The examples do not have every mode.
    let modes = vec![Mode::Walk, Mode::Bus, Mode::Tram, Mode::Rail, Mode::Ferry];
    layout.extend_from_slice(&encode(&modes).unwrap());
    assert_eq!(
        fingerprint(&layout),
        RKYV_SCHEMA,
        "the archives of the graph API examples changed: set RKYV_SCHEMA to the left value"
    );
}

fn example<T: DeserializeOwned>(name: &str) -> T {
    let examples = extract_examples(CONTRACT_DOC);
    let (_, json) = examples.iter().find(|(n, _)| n == name).unwrap();
    serde_json::from_str(json).unwrap()
}

#[test]
fn examples_make_sense() {
    let found: graph::PatternsByStopsResponse = example("graph.patterns_by_stops.response");
    for pattern in &found.patterns {
        for trip in &pattern.trips {
            assert_eq!(trip.arrivals.len(), pattern.stop_ids.len());
            assert_eq!(trip.departures.len(), pattern.stop_ids.len());
        }
    }
    let plans = ["core.plan.response", "core.plan.response_own_vehicle"];
    let plans = plans.map(example::<plan::PlanResponse>);
    for itinerary in plans.iter().flat_map(|plan| &plan.itineraries) {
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
            .filter(|l| l.mode == Mode::Walk)
            .map(|l| l.distance_m)
            .sum();
        assert_eq!(walk, itinerary.walk_distance_m);
    }
}
