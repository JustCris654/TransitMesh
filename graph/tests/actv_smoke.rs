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

/// Feed version of the zip the contract examples were taken from.
const CONTRACT_FEED_VERSION: &str = "f38f3460291c";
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
        bicycles: vec![],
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

    if info.feed_version == CONTRACT_FEED_VERSION {
        assert_contract_examples(&feed);
    }
}

/// The `docs/contracts.md` examples were taken from this exact zip.
fn assert_contract_examples(feed: &Feed) {
    assert_eq!(feed.info.counts.stops, 2230);
    assert_eq!(feed.info.counts.routes, 96);
    assert_eq!(feed.info.counts.trips, 64166);
    assert_eq!(feed.info.bbox, [11.882432, 45.044678, 12.384969, 45.661823]);
    assert_eq!(feed.info.publisher_name, "ACTV S.p.a");
    assert_eq!(feed.info.lang.as_deref(), Some("it"));
    assert_eq!(feed.info.valid_from.to_string(), "2026-11-16");
    assert_eq!(feed.info.valid_to.to_string(), "2027-01-15");

    let calendar = query::calendar_days(
        feed,
        "2026-11-30".parse().unwrap(),
        "2026-12-01".parse().ok(),
    )
    .unwrap();
    assert_eq!(calendar.days[0].service_ids, ["AUT_798_6B1601_000"]);
    assert_eq!(calendar.days[1].service_ids, ["AUT_798_6B1602_000"]);
    for (date, service, trip_count) in [
        ("2026-11-30", "AUT_798_6B1601_000", 4571),
        ("2026-12-06", "AUT_798_6B1606_000", 2252),
        ("2026-12-25", "AUT_798_6B1609_000", 1433),
    ] {
        let calendar = query::calendar_days(feed, date.parse().unwrap(), None).unwrap();
        let day = &calendar.days[0];
        assert!(day.in_feed_range);
        assert_eq!(day.service_ids, [service]);
        assert_eq!(day.trip_count, trip_count);
    }

    let request = PatternsByStopsRequest {
        stop_ids: vec!["6027".into(), "6084".into(), "6055".into()],
        date: "2026-11-30".parse().unwrap(),
        from_time: 22500,
        to_time: 33300,
        exclude_pattern_ids: Vec::new(),
        alighting: false,
        realtime_version: None,
        bicycles: vec![],
    };
    let response = query::patterns_by_stops(feed, None, &request).unwrap();
    let trip = response
        .patterns
        .iter()
        .flat_map(|p| &p.trips)
        .find(|t| t.trip_id == "AUT_ACTV_798_2534")
        .expect("contract example trip");
    assert_eq!(trip.departures[0], 21840);
    assert_eq!(trip.departures[13], 22980);
    assert_eq!(*trip.arrivals.last().unwrap(), 24180);

    let segments = query::trip_segments(
        feed,
        None,
        &TripSegmentsRequest {
            segments: vec![TripSegmentRef {
                trip_id: "AUT_ACTV_798_2534".into(),
                service_date: None,
                from_index: 13,
                to_index: 22,
            }],
            realtime_version: None,
        },
    )
    .unwrap();
    assert_eq!(
        segments.segments[0].stop_ids,
        ["6027", "6055", "6057", "6059", "6061", "6063", "6065", "6067", "6071", "6084"]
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
