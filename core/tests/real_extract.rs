//! Checks on the real OSM extract (`scripts/fetch-data.sh`). Ignored by
//! default; run with `cargo test --release -p tm-core --test real_extract -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Instant;

use tm_core::planner::load_street_graph;
use tm_core::walk::{bounded_dijkstra, same_edge_distance, shortest_path, snap_endpoints};

fn extract_path() -> Option<PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../data/osm/actv-walk.osm.pbf");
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
