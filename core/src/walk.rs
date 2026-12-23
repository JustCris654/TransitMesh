//! Walk routing over [`StreetGraph`]: bounded one-to-many Dijkstra (access,
//! egress, transfers) and point-to-point A* with geometry.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::geo::{haversine_m, line_length_m, LocalProjection};
use crate::street::{degrees, to_mm, Snap, StreetGraph};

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
    /// The streets it follows, without the off-network stretches.
    pub edges: Vec<PathEdge>,
}

/// An edge of a path, or the part of one at its ends. Each starts at the point
/// where the one before ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathEdge {
    pub edge: u32,
    /// Walked from `b` to `a`.
    pub backward: bool,
    /// Its first and last point in the geometry of the path.
    pub first: u32,
    pub last: u32,
}

impl PathEdge {
    /// The same edge of a path with so many more points before it.
    pub(crate) fn shifted(self, points: u32) -> PathEdge {
        PathEdge { first: self.first + points, last: self.last + points, ..self }
    }
}

/// Drops the points that repeat the one before, and the edges without length.
pub(crate) fn dedup(geometry: &mut Vec<[f64; 2]>, edges: &mut Vec<PathEdge>) {
    let mut kept = 0;
    let index: Vec<u32> = (0..geometry.len())
        .map(|i| {
            kept += u32::from(i > 0 && geometry[i] != geometry[i - 1]);
            kept
        })
        .collect();
    geometry.dedup();
    if geometry.len() == 1 {
        geometry.push(geometry[0]);
    }
    edges.retain_mut(|edge| {
        (edge.first, edge.last) = (index[edge.first as usize], index[edge.last as usize]);
        edge.first < edge.last
    });
}

/// Walking time for `distance_m` at `speed_mps` in whole seconds, rounded up so
/// that a journey with several walks never asks for a higher speed.
pub fn walk_duration_s(distance_m: f64, speed_mps: f64) -> u32 {
    (f64::from(to_mm(distance_m)) / (speed_mps * 1000.0)).ceil() as u32
}

/// The two ends of the snapped edge (`a`, then `b`) with the walk to them from
/// the query point: the off-network stretch plus the part of the edge walked.
pub fn snap_endpoints(graph: &StreetGraph, snap: &Snap) -> [(u32, u32); 2] {
    let edge = graph.edge(snap.edge);
    let off_mm = to_mm(snap.distance_m);
    [
        (edge.a, off_mm + snap.along_mm),
        (edge.b, off_mm + edge.street.length_mm() - snap.along_mm),
    ]
}

/// Walk between two snaps on the same edge, along that edge only.
pub fn same_edge_distance(from: &Snap, to: &Snap) -> Option<u32> {
    (from.edge == to.edge).then(|| {
        to_mm(from.distance_m) + from.along_mm.abs_diff(to.along_mm) + to_mm(to.distance_m)
    })
}

/// Straight walk between two points that are closer to each other than one of
/// them is to its street, such as two stops on a platform between the tracks:
/// a snap walks straight over that distance too.
pub fn off_street_distance(from: &Snap, to: &Snap) -> Option<u32> {
    let straight_m = haversine_m(from.query, to.query);
    (straight_m <= from.distance_m.max(to.distance_m)).then(|| to_mm(straight_m))
}

/// Snapped places by latitude, to find those that a straight walk leads to.
#[derive(Debug, Clone, Default)]
pub struct OffStreet {
    /// `[lat, lon]` and index.
    by_lat: Vec<([f64; 2], u32)>,
    /// Longest way from a place to its street.
    max_distance_m: f64,
}

impl OffStreet {
    pub fn new(snaps: &[Option<Snap>]) -> OffStreet {
        let snapped = || (0..).zip(snaps).filter_map(|(i, snap)| Some((i, snap.as_ref()?)));
        let mut by_lat: Vec<_> = snapped()
            .map(|(i, snap)| ([snap.query[1], snap.query[0]], i))
            .collect();
        by_lat.sort_by(|(a, _), (b, _)| a[0].total_cmp(&b[0]));
        OffStreet {
            by_lat,
            max_distance_m: snapped().map(|(_, s)| s.distance_m).fold(0.0, f64::max),
        }
    }

    /// The places with an [`off_street_distance`] from `from`, and that
    /// distance. `snaps` are those that [`Self::new`] got.
    pub fn near<'a>(
        &'a self,
        snaps: &'a [Option<Snap>],
        from: &'a Snap,
    ) -> impl Iterator<Item = (u32, u32)> + 'a {
        let [lon, lat] = from.query;
        let proj = LocalProjection::new(lat);
        // A box, a bit larger because the projection is not exact.
        let reach_m = from.distance_m.max(self.max_distance_m) * 1.01;
        let dlat = reach_m / proj.metres_per_deg_lat();
        let dlon = reach_m / proj.metres_per_deg_lon();
        let first = self.by_lat.partition_point(|(p, _)| p[0] < lat - dlat);
        self.by_lat[first..]
            .iter()
            .take_while(move |(p, _)| p[0] <= lat + dlat)
            .filter(move |(p, _)| (p[1] - lon).abs() <= dlon)
            .filter_map(|&(_, i)| {
                let snap = snaps[i as usize].as_ref()?;
                Some((i, off_street_distance(from, snap)?))
            })
    }
}

/// Dijkstra from the ends of the edge `from` is on, settling every vertex
/// within `max_mm` and calling `visit(vertex, distance_mm)` once per settled
/// vertex, in increasing distance order.
pub fn bounded_dijkstra(
    graph: &StreetGraph,
    from: &Snap,
    max_mm: u32,
    mut visit: impl FnMut(u32, u32),
) {
    with_search(|search| {
        for (node, cost) in snap_endpoints(graph, from) {
            if cost <= max_mm {
                search.reach(node, cost, NO_PRED, 0);
            }
        }
        while let Some((cost, node)) = search.pop() {
            if cost > search.labels.get(node).dist {
                continue;
            }
            visit(node, cost);
            for &(next, street) in graph.neighbours(node) {
                let dist = cost + street.length_mm();
                if dist <= max_mm && street.access().is_walkable() {
                    search.reach(next, dist, node, 0);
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
    if off_street_distance(from, to).is_some_and(|mm| mm <= to_mm(max_distance_m)) {
        let geometry = vec![from.query, to.query];
        return Some(WalkPath {
            distance_m: line_length_m(&geometry),
            geometry,
            edges: Vec::new(),
        });
    }
    let starts = snap_endpoints(graph, from);
    let targets = snap_endpoints(graph, to);
    if graph.component_of(starts[0].0) != graph.component_of(targets[0].0) {
        return None;
    }
    let proj = LocalProjection::new(to.point[1]);
    let heuristic = |n: u32| {
        let (x, y) = proj.xy(to.point, graph.coord(n));
        ((x * x + y * y).sqrt() * HEURISTIC_SCALE * 1000.0) as u32
    };

    with_search(|search| {
        for (node, cost) in starts {
            search.reach(node, cost, NO_PRED, heuristic(node));
        }
        // Shortest walk so far, and the end of the target's edge it comes
        // through (`None`: along the edge that holds both points).
        let mut best = same_edge_distance(from, to).map_or((u32::MAX, None), |d| (d, None));
        while let Some((key, node)) = search.pop() {
            if key >= best.0 || key > to_mm(max_distance_m) {
                break;
            }
            let dist = search.labels.get(node).dist;
            if key > dist + heuristic(node) {
                continue;
            }
            for (end, &(target, rest)) in targets.iter().enumerate() {
                if target == node && dist + rest < best.0 {
                    best = (dist + rest, Some(end));
                }
            }
            for &(next, street) in graph.neighbours(node) {
                if street.access().is_walkable() {
                    search.reach(next, dist + street.length_mm(), node, heuristic(next));
                }
            }
        }
        if best.0 > to_mm(max_distance_m) {
            return None;
        }
        let mut geometry = vec![from.query, from.point];
        let mut edges: Vec<PathEdge> = Vec::new();
        // The points of the edge are added: it starts where the one before ends.
        let mut follow = |edge: u32, backward: bool, geometry: &[[f64; 2]]| {
            let first = edges.last().map_or(1, |before| before.last);
            let last = geometry.len() as u32 - 1;
            edges.push(PathEdge { edge, backward, first, last });
        };
        match best.1 {
            None => {
                between(graph, from, to, &mut geometry);
                geometry.push(to.point);
                follow(from.edge, to.along_mm < from.along_mm, &geometry);
            }
            Some(end) => {
                let mut nodes = vec![targets[end].0];
                loop {
                    let label = search.labels.get(nodes[nodes.len() - 1]);
                    if label.pred == NO_PRED {
                        break;
                    }
                    nodes.push(label.pred);
                }
                nodes.reverse();
                let start = starts.map(|(node, cost)| (node != nodes[0], cost));
                let leaves_by_b = start[1] < start[0];
                to_end(graph, from, leaves_by_b, &mut geometry);
                follow(from.edge, !leaves_by_b, &geometry);
                for step in nodes.windows(2) {
                    let [u, v] = [step[0], step[1]];
                    let length = search.labels.get(v).dist - search.labels.get(u).dist;
                    let edge = graph
                        .edge_between(u, v, |s| {
                            s.length_mm() == length && s.access().is_walkable()
                        })
                        .expect("the search follows edges");
                    let first = geometry.len();
                    geometry.extend(graph.edge_points(edge).map(degrees));
                    if u > v {
                        geometry[first..].reverse();
                    }
                    follow(edge, u > v, &geometry);
                }
                let first = geometry.len();
                to_end(graph, to, end == 1, &mut geometry);
                geometry[first..].reverse();
                geometry.push(to.point);
                follow(to.edge, end == 1, &geometry);
            }
        }
        geometry.push(to.query);
        dedup(&mut geometry, &mut edges);
        let distance_m = line_length_m(&geometry);
        debug_assert!((distance_m - best.0 as f64 / 1000.0).abs() < 1.0 + distance_m * 0.001);
        Some(WalkPath {
            distance_m,
            geometry,
            edges,
        })
    })
}

/// Appends the points of `snap`'s edge from the snapped point to the edge's
/// end `b`, or `a`.
pub(crate) fn to_end(graph: &StreetGraph, snap: &Snap, to_b: bool, geometry: &mut Vec<[f64; 2]>) {
    let points = graph.edge_points(snap.edge).map(degrees);
    let before = snap.segment as usize + 1;
    if to_b {
        geometry.extend(points.skip(before));
    } else {
        let first = geometry.len();
        geometry.extend(points.take(before));
        geometry[first..].reverse();
    }
}

/// Appends the points between two snaps on the same edge.
pub(crate) fn between(
    graph: &StreetGraph,
    from: &Snap,
    to: &Snap,
    geometry: &mut Vec<[f64; 2]>,
) {
    let (low, high) = (from.segment.min(to.segment), from.segment.max(to.segment));
    let points = graph.edge_points(from.edge).map(degrees);
    let first = geometry.len();
    geometry.extend(points.skip(low as usize + 1).take((high - low) as usize));
    if from.segment > to.segment {
        geometry[first..].reverse();
    }
}

/// Best known way to a vertex in the search with the same `stamp`.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Label {
    stamp: u32,
    node: u32,
    pub(crate) dist: u32,
    pub(crate) pred: u32,
}

/// Open-addressing table of the vertices reached by a search: its size
/// depends on the search, not on the street network, and starting over only
/// takes a new `stamp`.
pub(crate) struct Labels {
    /// A power of two, at most half full.
    slots: Vec<Label>,
    stamp: u32,
    len: usize,
}

impl Labels {
    /// Slot of `node`: its label, or the free slot it would take.
    fn slot(&self, node: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = (node.wrapping_mul(0x9E37_79B9) as usize >> 7) & mask;
        while self.slots[i].stamp == self.stamp && self.slots[i].node != node {
            i = (i + 1) & mask;
        }
        i
    }

    /// Label of a vertex already reached.
    pub(crate) fn get(&self, node: u32) -> Label {
        self.slots[self.slot(node)]
    }

    pub(crate) fn is_reached(&self, node: u32, max_dist: u32) -> bool {
        let label = self.get(node);
        label.stamp == self.stamp && label.dist <= max_dist
    }

    /// Records a way to `node` if it is shorter than the known one.
    pub(crate) fn relax(&mut self, node: u32, dist: u32, pred: u32) -> bool {
        let slot = self.slot(node);
        let is_new = self.slots[slot].stamp != self.stamp;
        if !is_new && self.slots[slot].dist <= dist {
            return false;
        }
        self.slots[slot] = Label {
            stamp: self.stamp,
            node,
            dist,
            pred,
        };
        self.len += is_new as usize;
        if self.len * 2 > self.slots.len() {
            self.grow();
        }
        true
    }

    fn grow(&mut self) {
        let bigger = vec![Label::default(); self.slots.len() * 2];
        let old = std::mem::replace(&mut self.slots, bigger);
        for label in old.into_iter().filter(|l| l.stamp == self.stamp) {
            let slot = self.slot(label.node);
            self.slots[slot] = label;
        }
    }

    fn clear(&mut self) {
        self.len = 0;
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.slots.fill(Label::default());
            self.stamp = 1;
        }
    }
}

/// Labels and queue of a search, kept per thread and reused.
pub(crate) struct Search {
    pub(crate) labels: Labels,
    /// `key << 32 | vertex`, lowest first.
    queue: BinaryHeap<Reverse<u64>>,
}

impl Search {
    /// Queues `node` at `dist + heuristic` if this way to it is the shortest.
    pub(crate) fn reach(&mut self, node: u32, dist: u32, pred: u32, heuristic: u32) {
        if self.labels.relax(node, dist, pred) {
            let key = u64::from(dist + heuristic);
            self.queue.push(Reverse(key << 32 | u64::from(node)));
        }
    }

    pub(crate) fn pop(&mut self) -> Option<(u32, u32)> {
        self.queue
            .pop()
            .map(|Reverse(e)| ((e >> 32) as u32, e as u32))
    }
}

pub(crate) fn with_search<T>(f: impl FnOnce(&mut Search) -> T) -> T {
    thread_local! {
        static SEARCH: RefCell<Search> = RefCell::new(Search {
            labels: Labels { slots: vec![Label::default(); 1024], stamp: 0, len: 0 },
            queue: BinaryHeap::new(),
        });
    }
    SEARCH.with(|cell| {
        let mut search = cell.borrow_mut();
        search.labels.clear();
        search.queue.clear();
        f(&mut search)
    })
}
