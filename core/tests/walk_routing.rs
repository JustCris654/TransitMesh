mod common;

use common::{fixture_graph, grid};
use tm_core::access::Profile;
use tm_core::geo::{haversine_m, line_length_m};
use tm_core::no_bicycles::NoBicycles;
use tm_core::osm::{way_access, RawOsm, MISSING};
use tm_core::street::StreetGraph;
use tm_core::walk::{bounded_dijkstra, shortest_path, walk_duration_s};
use tm_core::way::Way;

const LAT_STEP_M: f64 = 111.2;
const LON_STEP_M: f64 = 109.1;

#[test]
fn loads_the_usable_ways() {
    let g = fixture_graph();
    let stats = g.stats();
    assert_eq!(stats.nodes, 20, "16 grid nodes + 4 island nodes");
    assert_eq!(
        stats.walkable_edges,
        24 + 1 + 2,
        "grid + private foot=yes diagonal + islands"
    );
    assert_eq!(
        stats.edges,
        stats.walkable_edges + 2,
        "the motorway and the primary road without pedestrians"
    );
    assert_eq!(stats.components, 3);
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
    let half = LON_STEP_M / 2.0 * 1000.0;
    assert!((snap.along_mm as f64 - half).abs() < 500.0, "{snap:?}");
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
fn a_gate_closes_a_shortcut_but_not_a_junction_or_the_only_way_out() {
    let town = tm_core::planner::load_street_graph(&common::town_path()).unwrap();
    // Go round gate 106, past a lift gate and the gate of a private driveway.
    let [a, b] = [45.4945, 45.5010].map(|lat| town.snap([12.5528, lat], 1.0).unwrap());
    let path = shortest_path(&town, &a, &b, 1200.0).unwrap();
    assert!(path.geometry.contains(&[12.5548, 45.4990]));
}

#[test]
fn bounded_dijkstra_visits_in_order_within_radius() {
    let g = fixture_graph();
    let snap = g.snap(grid(0, 0), 500.0).unwrap();
    let mut visited = Vec::new();
    bounded_dijkstra(&g, &snap, 250_000, |n, d| visited.push((n, d)));
    assert!(visited.windows(2).all(|w| w[0].1 <= w[1].1));
    assert!(visited.iter().all(|(_, d)| *d <= 250_000));
    // (0,0), (0,1), (1,0), (0,2), (2,0), (1,1)
    assert_eq!(visited.len(), 6, "{visited:?}");
}

#[test]
fn duration_uses_walking_speed() {
    assert_eq!(walk_duration_s(130.0, 1.3), 100);
    assert_eq!(walk_duration_s(130.1, 1.3), 101, "never faster than 1.3 m/s");
    assert_eq!(walk_duration_s(0.0, 1.3), 0);
}

/// Points in 1e-7 degrees east and north of (12.24, 45.49), joined by ways.
fn network(points: &[[i32; 2]], ways: &[&[u32]]) -> StreetGraph {
    let mut raw = RawOsm {
        points: points
            .iter()
            .map(|[east, north]| [122_400_000 + east, 454_900_000 + north])
            .collect(),
        ..RawOsm::default()
    };
    for way in ways {
        let access = way_access([("highway", "footway")]);
        raw.push_way(access, Way::default(), way.iter().copied());
    }
    StreetGraph::build(raw)
}

fn place(east: i32, north: i32) -> [f64; 2] {
    [
        (122_400_000 + east) as f64 / 1e7,
        (454_900_000 + north) as f64 / 1e7,
    ]
}

/// A street that crosses the area with its ends and its middle outside, one that
/// ends beyond it, and three beside it.
#[test]
fn an_area_without_bicycles_closes_only_the_streets_inside() {
    let points = [[0, 0], [40_000, 0], [0, 20_000], [40_000, 20_000], [20_000, 10_000]];
    let points = points.map(|[east, north]| [122_400_000 + east, 454_900_000 + north]);
    let mut raw = RawOsm { points: points.into(), ..RawOsm::default() };
    for way in [&[0, 1][..], &[2, 3], &[0, 2], &[1, 3], &[2, 4]] {
        raw.push_way(way_access([("highway", "residential")]), Way::default(), way.iter().copied());
    }
    let [west, south] = place(5_000, 5_000);
    let [east, north] = place(15_000, 25_000);
    let ring = [[west, south], [east, south], [east, north], [west, north], [west, south]];
    let area = serde_json::json!({"type": "FeatureCollection", "features": [
        {"properties": null, "geometry": {"type": "Polygon", "coordinates": [ring]}},
    ]});
    raw.no_bicycles = NoBicycles::parse(&area.to_string()).unwrap();
    let g = StreetGraph::build(raw);
    let snapped = |[east, north]: [i32; 2], profile| {
        g.snap_ride(place(east, north), profile, 60.0).is_some()
    };
    // Just east of the strip, only the street beyond it is within 150 m.
    let beside = place(16_000, 19_000);
    assert!(g.snap_ride(beside, Profile::Bicycle, 150.0).is_none());
    let east = g.snap_ride(beside, Profile::Bicycle, 200.0).unwrap();
    assert_eq!(east.point, place(40_000, 19_000));
    // A parking place inside the area cannot borrow a nearby street outside it.
    let inside = place(10_000, 10_000);
    assert!(g.snap_ride(inside, Profile::Bicycle, 200.0).is_none());
    assert!(g.snap_ride(inside, Profile::Car, 200.0).is_some());
    for street in [[20_000, 20_000], [10_000, 15_000]] {
        assert!(!snapped(street, Profile::Bicycle) && !snapped(street, Profile::Scooter));
        assert!(snapped(street, Profile::Car) && g.snap(place(street[0], street[1]), 60.0).is_some());
    }
    assert!([[20_000, 0], [0, 10_000], [40_000, 10_000]].iter().all(|&s| snapped(s, Profile::Bicycle)));
}

/// A hairpin whose ends are joined by a short street, a square that starts and
/// ends at the same junction, and a way that leaves the extract in between.
#[test]
fn walks_between_points_of_one_edge_take_the_shorter_way_round() {
    let g = network(
        &[
            [0, 0],
            [0, 30_000],
            [1_000, 30_000],
            [1_000, 0],
            [20_000, 0],
            [20_000, 10_000],
            [34_000, 10_000],
            [34_000, 0],
        ],
        &[&[0, 1, 2, 3], &[0, 3], &[3, 4], &[4, 5, 6, 7, 4], &[0, MISSING, 4]],
    );
    assert_eq!(g.stats().nodes, 3, "bends are not vertices");
    assert_eq!(g.stats().largest_component_nodes, 8, "bends count too");
    assert_eq!(g.stats().edges, 4, "none over the missing node");
    let walk = |from, to| {
        let (from, to) = (g.snap(from, 5.0).unwrap(), g.snap(to, 5.0).unwrap());
        let path = shortest_path(&g, &from, &to, 10_000.0).unwrap();
        let back = shortest_path(&g, &to, &from, 10_000.0).unwrap();
        assert!((path.distance_m - back.distance_m).abs() < 1e-6);
        (from.edge == to.edge, path.distance_m, path.geometry)
    };

    // Near the open end of the hairpin: across the short street.
    let (same_edge, metres, geometry) = walk(place(0, 3_000), place(1_000, 3_000));
    assert!(same_edge);
    assert!((metres - (2.0 * 33.4 + 7.8)).abs() < 0.5, "{metres}");
    assert!(geometry.contains(&place(0, 0)) && geometry.contains(&place(1_000, 0)));
    // Near the bend: along it, corners included.
    let (_, metres, geometry) = walk(place(0, 27_000), place(1_000, 27_000));
    assert!((metres - (2.0 * 33.4 + 7.8)).abs() < 0.5, "{metres}");
    assert!(geometry.contains(&place(0, 30_000)) && geometry.contains(&place(1_000, 30_000)));
    // Around the square through the junction, not along the three far sides.
    let (same_edge, metres, _) = walk(place(20_000, 1_000), place(22_000, 0));
    assert!(same_edge);
    assert!((metres - (11.1 + 15.6)).abs() < 0.5, "{metres}");
    // Out of the square over its nearest side, then half the hairpin.
    let (_, metres, geometry) = walk(place(22_000, 0), place(0, 28_000));
    let expected = 15.6 + 19_000.0 * 0.00779_45 + 7.8 + 28_000.0 * 0.011_119_5;
    assert!((metres - expected).abs() < 0.5, "{metres} vs {expected}");
    assert!((line_length_m(&geometry) - metres).abs() < 1e-6);
}

/// A dead end drawn out and back: each point of it is on both passes, and a walk
/// between two of them must not take the long way round.
#[test]
fn a_way_that_doubles_back_makes_no_detour() {
    let g = network(&[[0, 0], [7_000, 31_000]], &[&[0, 1, 0]]);
    let along = |i: i32| place(700 * i, 3_100 * i);
    let first = g.snap(along(1), 5.0).unwrap();
    for i in 2..10 {
        let to = g.snap(along(i), 5.0).unwrap();
        let path = shortest_path(&g, &first, &to, 10_000.0).unwrap();
        let expected = haversine_m(along(1), along(i));
        assert!((path.distance_m - expected).abs() < 0.5, "{i}: {path:?}");
    }
}

/// 15 x 15 grid (225 nodes, a "major" component) plus a 2-node stub closer
/// to the query point than any grid street.
fn grid_with_stub() -> StreetGraph {
    let mut points: Vec<[i32; 2]> = (0..225)
        .map(|i| [i % 15 * 14_000, i / 15 * 10_000])
        .collect();
    points.extend([[7_000, 5_000], [7_100, 5_000]]);
    let rows = (0..15).map(|r| (0..15).map(|c| r * 15 + c).collect::<Vec<u32>>());
    let cols = (0..15).map(|c| (0..15).map(|r| r * 15 + c).collect());
    let ways: Vec<Vec<u32>> = rows.chain(cols).chain([vec![225, 226]]).collect();
    network(&points, &ways.iter().map(Vec::as_slice).collect::<Vec<_>>())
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
