//! Searches by time over [`StreetGraph`]: on foot, on a vehicle, or on a
//! vehicle that is left somewhere to walk on. All start from several places at
//! once, each with the time already spent there. Times are in milliseconds.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use crate::access::{Access, Profile, Use};
use crate::geo::{line_length_m, LocalProjection};
use crate::sharing::Zones;
use crate::street::{degrees, to_mm, Snap, Street, StreetGraph};
use crate::walk::{
    between, dedup, off_street_distance, to_end, with_search, OffStreet, PathEdge, Search,
};

/// Keeps the A* heuristic admissible despite the planar approximation.
const HEURISTIC_SCALE: f64 = 0.99;

/// Set in the predecessor of the first vertex of a search, whose other bits
/// are the index of the start.
const START: u32 = 1 << 31;

/// Milliseconds per millimetre, times 2^16. 0 where there is no way.
type Pace = u32;

fn pace(speed_mps: f64) -> Pace {
    (65_536.0 / speed_mps).ceil() as Pace
}

/// Rounded up, so that no search is faster than its top speed.
fn time_ms(length_mm: u32, pace: Pace) -> u32 {
    ((u64::from(length_mm) * u64::from(pace) + 0xffff) >> 16) as u32
}

/// How fast a profile and its rider get along on every kind of street.
#[derive(Debug, Clone)]
pub struct Paces {
    profile: Profile,
    /// By [`Access`] in the direction of travel.
    ride: [Pace; 1 << Access::BITS],
    walk: Pace,
    /// Lower bound of `ride` and `walk`.
    top: Pace,
}

impl Paces {
    pub fn new(profile: Profile, walk_speed_mps: f64) -> Paces {
        let walk = pace(walk_speed_mps);
        let ride = |kmh: u8| pace(f64::from(kmh) / 3.6);
        Paces {
            profile,
            ride: std::array::from_fn(|bits| match profile.on(Access::from_bits(bits as u16)) {
                Use::No => 0,
                Use::Push => walk,
                Use::Ride(kmh) => ride(kmh),
            }),
            walk,
            top: walk.min(ride(profile.top_kmh())),
        }
    }
}

/// A snapped place where a search starts or ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub snap: Snap,
    /// Time spent before a start, or still to spend after an end.
    pub ms: u32,
}

/// A set of vertices. The empty one takes no memory.
#[derive(Debug, Clone, Default)]
pub struct VertexSet {
    /// Vertex / 64 of the first word.
    first: u32,
    words: Vec<u64>,
    /// For no-return sets only. A trip can end between the vertices.
    return_zones: Option<(Arc<Zones>, String)>,
}

impl VertexSet {
    pub const EMPTY: VertexSet = VertexSet {
        first: 0,
        words: Vec::new(),
        return_zones: None,
    };

    pub(crate) fn set_return_zones(&mut self, zones: &Arc<Zones>, type_id: &str) {
        self.return_zones = Some((zones.clone(), type_id.to_owned()));
    }

    fn allows_return(&self, point: [f64; 2]) -> bool {
        self.return_zones
            .as_ref()
            .is_none_or(|(zones, id)| zones.rules_at(point, id).end)
    }

    pub fn contains(&self, vertex: u32) -> bool {
        let word = (vertex / 64).wrapping_sub(self.first) as usize;
        self.words
            .get(word)
            .is_some_and(|w| w >> (vertex % 64) & 1 != 0)
    }
}

impl FromIterator<u32> for VertexSet {
    fn from_iter<T: IntoIterator<Item = u32>>(vertices: T) -> VertexSet {
        let vertices: Vec<u32> = vertices.into_iter().collect();
        let Some(first) = vertices.iter().min().map(|v| v / 64) else {
            return VertexSet::default();
        };
        let last = vertices.iter().max().map_or(first, |v| v / 64);
        let mut words = vec![0; (last - first) as usize + 1];
        for v in vertices {
            words[(v / 64 - first) as usize] |= 1 << (v % 64);
        }
        VertexSet {
            first,
            words,
            ..VertexSet::EMPTY
        }
    }
}

/// Snapped places to be found by a search, known by their index.
#[derive(Debug, Clone, Default)]
pub struct Places {
    snaps: Vec<Option<Snap>>,
    /// Ends of the edges with a place on them.
    vertices: VertexSet,
    by_vertex: HashMap<u32, Vec<u32>>,
    by_edge: HashMap<u32, Vec<u32>>,
    off_street: OffStreet,
}

impl Places {
    pub fn new(graph: &StreetGraph, snaps: Vec<Option<Snap>>) -> Places {
        let mut by_vertex: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut by_edge: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, snap) in (0..).zip(&snaps) {
            let Some(snap) = snap else { continue };
            let edge = graph.edge(snap.edge);
            by_vertex.entry(edge.a).or_default().push(i);
            if edge.b != edge.a {
                by_vertex.entry(edge.b).or_default().push(i);
            }
            by_edge.entry(snap.edge).or_default().push(i);
        }
        Places {
            off_street: OffStreet::new(&snaps),
            snaps,
            vertices: by_vertex.keys().copied().collect(),
            by_vertex,
            by_edge,
        }
    }

    pub fn snap(&self, place: u32) -> Option<&Snap> {
        self.snaps[place as usize].as_ref()
    }

    pub fn snaps(&self) -> impl Iterator<Item = &Snap> {
        self.snaps.iter().flatten()
    }

    fn at_vertex(&self, v: u32) -> &[u32] {
        if self.vertices.contains(v) {
            &self.by_vertex[&v]
        } else {
            &[]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Travel {
    Walk,
    /// On the vehicle up to the end.
    Ride,
    /// The vehicle is left at any junction, or at the end.
    RideThenWalk,
}

/// How a stretch of a path is travelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Walk,
    /// On foot with the vehicle in hand.
    Push,
    Ride,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub motion: Motion,
    pub ms: u32,
    /// Length of `geometry`.
    pub distance_m: f64,
    /// `[lon, lat]`; starts where the part before ends.
    pub geometry: Vec<[f64; 2]>,
    /// The streets it follows.
    pub edges: Vec<PathEdge>,
}

/// The fastest way between two sets of places.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// Indices of the start and of the end it takes.
    pub from: usize,
    pub to: usize,
    /// With the times of both anchors.
    pub ms: u32,
    /// From the point that was snapped at the start to the one at the end. The
    /// straight stretches to the street belong to the part next to them.
    pub parts: Vec<Part>,
}

/// One way of travelling over the streets.
///
/// Where a search starts or ends on foot the places are snapped with
/// [`StreetGraph::snap`], where it does on the vehicle with
/// [`StreetGraph::snap_ride`]: a `RideThenWalk` starts with the latter and ends
/// with the former.
#[derive(Clone, Copy)]
pub struct Router<'a> {
    pub graph: &'a StreetGraph,
    pub paces: &'a Paces,
    pub travel: Travel,
    /// Vertices that no ride may pass.
    pub no_ride: &'a VertexSet,
    /// Vertices where a `RideThenWalk` may not leave the vehicle.
    pub no_return: &'a VertexSet,
}

/// A vertex with how it is reached: on foot or on the vehicle.
fn state(vertex: u32, on_foot: bool) -> u32 {
    vertex << 1 | on_foot as u32
}

impl Router<'_> {
    fn pace(&self, access: Access, on_foot: bool) -> Pace {
        if !on_foot {
            self.paces.ride[access.bits() as usize]
        } else if access.is_walkable() {
            self.paces.walk
        } else {
            0
        }
    }

    /// Time along `length_mm` of a street.
    fn time(&self, access: Access, length_mm: u32, on_foot: bool) -> Option<u32> {
        let pace = self.pace(access, on_foot);
        (pace != 0).then(|| time_ms(length_mm, pace))
    }

    fn off_street_ms(&self, snap: &Snap) -> u32 {
        time_ms(to_mm(snap.distance_m), self.paces.walk)
    }

    /// How a search may be under way where it starts, or where it ends.
    fn modes(&self, at_end: bool) -> &'static [bool] {
        match self.travel {
            Travel::Walk => &[true],
            Travel::RideThenWalk if at_end => &[false, true],
            Travel::Ride | Travel::RideThenWalk => &[false],
        }
    }

    /// The ends `a` and `b` of the edge of `snap`, with the time from the
    /// snapped point to them, or from them when it is `at_end`.
    fn edge_ends(&self, snap: &Snap, on_foot: bool, at_end: bool) -> [(u32, Option<u32>); 2] {
        let edge = self.graph.edge(snap.edge);
        if at_end
            && !on_foot
            && self.travel == Travel::RideThenWalk
            && !self.no_return.allows_return(snap.query)
        {
            return [(edge.a, None), (edge.b, None)];
        }
        let (from_a, from_b) = (edge.street.access(), edge.street.access().reversed());
        let (at_a, at_b) = if at_end {
            (from_a, from_b)
        } else {
            (from_b, from_a)
        };
        let off_ms = self.off_street_ms(snap);
        let rest_mm = edge.street.length_mm() - snap.along_mm;
        [
            (edge.a, at_a, snap.along_mm),
            (edge.b, at_b, rest_mm),
        ]
        .map(|(v, access, mm)| {
            // At the junction no part of this oneway is travelled. A zero-length
            // street itself can be a barrier and still needs its access check.
            let ms = if mm == 0 && edge.street.length_mm() != 0 {
                Some(0)
            } else {
                self.time(access, mm, on_foot)
            };
            (v, ms.map(|ms| off_ms + ms))
        })
    }

    /// Time between two places on the same edge, along that edge only: on the
    /// vehicle, or on foot when there is none.
    fn along_edge(&self, from: &Snap, to: &Snap) -> Option<u32> {
        if from.edge != to.edge {
            return None;
        }
        let edge = self.graph.edge(from.edge);
        let access = if from.along_mm <= to.along_mm {
            edge.street.access()
        } else {
            edge.street.access().reversed()
        };
        // A zone holds the street when it holds both ends.
        let is_free = |zone: &VertexSet| !zone.contains(edge.a) || !zone.contains(edge.b);
        let is_allowed = match self.travel {
            Travel::Walk => true,
            Travel::Ride => is_free(self.no_ride),
            Travel::RideThenWalk => {
                is_free(self.no_ride)
                    && is_free(self.no_return)
                    && self.no_return.allows_return(to.query)
            }
        };
        if !is_allowed {
            return None;
        }
        // A vehicle already at its destination need not go out to the street and back.
        if from.query == to.query {
            return Some(0);
        }
        let mm = from.along_mm.abs_diff(to.along_mm);
        let ms = self.time(access, mm, self.travel == Travel::Walk)?;
        Some(self.off_street_ms(from) + ms + self.off_street_ms(to))
    }

    /// Time straight over from one place to another, on foot where that is
    /// allowed: it is never longer than the walk over the streets.
    fn straight(&self, from: &Snap, to: &Snap) -> Option<u32> {
        let mm = (self.travel == Travel::Walk).then(|| off_street_distance(from, to))??;
        Some(time_ms(mm, self.paces.walk))
    }

    /// The places joined with `from` without passing a vertex, along its edge or
    /// straight over, and the time to them, or from them when `backward`.
    fn beside<'a>(
        &'a self,
        from: &'a Snap,
        places: &'a Places,
        backward: bool,
    ) -> impl Iterator<Item = (u32, u32)> + 'a {
        let on_edge = places.by_edge.get(&from.edge).into_iter().flatten();
        let along = on_edge.filter_map(move |&place| {
            let snap = places.snap(place).expect("indexed places are snapped");
            let (from, to) = if backward { (snap, from) } else { (from, snap) };
            Some((place, self.along_edge(from, to)?))
        });
        let is_walk = self.travel == Travel::Walk;
        let near = is_walk.then(|| places.off_street.near(&places.snaps, from));
        let straight = near.into_iter().flatten();
        along.chain(straight.map(|(place, mm)| (place, time_ms(mm, self.paces.walk))))
    }

    /// The modes that a search which reached `vertex` on foot, or not, can end
    /// a path with along the next edge.
    fn last_modes(&self, vertex: u32, on_foot: bool) -> &'static [bool] {
        match self.travel {
            _ if on_foot => &[true],
            Travel::RideThenWalk if self.no_return.contains(vertex) => &[],
            _ => self.modes(true),
        }
    }

    /// Runs the search that [`Self::start`] has begun, forward or, from the ends
    /// to the starts, backward. `visit(vertex, on_foot, ms)` is called for every
    /// state settled and returns the latest key that still matters.
    fn run(
        &self,
        search: &mut Search,
        backward: bool,
        max_ms: u32,
        heuristic: impl Fn(u32, bool) -> u32,
        mut visit: impl FnMut(u32, bool, u32) -> u32,
    ) {
        let leaves = self.travel == Travel::RideThenWalk;
        let mut limit = max_ms;
        while let Some((key, at)) = search.pop() {
            if key > limit {
                break;
            }
            let (v, on_foot) = (at >> 1, at & 1 != 0);
            let ms = search.labels.get(at).dist;
            if key > ms + heuristic(v, on_foot) {
                continue;
            }
            let may_leave = leaves && !self.no_return.contains(v);
            if on_foot && !backward && may_leave && search.labels.is_reached(state(v, false), ms) {
                // The rider got here earlier and can walk from here as well.
                continue;
            }
            limit = limit.min(visit(v, on_foot, ms));
            if on_foot && backward && may_leave && !self.no_ride.contains(v) {
                search.reach(state(v, false), ms, at, heuristic(v, false));
            }
            for &(next, street) in self.graph.neighbours(v) {
                let (access, mm) = (street.access(), street.length_mm());
                let mut offer = |on_foot: bool, pace: Pace| {
                    let ms = ms + time_ms(mm, pace);
                    let rest_ms = heuristic(next, on_foot);
                    if ms + rest_ms <= limit {
                        search.reach(state(next, on_foot), ms, at, rest_ms);
                    }
                };
                if on_foot {
                    if access.is_walkable() {
                        offer(true, self.paces.walk);
                    }
                    continue;
                }
                let access_ahead = if backward { access.reversed() } else { access };
                let mut pace = self.pace(access_ahead, false);
                if self.no_ride.contains(next) {
                    pace = 0;
                }
                if pace != 0 {
                    offer(false, pace);
                }
                // Leave the vehicle here, unless it gets there as fast and can
                // be left there.
                if may_leave
                    && !backward
                    && access.is_walkable()
                    && (pace == 0 || self.paces.walk < pace || self.no_return.contains(next))
                {
                    offer(true, self.paces.walk);
                }
            }
        }
    }

    /// Puts the edges of the anchors into the queue.
    fn start(
        &self,
        search: &mut Search,
        anchors: &[Anchor],
        backward: bool,
        max_ms: u32,
        heuristic: impl Fn(u32, bool) -> u32,
    ) {
        for (i, anchor) in anchors.iter().enumerate() {
            for &on_foot in self.modes(backward) {
                // Backward a ride begins where the vehicle is left.
                let is_left = backward && !on_foot && self.travel == Travel::RideThenWalk;
                for (v, ms) in self.edge_ends(&anchor.snap, on_foot, backward) {
                    let Some(ms) = ms.map(|ms| ms + anchor.ms) else {
                        continue;
                    };
                    let is_barred = !on_foot && self.no_ride.contains(v)
                        || is_left && self.no_return.contains(v);
                    if ms <= max_ms && !is_barred {
                        let pred = START | i as u32;
                        search.reach(state(v, on_foot), ms, pred, heuristic(v, on_foot));
                    }
                }
            }
        }
    }

    /// The places that can be reached from `starts` within `max_ms`, with the
    /// time of the fastest way to each.
    pub fn reach(&self, starts: &[Anchor], places: &Places, max_ms: u32) -> Vec<(u32, u32)> {
        self.reach_any(starts, places, max_ms, false)
    }

    /// The places from which one of `ends` can be reached within `max_ms`.
    pub fn reach_back(&self, ends: &[Anchor], places: &Places, max_ms: u32) -> Vec<(u32, u32)> {
        self.reach_any(ends, places, max_ms, true)
    }

    fn reach_any(
        &self,
        anchors: &[Anchor],
        places: &Places,
        max_ms: u32,
        backward: bool,
    ) -> Vec<(u32, u32)> {
        let mut found = Found::new(places, max_ms);
        let snap_of = |place: u32| places.snap(place).expect("indexed places are snapped");
        for anchor in anchors {
            for (place, ms) in self.beside(&anchor.snap, places, backward) {
                found.offer(place, ms + anchor.ms);
            }
        }
        with_search(|search| {
            self.start(search, anchors, backward, max_ms, |_, _| 0);
            self.run(search, backward, max_ms, |_, _| 0, |v, on_foot, ms| {
                let modes = if !backward {
                    self.last_modes(v, on_foot)
                } else if on_foot == self.modes(false)[0] {
                    self.modes(false)
                } else {
                    &[]
                };
                for &place in places.at_vertex(v) {
                    for &on_foot in modes {
                        for (end, last_ms) in self.edge_ends(snap_of(place), on_foot, !backward) {
                            if let Some(last_ms) = last_ms.filter(|_| end == v) {
                                found.offer(place, ms + last_ms);
                            }
                        }
                    }
                }
                u32::MAX
            });
        });
        found.finish()
    }

    /// As [`Self::reach`], on foot and with a walk of at most `max_walk_ms`
    /// from the start that is taken, whatever the time spent before it.
    pub fn reach_on_foot(
        &self,
        starts: &[Anchor],
        places: &Places,
        max_ms: u32,
        max_walk_ms: u32,
    ) -> Vec<(u32, u32)> {
        let mut found = Found::new(places, max_ms);
        let snap_of = |place: u32| places.snap(place).expect("indexed places are snapped");
        let foot = Router {
            travel: Travel::Walk,
            ..*self
        };
        // Time, vertex and the walk in that time, earliest first.
        let mut queue = BinaryHeap::new();
        for start in starts {
            for (place, walk_ms) in foot.beside(&start.snap, places, false) {
                if walk_ms <= max_walk_ms {
                    found.offer(place, start.ms + walk_ms);
                }
            }
            for (v, walk_ms) in foot.edge_ends(&start.snap, true, false) {
                if let Some(walk_ms) = walk_ms.filter(|&ms| ms <= max_walk_ms) {
                    queue.push(Reverse((start.ms + walk_ms, v, walk_ms)));
                }
            }
        }
        // The label of a vertex is the shortest walk to it so far: who comes
        // later gets further only after a shorter one.
        with_search(|search| {
            while let Some(Reverse((ms, v, walk_ms))) = queue.pop() {
                if ms > max_ms {
                    break;
                }
                if !search.labels.relax(v, walk_ms, 0) {
                    continue;
                }
                for &place in places.at_vertex(v) {
                    for (end, last_ms) in foot.edge_ends(snap_of(place), true, true) {
                        let is_near = |&last_ms: &u32| end == v && walk_ms + last_ms <= max_walk_ms;
                        if let Some(last_ms) = last_ms.filter(is_near) {
                            found.offer(place, ms + last_ms);
                        }
                    }
                }
                for &(next, street) in self.graph.neighbours(v) {
                    let Some(edge_ms) = foot.time(street.access(), street.length_mm(), true) else {
                        continue;
                    };
                    let walk_ms = walk_ms + edge_ms;
                    if walk_ms <= max_walk_ms && !search.labels.is_reached(next, walk_ms) {
                        queue.push(Reverse((ms + edge_ms, next, walk_ms)));
                    }
                }
            }
        });
        found.finish()
    }

    /// The fastest way from one of `starts` to one of `ends` within `max_ms`
    /// (A*).
    pub fn path(&self, starts: &[Anchor], ends: &[Anchor], max_ms: u32) -> Option<Path> {
        let is_joined = starts
            .iter()
            .any(|s| ends.iter().any(|e| self.may_join(&s.snap, &e.snap)));
        // Straight over there may still be a walk.
        if !is_joined && self.travel != Travel::Walk {
            return None;
        }
        // The ends are inside a circle and none adds less than `least_ms`.
        let proj = LocalProjection::new(ends[0].snap.point[1]);
        let center = [0, 1]
            .map(|i| ends.iter().map(|e| e.snap.point[i]).sum::<f64>() / ends.len() as f64);
        let distance = |p: [f64; 2]| {
            let (x, y) = proj.xy(center, p);
            x.hypot(y)
        };
        let radius = ends
            .iter()
            .map(|e| distance(e.snap.point))
            .fold(0.0, f64::max);
        let least_ms = ends
            .iter()
            .map(|e| e.ms + self.off_street_ms(&e.snap))
            .min()?;
        let ms_per_m = |pace: Pace| f64::from(pace) * HEURISTIC_SCALE * 1000.0 / 65_536.0;
        let (walk, top) = (ms_per_m(self.paces.walk), ms_per_m(self.paces.top));
        let heuristic = |v: u32, on_foot: bool| {
            let rest_m = (distance(self.graph.coord(v)) - radius).max(0.0);
            least_ms + (rest_m * if on_foot { walk } else { top }) as u32
        };
        // End vertices of the edges with an end: vertex, end, index in
        // `edge_ends`, whether on foot, time to the end.
        let mut last_edges = Vec::new();
        for (i, end) in ends.iter().enumerate() {
            for &on_foot in self.modes(true) {
                let edge_ends = self.edge_ends(&end.snap, on_foot, true);
                for (side, (v, ms)) in edge_ends.into_iter().enumerate() {
                    if let Some(ms) = ms {
                        last_edges.push((v, i, side, on_foot, ms + end.ms));
                    }
                }
            }
        }

        with_search(|search| {
            let mut best_ms = max_ms.saturating_add(1);
            let mut best = None;
            for (i, start) in starts.iter().enumerate() {
                for (j, end) in ends.iter().enumerate() {
                    let straight = self.straight(&start.snap, &end.snap);
                    if let Some(ms) = straight.or_else(|| self.along_edge(&start.snap, &end.snap)) {
                        let ms = ms + start.ms + end.ms;
                        if ms < best_ms {
                            best_ms = ms;
                            best = Some((j, self.travel == Travel::Walk, Last::Along(i)));
                        }
                    }
                }
            }
            if is_joined {
                self.start(search, starts, false, max_ms, heuristic);
            }
            self.run(search, false, best_ms, heuristic, |v, on_foot, ms| {
                let modes = self.last_modes(v, on_foot);
                for &(end_vertex, end, side, last_on_foot, last_ms) in &last_edges {
                    if end_vertex == v && ms + last_ms < best_ms && modes.contains(&last_on_foot) {
                        best_ms = ms + last_ms;
                        best = Some((end, last_on_foot, Last::Edge(state(v, on_foot), side)));
                    }
                }
                best_ms
            });
            let (to, on_foot, last) = best?;
            let mut line = Line::default();
            let end = &ends[to];
            let from = match last {
                Last::Along(from) => {
                    let start = &starts[from];
                    let access = self.graph.edge(start.snap.edge).street.access();
                    let access = if start.snap.along_mm <= end.snap.along_mm {
                        access
                    } else {
                        access.reversed()
                    };
                    let mut points = vec![start.snap.query];
                    let mut edge = None;
                    if start.snap.query != end.snap.query
                        && self.straight(&start.snap, &end.snap).is_none()
                    {
                        points.push(start.snap.point);
                        between(self.graph, &start.snap, &end.snap, &mut points);
                        points.push(end.snap.point);
                        edge = Some(PathEdge {
                            edge: start.snap.edge,
                            backward: end.snap.along_mm < start.snap.along_mm,
                            first: 1,
                            last: points.len() as u32 - 1,
                        });
                    }
                    points.push(end.snap.query);
                    let ms = best_ms - start.ms - end.ms;
                    line.add(self.motion(access, on_foot), ms, points, edge);
                    from
                }
                Last::Edge(last_state, side) => {
                    let mut states = vec![last_state];
                    let from = loop {
                        let pred = search.labels.get(states[states.len() - 1]).pred;
                        if pred & START != 0 {
                            break (pred & !START) as usize;
                        }
                        states.push(pred);
                    };
                    states.reverse();
                    self.first_edge(&starts[from], states[0], search, &mut line);
                    for step in states.windows(2) {
                        let ms = search.labels.get(step[1]).dist - search.labels.get(step[0]).dist;
                        self.edge(step[0] >> 1, step[1] >> 1, step[1] & 1 != 0, ms, &mut line);
                    }
                    let edge = self.graph.edge(end.snap.edge).street.access();
                    let access = if side == 0 { edge } else { edge.reversed() };
                    let mut points = Vec::new();
                    to_end(self.graph, &end.snap, side == 1, &mut points);
                    points.reverse();
                    points.extend([end.snap.point, end.snap.query]);
                    let ms = best_ms - end.ms - search.labels.get(last_state).dist;
                    let edge = PathEdge {
                        edge: end.snap.edge,
                        backward: side == 1,
                        first: 0,
                        last: points.len() as u32 - 2,
                    };
                    line.add(self.motion(access, on_foot), ms, points, Some(edge));
                    from
                }
            };
            Some(Path {
                from,
                to,
                ms: best_ms,
                parts: line.finish(),
            })
        })
    }

    /// Whether the network lets a way from one place to the other exist.
    fn may_join(&self, from: &Snap, to: &Snap) -> bool {
        let (from, to) = (self.graph.edge(from.edge).a, self.graph.edge(to.edge).a);
        let profile = self.paces.profile;
        match self.travel {
            Travel::Walk => self.graph.component_of(from) == self.graph.component_of(to),
            Travel::Ride => {
                let [from, to] = [from, to].map(|v| self.graph.vehicle_network(v, profile));
                self.graph.may_ride(profile, from, to)
            }
            Travel::RideThenWalk => {
                let network = self.graph.vehicle_network(from, profile);
                self.graph
                    .meets_component(profile, network, self.graph.component_of(to))
            }
        }
    }

    fn motion(&self, access: Access, on_foot: bool) -> Motion {
        if on_foot {
            Motion::Walk
        } else if self.paces.profile.on(access) == Use::Push {
            Motion::Push
        } else {
            Motion::Ride
        }
    }

    /// Adds the way from a start to the vertex of `first`.
    fn first_edge(&self, start: &Anchor, first: u32, search: &Search, line: &mut Line) {
        let (v, on_foot) = (first >> 1, first & 1 != 0);
        let ms = search.labels.get(first).dist - start.ms;
        let edge_ends = self.edge_ends(&start.snap, on_foot, false);
        let to_b = edge_ends[0] != (v, Some(ms));
        let access = self.graph.edge(start.snap.edge).street.access();
        let access = if to_b { access } else { access.reversed() };
        let mut points = vec![start.snap.query, start.snap.point];
        to_end(self.graph, &start.snap, to_b, &mut points);
        let edge = PathEdge {
            edge: start.snap.edge,
            backward: !to_b,
            first: 1,
            last: points.len() as u32 - 1,
        };
        line.add(self.motion(access, on_foot), ms, points, Some(edge));
    }

    /// Adds the edge from `u` to `v` that takes `ms`.
    fn edge(&self, u: u32, v: u32, on_foot: bool, ms: u32, line: &mut Line) {
        let fits = |s: Street| self.time(s.access(), s.length_mm(), on_foot) == Some(ms);
        let edge = self
            .graph
            .edge_between(u, v, fits)
            .expect("the search follows edges");
        let mut points: Vec<_> = self.graph.edge_points(edge).map(degrees).collect();
        let mut access = self.graph.edge(edge).street.access();
        if u > v {
            points.reverse();
            access = access.reversed();
        }
        let last = points.len() as u32 - 1;
        let edge = PathEdge { edge, backward: u > v, first: 0, last };
        line.add(self.motion(access, on_foot), ms, points, Some(edge));
    }
}

/// The places found so far by a search, with the best time to each.
struct Found {
    max_ms: u32,
    best: Vec<u32>,
    places: Vec<u32>,
}

impl Found {
    fn new(places: &Places, max_ms: u32) -> Found {
        Found {
            max_ms,
            best: vec![u32::MAX; places.snaps.len()],
            places: Vec::new(),
        }
    }

    fn offer(&mut self, place: u32, ms: u32) {
        let known = &mut self.best[place as usize];
        if ms <= self.max_ms && ms < *known {
            if *known == u32::MAX {
                self.places.push(place);
            }
            *known = ms;
        }
    }

    fn finish(self) -> Vec<(u32, u32)> {
        let best = self.best;
        let places = self.places.into_iter();
        places.map(|place| (place, best[place as usize])).collect()
    }
}

/// End of the best path so far.
enum Last {
    /// From this start straight over, or along the edge that it shares with the
    /// end.
    Along(usize),
    /// From this state over the edge of the end, whose `a` (0) or `b` (1) it is.
    Edge(u32, usize),
}

/// The parts of a path while they are put together.
#[derive(Default)]
struct Line(Vec<Part>);

impl Line {
    /// `edge` is where in `points` a street is followed.
    fn add(&mut self, motion: Motion, ms: u32, points: Vec<[f64; 2]>, edge: Option<PathEdge>) {
        match self.0.last_mut() {
            // No time is no distance.
            Some(_) if ms == 0 => {}
            Some(last) if last.motion == motion || last.ms == 0 => {
                last.motion = motion;
                last.ms += ms;
                last.edges.extend(edge.map(|edge| edge.shifted(last.geometry.len() as u32)));
                last.geometry.extend(points);
            }
            _ => self.0.push(Part {
                motion,
                ms,
                distance_m: 0.0,
                geometry: points,
                edges: edge.into_iter().collect(),
            }),
        }
    }

    fn finish(mut self) -> Vec<Part> {
        for part in &mut self.0 {
            dedup(&mut part.geometry, &mut part.edges);
            part.distance_m = line_length_m(&part.geometry);
        }
        self.0
    }
}
