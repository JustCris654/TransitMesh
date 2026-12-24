//! Load and query benchmark against a real feed.
//!
//! `cargo run --release -p tm-graph --example bench [-- path/to/gtfs.zip]`
//!
//! Times `patterns-by-stops` in process (no HTTP) for batches of stops
//! nearest to Mestre station, a simulated second RAPTOR round, and
//! `trip-segments`: the query, then writing and reading the answer as JSON
//! and as rkyv. Reading rkyv is its validation; `tm-core`'s `ingest` example
//! goes on from there.

use std::{path::PathBuf, time::Instant};

use chrono::{Datelike, NaiveDate, Weekday};
use tm_contract::graph::{PatternsByStopsRequest, TripSegmentRef, TripSegmentsRequest};
use tm_contract::wire::{encode, ValidatedArchive, WireType};
use tm_graph::{query, Feed, FeedMeta, DEFAULT_GTFS_PATH};

const MESTRE_STATION: (f64, f64) = (45.4826, 12.2316);
const ITERATIONS: usize = 200;

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_GTFS_PATH));
    let started = Instant::now();
    let feed = Feed::load(&path, FeedMeta::actv("actv-aut")).expect("feed loads");
    let load_ms = started.elapsed().as_millis();
    let (_, peak_kb) = tm_graph::memory_kb().unwrap_or_default();
    tm_graph::release_freed_memory();
    let (rss_kb, _) = tm_graph::memory_kb().unwrap_or_default();
    println!(
        "load: {load_ms} ms, {:?}, {} stop sequences; RSS {} MB after load, peak {} MB",
        feed.info.counts,
        feed.stats.stop_sequences,
        rss_kb / 1024,
        peak_kb / 1024
    );

    let date = monday_in_feed(&feed);
    println!("date {date} (Monday), stops nearest to Mestre station, {ITERATIONS} runs each\n");
    println!(
        "{:<34} {:>8} {:>6} | JSON {:>7} {:>8} {:>9} | rkyv {:>7} {:>8} {:>9}",
        "median ms", "patterns", "query", "write", "read", "bytes", "write", "read", "bytes"
    );
    for count in [20, 50, 100] {
        let stop_ids = nearest_stops(&feed, count);
        for (label, hours) in [("2 h", 2), ("3 h", 3)] {
            let request = window_request(stop_ids.clone(), date, 7 * 3600, hours);
            run_case(&feed, &format!("{count} stops, 07:00 + {label}"), &request);
        }
    }

    let round1 = window_request(nearest_stops(&feed, 50), date, 7 * 3600, 3);
    let response = query::patterns_by_stops(&feed, None, &round1).unwrap();
    let mut round2_stops: Vec<String> = response
        .patterns
        .iter()
        .flat_map(|p| p.stop_ids.iter().cloned())
        .filter(|s| !round1.stop_ids.contains(s))
        .collect();
    round2_stops.sort();
    round2_stops.dedup();
    let round2 = PatternsByStopsRequest {
        stop_ids: round2_stops,
        exclude_pattern_ids: response
            .patterns
            .iter()
            .map(|p| p.pattern_id.clone())
            .collect(),
        ..round1.clone()
    };
    let label = format!(
        "round 2: {} stops, {} excl.",
        round2.stop_ids.len(),
        round2.exclude_pattern_ids.len()
    );
    run_case(&feed, &label, &round2);

    let all_stops = feed
        .boarding_stops
        .iter()
        .map(|&s| feed.stop_id(s).to_string())
        .collect();
    run_case(
        &feed,
        "all stops, 07:00 + 3 h",
        &window_request(all_stops, date, 7 * 3600, 3),
    );

    let segments: Vec<TripSegmentRef> = response
        .patterns
        .iter()
        .take(20)
        .map(|p| TripSegmentRef {
            trip_id: p.trips[0].trip_id.clone(),
            service_date: None,
            from_index: 0,
            to_index: p.stop_ids.len() as u32 - 1,
        })
        .collect();
    let request = TripSegmentsRequest {
        segments,
        realtime_version: None,
    };
    let label = format!("trip-segments: {} full trips", request.segments.len());
    measure(&label, "-", || {
        query::trip_segments(&feed, None, &request).unwrap()
    });
}

fn run_case(feed: &Feed, label: &str, request: &PatternsByStopsRequest) {
    let run = || query::patterns_by_stops(feed, None, request).unwrap();
    measure(label, &run().patterns.len().to_string(), run);
}

/// Prints one row: `query`, and its answer written and read in both formats.
fn measure<T: WireType>(label: &str, patterns: &str, query: impl Fn() -> T) {
    let mut times: [Vec<f64>; 5] = Default::default();
    let (mut json_bytes, mut rkyv_bytes) = (0, 0);
    for _ in 0..ITERATIONS {
        let answer = timed(&mut times[0], &query);
        let json = timed(&mut times[1], || serde_json::to_vec(&answer).unwrap());
        timed(&mut times[2], || {
            serde_json::from_slice::<T>(&json).unwrap()
        });
        let rkyv = timed(&mut times[3], || encode(&answer).unwrap());
        (json_bytes, rkyv_bytes) = (json.len(), rkyv.len());
        timed(&mut times[4], || ValidatedArchive::<T>::new(rkyv).unwrap());
    }
    let [query, json_write, json_read, rkyv_write, rkyv_read] = times.map(median);
    println!(
        "{label:<34} {patterns:>8} {query:>6.2} |      {json_write:>7.2} {json_read:>8.2} {json_bytes:>9} |      {rkyv_write:>7.2} {rkyv_read:>8.3} {rkyv_bytes:>9}"
    );
}

fn timed<R>(times: &mut Vec<f64>, run: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let result = run();
    times.push(started.elapsed().as_secs_f64() * 1000.0);
    result
}

fn window_request(
    stop_ids: Vec<String>,
    date: NaiveDate,
    from_time: i32,
    hours: i32,
) -> PatternsByStopsRequest {
    PatternsByStopsRequest {
        stop_ids,
        date,
        from_time,
        to_time: from_time + hours * 3600,
        exclude_pattern_ids: Vec::new(),
        alighting: false,
        realtime_version: None,
        bicycles: Vec::new(),
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// 2026-11-30 (the contract's example date) when the feed covers it, else
/// the first Monday after the feed's first day.
fn monday_in_feed(feed: &Feed) -> NaiveDate {
    let example = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
    if feed.info.valid_from < example && example <= feed.info.valid_to {
        return example;
    }
    feed.info
        .valid_from
        .iter_days()
        .skip(1)
        .find(|d| d.weekday() == Weekday::Mon)
        .unwrap()
}

fn nearest_stops(feed: &Feed, count: usize) -> Vec<String> {
    let (lat, lon) = MESTRE_STATION;
    let mut stops: Vec<(f64, &str)> = feed
        .boarding_stops
        .iter()
        .map(|&s| {
            let stop = &feed.stops[s as usize].stop;
            let dx = (stop.lon - lon) * lat.to_radians().cos();
            (dx * dx + (stop.lat - lat).powi(2), stop.stop_id.as_str())
        })
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    stops
        .into_iter()
        .take(count)
        .map(|(_, id)| id.to_string())
        .collect()
}
