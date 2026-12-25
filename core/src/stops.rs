//! Links transit stops to the street graph and computes stop walks: access
//! and egress from arbitrary points and precomputed stop-to-stop transfers.
//!
//! Stop ids are only unique within one graph, so the core numbers the stops
//! of all graphs into one global [`StopIdx`] space (graph 0's stops first,
//! then graph 1's, ...) and looks ids up by `(graph, stop_id)`. Transfers
//! between stops of different graphs ("interchange" walks) use the same OSM
//! routing with their own distance limit.

use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use tm_contract::graph::Stop;
use tm_contract::{Bbox, StopId};
use rayon::prelude::*;

use crate::bicycles::BicycleStops;
use crate::config::Params;
use crate::geo::extent;
use crate::street::{to_mm, Snap, StreetGraph};
use crate::walk::{
    bounded_dijkstra, same_edge_distance, snap_endpoints, walk_duration_s, OffStreet,
};

/// Index into [`LinkedStops::stops`], global over all graphs.
pub type StopIdx = u32;
/// Index of a regional graph in the core's configuration order.
pub type GraphIdx = u16;

/// A walk to (or from) a stop, or a way on a vehicle. A long plan looks at millions of
/// them: keep it small.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StopWalk {
    pub stop: StopIdx,
    /// On foot: 0 for a way on a vehicle.
    pub distance_mm: u32,
    pub duration_s: u32,
}

impl StopWalk {
    /// No walk: the journey starts or ends at the stop.
    pub fn none(stop: StopIdx) -> StopWalk {
        StopWalk { stop, distance_mm: 0, duration_s: 0 }
    }

    pub fn distance_m(&self) -> f64 {
        f64::from(self.distance_mm) / 1000.0
    }

    /// The walk at another speed, `None` for the one it was made with.
    #[inline]
    pub fn at_speed(mut self, walk_mps: Option<f64>) -> StopWalk {
        if let Some(speed) = walk_mps {
            self.duration_s = walk_duration_s(self.distance_m(), speed);
        }
        self
    }
}

/// How a journey gets from the stop of one ride to that of the next.
#[derive(Debug, Clone, Copy, Default)]
pub struct Changes<'a> {
    /// Walking speed, `None` for the one of [`LinkedStops::transfers_from`] and for who has a
    /// bicycle in hand.
    pub walk_mps: Option<f64>,
    /// The ways on the bicycle that is on board of every ride, and the most seconds on it.
    pub bicycle: Option<(&'a BicycleStops, u32)>,
}

impl<'a> Changes<'a> {
    /// The walks from `stop`, and the ways on the bicycle, each fastest first. With
    /// `backward` those that lead to it.
    #[inline]
    pub fn ways(
        &self,
        linked: &'a LinkedStops,
        stop: StopIdx,
        backward: bool,
    ) -> [&'a [StopWalk]; 2] {
        let ridden = self.bicycle.map(|(stops, max_s)| stops.ways(stop, backward, max_s));
        [linked.transfers_from(stop), ridden.unwrap_or_default()]
    }

    /// The seconds of the fastest one between two stops.
    pub fn between(&self, linked: &LinkedStops, from: StopIdx, to: StopIdx) -> Option<u32> {
        if from == to {
            return Some(0);
        }
        let ways = Changes::ways(self, linked, from, false);
        let found = ways.into_iter().filter_map(|ways| ways.iter().find(|way| way.stop == to));
        found.map(|way| way.at_speed(self.walk_mps).duration_s).min()
    }
}

/// Hashes stop ids in a fraction of the time of the default hasher, once per
/// stop of every pattern of a plan. The ids come from the feeds, so nobody can
/// choose them to collide.
#[derive(Debug, Clone, Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            let mixed = u128::from(self.0 ^ u64::from_le_bytes(word)) * 0x9e37_79b9_7f4a_7c15;
            self.0 = mixed as u64 ^ (mixed >> 64) as u64;
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// Stops from the graph service, snapped to the street network.
#[derive(Debug)]
pub struct LinkedStops {
    pub stops: Vec<Stop>,
    /// Graph of each stop.
    pub graph_of: Vec<GraphIdx>,
    /// Number of graphs; stops of graph `g` are `ranges[g]`.
    pub ranges: Vec<std::ops::Range<StopIdx>>,
    /// `None` for stops with no walkable edge within the snap radius.
    pub snaps: Vec<Option<Snap>>,
    /// Walking transfers from each stop to other stops, nearest first: those of a stop
    /// after those of the one before, and where the ones of each stop end.
    transfers: Vec<StopWalk>,
    transfer_ends: Vec<usize>,
    /// Per graph: `stop_id` -> global index.
    index: Vec<HashMap<StopId, StopIdx, BuildHasherDefault<IdHasher>>>,
    /// Stops on the edges of a vertex, with the walk between the two in mm.
    by_node: HashMap<u32, Vec<(StopIdx, u32)>>,
    by_edge: HashMap<u32, Vec<StopIdx>>,
    off_street: OffStreet,
}

impl LinkedStops {
    /// Snaps the stops of every graph (`per_graph[g]` are graph `g`'s) and
    /// precomputes transfers, in parallel.
    pub fn link_graphs(
        graph: &StreetGraph,
        per_graph: Vec<Vec<Stop>>,
        params: &Params,
    ) -> LinkedStops {
        let mut stops = Vec::new();
        let mut graph_of = Vec::new();
        let mut ranges = Vec::new();
        for (g, list) in per_graph.into_iter().enumerate() {
            let start = stops.len() as StopIdx;
            graph_of.extend(std::iter::repeat_n(g as GraphIdx, list.len()));
            stops.extend(list);
            ranges.push(start..stops.len() as StopIdx);
        }
        let snaps: Vec<Option<Snap>> = stops
            .par_iter()
            .map(|s| graph.snap([s.lon, s.lat], params.stop_snap_radius_m))
            .collect();
        let mut by_node: HashMap<u32, Vec<(StopIdx, u32)>> = HashMap::new();
        let mut by_edge: HashMap<u32, Vec<StopIdx>> = HashMap::new();
        for (i, snap) in snaps.iter().enumerate() {
            let Some(snap) = snap else { continue };
            for (node, cost) in snap_endpoints(graph, snap) {
                by_node.entry(node).or_default().push((i as StopIdx, cost));
            }
            by_edge.entry(snap.edge).or_default().push(i as StopIdx);
        }
        let off_street = OffStreet::new(&snaps);
        let mut index = vec![HashMap::default(); ranges.len()];
        for (i, s) in stops.iter().enumerate() {
            index[graph_of[i] as usize].insert(s.stop_id.clone(), i as StopIdx);
        }
        let mut linked = LinkedStops {
            stops,
            graph_of,
            ranges,
            snaps,
            transfers: Vec::new(),
            transfer_ends: Vec::new(),
            index,
            by_node,
            by_edge,
            off_street,
        };
        let reach = params.max_transfer_m.max(params.max_cross_transfer_m);
        let transfers: Vec<Vec<StopWalk>> = (0..linked.stops.len())
            .into_par_iter()
            .map(|i| match &linked.snaps[i] {
                Some(snap) => linked
                    .walks_from(graph, snap, reach, params.walk_speed_mps)
                    .into_iter()
                    .filter(|w| w.stop as usize != i)
                    .filter(|w| {
                        let limit = if linked.graph_of[w.stop as usize] == linked.graph_of[i] {
                            params.max_transfer_m
                        } else {
                            params.max_cross_transfer_m
                        };
                        w.distance_m() <= limit
                    })
                    .collect(),
                None => Vec::new(),
            })
            .collect();
        linked.transfers = transfers.concat();
        let ends = transfers.iter().scan(0, |end, walks| {
            *end += walks.len();
            Some(*end)
        });
        linked.transfer_ends = ends.collect();
        linked
    }

    /// The walks from `stop` to others nearby, nearest first. Nobody walks from a vehicle.
    #[inline]
    pub fn transfers_from(&self, stop: StopIdx) -> &[StopWalk] {
        let stop = stop as usize;
        let Some(&end) = self.transfer_ends.get(stop) else { return &[] };
        let start = stop.checked_sub(1).map_or(0, |before| self.transfer_ends[before]);
        &self.transfers[start..end]
    }

    /// Global index of `stop_id` in graph `graph`.
    pub fn idx(&self, graph: GraphIdx, stop_id: &str) -> Option<StopIdx> {
        self.index.get(graph as usize)?.get(stop_id).copied()
    }

    pub fn graph_count(&self) -> usize {
        self.ranges.len()
    }

    pub fn graph(&self, idx: StopIdx) -> GraphIdx {
        self.graph_of[idx as usize]
    }

    /// Transfer pairs (directed) per `(from graph, to graph)`, `from != to`.
    pub fn cross_transfer_counts(&self) -> BTreeMap<(GraphIdx, GraphIdx), usize> {
        let mut counts = BTreeMap::new();
        for (from, &a) in (0..).zip(&self.graph_of) {
            for w in self.transfers_from(from) {
                let b = self.graph_of[w.stop as usize];
                if a != b {
                    *counts.entry((a, b)).or_insert(0) += 1;
                }
            }
        }
        counts
    }

    /// Bbox of the linked stops of graph `g` (`None` if none is linked).
    pub fn coverage_bbox(&self, g: GraphIdx) -> Option<Bbox> {
        extent(self.linked_in(g).map(|stop| self.point(stop)))
    }

    /// Linked stops of graph `g`.
    pub fn linked_in(&self, g: GraphIdx) -> impl Iterator<Item = StopIdx> + '_ {
        self.ranges[g as usize]
            .clone()
            .filter(|&i| self.snaps[i as usize].is_some())
    }

    /// Not a stop, but the index after the last one: in a plan from on board it
    /// stands for the place on the vehicle, where the search starts.
    pub fn vehicle(&self) -> StopIdx {
        self.stops.len() as StopIdx
    }

    pub fn stop(&self, idx: StopIdx) -> &Stop {
        &self.stops[idx as usize]
    }

    /// `[lon, lat]` of a stop.
    pub fn point(&self, idx: StopIdx) -> [f64; 2] {
        let stop = self.stop(idx);
        [stop.lon, stop.lat]
    }

    pub fn linked_count(&self) -> usize {
        self.snaps.iter().filter(|s| s.is_some()).count()
    }

    pub fn transfer_count(&self) -> usize {
        self.transfers.len()
    }

    /// Every linked stop within `max_distance_m` walking of `from`, nearest
    /// first. Walking is symmetric, so this serves access and egress alike.
    pub fn walks_from(
        &self,
        graph: &StreetGraph,
        from: &Snap,
        max_distance_m: f64,
        walk_speed_mps: f64,
    ) -> Vec<StopWalk> {
        let max_mm = to_mm(max_distance_m);
        let mut best: HashMap<StopIdx, u32> = HashMap::new();
        let mut offer = |stop: StopIdx, mm: u32| {
            if mm <= max_mm {
                best.entry(stop)
                    .and_modify(|b| *b = mm.min(*b))
                    .or_insert(mm);
            }
        };
        let snap_of = |stop: StopIdx| {
            self.snaps[stop as usize]
                .as_ref()
                .expect("indexed stops are snapped")
        };
        for &stop in self.by_edge.get(&from.edge).into_iter().flatten() {
            if let Some(mm) = same_edge_distance(from, snap_of(stop)) {
                offer(stop, mm);
            }
        }
        for (stop, mm) in self.off_street.near(&self.snaps, from) {
            offer(stop, mm);
        }
        bounded_dijkstra(graph, from, max_mm, |node, mm| {
            for &(stop, extra) in self.by_node.get(&node).into_iter().flatten() {
                offer(stop, mm + extra);
            }
        });
        let mut walks: Vec<StopWalk> = best
            .into_iter()
            .map(|(stop, distance_mm)| {
                StopWalk { stop, distance_mm, duration_s: 0 }.at_speed(Some(walk_speed_mps))
            })
            .collect();
        walks.sort_unstable_by_key(|walk| (walk.distance_mm, walk.stop));
        walks
    }
}
