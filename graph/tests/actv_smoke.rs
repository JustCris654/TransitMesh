//! Smoke test against the real ACTV feed in `data/gtfs/actv_aut.zip`
//! (`scripts/fetch-data.sh`). Skipped when the file is absent.

mod common;

use std::path::PathBuf;

use common::assert_pattern_invariants;
use tm_contract::graph::{PatternsByStopsRequest, TripSegmentRef, TripSegmentsRequest};
use tm_graph::{query, Feed, FeedMeta};

fn actv_path() -> Option<PathBuf> {
    let path = std::env::var_os("TM_GTFS_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data/gtfs/actv_aut.zip")
        });
    path.exists().then_some(path)
}

const MESTRE_STATION: (f64, f64) = (45.4826, 12.2316);

#[test]
fn actv_feed_loads_and_answers() {
    let Some(path) = actv_path() else {
        eprintln!("skipping: no ACTV GTFS at data/gtfs/actv_aut.zip (run scripts/fetch-data.sh)");
        return;
    };
    let feed = Feed::load(&path, FeedMeta::actv("actv-aut")).expect("ACTV feed loads");
    let info = &feed.info;
    eprintln!(
        "ACTV {}: {:?}, {} stop sequences, loaded in {} ms (debug build)",
        info.feed_version, info.counts, feed.stats.stop_sequences, feed.stats.load_ms
    );
    assert_eq!(info.timezone, "Europe/Rome");
    assert!(info.counts.stops > 1_000 && info.counts.routes > 50 && info.counts.trips > 10_000);
    assert!(info.counts.patterns >= feed.stats.stop_sequences);
    assert!(
        feed.stats.dropped_trips * 100 < info.counts.trips,
        "{:?}",
        feed.stats
    );
    assert!(info.valid_from < info.valid_to);

    assert_stored_patterns_never_overtake(&feed);

    // Weekday morning around Mestre station, on a Monday whose Sunday is in the feed.
    let date = first_weekday_on_or_after(info.valid_from.succ_opt().unwrap(), chrono::Weekday::Mon);
    let stop_ids = nearest_stops(&feed, MESTRE_STATION, 50);
    let request = PatternsByStopsRequest {
        stop_ids,
        date,
        from_time: 7 * 3600,
        to_time: 9 * 3600,
        exclude_pattern_ids: Vec::new(),
        alighting: false,
        realtime_version: None,
        bicycles: false,
    };
    let response = query::patterns_by_stops(&feed, None, &request).unwrap();
    assert_pattern_invariants(&response);
    assert!(
        response.patterns.len() > 10,
        "{} patterns",
        response.patterns.len()
    );
    assert!(response.unknown_stop_ids.is_empty());

    // Just after midnight: trips of the previous service date shifted by -24 h.
    let night = PatternsByStopsRequest {
        from_time: 0,
        to_time: 2 * 3600,
        ..request.clone()
    };
    let response = query::patterns_by_stops(&feed, None, &night).unwrap();
    assert_pattern_invariants(&response);
    let previous_day = date.pred_opt().unwrap();
    assert!(
        response
            .patterns
            .iter()
            .flat_map(|p| &p.trips)
            .any(|t| t.service_date == previous_day),
        "ACTV runs past midnight; expected trips of {previous_day}"
    );

    // Full-length geometry of a few returned trips follows ACTV shapes.
    let segments: Vec<TripSegmentRef> = response
        .patterns
        .iter()
        .take(10)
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
    let geometry = query::trip_segments(&feed, None, &request).unwrap();
    assert!(
        geometry.segments.iter().all(|s| s.from_shape),
        "ACTV trips all have shapes"
    );
}

fn assert_stored_patterns_never_overtake(feed: &Feed) {
    for pattern in &feed.patterns {
        for row in 1..pattern.trips.len() {
            let (a, b) = (pattern.departures(row - 1), pattern.departures(row));
            assert!(
                a.iter().zip(b).all(|(x, y)| x <= y),
                "{}",
                pattern.pattern_id
            );
        }
    }
}

fn first_weekday_on_or_after(
    date: chrono::NaiveDate,
    weekday: chrono::Weekday,
) -> chrono::NaiveDate {
    use chrono::Datelike;
    date.iter_days().find(|d| d.weekday() == weekday).unwrap()
}

fn nearest_stops(feed: &Feed, (lat, lon): (f64, f64), count: usize) -> Vec<String> {
    let mut stops: Vec<(f64, &str)> = feed
        .boarding_stops
        .iter()
        .map(|&s| {
            let stop = &feed.stops[s as usize].stop;
            let dx = (stop.lon - lon) * lat.to_radians().cos();
            ((dx * dx + (stop.lat - lat).powi(2)), stop.stop_id.as_str())
        })
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    stops
        .into_iter()
        .take(count)
        .map(|(_, id)| id.to_string())
        .collect()
}
