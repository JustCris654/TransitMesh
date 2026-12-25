//! Smoke test against the real ACTV feed in `data/gtfs/actv_aut.zip`
//! (`scripts/fetch-data.sh`). Skipped when the file is absent.

mod common;

use std::path::PathBuf;

use chrono::{Datelike, Weekday};
use common::*;
use tm_graph::{Feed, FeedMeta};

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
    let feed = Feed::load(&path, FeedMeta::new("actv-aut")).expect("ACTV feed loads");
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
    let mut days = info.valid_from.succ_opt().unwrap().iter_days();
    let date = days.find(|day| day.weekday() == Weekday::Mon).unwrap();
    let stop_ids = stops_near(&feed, MESTRE_STATION, 700.0);
    let response = patterns_of(&feed, stop_ids.clone(), date, (hm(7, 0), hm(9, 0)));
    assert!(
        response.patterns.len() > 10,
        "{} patterns",
        response.patterns.len()
    );
    assert!(response.unknown_stop_ids.is_empty());

    // Just after midnight: trips of the previous service date shifted by -24 h.
    let response = patterns_of(&feed, stop_ids, date, (0, hm(2, 0)));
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
    let rides = whole_rides(&feed, &response);
    assert!(rides.iter().all(|s| s.from_shape), "ACTV trips all have shapes");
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
