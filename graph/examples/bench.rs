//! Load and query benchmark against a real feed.
//!
//! `cargo run --release -p tm-graph --example bench [-- path/to/gtfs.zip]`
//!
//! Times `patterns-by-stops` in process (query + JSON serialisation, no
//! HTTP) for batches of stops nearest to Mestre station, a simulated
//! second RAPTOR round, and `trip-segments`.

use std::{path::PathBuf, time::Instant};

use chrono::{Datelike, NaiveDate, Weekday};
use tm_contract::graph::{PatternsByStopsRequest, TripSegmentRef, TripSegmentsRequest};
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
        "{:<34} {:>8} {:>8} {:>8} {:>8} {:>9} {:>7} {:>10}",
        "case", "p50 ms", "p95 ms", "max ms", "json ms", "patterns", "trips", "bytes"
    );
    for count in [20, 50, 100] {
        let stop_ids = nearest_stops(&feed, count);
        for (label, hours) in [("2 h", 2), ("3 h", 3)] {
            let request = window_request(stop_ids.clone(), date, 7 * 3600, hours);
            run_case(&feed, &format!("{count} stops, 07:00 + {label}"), &request);
        }
    }

    let round1 = window_request(nearest_stops(&feed, 50), date, 7 * 3600, 3);
    let response = query::patterns_by_stops(&feed, &round1).unwrap();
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
            from_index: 0,
            to_index: p.stop_ids.len() as u32 - 1,
        })
        .collect();
    let request = TripSegmentsRequest { segments };
    let mut times = Vec::with_capacity(ITERATIONS);
    let mut bytes = 0;
    for _ in 0..ITERATIONS {
        let started = Instant::now();
        let response = query::trip_segments(&feed, &request).unwrap();
        bytes = serde_json::to_vec(&response).unwrap().len();
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    let (p50, p95, max) = percentiles(&mut times);
    println!(
        "\ntrip-segments, {} full-length trips: p50 {p50:.2} ms, p95 {p95:.2} ms, max {max:.2} ms, {bytes} bytes",
        request.segments.len()
    );
}

fn run_case(feed: &Feed, label: &str, request: &PatternsByStopsRequest) {
    let mut query_ms = Vec::with_capacity(ITERATIONS);
    let mut json_ms = Vec::with_capacity(ITERATIONS);
    let (mut patterns, mut trips, mut bytes) = (0, 0, 0);
    for _ in 0..ITERATIONS {
        let started = Instant::now();
        let response = query::patterns_by_stops(feed, request).unwrap();
        let queried = Instant::now();
        let body = serde_json::to_vec(&response).unwrap();
        json_ms.push(queried.elapsed().as_secs_f64() * 1000.0);
        query_ms.push(started.elapsed().as_secs_f64() * 1000.0);
        patterns = response.patterns.len();
        trips = response.patterns.iter().map(|p| p.trips.len()).sum();
        bytes = body.len();
    }
    let (p50, p95, max) = percentiles(&mut query_ms);
    let (json_p50, _, _) = percentiles(&mut json_ms);
    println!(
        "{label:<34} {p50:>8.2} {p95:>8.2} {max:>8.2} {json_p50:>8.2} {patterns:>9} {trips:>7} {bytes:>10}"
    );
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
    }
}

fn percentiles(values: &mut [f64]) -> (f64, f64, f64) {
    values.sort_by(f64::total_cmp);
    let at = |q: f64| values[((values.len() - 1) as f64 * q).round() as usize];
    (at(0.5), at(0.95), at(1.0))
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
