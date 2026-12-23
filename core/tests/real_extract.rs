//! Checks on a real OSM extract, `TM_OSM_PATH` or the one that
//! `scripts/fetch-data.sh` makes. Ignored by default; run with
//! `cargo test --release -p tm-core --test real_extract -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Instant;

use tm_core::access::Profile;
use tm_core::planner::load_street_graph;
use tm_core::ride::{Anchor, Motion, Paces, Places, Router, Travel, VertexSet};
use tm_core::walk::{bounded_dijkstra, same_edge_distance, shortest_path, snap_endpoints};

fn extract_path() -> Option<PathBuf> {
    let path = std::env::var_os("TM_OSM_PATH").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data/osm/actv-walk.osm.pbf"),
        PathBuf::from,
    );
    path.exists().then_some(path)
}

/// Deterministic pseudo-random points in Mestre and the Venice historic centre.
fn sample_points(n: usize) -> Vec<[f64; 2]> {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    (0..n)
        .map(|_| [12.20 + next() * 0.15, 45.43 + next() * 0.07])
        .collect()
}

#[test]
#[ignore = "needs data/osm/actv-walk.osm.pbf"]
fn astar_matches_dijkstra_on_real_extract() {
    let Some(path) = extract_path() else {
        eprintln!("skipping: no extract");
        return;
    };
    let started = Instant::now();
    let g = load_street_graph(&path).unwrap();
    eprintln!("loaded in {:?}: {:?}", started.elapsed(), g.stats());

    let snaps: Vec<_> = sample_points(120)
        .into_iter()
        .filter_map(|p| g.snap(p, 500.0))
        .collect();
    let (mut compared, mut astar_total) = (0, std::time::Duration::ZERO);
    for pair in snaps.chunks_exact(2) {
        let (from, to) = (&pair[0], &pair[1]);
        let t = Instant::now();
        let astar = shortest_path(&g, from, to, 50_000.0);
        astar_total += t.elapsed();

        let targets = snap_endpoints(&g, to);
        let mut best = same_edge_distance(from, to).unwrap_or(u32::MAX);
        bounded_dijkstra(&g, from, 50_000_000, |node, cost| {
            for &(target, extra) in &targets {
                if target == node {
                    best = best.min(cost + extra);
                }
            }
        });
        let best = f64::from(best) / 1000.0;
        match astar {
            Some(path) => {
                assert!(
                    (path.distance_m - best).abs() < 0.1 + best * 0.000_01,
                    "A* {} vs Dijkstra {best}",
                    path.distance_m
                );
                compared += 1;
            }
            None => assert!(best > 50_000.0, "A* found nothing, Dijkstra {best}"),
        }
    }
    eprintln!(
        "{compared} routed pairs agree; mean A* {:?}",
        astar_total / (snaps.len() as u32 / 2)
    );
    assert!(compared > 20);
}

/// Rides from several vehicles to several ends, with and without a walk after
/// them, on every profile.
#[test]
#[ignore = "needs data/osm/actv-walk.osm.pbf"]
fn fastest_rides_match_dijkstra_on_real_extract() {
    let Some(path) = extract_path() else {
        eprintln!("skipping: no extract");
        return;
    };
    let g = load_street_graph(&path).unwrap();
    const HOUR_MS: u32 = 3_600_000;
    for profile in Profile::ALL {
        let paces = Paces::new(profile, 1.3);
        for travel in [Travel::Walk, Travel::Ride, Travel::RideThenWalk] {
            let router = Router {
                graph: &g,
                paces: &paces,
                travel,
                no_ride: &VertexSet::EMPTY,
                no_return: &VertexSet::EMPTY,
            };
            let snap = |p: &[f64; 2], is_ride: bool| {
                if is_ride {
                    g.snap_ride(*p, profile, 500.0)
                } else {
                    g.snap(*p, 500.0)
                }
            };
            let (mut found, mut none, mut ridden_m, mut ms) = (0, 0, 0.0, 0);
            for group in sample_points(700).chunks_exact(7) {
                let anchors = |points: &[[f64; 2]], is_ride: bool| -> Vec<Anchor> {
                    let snaps = points.iter().filter_map(|p| snap(p, is_ride));
                    snaps
                        .zip([0, 90_000, 30_000])
                        .map(|(snap, ms)| Anchor { snap, ms })
                        .collect()
                };
                let starts = anchors(&group[..3], travel != Travel::Walk);
                let ends = anchors(&group[4..], travel == Travel::Ride);
                if starts.is_empty() || ends.is_empty() {
                    continue;
                }
                let places = Places::new(&g, ends.iter().map(|e| Some(e.snap)).collect());
                let reached = router.reach(&starts, &places, HOUR_MS);
                let best = reached
                    .iter()
                    .map(|&(place, ms)| ms + ends[place as usize].ms)
                    .filter(|&ms| ms <= HOUR_MS)
                    .min();
                let path = router.path(&starts, &ends, HOUR_MS);
                assert_eq!(path.as_ref().map(|p| p.ms), best, "{profile:?} {travel:?}");
                let Some(path) = path else {
                    none += 1;
                    continue;
                };
                let on_the_way: u32 = path.parts.iter().map(|p| p.ms).sum();
                assert_eq!(path.ms, starts[path.from].ms + on_the_way + ends[path.to].ms);
                found += 1;
                for part in path.parts.iter().filter(|p| p.motion == Motion::Ride) {
                    ridden_m += part.distance_m;
                    ms += part.ms;
                }
            }
            eprintln!(
                "{profile:?}, {travel:?}: {found} ways agree, {none} without, rides at {:.1} km/h",
                ridden_m * 3600.0 / f64::from(ms.max(1))
            );
            assert!(found > 20);
        }
    }
}
