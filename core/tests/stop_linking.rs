mod common;

use common::{fixture_graph, grid};
use tm_core::mock_graph;
use tm_core::stops::{LinkParams, LinkedStops};
use tm_core::walk::shortest_path;

const PARAMS: LinkParams = LinkParams {
    stop_snap_radius_m: 500.0,
    max_transfer_m: 500.0,
    max_cross_transfer_m: 600.0,
    walk_speed_mps: 1.3,
};

/// The fixture's line 1 stops and `FAR` (line 2's S4/S5 left out).
fn linked() -> (tm_core::street::StreetGraph, LinkedStops) {
    let g = fixture_graph();
    let mut fixture_stops = mock_graph::fixture().stops;
    fixture_stops.retain(|s| ["S1", "S2", "S3", "FAR"].contains(&s.stop_id.as_str()));
    let stops = LinkedStops::link_graphs(&g, vec![fixture_stops], PARAMS);
    (g, stops)
}

fn transfer_m(stops: &LinkedStops, from: &str, to: &str) -> Option<f64> {
    let (from, to) = (stops.idx(0, from)?, stops.idx(0, to)?);
    stops.transfers[from as usize]
        .iter()
        .find(|t| t.stop == to)
        .map(|t| t.distance_m)
}

#[test]
fn links_stops_near_streets_only() {
    let (_, stops) = linked();
    assert_eq!(stops.stops.len(), 4);
    assert_eq!(stops.linked_count(), 3);
    let far = stops.idx(0, "FAR").unwrap();
    assert!(stops.snaps[far as usize].is_none());
    assert!(stops.transfers[far as usize].is_empty());
    for id in ["S1", "S2", "S3"] {
        let snap = stops.snaps[stops.idx(0, id).unwrap() as usize].unwrap();
        assert!(
            (snap.distance_m - 11.1).abs() < 0.5,
            "{id}: {}",
            snap.distance_m
        );
    }
}

#[test]
fn computes_symmetric_transfers_within_radius() {
    let (_, stops) = linked();
    let s1_s2 = transfer_m(&stops, "S1", "S2").expect("S1-S2 within 500 m");
    let s2_s3 = transfer_m(&stops, "S2", "S3").expect("S2-S3 within 500 m");
    assert!((s1_s2 - 408.0).abs() < 3.0, "{s1_s2}");
    assert!((s2_s3 - 297.0).abs() < 3.0, "{s2_s3}");
    let s2_s1 = transfer_m(&stops, "S2", "S1").expect("symmetric");
    assert!((s2_s1 - s1_s2).abs() < 0.01, "{s2_s1} vs {s1_s2}");
    assert!(
        transfer_m(&stops, "S1", "S3").is_none(),
        "about 680 m, over the limit"
    );
    assert!(
        transfer_m(&stops, "S1", "S1").is_none(),
        "no self transfers"
    );
    assert_eq!(stops.transfer_count(), 4);
    let t = &stops.transfers[stops.idx(0, "S2").unwrap() as usize];
    assert!(
        t.windows(2).all(|w| w[0].distance_m <= w[1].distance_m),
        "nearest first"
    );
    assert_eq!(t[0].duration_s, (t[0].distance_m / 1.3).ceil() as u32);
}

#[test]
fn finds_access_stops_from_a_point() {
    let (g, stops) = linked();
    let origin = g.snap(grid(0, 0), 500.0).unwrap();
    let walks = stops.walks_from(&g, &origin, 1_000.0, 1.3);
    let ids: Vec<&str> = walks
        .iter()
        .map(|w| stops.stop(w.stop).stop_id.as_str())
        .collect();
    assert_eq!(ids, ["S2", "S3", "S1"]);
    assert!(
        (walks[0].distance_m - 286.0).abs() < 3.0,
        "{}",
        walks[0].distance_m
    );
    let near = stops.walks_from(&g, &origin, 300.0, 1.3);
    assert_eq!(near.len(), 1, "only S2 within 300 m");
}

#[test]
fn access_on_the_stop_edge_walks_along_it() {
    let (g, stops) = linked();
    // On row 1 between nodes (1,1) and (1,2), like S2.
    let origin = g.snap([12.2416, 45.4910], 500.0).unwrap();
    let walks = stops.walks_from(&g, &origin, 1_000.0, 1.3);
    let s2 = stops.idx(0, "S2").unwrap();
    assert_eq!(walks[0].stop, s2);
    assert!(
        (walks[0].distance_m - (0.0005 * 77_945.0 + 11.1)).abs() < 1.5,
        "{}",
        walks[0].distance_m
    );
}

/// Two stops in the middle of a block, each nearest to the street on its own
/// side: like a platform between the tracks.
#[test]
fn stops_closer_to_each_other_than_to_a_street_are_joined_straight() {
    let g = fixture_graph();
    let mut stops = mock_graph::fixture().stops;
    stops.truncate(2);
    (stops[0].lon, stops[0].lat) = (12.24065, 45.4905);
    (stops[1].lon, stops[1].lat) = (12.24075, 45.4905);
    let stops = LinkedStops::link_graphs(&g, vec![stops], PARAMS);
    let [a, b] = [stops.snaps[0].unwrap(), stops.snaps[1].unwrap()];
    assert_ne!(a.edge, b.edge);
    assert!(a.distance_m > 45.0 && b.distance_m > 45.0);
    let (there, back) = (stops.transfers[0][0], stops.transfers[1][0]);
    assert!((there.distance_m - 7.8).abs() < 0.1, "{there:?}");
    assert_eq!(there.distance_m, back.distance_m);
    let path = shortest_path(&g, &a, &b, 1_000.0).unwrap();
    assert_eq!(path.geometry, [a.query, b.query]);
}

/// Cross-graph transfers use their own limit; stop ids are per graph.
#[test]
fn cross_graph_transfers_have_their_own_limit() {
    let g = fixture_graph();
    let [bus, rail, far] = mock_graph::multi_fixture();
    let per_graph = || vec![bus.stops.clone(), rail.stops.clone(), far.stops.clone()];
    let stops = LinkedStops::link_graphs(&g, per_graph(), PARAMS);
    assert_eq!(stops.graph_count(), 3);
    // "1" exists in every graph, at three different places.
    let ones: Vec<u32> = (0..3).map(|gi| stops.idx(gi, "1").unwrap()).collect();
    assert_eq!(ones, [0, 2, 4]);
    assert_eq!(stops.stop(ones[1]).name, "Stazione Sud Est");
    let counts = stops.cross_transfer_counts();
    // bus "2" <-> rail "1" (~20 m), bus "1" <-> rail "2" (~330 m) and the
    // corner pairs within 600 m; nothing to or from far-c.
    assert!(counts[&(0, 1)] >= 2 && counts[&(1, 0)] >= 2, "{counts:?}");
    assert!(counts.keys().all(|&(a, b)| a != 2 && b != 2));
    let bus2 = stops.idx(0, "2").unwrap();
    let rail1 = stops.idx(1, "1").unwrap();
    let walk = stops.transfers[bus2 as usize]
        .iter()
        .find(|w| w.stop == rail1)
        .expect("interchange walk");
    assert!(walk.distance_m < 50.0, "{walk:?}");

    // No cross-graph transfers at all with a 0 m limit; same-graph ones stay.
    let strict = LinkParams {
        max_cross_transfer_m: 0.0,
        ..PARAMS
    };
    let stops = LinkedStops::link_graphs(&g, per_graph(), strict);
    assert!(stops.cross_transfer_counts().is_empty());
    assert!(
        stops.transfers[2].iter().any(|w| w.stop == 3),
        "rail 1 -> rail 2"
    );
}
