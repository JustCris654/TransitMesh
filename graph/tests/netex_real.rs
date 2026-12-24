//! NeTEx against the GTFS that Entur makes from it (Norway, licence NLOD,
//! https://developer.entur.org). Ignored by default (real data):
//!
//! ```bash
//! for o in goa bra rut; do     # Go-Ahead trains, Brakar buses, Ruter (Oslo, the largest)
//!   mkdir -p data/netex/$o
//!   for f in gtfs netex; do
//!     curl -o data/netex/$o-$f.zip https://storage.googleapis.com/marduk-production/outbound/$f/rb_$o-aggregated-$f.zip
//!   done
//!   mv data/netex/$o-netex.zip data/netex/$o/lines.zip
//!   curl -o data/netex/$o/stops.zip https://storage.googleapis.com/marduk-production/tiamat/Current_latest.zip
//! done
//! cargo test --release -p tm-graph --test netex_real -- --ignored --nocapture
//! ```

mod common;

use std::path::Path;

use common::assert_pattern_invariants;
use tm_contract::graph::PatternsByStopsRequest;
use tm_graph::{query, Feed, FeedMeta};

#[test]
#[ignore = "needs data/netex"]
fn answers_as_the_gtfs_of_the_same_operator() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../data/netex");
    for operator in ["goa", "bra", "rut"] {
        let gtfs = data.join(format!("{operator}-gtfs.zip"));
        if !gtfs.exists() {
            eprintln!("skipping: no {}", gtfs.display());
            continue;
        }
        let [netex, gtfs] = [data.join(operator), gtfs].map(|path| {
            let feed = Feed::load(&path, FeedMeta::actv(operator)).expect("feed loads");
            eprintln!(
                "{operator}: {:?}, {} shapes, loaded in {} ms, {:?}",
                feed.info.counts,
                feed.shapes.len(),
                feed.stats.load_ms,
                feed.stats.skipped_rows
            );
            feed
        });
        assert_eq!(netex.info.counts, gtfs.info.counts);
        assert_eq!(netex.info.bbox, gtfs.info.bbox);

        let first = gtfs.info.valid_from;
        assert_eq!(
            (netex.info.valid_from, netex.info.valid_to),
            (first, gtfs.info.valid_to)
        );
        for date in first
            .iter_days()
            .take_while(|date| *date <= gtfs.info.valid_to)
        {
            let trips = |feed| query::calendar_days(feed, date, None).unwrap().days[0].trip_count;
            assert_eq!(trips(&netex), trips(&gtfs), "{operator} {date}");
        }

        // A week, from every stop: what a search can ever ask for.
        for date in first.iter_days().take(7) {
            let request = PatternsByStopsRequest {
                stop_ids: gtfs
                    .boarding_stops
                    .iter()
                    .map(|&s| gtfs.stop_id(s).into())
                    .collect(),
                date,
                from_time: 0,
                to_time: 26 * 3600,
                exclude_pattern_ids: Vec::new(),
                alighting: false,
                realtime_version: None,
                bicycles: Vec::new(),
            };
            let [netex, gtfs] = [&netex, &gtfs].map(|feed| {
                let mut answer = query::patterns_by_stops(feed, None, &request).unwrap();
                assert_pattern_invariants(&answer);
                for pattern in &mut answer.patterns {
                    // Entur writes 0 where the NeTEx gives no direction.
                    pattern.direction_id = pattern.direction_id.or(Some(0));
                }
                answer
            });
            assert!(!gtfs.patterns.is_empty(), "{operator} {date}");
            assert!(netex.patterns == gtfs.patterns, "{operator} {date}");
        }
    }
}
