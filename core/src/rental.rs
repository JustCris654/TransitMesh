//! Journeys on shared vehicles: walk to one, ride it, walk on. All vehicles in
//! range are tried by one search.

use std::sync::Arc;

use tm_contract::Bbox;

use crate::access::Profile;
use crate::geo::union;
use crate::ride::{Anchor, Motion, Part, Paces, Places, Router, Travel, VertexSet};
use crate::street::{Snap, StreetGraph};

/// Vehicles or stations further from a street than this are left out.
const SNAP_RADIUS_M: f64 = 100.0;

/// Places where vehicles stand, linked to the streets for the walk to them and
/// for the ride.
#[derive(Debug, Clone)]
pub struct Spots {
    on_foot: Places,
    riding: Places,
}

impl Spots {
    /// Links `points` (`[lon, lat]`), which keep their indices. A point too far
    /// from the streets is never found.
    pub fn new(graph: &StreetGraph, profile: Profile, points: &[[f64; 2]]) -> Spots {
        let (on_foot, riding) = points
            .iter()
            .map(|&p| {
                let walk = graph.snap(p, SNAP_RADIUS_M)?;
                Some((walk, graph.snap_ride(p, profile, SNAP_RADIUS_M)?))
            })
            .map(Option::unzip)
            .unzip();
        Spots {
            on_foot: Places::new(graph, on_foot),
            riding: Places::new(graph, riding),
        }
    }

    /// Box around the spots that are linked to the streets, if any is.
    pub fn extent(&self) -> Option<Bbox> {
        let points = self.on_foot.snaps().map(|snap| snap.query);
        points.map(|[lon, lat]| [lon, lat, lon, lat]).reduce(union)
    }
}

/// Where a vehicle is given back. There is one per fleet, so its size does not matter.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Returns {
    /// Anywhere on a street that can be walked, but for these vertices.
    Anywhere { except: Arc<VertexSet> },
    /// At one of these stations.
    At(Spots),
}

/// Vehicles that can be taken in place of one another: same system, same
/// profile, same rules. Built when the data of the system changes, then read by
/// every request.
#[derive(Debug, Clone)]
pub struct Fleet {
    pub paces: Paces,
    /// The vehicles, or the stations that have one.
    pub pick_ups: Spots,
    /// Metres that each of `pick_ups` can still go, `u32::MAX` when unknown.
    pub ranges_m: Vec<u32>,
    pub returns: Returns,
    /// Vertices that no ride may pass.
    pub no_ride: Arc<VertexSet>,
}

/// Times of a rental journey, in milliseconds.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Longest journey, everything included.
    pub max_ms: u32,
    /// Longest walk to a vehicle or a station, and from a station. The walk
    /// from a vehicle left on the street is as long as it takes.
    pub max_walk_ms: u32,
    /// Time to unlock a vehicle and to give it back.
    pub pick_up_ms: u32,
    pub return_ms: u32,
    /// Vehicles that cannot go this far are left out.
    pub min_range_m: u32,
}

/// A journey on one vehicle.
#[derive(Debug, Clone, PartialEq)]
pub struct Trip {
    /// Index of the vehicle or station in `Fleet::pick_ups`.
    pub pick_up: u32,
    /// Index of the station in `Returns::At`.
    pub give_back: Option<u32>,
    /// Everything included.
    pub ms: u32,
    /// The walk to the vehicle, the ride (one part or more, with the stretches
    /// where it is pushed), then the walk from it. Walks of no length are left
    /// out.
    pub parts: Vec<Part>,
}

impl Trip {
    /// The walk before, the ride and the walk after.
    pub fn legs(&self) -> [&[Part]; 3] {
        let is_ride = |p: &Part| p.motion != Motion::Walk;
        let first = self.parts.iter().position(is_ride).unwrap_or(0);
        let last = self.parts.iter().rposition(is_ride).map_or(0, |i| i + 1);
        [
            &self.parts[..first],
            &self.parts[first..last],
            &self.parts[last..],
        ]
    }
}

pub static NOWHERE: VertexSet = VertexSet::EMPTY;

impl Fleet {
    fn router<'a>(&'a self, graph: &'a StreetGraph, travel: Travel) -> Router<'a> {
        Router {
            graph,
            paces: &self.paces,
            travel,
            no_ride: &self.no_ride,
            no_return: match &self.returns {
                Returns::Anywhere { except } => except,
                Returns::At(_) => &NOWHERE,
            },
        }
    }

    /// `spots` within the longest walk of `point`, with the walk and `extra_ms`.
    fn near(
        &self,
        graph: &StreetGraph,
        point: &Snap,
        spots: &Spots,
        limits: &Limits,
        extra_ms: u32,
    ) -> Vec<(u32, u32)> {
        let max_walk_ms = limits.max_walk_ms.min(limits.max_ms);
        let point = Anchor { snap: *point, ms: 0 };
        let mut near =
            self.router(graph, Travel::Walk)
                .reach(&[point], &spots.on_foot, max_walk_ms);
        for (_, ms) in &mut near {
            *ms += extra_ms;
        }
        near
    }

    /// The vehicles within the longest walk of `from`, with the time to have
    /// one.
    fn taken(&self, graph: &StreetGraph, from: &Snap, limits: &Limits) -> Vec<(u32, u32)> {
        let mut taken = self.near(graph, from, &self.pick_ups, limits, limits.pick_up_ms);
        taken.retain(|&(i, _)| self.ranges_m[i as usize] >= limits.min_range_m);
        taken
    }

    /// The places of `to`, snapped for walking, that can be reached from
    /// `from` with a vehicle, and the time of the fastest way to each.
    pub fn access(
        &self,
        graph: &StreetGraph,
        from: &Snap,
        to: &Places,
        limits: &Limits,
    ) -> Vec<(u32, u32)> {
        let taken = self.taken(graph, from, limits);
        let starts = anchors(&self.pick_ups.riding, &taken);
        let max_ms = limits.max_ms.saturating_sub(limits.return_ms);
        let mut reached = match &self.returns {
            Returns::Anywhere { .. } => {
                self.router(graph, Travel::RideThenWalk)
                    .reach(&starts, to, max_ms)
            }
            Returns::At(stations) => {
                let ridden =
                    self.router(graph, Travel::Ride)
                        .reach(&starts, &stations.riding, max_ms);
                let starts = anchors(&stations.on_foot, &ridden);
                self.router(graph, Travel::Walk)
                    .reach_on_foot(&starts, to, max_ms, limits.max_walk_ms)
            }
        };
        for (_, ms) in &mut reached {
            *ms += limits.return_ms;
        }
        reached
    }

    /// The places of `from`, snapped for walking, from which `to` can be
    /// reached with a vehicle, and the time of the fastest way from each.
    pub fn egress(
        &self,
        graph: &StreetGraph,
        from: &Places,
        to: &Snap,
        limits: &Limits,
    ) -> Vec<(u32, u32)> {
        let max_ms = limits.max_ms.saturating_sub(limits.pick_up_ms);
        let mut taken = match &self.returns {
            Returns::Anywhere { .. } => {
                let end = Anchor {
                    snap: *to,
                    ms: limits.return_ms,
                };
                self.router(graph, Travel::RideThenWalk).reach_back(
                    &[end],
                    &self.pick_ups.riding,
                    max_ms,
                )
            }
            Returns::At(stations) => {
                let given = self.near(graph, to, stations, limits, limits.return_ms);
                let ends = anchors(&stations.riding, &given);
                self.router(graph, Travel::Ride)
                    .reach_back(&ends, &self.pick_ups.riding, max_ms)
            }
        };
        taken.retain(|&(i, _)| self.ranges_m[i as usize] >= limits.min_range_m);
        for (_, ms) in &mut taken {
            *ms += limits.pick_up_ms;
        }
        let starts = anchors(&self.pick_ups.on_foot, &taken);
        self.router(graph, Travel::Walk)
            .reach_on_foot(&starts, from, limits.max_ms, limits.max_walk_ms)
    }

    /// The fastest journey between two places snapped for walking. It takes the
    /// time that [`Self::access`] and [`Self::egress`] give for the same places
    /// and limits.
    pub fn trip(
        &self,
        graph: &StreetGraph,
        from: &Snap,
        to: &Snap,
        limits: &Limits,
    ) -> Option<Trip> {
        let taken = self.taken(graph, from, limits);
        let starts = anchors(&self.pick_ups.riding, &taken);
        let given = match &self.returns {
            Returns::Anywhere { .. } => Vec::new(),
            Returns::At(stations) => self.near(graph, to, stations, limits, limits.return_ms),
        };
        let (travel, ends) = match &self.returns {
            Returns::Anywhere { .. } => (
                Travel::RideThenWalk,
                vec![Anchor {
                    snap: *to,
                    ms: limits.return_ms,
                }],
            ),
            Returns::At(stations) => (Travel::Ride, anchors(&stations.riding, &given)),
        };
        let ride = self
            .router(graph, travel)
            .path(&starts, &ends, limits.max_ms)?;
        let walk = |from: &Snap, to: &Snap| {
            let ends = [from, to].map(|snap| Anchor { snap: *snap, ms: 0 });
            let path = self
                .router(graph, Travel::Walk)
                .path(&ends[..1], &ends[1..], limits.max_ms);
            let mut parts = path.expect("the walk was found before").parts;
            parts.retain(|part| part.ms > 0);
            parts
        };
        let pick_up = taken[ride.from].0;
        let snap_of = |spots: &Spots, i: u32| *spots.on_foot.snap(i).expect("found by a search");
        let mut parts = walk(from, &snap_of(&self.pick_ups, pick_up));
        parts.extend(ride.parts);
        let give_back = match &self.returns {
            Returns::Anywhere { .. } => None,
            Returns::At(stations) => {
                let station = given[ride.to].0;
                parts.extend(walk(&snap_of(stations, station), to));
                Some(station)
            }
        };
        Some(Trip {
            pick_up,
            give_back,
            ms: ride.ms,
            parts,
        })
    }
}

/// The places found by a search as the ends of another one.
fn anchors(places: &Places, found: &[(u32, u32)]) -> Vec<Anchor> {
    found
        .iter()
        .map(|&(place, ms)| Anchor {
            snap: *places.snap(place).expect("both snaps of a spot exist"),
            ms,
        })
        .collect()
}
