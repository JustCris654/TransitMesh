//! Names for the ways of pedestrians that have none: most sidewalks in
//! OpenStreetMap are ways of their own, and nothing says of which street. The
//! name is that of the street that runs next to the way.

use std::collections::HashMap;

use rayon::prelude::*;

use crate::geo::LocalProjection;
use crate::osm::PointE7;
use crate::street::{degrees, StreetGraph};
use crate::way::{Kind, Way};

/// Farthest the middle of a street is from its sidewalk. Of the ways that do have
/// the name of a street nearby, about nine in ten get it back below 12 m and two
/// in three above 15 m.
const MAX_DISTANCE_M: f64 = 20.0;
/// Sine of the largest angle between them, 30 degrees.
const MAX_SINE: f64 = 0.5;
/// Part of the way that the street has to run next to.
const MIN_COVERED: f64 = 0.85;
/// The way is looked at every so many metres, at most so many times.
const STEP_M: f64 = 8.0;
const MAX_SAMPLES: f64 = 12.0;

const EDGES_PER_TASK: usize = 16384;

/// The unnamed ways next to a street, with its name.
pub(crate) fn names(graph: &StreetGraph) -> Vec<(u32, u32)> {
    let edges: Vec<u32> = (0..graph.edge_count() as u32).collect();
    let found: Vec<Vec<(u32, u32)>> = edges
        .par_chunks(EDGES_PER_TASK)
        .map(|chunk| {
            let mut streets = Streets::new(graph);
            let unnamed = chunk.iter().filter(|&&e| lacks_name(graph.way(e)));
            unnamed
                .filter_map(|&e| Some((e, streets.along(e)?)))
                .collect()
        })
        .collect();
    found.concat()
}

fn lacks_name(way: Way) -> bool {
    let is_beside = matches!(way.kind(), Kind::Footway | Kind::Cycleway | Kind::Path);
    is_beside && way.name() == 0 && !way.is_underpass()
}

/// A straight piece of a street with a name.
#[derive(Clone, Copy)]
struct Piece {
    a: PointE7,
    b: PointE7,
    name: u32,
}

/// A street and how much of a way it runs next to.
struct Beside {
    name: u32,
    /// Places looked at that are next to it, and the sum of the distances there.
    samples: f64,
    sum_m: f64,
    /// Distance to its closest piece at the present place.
    here_m: f64,
}

impl Beside {
    fn mean_m(&self) -> f64 {
        self.sum_m / self.samples
    }
}

/// The streets of the cells looked at so far. Edges with neighbouring indices
/// are close, so a task needs few cells.
struct Streets<'a> {
    graph: &'a StreetGraph,
    by_cell: HashMap<u32, Vec<Piece>>,
}

impl<'a> Streets<'a> {
    fn new(graph: &'a StreetGraph) -> Streets<'a> {
        Streets {
            graph,
            by_cell: HashMap::new(),
        }
    }

    /// The name of the street that runs next to edge `e`, the closest one if
    /// there are several.
    fn along(&mut self, e: u32) -> Option<u32> {
        let points: Vec<PointE7> = self.graph.edge_points(e).collect();
        let near = self.near(&points);
        if near.is_empty() {
            return None;
        }
        let proj = LocalProjection::new(degrees(points[0])[1]);
        let xy = |p: PointE7| proj.xy(degrees(points[0]), degrees(p));
        let line: Vec<(f64, f64)> = points.iter().map(|&p| xy(p)).collect();
        let lengths = || {
            line.windows(2)
                .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        };
        let total: f64 = lengths().sum();
        let count = (total / STEP_M).ceil().clamp(1.0, MAX_SAMPLES);
        let mut streets: Vec<Beside> = Vec::new();
        // The pieces with the index of their street.
        let mut pieces = Vec::with_capacity(near.len());
        for p in &near {
            let known = streets.iter().position(|s| s.name == p.name);
            pieces.push((xy(p.a), xy(p.b), known.unwrap_or(streets.len())));
            if known.is_none() {
                streets.push(Beside {
                    name: p.name,
                    samples: 0.0,
                    sum_m: 0.0,
                    here_m: f64::INFINITY,
                });
            }
        }
        // Places looked at, and the metres before the present segment.
        let (mut i, mut before) = (0.0, 0.0);
        for (ends, length) in line.windows(2).zip(lengths()) {
            let (dx, dy) = (
                (ends[1].0 - ends[0].0) / length,
                (ends[1].1 - ends[0].1) / length,
            );
            while i < count && total * (i + 0.5) / count <= before + length {
                let along = total * (i + 0.5) / count - before;
                let at = (ends[0].0 + dx * along, ends[0].1 + dy * along);
                for &(p, q, street) in &pieces {
                    if let Some(metres) = distance_alongside(at, (dx, dy), p, q) {
                        streets[street].here_m = streets[street].here_m.min(metres);
                    }
                }
                i += 1.0;
                let mut best = 0.0f64;
                for s in &mut streets {
                    let metres = std::mem::replace(&mut s.here_m, f64::INFINITY);
                    if metres < f64::INFINITY {
                        (s.samples, s.sum_m) = (s.samples + 1.0, s.sum_m + metres);
                    }
                    best = best.max(s.samples);
                }
                // No street can make it any more.
                if best + (count - i) < MIN_COVERED * count {
                    return None;
                }
            }
            before += length;
        }
        let covering = streets.iter().filter(|s| s.samples >= MIN_COVERED * count);
        Some(
            covering
                .min_by(|a, b| a.mean_m().total_cmp(&b.mean_m()))?
                .name,
        )
    }

    /// The pieces of streets whose box is in range of the box around `points`.
    fn near(&mut self, points: &[PointE7]) -> Vec<Piece> {
        let proj = LocalProjection::new(degrees(points[0])[1]);
        let reach = [proj.metres_per_deg_lon(), proj.metres_per_deg_lat()]
            .map(|metres_per_deg| (MAX_DISTANCE_M / metres_per_deg * 1e7) as i32 + 1);
        let low = [0, 1].map(|i| points.iter().map(|p| p[i]).min().unwrap_or(0) - reach[i]);
        let high = [0, 1].map(|i| points.iter().map(|p| p[i]).max().unwrap_or(0) + reach[i]);
        let mut near = Vec::new();
        for cell in self.graph.cells_in(low, high) {
            let pieces = self
                .by_cell
                .entry(cell)
                .or_insert_with(|| streets_in(self.graph, cell));
            near.extend(pieces.iter().filter(|p| {
                (0..2).all(|i| p.a[i].min(p.b[i]) <= high[i] && p.a[i].max(p.b[i]) >= low[i])
            }));
        }
        near
    }
}

fn is_street(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Street | Kind::Roundabout | Kind::Service | Kind::Pedestrian | Kind::Square
    )
}

fn streets_in(graph: &StreetGraph, cell: u32) -> Vec<Piece> {
    let mut pieces = Vec::new();
    for &e in graph.edges_in(cell) {
        let way = graph.way(e);
        if way.name() == 0 || !is_street(way.kind()) {
            continue;
        }
        let mut points = graph.edge_points(e);
        let mut a = points.next().expect("an edge has two ends");
        for b in points {
            pieces.push(Piece {
                a,
                b,
                name: way.name(),
            });
            a = b;
        }
    }
    pieces
}

/// Distance from `at` to the piece from `p` to `q`, if it is in range and runs
/// about the same way as the unit vector `(dx, dy)`.
fn distance_alongside(
    at: (f64, f64),
    (dx, dy): (f64, f64),
    p: (f64, f64),
    q: (f64, f64),
) -> Option<f64> {
    let (px, py) = (q.0 - p.0, q.1 - p.1);
    let squared = px * px + py * py;
    let sine = px * dy - py * dx;
    if squared == 0.0 || sine * sine > MAX_SINE * MAX_SINE * squared {
        return None;
    }
    let t = (((at.0 - p.0) * px + (at.1 - p.1) * py) / squared).clamp(0.0, 1.0);
    let (x, y) = (p.0 + t * px - at.0, p.1 + t * py - at.1);
    let squared = x * x + y * y;
    (squared <= MAX_DISTANCE_M * MAX_DISTANCE_M).then(|| squared.sqrt())
}
