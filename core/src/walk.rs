//! Walk routing over [`StreetGraph`]: bounded one-to-many Dijkstra (access,
//! egress, transfers) and point-to-point A* with geometry.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::geo::{line_length_m, LocalProjection};
use crate::street::{Snap, StreetGraph};

const NO_PRED: u32 = u32::MAX;
/// Keeps the A* heuristic admissible despite the planar approximation.
const HEURISTIC_SCALE: f64 = 0.99;

/// A walk between two snapped points.
#[derive(Debug, Clone, PartialEq)]
pub struct WalkPath {
    /// Length of `geometry` in metres, including the off-network stretches.
    pub distance_m: f64,
    /// `[lon, lat]` from the start query point to the end query point.
    pub geometry: Vec<[f64; 2]>,
}

/// Walking time for `distance_m` at `speed_mps`, rounded to whole seconds.
pub fn walk_duration_s(distance_m: f64, speed_mps: f64) -> u32 {
    (distance_m / speed_mps).round() as u32
}

/// The two edge endpoints reachable from a snap, with their distance from the
/// query point (off-network stretch plus the part of the edge walked).
pub fn snap_endpoints(graph: &StreetGraph, snap: &Snap) -> [(u32, f64); 2] {
    let edge = graph.edge(snap.edge);
    let len = edge.length_m as f64;
    [
        (edge.a, snap.distance_m + snap.t * len),
        (edge.b, snap.distance_m + (1.0 - snap.t) * len),
    ]
}

/// Distance between two snaps on the same edge, walking along it directly.
pub fn same_edge_distance(graph: &StreetGraph, from: &Snap, to: &Snap) -> Option<f64> {
    if from.edge != to.edge {
        return None;
    }
    let len = graph.edge(from.edge).length_m as f64;
    Some(from.distance_m + (from.t - to.t).abs() * len + to.distance_m)
}

/// Dijkstra from `sources` (`(node, initial_cost_m)`), settling every node
/// with cost `<= max_distance_m` and calling `visit(node, cost_m)` once per
/// settled node, in increasing cost order.
pub fn bounded_dijkstra(
    graph: &StreetGraph,
    sources: &[(u32, f64)],
    max_distance_m: f64,
    mut visit: impl FnMut(u32, f64),
) {
    with_space(graph, |space| {
        let mut heap = BinaryHeap::new();
        for &(node, cost) in sources {
            if cost <= max_distance_m && space.relax(node, cost as f32, NO_PRED) {
                heap.push(Entry {
                    key: cost as f32,
                    node,
                });
            }
        }
        while let Some(Entry { key, node }) = heap.pop() {
            if key > space.dist[node as usize] {
                continue;
            }
            visit(node, key as f64);
            for (next, len) in graph.neighbours(node) {
                let cost = key + len;
                if cost as f64 <= max_distance_m && space.relax(next, cost, node) {
                    heap.push(Entry {
                        key: cost,
                        node: next,
                    });
                }
            }
        }
    })
}

/// Shortest walk from `from` to `to` (A*). `None` when they are in different
/// components or the path is longer than `max_distance_m`.
pub fn shortest_path(
    graph: &StreetGraph,
    from: &Snap,
    to: &Snap,
    max_distance_m: f64,
) -> Option<WalkPath> {
    if let Some(direct) = same_edge_distance(graph, from, to) {
        if direct > max_distance_m {
            return None;
        }
        return Some(path_from_points(vec![
            from.query, from.point, to.point, to.query,
        ]));
    }
    let targets = snap_endpoints(graph, to);
    let starts = snap_endpoints(graph, from);
    if graph.component_of(starts[0].0) != graph.component_of(targets[0].0) {
        return None;
    }

    let proj = LocalProjection::new(to.point[1]);
    let heuristic = |n: u32| {
        let (x, y) = proj.xy(to.point, graph.coord(n));
        ((x * x + y * y).sqrt() * HEURISTIC_SCALE) as f32
    };

    with_space(graph, |space| {
        let mut heap = BinaryHeap::new();
        for &(node, cost) in &starts {
            if space.relax(node, cost as f32, NO_PRED) {
                heap.push(Entry {
                    key: cost as f32 + heuristic(node),
                    node,
                });
            }
        }
        let mut best: Option<(f64, u32)> = None;
        while let Some(Entry { key, node }) = heap.pop() {
            if best.is_some_and(|(b, _)| key as f64 >= b) || key as f64 > max_distance_m {
                break;
            }
            let g = space.dist[node as usize];
            if key > g + heuristic(node) {
                continue;
            }
            for &(target, extra) in &targets {
                let total = g as f64 + extra;
                if target == node && best.is_none_or(|(b, _)| total < b) {
                    best = Some((total, node));
                }
            }
            for (next, len) in graph.neighbours(node) {
                let cost = g + len;
                if space.relax(next, cost, node) {
                    heap.push(Entry {
                        key: cost + heuristic(next),
                        node: next,
                    });
                }
            }
        }
        let (total, end) = best.filter(|(total, _)| *total <= max_distance_m)?;
        let mut nodes = vec![end];
        while let Some(&last) = nodes.last() {
            let pred = space.pred[last as usize];
            if pred == NO_PRED {
                break;
            }
            nodes.push(pred);
        }
        nodes.reverse();
        let mut points = Vec::with_capacity(nodes.len() + 4);
        points.extend([from.query, from.point]);
        points.extend(nodes.iter().map(|&n| graph.coord(n)));
        points.extend([to.point, to.query]);
        let path = path_from_points(points);
        debug_assert!((path.distance_m - total).abs() < 1.0 + total * 0.01);
        Some(path)
    })
}

fn path_from_points(mut geometry: Vec<[f64; 2]>) -> WalkPath {
    geometry.dedup();
    if geometry.len() == 1 {
        geometry.push(geometry[0]);
    }
    WalkPath {
        distance_m: line_length_m(&geometry),
        geometry,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    key: f32,
    node: u32,
}

impl Eq for Entry {}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .key
            .total_cmp(&self.key)
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Per-thread Dijkstra labels, reset lazily via the `touched` list so a
/// search costs O(nodes visited), not O(graph size).
#[derive(Default)]
struct SearchSpace {
    dist: Vec<f32>,
    pred: Vec<u32>,
    touched: Vec<u32>,
}

impl SearchSpace {
    fn relax(&mut self, node: u32, cost: f32, pred: u32) -> bool {
        let slot = &mut self.dist[node as usize];
        if cost >= *slot {
            return false;
        }
        if slot.is_infinite() {
            self.touched.push(node);
        }
        *slot = cost;
        self.pred[node as usize] = pred;
        true
    }

    fn reset(&mut self) {
        for &n in &self.touched {
            self.dist[n as usize] = f32::INFINITY;
            self.pred[n as usize] = NO_PRED;
        }
        self.touched.clear();
    }
}

thread_local! {
    static SPACE: RefCell<SearchSpace> = RefCell::new(SearchSpace::default());
}

fn with_space<T>(graph: &StreetGraph, f: impl FnOnce(&mut SearchSpace) -> T) -> T {
    SPACE.with(|cell| {
        let mut space = cell.borrow_mut();
        let n = graph.node_count();
        if space.dist.len() < n {
            space.dist.resize(n, f32::INFINITY);
            space.pred.resize(n, NO_PRED);
        }
        let out = f(&mut space);
        space.reset();
        out
    })
}
