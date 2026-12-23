//! In-memory walk network. Vertices are the junctions and the way ends; the
//! OSM nodes in between are the shape of the edges. A uniform grid finds the
//! edges near a point.
//!
//! Lengths are whole millimetres (`u32`, up to 4 294 km), so the length of a
//! walk does not depend on the order in which its parts are added: it is the
//! same in both directions.

use rayon::prelude::*;
use tm_contract::Bbox;

use crate::geo::{haversine_m, project_on_segment, round_e7, LocalProjection};
use crate::osm::{PointE7, RawOsm, MISSING};

/// Components with fewer OSM nodes than this (stray footways inside
/// courtyards, unconnected platforms) are only snapped to when nothing larger
/// is in range.
pub const MIN_MAJOR_COMPONENT_NODES: u32 = 200;

const GRID_CELL_DEG_LAT: f64 = 0.002;
const GRID_CELL_DEG_LON: f64 = 0.003;

/// Edges handled by one parallel task while building.
const EDGES_PER_TASK: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edge {
    pub a: u32,
    /// Never lower than `a`; equal to it when the edge is a loop.
    pub b: u32,
    pub length_mm: u32,
    /// Start of the edge's points between `a` and `b` in `StreetGraph::shapes`.
    shape_start: u32,
}

/// A point projected onto the closest walkable edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    /// The point that was snapped, `[lon, lat]`.
    pub query: [f64; 2],
    pub edge: u32,
    /// Segment of the edge that holds `point`, 0 being the one at `a`.
    pub segment: u32,
    /// Walk along the edge from `a` to `point`.
    pub along_mm: u32,
    /// Projected point on the edge, `[lon, lat]`.
    pub point: [f64; 2],
    /// Straight-line distance from `query` to `point`.
    pub distance_m: f64,
}

#[derive(Debug)]
pub struct StreetGraph {
    /// Vertices, in Z-order so that neighbours are close in memory.
    coords: Vec<PointE7>,
    /// Sorted by `(a, b)`.
    edges: Vec<Edge>,
    /// Points of the edges between their ends: zigzag varints of the lon and
    /// lat differences from the point before.
    shapes: Vec<u8>,
    /// CSR adjacency: the neighbours of `n` and the length of the edge to them
    /// are `out[first_out[n]..first_out[n + 1]]`.
    first_out: Vec<u32>,
    out: Vec<(u32, u32)>,
    component: Vec<u32>,
    /// OSM nodes per component.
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
    /// OSM nodes of the largest component.
    pub largest_component_nodes: u32,
    pub approx_heap_bytes: usize,
}

/// An edge before encoding: `refs[first..=last]`, or the same backwards when
/// `first > last`.
struct Piece {
    a: u32,
    b: u32,
    first: u32,
    last: u32,
}

const NONE: u32 = u32::MAX;

impl StreetGraph {
    /// Builds the graph from walkable ways. Ways referencing nodes missing
    /// from the extract are split at the gap.
    pub fn build(raw: RawOsm) -> StreetGraph {
        let RawOsm {
            points,
            refs,
            way_ends,
            bbox,
        } = raw;
        // A node is a vertex when a way ends or turns back there, or it is used
        // twice.
        let mut uses = vec![0u8; points.len()];
        for way in ways(&way_ends) {
            for i in way.clone() {
                if refs[i] == MISSING {
                    continue;
                }
                let is_end = i == way.start
                    || i + 1 == way.end
                    || refs[i - 1] == MISSING
                    || refs[i + 1] == MISSING
                    || refs[i - 1] == refs[i + 1];
                let count = &mut uses[refs[i] as usize];
                *count = count.saturating_add(1 + is_end as u8);
            }
        }
        let point = |i: u32| points[i as usize];
        let used = || (0..points.len() as u32).filter(|&i| uses[i as usize] > 0);
        let extent = extent(used().map(point));

        let mut vertices: Vec<(u64, u32)> = used()
            .filter(|&i| uses[i as usize] > 1)
            .map(|i| (z_order(point(i)), i))
            .collect();
        vertices.par_sort_unstable();
        let mut vertex_of = vec![NONE; points.len()];
        for (v, &(_, i)) in vertices.iter().enumerate() {
            vertex_of[i as usize] = v as u32;
        }
        let coords: Vec<PointE7> = vertices.iter().map(|&(_, i)| point(i)).collect();
        drop((vertices, uses));

        let mut pieces = split_ways(&refs, &way_ends, &vertex_of);
        drop((vertex_of, way_ends));
        pieces.par_sort_unstable_by_key(|p| (p.a, p.b, p.first));

        let encoded: Vec<(Vec<Edge>, Vec<u8>)> = pieces
            .par_chunks(EDGES_PER_TASK)
            .map(|chunk| {
                let mut shapes = Vec::new();
                let edges = chunk
                    .iter()
                    .map(|p| encode(p, |i| point(refs[i as usize]), &mut shapes))
                    .collect();
                shapes.shrink_to_fit();
                (edges, shapes)
            })
            .collect();
        let nodes_inside: Vec<u32> = pieces
            .iter()
            .map(|p| p.first.abs_diff(p.last) - 1)
            .collect();
        drop((pieces, refs, points));
        let mut edges = Vec::with_capacity(nodes_inside.len());
        let mut shapes = Vec::with_capacity(encoded.iter().map(|(_, s)| s.len()).sum());
        for (chunk, bytes) in encoded {
            let offset = u32::try_from(shapes.len() + bytes.len()).expect("shapes overflow u32")
                - bytes.len() as u32;
            edges.extend(chunk.into_iter().map(|e| Edge {
                shape_start: e.shape_start + offset,
                ..e
            }));
            shapes.extend(bytes);
        }

        let (first_out, out) = adjacency(coords.len(), &edges);
        let (component, mut component_size) = components(&first_out, &out);
        for (e, inside) in edges.iter().zip(nodes_inside) {
            component_size[component[e.a as usize] as usize] += inside;
        }
        let mut graph = StreetGraph {
            coords,
            edges,
            shapes,
            first_out,
            out,
            component,
            component_size,
            grid: Grid::new(extent),
            bbox: bbox.unwrap_or(extent),
        };
        graph.index_edges();
        graph
    }

    /// Fills the grid with the edges of each cell.
    fn index_edges(&mut self) {
        let ids: Vec<u32> = (0..self.edges.len() as u32).collect();
        let entries: Vec<Vec<(u32, u32)>> = ids
            .par_chunks(EDGES_PER_TASK)
            .map(|chunk| {
                let mut entries = Vec::new();
                for &e in chunk {
                    let first = entries.len();
                    let mut points = self.edge_points(e).map(degrees);
                    let mut a = points.next().expect("an edge has two ends");
                    for b in points {
                        let (cols, rows) = self.grid.cells([
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[0].max(b[0]),
                            a[1].max(b[1]),
                        ]);
                        for row in rows {
                            for col in cols.clone() {
                                let entry = (self.grid.cell(col, row), e);
                                if !entries[first..].contains(&entry) {
                                    entries.push(entry);
                                }
                            }
                        }
                        a = b;
                    }
                }
                entries
            })
            .collect();
        self.grid.fill(&entries);
    }

    pub fn node_count(&self) -> usize {
        self.coords.len()
    }

    /// Street network extent: the extract's clip bbox, else the node extent.
    pub fn bbox(&self) -> Bbox {
        self.bbox
    }

    /// `[lon, lat]` of vertex `n`.
    pub fn coord(&self, n: u32) -> [f64; 2] {
        degrees(self.coords[n as usize])
    }

    pub fn edge(&self, e: u32) -> Edge {
        self.edges[e as usize]
    }

    /// The edge of `length_mm` between two vertices.
    pub fn edge_between(&self, u: u32, v: u32, length_mm: u32) -> Option<u32> {
        let ends = (u.min(v), u.max(v));
        let first = self.edges.partition_point(|e| (e.a, e.b) < ends);
        self.edges[first..]
            .iter()
            .take_while(|e| (e.a, e.b) == ends)
            .position(|e| e.length_mm == length_mm)
            .map(|i| (first + i) as u32)
    }

    /// Points of edge `e` from `a` to `b`, both included.
    pub fn edge_points(&self, e: u32) -> impl Iterator<Item = PointE7> + '_ {
        let edge = self.edges[e as usize];
        let end = self
            .edges
            .get(e as usize + 1)
            .map_or(self.shapes.len(), |next| next.shape_start as usize);
        let mut bytes = &self.shapes[edge.shape_start as usize..end];
        let mut at = self.coords[edge.a as usize];
        let inside = std::iter::from_fn(move || {
            if bytes.is_empty() {
                return None;
            }
            at[0] += read_varint(&mut bytes);
            at[1] += read_varint(&mut bytes);
            Some(at)
        });
        std::iter::once(self.coords[edge.a as usize])
            .chain(inside)
            .chain(std::iter::once(self.coords[edge.b as usize]))
    }

    /// `(neighbour, length_mm)` pairs of vertex `n`.
    pub fn neighbours(&self, n: u32) -> &[(u32, u32)] {
        &self.out[self.first_out[n as usize] as usize..self.first_out[n as usize + 1] as usize]
    }

    pub fn component_of(&self, n: u32) -> u32 {
        self.component[n as usize]
    }

    pub fn stats(&self) -> GraphStats {
        fn bytes<T>(v: &Vec<T>) -> usize {
            v.capacity() * std::mem::size_of::<T>()
        }
        GraphStats {
            nodes: self.node_count(),
            edges: self.edges.len(),
            components: self.component_size.len(),
            largest_component_nodes: self.component_size.iter().copied().max().unwrap_or(0),
            approx_heap_bytes: bytes(&self.coords)
                + bytes(&self.edges)
                + bytes(&self.shapes)
                + bytes(&self.first_out)
                + bytes(&self.out)
                + bytes(&self.component)
                + bytes(&self.component_size)
                + bytes(&self.grid.cell_start)
                + bytes(&self.grid.cell_edges),
        }
    }

    /// Snaps `query` (`[lon, lat]`) to the closest edge within `max_distance_m`,
    /// preferring edges of components with at least
    /// [`MIN_MAJOR_COMPONENT_NODES`] nodes.
    pub fn snap(&self, query: [f64; 2], max_distance_m: f64) -> Option<Snap> {
        if !query[0].is_finite() || !query[1].is_finite() {
            return None;
        }
        let proj = LocalProjection::new(query[1]);
        let mut best_major: Option<Snap> = None;
        let mut best_minor: Option<Snap> = None;
        for (gap_m, cell) in self.grid.cells_near(&proj, query, max_distance_m) {
            if best_major.is_some_and(|b| b.distance_m < gap_m) {
                break;
            }
            for &e in self.grid.edges_of(cell) {
                let component = self.component[self.edges[e as usize].a as usize];
                let is_major = self.component_size[component as usize] >= MIN_MAJOR_COMPONENT_NODES;
                let best = if is_major {
                    &mut best_major
                } else {
                    &mut best_minor
                };
                let snap = self.closest_on_edge(&proj, query, e);
                if snap.distance_m <= max_distance_m
                    && best.is_none_or(|b| snap.distance_m < b.distance_m)
                {
                    *best = Some(snap);
                }
            }
        }
        best_major.or(best_minor).map(|snap| self.measured(snap))
    }

    /// The point of edge `e` closest to `query`, without its `along_mm`.
    fn closest_on_edge(&self, proj: &LocalProjection, query: [f64; 2], e: u32) -> Snap {
        let mut best = Snap {
            query,
            edge: e,
            segment: 0,
            along_mm: 0,
            point: query,
            distance_m: f64::INFINITY,
        };
        let mut from = degrees(self.coords[self.edges[e as usize].a as usize]);
        for (segment, to) in self.edge_points(e).skip(1).map(degrees).enumerate() {
            let on = project_on_segment(proj, query, from, to);
            if on.distance_m < best.distance_m {
                best.segment = segment as u32;
                best.point = [round_e7(on.point[0]), round_e7(on.point[1])];
                best.distance_m = on.distance_m;
            }
            from = to;
        }
        best
    }

    /// `snap` with its distance along the edge.
    fn measured(&self, snap: Snap) -> Snap {
        let points: Vec<[f64; 2]> = self
            .edge_points(snap.edge)
            .take(snap.segment as usize + 1)
            .map(degrees)
            .chain([snap.point])
            .collect();
        let along_mm = to_mm(crate::geo::line_length_m(&points));
        Snap {
            along_mm: along_mm.min(self.edge(snap.edge).length_mm),
            ..snap
        }
    }
}

/// `metres` in whole millimetres.
pub fn to_mm(metres: f64) -> u32 {
    (metres * 1000.0).round() as u32
}

/// `[lon, lat]` in degrees.
pub fn degrees(p: PointE7) -> [f64; 2] {
    [p[0] as f64 / 1e7, p[1] as f64 / 1e7]
}

/// The range in `refs` of each way.
fn ways(way_ends: &[u32]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let starts = std::iter::once(&0).chain(way_ends);
    starts
        .zip(way_ends)
        .map(|(&start, &end)| start as usize..end as usize)
}

/// Cuts the ways at their vertices. Way ends are vertices, so every piece
/// lies on a single way.
fn split_ways(refs: &[u32], way_ends: &[u32], vertex_of: &[u32]) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for way in ways(way_ends) {
        let mut start: Option<(u32, usize)> = None;
        for i in way {
            if refs[i] == MISSING {
                start = None;
                continue;
            }
            let v = vertex_of[refs[i] as usize];
            if v == NONE {
                continue;
            }
            // A node repeated in a row makes no edge.
            if let Some((u, first)) = start.filter(|&(u, first)| u != v || i - first > 1) {
                let (first, last) = (first as u32, i as u32);
                let (a, b, first, last) = if u <= v {
                    (u, v, first, last)
                } else {
                    (v, u, last, first)
                };
                pieces.push(Piece { a, b, first, last });
            }
            start = Some((v, i));
        }
    }
    pieces
}

/// Bits of `lon` and `lat` interleaved.
fn z_order(p: PointE7) -> u64 {
    let spread = |v: i32| {
        let mut x = (v as i64 - i32::MIN as i64) as u64;
        x = (x | x << 16) & 0x0000_ffff_0000_ffff;
        x = (x | x << 8) & 0x00ff_00ff_00ff_00ff;
        x = (x | x << 4) & 0x0f0f_0f0f_0f0f_0f0f;
        x = (x | x << 2) & 0x3333_3333_3333_3333;
        (x | x << 1) & 0x5555_5555_5555_5555
    };
    spread(p[0]) | spread(p[1]) << 1
}

/// Measures an edge and appends its inner points to `shapes`.
fn encode(piece: &Piece, point: impl Fn(u32) -> PointE7, shapes: &mut Vec<u8>) -> Edge {
    let shape_start = shapes.len() as u32;
    let count = piece.first.abs_diff(piece.last);
    let mut at = point(piece.first);
    let mut length_m = 0.0;
    for i in 1..=count {
        let next = point(if piece.first < piece.last {
            piece.first + i
        } else {
            piece.first - i
        });
        length_m += haversine_m(degrees(at), degrees(next));
        if i < count {
            write_varint(next[0] - at[0], shapes);
            write_varint(next[1] - at[1], shapes);
        }
        at = next;
    }
    Edge {
        a: piece.a,
        b: piece.b,
        length_mm: to_mm(length_m),
        shape_start,
    }
}

fn write_varint(value: i32, out: &mut Vec<u8>) {
    let mut rest = (value << 1 ^ value >> 31) as u32;
    while rest >= 0x80 {
        out.push(rest as u8 | 0x80);
        rest >>= 7;
    }
    out.push(rest as u8);
}

fn read_varint(bytes: &mut &[u8]) -> i32 {
    let (mut value, mut shift) = (0u32, 0);
    loop {
        let byte = bytes[0];
        *bytes = &bytes[1..];
        value |= u32::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return (value >> 1) as i32 ^ -((value & 1) as i32);
        }
        shift += 7;
    }
}

/// CSR adjacency of `n` vertices. Loops lead nowhere and are left out.
fn adjacency(n: usize, edges: &[Edge]) -> (Vec<u32>, Vec<(u32, u32)>) {
    let directed = || {
        edges
            .iter()
            .filter(|e| e.a != e.b)
            .flat_map(|e| [(e.a, e.b, e.length_mm), (e.b, e.a, e.length_mm)])
    };
    let mut first_out = vec![0u32; n + 1];
    for (from, _, _) in directed() {
        first_out[from as usize + 1] += 1;
    }
    for i in 0..n {
        first_out[i + 1] += first_out[i];
    }
    let mut cursor = first_out.clone();
    let mut out = vec![(0, 0); first_out[n] as usize];
    for (from, to, length_mm) in directed() {
        out[cursor[from as usize] as usize] = (to, length_mm);
        cursor[from as usize] += 1;
    }
    (first_out, out)
}

/// Labels connected components; returns per-vertex labels and per-label
/// vertex counts.
fn components(first_out: &[u32], out: &[(u32, u32)]) -> (Vec<u32>, Vec<u32>) {
    let n = first_out.len() - 1;
    let mut label = vec![NONE; n];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for start in 0..n {
        if label[start] != NONE {
            continue;
        }
        let id = sizes.len() as u32;
        let mut size = 0u32;
        label[start] = id;
        stack.push(start as u32);
        while let Some(v) = stack.pop() {
            size += 1;
            for &(w, _) in &out[first_out[v as usize] as usize..first_out[v as usize + 1] as usize]
            {
                if label[w as usize] == NONE {
                    label[w as usize] = id;
                    stack.push(w);
                }
            }
        }
        sizes.push(size);
    }
    (label, sizes)
}

fn extent(points: impl Iterator<Item = PointE7>) -> Bbox {
    let [west, south, east, north] = points
        .fold(None, |acc: Option<[i32; 4]>, [lon, lat]| {
            let [w, s, e, n] = acc.unwrap_or([lon, lat, lon, lat]);
            Some([w.min(lon), s.min(lat), e.max(lon), n.max(lat)])
        })
        .unwrap_or_default();
    let ([west, south], [east, north]) = (degrees([west, south]), degrees([east, north]));
    [west, south, east, north]
}

/// Uniform lon/lat grid listing the edges with a segment whose bbox overlaps
/// each cell.
#[derive(Debug)]
struct Grid {
    extent: Bbox,
    cols: u32,
    rows: u32,
    cell_start: Vec<u32>,
    cell_edges: Vec<u32>,
}

impl Grid {
    fn new(extent: Bbox) -> Grid {
        let count = |from: f64, to: f64, size: f64| (((to - from) / size) as u32) + 1;
        Grid {
            extent,
            cols: count(extent[0], extent[2], GRID_CELL_DEG_LON),
            rows: count(extent[1], extent[3], GRID_CELL_DEG_LAT),
            cell_start: Vec::new(),
            cell_edges: Vec::new(),
        }
    }

    fn cell(&self, col: u32, row: u32) -> u32 {
        row * self.cols + col
    }

    /// Columns and rows that `bbox` touches, clamped to the grid.
    fn cells(&self, bbox: Bbox) -> (std::ops::RangeInclusive<u32>, std::ops::RangeInclusive<u32>) {
        let col =
            |lon: f64| (((lon - self.extent[0]) / GRID_CELL_DEG_LON) as u32).min(self.cols - 1);
        let row =
            |lat: f64| (((lat - self.extent[1]) / GRID_CELL_DEG_LAT) as u32).min(self.rows - 1);
        (col(bbox[0])..=col(bbox[2]), row(bbox[1])..=row(bbox[3]))
    }

    /// Sets the content of the cells from `(cell, edge)` entries.
    fn fill(&mut self, entries: &[Vec<(u32, u32)>]) {
        let cells = self.cols as usize * self.rows as usize;
        let mut start = vec![0u32; cells + 1];
        for &(cell, _) in entries.iter().flatten() {
            start[cell as usize + 1] += 1;
        }
        for i in 0..cells {
            start[i + 1] += start[i];
        }
        let mut cursor = start.clone();
        self.cell_edges = vec![0; start[cells] as usize];
        for &(cell, edge) in entries.iter().flatten() {
            self.cell_edges[cursor[cell as usize] as usize] = edge;
            cursor[cell as usize] += 1;
        }
        self.cell_start = start;
    }

    fn edges_of(&self, cell: u32) -> &[u32] {
        let range = self.cell_start[cell as usize]..self.cell_start[cell as usize + 1];
        &self.cell_edges[range.start as usize..range.end as usize]
    }

    /// Cells within `radius_m` of `p` with their distance, nearest first.
    fn cells_near(&self, proj: &LocalProjection, p: [f64; 2], radius_m: f64) -> Vec<(f64, u32)> {
        let dlon = radius_m / proj.metres_per_deg_lon();
        let dlat = radius_m / proj.metres_per_deg_lat();
        let (cols, rows) = self.cells([p[0] - dlon, p[1] - dlat, p[0] + dlon, p[1] + dlat]);
        let gap = |p: f64, from: f64, size: f64| (from - p).max(p - from - size).max(0.0);
        let mut near = Vec::new();
        for row in rows {
            let south = self.extent[1] + row as f64 * GRID_CELL_DEG_LAT;
            let dy = gap(p[1], south, GRID_CELL_DEG_LAT) * proj.metres_per_deg_lat();
            for col in cols.clone() {
                let west = self.extent[0] + col as f64 * GRID_CELL_DEG_LON;
                let dx = gap(p[0], west, GRID_CELL_DEG_LON) * proj.metres_per_deg_lon();
                let gap_m = dx.hypot(dy);
                if gap_m <= radius_m {
                    near.push((gap_m, self.cell(col, row)));
                }
            }
        }
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        near
    }
}
