//! Smoke tests on the other regional feeds of `scripts/fetch-data.sh`:
//! MOM Treviso (`calendar_dates.txt` only) and Trenitalia clipped to the nord-est extract
//! (`trenitalia_veneto.zip`, rail). Ignored by default (real data, ~10 s in a
//! debug build):
//! `cargo test --release -p tm-graph --test regional_smoke -- --ignored --nocapture`.

mod common;

use std::path::PathBuf;

use common::assert_pattern_invariants;
use tm_contract::graph::{PatternsByStopsRequest, TripSegmentRef, TripSegmentsRequest};
use tm_contract::Mode;
use tm_graph::{query, Feed, FeedMeta};

fn data(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../data/gtfs")
        .join(name);
    path.exists().then_some(path)
}

/// Tuesday inside every feed's validity (see docs/interregional.md).
const DATE: &str = "2026-12-01";

fn stops_near(feed: &Feed, (lat, lon): (f64, f64), radius_m: f64) -> Vec<String> {
    feed.boarding_stops
        .iter()
        .map(|&s| &feed.stops[s as usize].stop)
        .filter(|s| {
            let dx = (s.lon - lon) * lat.to_radians().cos() * 111_320.0;
            let dy = (s.lat - lat) * 111_320.0;
            (dx * dx + dy * dy).sqrt() <= radius_m
        })
        .map(|s| s.stop_id.clone())
        .collect()
}

fn morning(feed: &Feed, stop_ids: Vec<String>) -> tm_contract::graph::PatternsByStopsResponse {
    let request = PatternsByStopsRequest {
        stop_ids,
        date: DATE.parse().unwrap(),
        from_time: 7 * 3600,
        to_time: 10 * 3600,
        exclude_pattern_ids: Vec::new(),
        alighting: false,
        realtime_version: None,
    };
    let response = query::patterns_by_stops(feed, None, &request).unwrap();
    assert_pattern_invariants(&response);
    response
}

#[test]
#[ignore = "needs data/gtfs/mom_treviso.zip"]
fn mom_treviso_calendar_dates_only() {
    let Some(path) = data("mom_treviso.zip") else {
        eprintln!("skipping: no data/gtfs/mom_treviso.zip");
        return;
    };
    let feed = Feed::load(&path, FeedMeta::preset("mom-treviso")).expect("MOM loads");
    let info = &feed.info;
    eprintln!(
        "MOM {}: {:?}, valid {}..{}, loaded in {} ms",
        info.feed_version, info.counts, info.valid_from, info.valid_to, feed.stats.load_ms
    );
    assert_eq!(info.feed_id, "mom-treviso");
    assert_eq!(info.timezone, "Europe/Rome");
    assert!(info.counts.stops > 3_000 && info.counts.trips > 5_000);
    let date = DATE.parse().unwrap();
    assert!(info.valid_from <= date && date <= info.valid_to);
    let day = &query::calendar_days(&feed, date, None).unwrap().days[0];
    assert!(day.trip_count > 1_000, "{day:?}");

    // Treviso station forecourt ("FS ...") is served on a weekday morning.
    let response = morning(&feed, stops_near(&feed, (45.6597, 12.2460), 300.0));
    assert!(response.patterns.len() > 5, "{}", response.patterns.len());
    assert!(response.routes.iter().all(|r| r.mode == Mode::Bus));
    assert!(response
        .routes
        .iter()
        .all(|r| r.agency_name.as_deref() == Some("Mobilità di Marca")));
    // Venezia Piazzale Roma corsia B5 and Padova autostazione are in the feed.
    assert!(!stops_near(&feed, (45.43787, 12.31925), 50.0).is_empty());
    assert!(!stops_near(&feed, (45.41649, 11.88222), 50.0).is_empty());
}

#[test]
#[ignore = "needs data/gtfs/trenitalia_veneto.zip"]
fn trenitalia_veneto_rail() {
    let Some(path) = data("trenitalia_veneto.zip") else {
        eprintln!("skipping: no data/gtfs/trenitalia_veneto.zip");
        return;
    };
    let feed = Feed::load(&path, FeedMeta::preset("trenitalia-veneto")).expect("rail loads");
    let info = &feed.info;
    eprintln!(
        "Trenitalia Veneto {}: {:?}, bbox {:?}, valid {}..{}, loaded in {} ms",
        info.feed_version,
        info.counts,
        info.bbox,
        info.valid_from,
        info.valid_to,
        feed.stats.load_ms
    );
    // Clipped to the ACTV + MOM area (padded).
    assert!(info.bbox[0] > 11.4 && info.bbox[2] < 13.0);
    assert!(info.bbox[1] > 44.9 && info.bbox[3] < 46.3);
    assert!(info.counts.stops > 50 && info.counts.stops < 400);
    // StopPlace parents are stations, not returned as boarding stops.
    assert!(feed.boarding_stops.iter().all(|&s| feed.stops[s as usize]
        .stop
        .stop_id
        .contains("ScheduledStopPoint")));

    let mestre = stops_near(&feed, (45.48203, 12.23208), 200.0);
    assert!(!mestre.is_empty(), "Venezia Mestre station");
    let response = morning(&feed, mestre);
    assert!(response.patterns.len() > 5);
    assert!(response.routes.iter().all(|r| r.mode == Mode::Rail));
    assert!(response.routes.iter().all(|r| r.route_type == 2));
    assert!(response
        .routes
        .iter()
        .all(|r| r.agency_name.as_deref() == Some("TRENITALIA")));
    // Some morning train from Mestre calls at Padova.
    let padova = stops_near(&feed, (45.41779, 11.88080), 200.0);
    assert!(!padova.is_empty());
    assert!(response
        .patterns
        .iter()
        .any(|p| p.stop_ids.iter().any(|s| padova.contains(s))));
    // Geometry: segments come back (shapes were cut to the bbox).
    let p = &response.patterns[0];
    let segments = TripSegmentsRequest {
        segments: vec![TripSegmentRef {
            trip_id: p.trips[0].trip_id.clone(),
            service_date: None,
            from_index: 0,
            to_index: p.stop_ids.len() as u32 - 1,
        }],
        realtime_version: None,
    };
    let geometry = query::trip_segments(&feed, None, &segments).unwrap();
    assert_eq!(geometry.segments[0].stop_ids, p.stop_ids);
}
