//! In-memory walk network: nodes, undirected edges in CSR form, connected
//! components and a uniform grid for snapping points onto edges.

use tm_contract::Bbox;

use crate::geo::{haversine_m, project_on_segment, round_e7, LocalProjection};
use crate::osm::RawOsm;

/// Components smaller than this (stray footways inside courtyards, unconnected
/// platforms) are only snapped to when nothing larger is in range.
pub const MIN_MAJOR_COMPONENT_NODES: u32 = 200;

const GRID_CELL_DEG_LAT: f64 = 0.002;
const GRID_CELL_DEG_LON: f64 = 0.003;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
    pub length_m: f32,
}

/// A point projected onto the closest walkable edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    /// The point that was snapped, `[lon, lat]`.
    pub query: [f64; 2],
    pub edge: u32,
    /// Position along the edge, 0 at `a`, 1 at `b`.
    pub t: f64,
    /// Projected point on the edge, `[lon, lat]`.
    pub point: [f64; 2],
    /// Straight-line distance from `query` to `point`.
    pub distance_m: f64,
}

#[derive(Debug)]
pub struct StreetGraph {
    lon_e7: Vec<i32>,
    lat_e7: Vec<i32>,
    edges: Vec<Edge>,
    /// CSR adjacency: neighbours of `n` are `heads[first_out[n]..first_out[n + 1]]`.
    first_out: Vec<u32>,
    heads: Vec<u32>,
    head_lengths: Vec<f32>,
    component: Vec<u32>,
    component_size: Vec<u32>,
    grid: Grid,
    bbox: Bbox,
}

/// Size figures for logs and `/info`-style reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphStats {
    pub nodes: usize,
    pub edges: usize,
    pub components: usize,
    pub largest_component_nodes: u32,
    pub approx_heap_bytes: usize,
}

impl StreetGraph {
    /// Builds the graph from walkable ways. Every way node becomes a graph
    /// node, so edge geometry is a straight segment. Ways referencing nodes
    /// missing from the extract are split at the gap.
    pub fn build(raw: RawOsm) -> StreetGraph {
        let RawOsm {
            mut nodes,
            ways,
            bbox,
        } = raw;
        nodes.sort_unstable_by_key(|n| n.id);
        nodes.dedup_by_key(|n| n.id);

        let unused = u32::MAX;
        let mut compact = vec![unused; nodes.len()];
        let (mut lon_e7, mut lat_e7) = (Vec::new(), Vec::new());
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        for way in &ways {
            let mut prev: Option<u32> = None;
            for id in way {
                let Ok(raw_idx) = nodes.binary_search_by_key(id, |n| n.id) else {
                    prev = None;
                    continue;
                };
                if compact[raw_idx] == unused {
                    compact[raw_idx] = lon_e7.len() as u32;
                    lon_e7.push(nodes[raw_idx].lon_e7);
                    lat_e7.push(nodes[raw_idx].lat_e7);
                }
                let idx = compact[raw_idx];
                if let Some(p) = prev.filter(|&p| p != idx) {
                    pairs.push((p.min(idx), p.max(idx)));
                }
                prev = Some(idx);
            }
        }
        drop(nodes);
        pairs.sort_unstable();
        pairs.dedup();

        let coord = |i: u32| {
            [
                lon_e7[i as usize] as f64 / 1e7,
                lat_e7[i as usize] as f64 / 1e7,
            ]
        };
        let edges: Vec<Edge> = pairs
            .iter()
            .map(|&(a, b)| Edge {
                a,
                b,
                length_m: haversine_m(coord(a), coord(b)) as f32,
            })
            .collect();
        drop(pairs);

        let n = lon_e7.len();
        let mut first_out = vec![0u32; n + 1];
        for e in &edges {
            first_out[e.a as usize + 1] += 1;
            first_out[e.b as usize + 1] += 1;
        }
        for i in 0..n {
            first_out[i + 1] += first_out[i];
        }
        let mut cursor = first_out.clone();
        let mut heads = vec![0u32; edges.len() * 2];
        let mut head_lengths = vec![0f32; edges.len() * 2];
        for e in &edges {
            for (from, to) in [(e.a, e.b), (e.b, e.a)] {
                let slot = cursor[from as usize] as usize;
                heads[slot] = to;
                head_lengths[slot] = e.length_m;
                cursor[from as usize] += 1;
            }
        }

        let (component, component_size) = components(&first_out, &heads);
        let bbox = bbox.unwrap_or_else(|| extent(&lon_e7, &lat_e7));
        let grid = Grid::build(bbox, &edges, &lon_e7, &lat_e7);

        StreetGraph {
            lon_e7,
            lat_e7,
            edges,
            first_out,
            heads,
            head_lengths,
            component,
            component_size,
            grid,
            bbox,
        }
    }

    pub fn node_count(&self) -> usize {
        self.lon_e7.len()
    }

    /// Street network extent: the extract's clip bbox, else the node extent.
    pub fn bbox(&self) -> Bbox {
        self.bbox
    }

    /// `[lon, lat]` of node `n`.
    pub fn coord(&self, n: u32) -> [f64; 2] {
        [
            self.lon_e7[n as usize] as f64 / 1e7,
            self.lat_e7[n as usize] as f64 / 1e7,
        ]
    }

    pub fn edge(&self, e: u32) -> Edge {
        self.edges[e as usize]
    }

    /// `(neighbour, length_m)` pairs of node `n`.
    pub fn neighbours(&self, n: u32) -> impl Iterator<Item = (u32, f32)> + '_ {
        let range = self.first_out[n as usize] as usize..self.first_out[n as usize + 1] as usize;
        self.heads[range.clone()]
            .iter()
            .copied()
            .zip(self.head_lengths[range].iter().copied())
    }

    pub fn component_of(&self, n: u32) -> u32 {
        self.component[n as usize]
    }

    pub fn stats(&self) -> GraphStats {
        let vec_bytes = self.lon_e7.capacity() * 4
            + self.lat_e7.capacity() * 4
            + self.edges.capacity() * std::mem::size_of::<Edge>()
            + self.first_out.capacity() * 4
            + self.heads.capacity() * 4
            + self.head_lengths.capacity() * 4
            + self.component.capacity() * 4
            + self.component_size.capacity() * 4
            + self.grid.cell_start.capacity() * 4
            + self.grid.cell_edges.capacity() * 4;
        GraphStats {
            nodes: self.node_count(),
            edges: self.edges.len(),
            components: self.component_size.len(),
            largest_component_nodes: self.component_size.iter().copied().max().unwrap_or(0),
            approx_heap_bytes: vec_bytes,
        }
    }

    /// Snaps `query` (`[lon, lat]`) to the closest edge within `max_distance_m`,
    /// preferring edges of components with at least
    /// [`MIN_MAJOR_COMPONENT_NODES`] nodes.
    pub fn snap(&self, query: [f64; 2], max_distance_m: f64) -> Option<Snap> {
        if !query[0].is_finite() || !query[1].is_finite() {
            return None;
        }
        let mut best_major: Option<Snap> = None;
        let mut best_any: Option<Snap> = None;
        for e in self.grid.edges_near(query, max_distance_m) {
            let edge = self.edges[e as usize];
            let proj = project_on_segment(query, self.coord(edge.a), self.coord(edge.b));
            if proj.distance_m > max_distance_m {
                continue;
            }
            let snap = Snap {
                query,
                edge: e,
                t: proj.t,
                point: [round_e7(proj.point[0]), round_e7(proj.point[1])],
                distance_m: proj.distance_m,
            };
            let is_major = self.component_size[self.component[edge.a as usize] as usize]
                >= MIN_MAJOR_COMPONENT_NODES;
            let closer =
                |best: &Option<Snap>| best.map_or(true, |b| snap.distance_m < b.distance_m);
            if is_major && closer(&best_major) {
                best_major = Some(snap);
            }
            if closer(&best_any) {
                best_any = Some(snap);
            }
        }
        best_major.or(best_any)
    }
}

/// Labels connected components; returns per-node labels and per-label sizes.
fn components(first_out: &[u32], heads: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let n = first_out.len() - 1;
    let unset = u32::MAX;
    let mut label = vec![unset; n];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..n {
        if label[start] != unset {
            continue;
        }
        let id = sizes.len() as u32;
        let mut size = 0u32;
        label[start] = id;
        stack.push(start as u32);
        while let Some(v) = stack.pop() {
            size += 1;
            for &w in &heads[first_out[v as usize] as usize..first_out[v as usize + 1] as usize] {
                if label[w as usize] == unset {
                    label[w as usize] = id;
                    stack.push(w);
                }
            }
        }
        sizes.push(size);
    }
    (label, sizes)
}

fn extent(lon_e7: &[i32], lat_e7: &[i32]) -> Bbox {
    let min = |v: &[i32]| v.iter().copied().min().unwrap_or(0) as f64 / 1e7;
    let max = |v: &[i32]| v.iter().copied().max().unwrap_or(0) as f64 / 1e7;
    [min(lon_e7), min(lat_e7), max(lon_e7), max(lat_e7)]
}

/// Uniform lon/lat grid listing the edges whose bbox overlaps each cell.
#[derive(Debug)]
struct Grid {
    origin: [f64; 2],
    cols: usize,
    rows: usize,
    cell_start: Vec<u32>,
    cell_edges: Vec<u32>,
}

impl Grid {
    fn build(bbox: Bbox, edges: &[Edge], lon_e7: &[i32], lat_e7: &[i32]) -> Grid {
        let origin = [bbox[0], bbox[1]];
        let cols = (((bbox[2] - bbox[0]) / GRID_CELL_DEG_LON).ceil() as usize).max(1);
        let rows = (((bbox[3] - bbox[1]) / GRID_CELL_DEG_LAT).ceil() as usize).max(1);
        let mut grid = Grid {
            origin,
            cols,
            rows,
            cell_start: vec![0; cols * rows + 1],
            cell_edges: Vec::new(),
        };
        let edge_cells = |e: &Edge| {
            let (lon_a, lat_a) = (
                lon_e7[e.a as usize] as f64 / 1e7,
                lat_e7[e.a as usize] as f64 / 1e7,
            );
            let (lon_b, lat_b) = (
                lon_e7[e.b as usize] as f64 / 1e7,
                lat_e7[e.b as usize] as f64 / 1e7,
            );
            grid.cell_range([
                lon_a.min(lon_b),
                lat_a.min(lat_b),
                lon_a.max(lon_b),
                lat_a.max(lat_b),
            ])
        };
        let ranges: Vec<_> = edges.iter().map(edge_cells).collect();
        let mut counts = vec![0u32; cols * rows + 1];
        for (c0, c1, r0, r1) in &ranges {
            for r in *r0..=*r1 {
                for c in *c0..=*c1 {
                    counts[r * cols + c + 1] += 1;
                }
            }
        }
        for i in 0..cols * rows {
            counts[i + 1] += counts[i];
        }
        let mut cursor = counts.clone();
        let mut cell_edges = vec![0u32; counts[cols * rows] as usize];
        for (e, (c0, c1, r0, r1)) in ranges.iter().enumerate() {
            for r in *r0..=*r1 {
                for c in *c0..=*c1 {
                    let cell = r * cols + c;
                    cell_edges[cursor[cell] as usize] = e as u32;
                    cursor[cell] += 1;
                }
            }
        }
        grid.cell_start = counts;
        grid.cell_edges = cell_edges;
        grid
    }

    /// Inclusive `(col_min, col_max, row_min, row_max)` covering `bbox`, clamped.
    fn cell_range(&self, bbox: Bbox) -> (usize, usize, usize, usize) {
        let col = |lon: f64| {
            (((lon - self.origin[0]) / GRID_CELL_DEG_LON)
                .floor()
                .max(0.0) as usize)
                .min(self.cols - 1)
        };
        let row = |lat: f64| {
            (((lat - self.origin[1]) / GRID_CELL_DEG_LAT)
                .floor()
                .max(0.0) as usize)
                .min(self.rows - 1)
        };
        (col(bbox[0]), col(bbox[2]), row(bbox[1]), row(bbox[3]))
    }

    /// Edge ids in cells within `radius_m` of `p` (may repeat an edge).
    fn edges_near(&self, p: [f64; 2], radius_m: f64) -> impl Iterator<Item = u32> + '_ {
        let proj = LocalProjection::new(p[1]);
        let dlon = radius_m / proj.metres_per_deg_lon();
        let dlat = radius_m / proj.metres_per_deg_lat();
        let query = [p[0] - dlon, p[1] - dlat, p[0] + dlon, p[1] + dlat];
        let is_outside = query[2] < self.origin[0]
            || query[3] < self.origin[1]
            || query[0] > self.origin[0] + self.cols as f64 * GRID_CELL_DEG_LON
            || query[1] > self.origin[1] + self.rows as f64 * GRID_CELL_DEG_LAT;
        let (c0, c1, r0, r1) = if is_outside {
            (1, 0, 1, 0)
        } else {
            self.cell_range(query)
        };
        (r0..=r1).flat_map(move |r| {
            (c0..=c1).flat_map(move |c| {
                let cell = r * self.cols + c;
                self.cell_edges[self.cell_start[cell] as usize..self.cell_start[cell + 1] as usize]
                    .iter()
                    .copied()
            })
        })
    }
}
