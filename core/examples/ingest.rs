//! What the core does with a `patterns-by-stops` answer of a real feed, from
//! the received bytes to the end of a search over them, for an answer in rkyv
//! and in JSON.
//!
//! `cargo run --release -p tm-core --example ingest [-- path/to/gtfs.zip]`

use std::path::PathBuf;
use std::time::Instant;

use tm_contract::graph::{PatternsByStopsRequest, PatternsByStopsResponse};
use tm_contract::wire::{encode, AlignedVec, ValidatedArchive};
use tm_core::planner::load_street_graph;
use tm_core::raptor::{PatternStore, RaptorParams, Search};
use tm_core::stops::{LinkParams, LinkedStops, StopIdx, StopWalk};
use tm_graph::{query, Feed, FeedMeta, DEFAULT_GTFS_PATH};

const ITERATIONS: usize = 200;
const FROM: i32 = 8 * 3600;
const TO: i32 = 11 * 3600;

fn main() {
    let path = std::env::args().nth(1).map(PathBuf::from);
    let path = path.unwrap_or_else(|| PathBuf::from(DEFAULT_GTFS_PATH));
    let feed = Feed::load(&path, FeedMeta::actv("bench")).expect("feed loads");
    let date = feed.info.valid_from + (feed.info.valid_to - feed.info.valid_from) / 2;

    // The street network only matters for transfers: any extract will do.
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/grid.osm.pbf");
    let street = load_street_graph(fixture.as_ref()).unwrap();
    let link = LinkParams {
        stop_snap_radius_m: 500.0,
        max_transfer_m: 1000.0,
        max_cross_transfer_m: 1000.0,
        walk_speed_mps: 1.3,
    };
    let linked = LinkedStops::link(&street, query::stops_in_bbox(&feed, None).stops, link);

    println!("{date}, 08:00 + 3 h, median ms of {ITERATIONS} runs");
    println!("stops patterns   trips | rkyv: read     add  search | JSON: read     add  search");
    for count in [20, 100, linked.stops.len()] {
        // Evenly spread stops, the first ten of them reached on foot.
        let step = linked.stops.len() / count;
        let stops: Vec<StopIdx> = (0..count).map(|i| (i * step) as StopIdx).collect();
        let access: Vec<StopWalk> = stops.iter().take(10).map(|&s| walk(s)).collect();
        let request = PatternsByStopsRequest {
            stop_ids: stops
                .iter()
                .map(|&s| linked.stop(s).stop_id.clone())
                .collect(),
            date,
            from_time: FROM,
            to_time: TO,
            exclude_pattern_ids: Vec::new(),
        };
        let answer = query::patterns_by_stops(&feed, &request).unwrap();
        let (rkyv, json) = (
            encode(&answer).unwrap(),
            serde_json::to_vec(&answer).unwrap(),
        );
        let ingest = |read: &dyn Fn() -> ValidatedArchive<PatternsByStopsResponse>| {
            let mut times: [Vec<f64>; 3] = Default::default();
            for _ in 0..ITERATIONS {
                let mut store = PatternStore::new(&linked, date, FROM, TO);
                let started = Instant::now();
                let response = read();
                let read = started.elapsed();
                store.add(&linked, 0, &stops, response).unwrap();
                let added = started.elapsed();
                let params = RaptorParams {
                    max_rounds: 6,
                    min_transfer_s: 60,
                };
                let mut search = Search::new(&linked, params, FROM, &access, &[]);
                while search.next_round().is_some() {
                    search.scan_round(&store);
                }
                let steps = [read, added - read, started.elapsed() - added];
                for (times, step) in times.iter_mut().zip(steps) {
                    times.push(step.as_secs_f64() * 1000.0);
                }
            }
            times.map(|mut t| {
                t.sort_by(f64::total_cmp);
                t[t.len() / 2]
            })
        };
        let [r1, r2, r3] = ingest(&|| {
            let mut received = AlignedVec::with_capacity(rkyv.len());
            received.extend_from_slice(&rkyv);
            ValidatedArchive::new(received).unwrap()
        });
        let [j1, j2, j3] = ingest(&|| {
            let value = serde_json::from_slice(&json).unwrap();
            ValidatedArchive::from_value(&value).unwrap()
        });
        let trips: usize = answer.patterns.iter().map(|p| p.trips.len()).sum();
        println!(
            "{count:>5} {:>8} {trips:>7} |     {r1:>7.3} {r2:>7.3} {r3:>7.3} |     {j1:>7.3} {j2:>7.3} {j3:>7.3}",
            answer.patterns.len()
        );
    }
}

fn walk(stop: StopIdx) -> StopWalk {
    StopWalk {
        stop,
        distance_m: 100.0,
        duration_s: 77,
    }
}
