mod common;

use common::{fixture_graph, grid};
use tm_core::geo::{haversine_m, line_length_m};
use tm_core::osm::{RawNode, RawOsm};
use tm_core::street::StreetGraph;
use tm_core::walk::{bounded_dijkstra, shortest_path, snap_endpoints, walk_duration_s};

const LAT_STEP_M: f64 = 111.2;
const LON_STEP_M: f64 = 109.1;

#[test]
fn loads_only_walkable_ways() {
    let g = fixture_graph();
    let stats = g.stats();
    assert_eq!(stats.nodes, 18, "16 grid nodes + 2 island nodes");
    assert_eq!(
        stats.edges,
        24 + 1 + 1,
        "grid + private foot=yes diagonal + island"
    );
    assert_eq!(stats.components, 2);
    assert_eq!(stats.largest_component_nodes, 16);
    assert_eq!(
        g.bbox(),
        [12.238, 45.488, 12.249, 45.495],
        "PBF header bbox"
    );
}

#[test]
fn snaps_to_nearest_edge() {
    let g = fixture_graph();
    let p = [12.2421, 45.4911];
    let snap = g.snap(p, 500.0).expect("near the grid");
    assert!((snap.distance_m - 11.1).abs() < 0.5, "{}", snap.distance_m);
    assert!((snap.t - 0.5).abs() < 0.01, "{}", snap.t);
    assert!((snap.point[1] - 45.491).abs() < 1e-9);
    assert!(
        g.snap([12.30, 45.52], 500.0).is_none(),
        "far from any street"
    );
}

#[test]
fn routes_on_the_grid_avoiding_excluded_ways() {
    let g = fixture_graph();
    let from = g.snap(grid(0, 0), 500.0).unwrap();
    let to = g.snap(grid(3, 3), 500.0).unwrap();
    let path = shortest_path(&g, &from, &to, 10_000.0).expect("connected");
    // Grid path using the 6-11 diagonal; the motorway 1-16 (469 m) is not walkable.
    let diagonal = haversine_m(grid(1, 1), grid(2, 2));
    let expected = 2.0 * LAT_STEP_M + 2.0 * LON_STEP_M + diagonal;
    assert!(
        (path.distance_m - expected).abs() < 2.0,
        "{} vs {expected}",
        path.distance_m
    );
    assert_eq!(path.geometry.first(), Some(&grid(0, 0)));
    assert_eq!(path.geometry.last(), Some(&grid(3, 3)));
    assert!((line_length_m(&path.geometry) - path.distance_m).abs() < 1e-6);
    assert!(path.geometry.contains(&grid(1, 1)) && path.geometry.contains(&grid(2, 2)));
}

#[test]
fn path_includes_off_network_stretches() {
    let g = fixture_graph();
    let start = [12.2400, 45.4899];
    let end = [12.2442, 45.4931];
    let from = g.snap(start, 500.0).unwrap();
    let to = g.snap(end, 500.0).unwrap();
    let path = shortest_path(&g, &from, &to, 10_000.0).unwrap();
    assert_eq!(path.geometry.first(), Some(&start));
    assert_eq!(path.geometry[1], grid(0, 0));
    assert_eq!(path.geometry.last(), Some(&end));
    assert!(path.distance_m > from.distance_m + to.distance_m + 400.0);
}

#[test]
fn same_edge_walk_goes_straight_along_it() {
    let g = fixture_graph();
    let from = g.snap([12.2403, 45.4901], 500.0).unwrap();
    let to = g.snap([12.2410, 45.4901], 500.0).unwrap();
    assert_eq!(from.edge, to.edge);
    let path = shortest_path(&g, &from, &to, 10_000.0).unwrap();
    assert_eq!(path.geometry.len(), 4);
    let along = 0.0007 * LON_STEP_M / 0.0014;
    assert!(
        (path.distance_m - (along + 2.0 * 11.12)).abs() < 1.0,
        "{}",
        path.distance_m
    );
}

#[test]
fn no_path_between_components_or_beyond_limit() {
    let g = fixture_graph();
    let grid_snap = g.snap(grid(1, 3), 500.0).unwrap();
    let island = g.snap([12.2470, 45.4920], 500.0).unwrap();
    assert!(shortest_path(&g, &grid_snap, &island, 10_000.0).is_none());
    let far_corner = g.snap(grid(3, 0), 500.0).unwrap();
    assert!(shortest_path(&g, &grid_snap, &far_corner, 200.0).is_none());
    assert!(shortest_path(&g, &grid_snap, &far_corner, 1_000.0).is_some());
}

#[test]
fn bounded_dijkstra_visits_in_order_within_radius() {
    let g = fixture_graph();
    let snap = g.snap(grid(0, 0), 500.0).unwrap();
    let mut visited = Vec::new();
    bounded_dijkstra(&g, &snap_endpoints(&g, &snap), 250.0, |n, d| {
        visited.push((n, d))
    });
    assert!(visited.windows(2).all(|w| w[0].1 <= w[1].1));
    assert!(visited.iter().all(|(_, d)| *d <= 250.0));
    // (0,0), (0,1), (1,0), (0,2), (2,0), (1,1)
    assert_eq!(visited.len(), 6, "{visited:?}");
}

#[test]
fn duration_uses_walking_speed() {
    assert_eq!(walk_duration_s(130.0, 1.3), 100);
    assert_eq!(walk_duration_s(0.0, 1.3), 0);
}

/// 15 x 15 grid (225 nodes, a "major" component) plus a 2-node stub closer
/// to the query point than any grid street.
fn grid_with_stub() -> StreetGraph {
    let mut raw = RawOsm::default();
    let id = |r: i64, c: i64| r * 100 + c + 1;
    for r in 0..15 {
        for c in 0..15 {
            raw.nodes.push(RawNode {
                id: id(r, c),
                lat_e7: 454_900_000 + r as i32 * 10_000,
                lon_e7: 122_400_000 + c as i32 * 14_000,
            });
        }
        raw.ways.push((0..15).map(|c| id(r, c)).collect());
    }
    for c in 0..15 {
        raw.ways.push((0..15).map(|r| id(r, c)).collect());
    }
    raw.nodes.push(RawNode {
        id: 90_001,
        lat_e7: 454_905_000,
        lon_e7: 122_407_000,
    });
    raw.nodes.push(RawNode {
        id: 90_002,
        lat_e7: 454_905_000,
        lon_e7: 122_407_100,
    });
    raw.ways.push(vec![90_001, 90_002]);
    StreetGraph::build(raw)
}

#[test]
fn snapping_prefers_major_components() {
    let g = grid_with_stub();
    assert_eq!(g.stats().components, 2);
    let p = [12.24070, 45.49052];
    let snap = g.snap(p, 500.0).unwrap();
    assert!(
        snap.distance_m > 40.0,
        "snapped to the grid, not the stub: {}",
        snap.distance_m
    );
    let near_only = g.snap(p, 10.0).unwrap();
    assert!(
        near_only.distance_m < 5.0,
        "falls back to the stub when the grid is out of range"
    );
}
