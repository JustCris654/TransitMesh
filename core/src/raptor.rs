//! RAPTOR over transit data fetched on demand from the graph
//! (`docs/contracts.md` 2.6 and 4).
//!
//! The search is synchronous and driven round by round by the caller, so the
//! one `POST /v1/patterns-by-stops` per round happens outside of it:
//!
//! ```text
//! let mut search = Search::new(...);
//! while let Some(stops) = search.next_round() {
//!     // fetch the patterns of `store.unfetched(&stops)` into `store` (or not)
//!     search.scan_round(&store);
//! }
//! ```
//!
//! Times are graph service times (seconds on the reference date's service
//! clock). A stop is "reached" in round `k` with at most `k` trips; walking
//! transfers (precomputed by the core, at most one between two trips) are
//! relaxed after each round's route scan.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use tm_contract::graph::{
    ArchivedPattern, PatternsByStopsRequest, PatternsByStopsResponse, Route,
    MAX_STOP_IDS_PER_REQUEST,
};
use tm_contract::wire::{decode, ValidatedArchive};
use tm_contract::ServiceTime;

use crate::stops::{GraphIdx, LinkedStops, StopIdx, StopWalk};

/// Pattern stop position whose `stop_id` the core does not know (never boarded).
const UNKNOWN_STOP: StopIdx = StopIdx::MAX;
const INF: ServiceTime = ServiceTime::MAX;

/// Search tunables (`docs/contracts.md` 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RaptorParams {
    /// Rounds = max trips per journey = max transfers + 1.
    pub max_rounds: usize,
    /// Time to change vehicles, on top of the walk between the two stops.
    pub min_transfer_s: ServiceTime,
}

/// A pattern held by a [`PatternStore`], read in place from the graph's
/// answer. Trips are sorted by departure and named by their position; times
/// are on the store's (plan) clock.
#[derive(Clone, Copy)]
pub struct StoredPattern<'a> {
    /// Graph the pattern came from; the route and trip ids are only unique
    /// within it.
    pub graph: GraphIdx,
    /// Same length and order as the graph's `stop_ids`; [`StopIdx::MAX`]
    /// for ids the core does not know.
    pub stops: &'a [StopIdx],
    archived: &'a ArchivedPattern,
    offset: ServiceTime,
}

impl<'a> StoredPattern<'a> {
    pub fn route_id(&self) -> &'a str {
        &self.archived.route_id
    }

    pub fn trip_id(&self, trip: usize) -> &'a str {
        &self.archived.trips[trip].trip_id
    }

    pub fn headsign(&self, trip: usize) -> Option<&'a str> {
        self.archived.trips[trip].headsign.as_deref()
    }

    /// Whether no trip can be boarded at stop position `pos`.
    #[inline]
    pub fn no_pickup(&self, pos: usize) -> bool {
        self.archived.no_pickup.iter().any(|&p| p == pos as u32)
    }

    /// Whether no trip can be left at stop position `pos`.
    #[inline]
    pub fn no_drop_off(&self, pos: usize) -> bool {
        self.archived.no_drop_off.iter().any(|&p| p == pos as u32)
    }

    #[inline]
    pub fn trip_count(&self) -> usize {
        self.archived.trips.len()
    }

    /// Arrival of `trip` at stop position `pos`.
    #[inline]
    pub fn arrival(&self, trip: usize, pos: usize) -> ServiceTime {
        self.archived.trips[trip].arrivals[pos].to_native() + self.offset
    }

    /// Departure of `trip` from stop position `pos`.
    #[inline]
    pub fn departure(&self, trip: usize, pos: usize) -> ServiceTime {
        self.archived.trips[trip].departures[pos].to_native() + self.offset
    }

    /// The first trip that leaves stop position `pos` at `time` or later.
    #[inline]
    pub fn first_trip_from(&self, pos: usize, time: ServiceTime) -> Option<usize> {
        let time = time - self.offset;
        let trips = &self.archived.trips;
        let first = trips.partition_point(|t| t.departures[pos].to_native() < time);
        (first < self.trip_count()).then_some(first)
    }
}

/// Where a [`StoredPattern`] is.
#[derive(Debug)]
struct PatternSlot {
    graph: GraphIdx,
    /// Position in [`PatternStore::batches`].
    batch: u32,
    /// Position in the batch's `patterns`.
    index: u32,
    stops: Vec<StopIdx>,
}

/// Patterns fetched so far for one search (one reference date and window),
/// from every graph of the plan. Selection is per pattern, so whatever a
/// round fetched is complete for every later round (contract 2.6).
#[derive(Debug)]
pub struct PatternStore {
    pub date: NaiveDate,
    pub from_time: ServiceTime,
    pub to_time: ServiceTime,
    /// The graphs' answers, as they arrived.
    batches: Vec<ValidatedArchive<PatternsByStopsResponse>>,
    patterns: Vec<PatternSlot>,
    /// `(pattern, position)` for every visit of a pattern to a stop.
    by_stop: Vec<Vec<(u32, u32)>>,
    /// Stops whose patterns have all been fetched (or will never be).
    fetched: Vec<bool>,
    /// Pattern ids held, per graph.
    known: Vec<HashSet<String>>,
    /// Per graph: seconds added to its times to put them on the plan
    /// clock (non-zero only for a graph in another timezone).
    offsets: Vec<ServiceTime>,
    /// Graphs taking part in the search.
    active: Vec<bool>,
}

impl PatternStore {
    /// An empty store over every stop of `linked`, all graphs active.
    pub fn new(
        linked: &LinkedStops,
        date: NaiveDate,
        from_time: ServiceTime,
        to_time: ServiceTime,
    ) -> PatternStore {
        let (stop_count, graphs) = (linked.stops.len(), linked.graph_count().max(1));
        PatternStore {
            date,
            from_time,
            to_time,
            batches: Vec::new(),
            patterns: Vec::new(),
            by_stop: vec![Vec::new(); stop_count],
            fetched: vec![false; stop_count],
            known: vec![HashSet::new(); graphs],
            offsets: vec![0; graphs],
            active: vec![true; graphs],
        }
    }

    /// Leaves graph `g` out: its stops are never requested again.
    pub fn deactivate(&mut self, g: GraphIdx) {
        self.active[g as usize] = false;
    }

    pub fn is_active(&self, g: GraphIdx) -> bool {
        self.active[g as usize]
    }

    /// Plan clock = graph clock + `offset` for graph `g`.
    pub fn set_offset(&mut self, g: GraphIdx, offset: ServiceTime) {
        self.offsets[g as usize] = offset;
    }

    /// The stops of `stops` of active graphs whose patterns are not fetched
    /// yet, sorted (so grouped by graph).
    pub fn unfetched(&self, linked: &LinkedStops, stops: &[StopIdx]) -> Vec<StopIdx> {
        let mut out: Vec<StopIdx> = stops
            .iter()
            .copied()
            .filter(|&s| !self.fetched[s as usize] && self.active[linked.graph(s) as usize])
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// `stops` (from [`PatternStore::unfetched`]) split by graph, at most
    /// [`MAX_STOP_IDS_PER_REQUEST`] per part: one request per graph and
    /// round, unless a graph has more marked stops than that.
    pub fn partition(linked: &LinkedStops, stops: &[StopIdx]) -> Vec<(GraphIdx, Vec<StopIdx>)> {
        let mut out: Vec<(GraphIdx, Vec<StopIdx>)> = Vec::new();
        for &s in stops {
            let g = linked.graph(s);
            match out.last_mut() {
                Some((last, part)) if *last == g && part.len() < MAX_STOP_IDS_PER_REQUEST => {
                    part.push(s)
                }
                _ => out.push((g, vec![s])),
            }
        }
        out
    }

    /// The round request to graph `g` for its `stops`: the search window on
    /// the graph's clock, and every pattern of `g` already held as
    /// `exclude_pattern_ids`.
    pub fn request(
        &self,
        linked: &LinkedStops,
        g: GraphIdx,
        stops: &[StopIdx],
    ) -> PatternsByStopsRequest {
        let mut exclude: Vec<String> = self.known[g as usize].iter().cloned().collect();
        exclude.sort_unstable();
        let offset = self.offsets[g as usize];
        PatternsByStopsRequest {
            stop_ids: stops
                .iter()
                .map(|&s| linked.stop(s).stop_id.clone())
                .collect(),
            date: self.date,
            from_time: self.from_time - offset,
            to_time: self.to_time - offset,
            exclude_pattern_ids: exclude,
        }
    }

    /// Marks `stops` as done without patterns (their graph failed).
    pub fn mark_fetched(&mut self, stops: &[StopIdx]) {
        for &s in stops {
            self.fetched[s as usize] = true;
        }
    }

    /// Adds graph `g`'s round response for `requested` stops. Refuses it,
    /// adding nothing, when its trips are not as the contract (2.6) says.
    pub fn add(
        &mut self,
        linked: &LinkedStops,
        g: GraphIdx,
        requested: &[StopIdx],
        response: ValidatedArchive<PatternsByStopsResponse>,
    ) -> Result<(), String> {
        for pattern in response.patterns.iter() {
            check_trips(pattern)?;
        }
        self.mark_fetched(requested);
        for (index, pattern) in response.patterns.iter().enumerate() {
            if !self.known[g as usize].insert(pattern.pattern_id.to_string()) {
                continue;
            }
            let p = self.patterns.len() as u32;
            let stops: Vec<StopIdx> = pattern
                .stop_ids
                .iter()
                .map(|id| linked.idx(g, id).unwrap_or(UNKNOWN_STOP))
                .collect();
            for (pos, &s) in stops.iter().enumerate() {
                if s != UNKNOWN_STOP {
                    self.by_stop[s as usize].push((p, pos as u32));
                }
            }
            self.patterns.push(PatternSlot {
                graph: g,
                batch: self.batches.len() as u32,
                index: index as u32,
                stops,
            });
        }
        self.batches.push(response);
        Ok(())
    }

    #[inline]
    pub fn pattern(&self, p: u32) -> StoredPattern<'_> {
        let slot = &self.patterns[p as usize];
        StoredPattern {
            graph: slot.graph,
            stops: &slot.stops,
            archived: &self.batches[slot.batch as usize].patterns[slot.index as usize],
            offset: self.offsets[slot.graph as usize],
        }
    }

    /// The route of pattern `p`, which came in the same answer.
    pub fn route(&self, p: u32) -> Option<Route> {
        let batch = &self.batches[self.patterns[p as usize].batch as usize];
        let id = self.pattern(p).route_id();
        let route = batch.routes.iter().find(|r| r.route_id == *id)?;
        decode(route).ok()
    }

    pub fn pattern_count(&self) -> usize {
        self.patterns.len()
    }
}

/// The search indexes trips by stop position and looks them up by departure,
/// so every trip needs a time per stop and the trips their order.
fn check_trips(pattern: &ArchivedPattern) -> Result<(), String> {
    let stops = pattern.stop_ids.len();
    let complete = stops > 0
        && pattern
            .trips
            .iter()
            .all(|t| t.arrivals.len() == stops && t.departures.len() == stops);
    let sorted = || {
        pattern.trips.windows(2).all(|w| {
            let key = |i: usize| (w[i].departures[0].to_native(), w[i].trip_id.as_str());
            key(0) <= key(1)
        })
    };
    if complete && sorted() {
        Ok(())
    } else {
        Err(format!("bad trips in pattern {}", pattern.pattern_id))
    }
}

/// How a stop was reached in a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    Ride,
    Walk,
}

#[derive(Debug, Clone, Copy)]
struct RideLabel {
    arrival: ServiceTime,
    pattern: u32,
    trip: u32,
    board_pos: u32,
    alight_pos: u32,
    /// The label boarded from: `(round, how)` at the boarding stop.
    boarded_from: (u8, Via),
}

#[derive(Debug, Clone, Copy)]
struct WalkLabel {
    arrival: ServiceTime,
    /// `None`: access walk from the origin (round 0); else a transfer from
    /// a stop reached by a ride in the same round.
    from: Option<StopIdx>,
    duration_s: u32,
    distance_m: f64,
}

/// Earliest time a stop can be left with the trips of earlier rounds.
#[derive(Debug, Clone, Copy)]
struct Ready {
    time: ServiceTime,
    round: u8,
    via: Via,
}

/// One leg of a [`Journey`].
#[derive(Debug, Clone, PartialEq)]
pub enum JourneyLeg {
    Access {
        to: StopIdx,
        duration_s: u32,
        distance_m: f64,
    },
    Ride {
        pattern: u32,
        trip: u32,
        board_pos: u32,
        alight_pos: u32,
    },
    Transfer {
        from: StopIdx,
        to: StopIdx,
        duration_s: u32,
        distance_m: f64,
    },
    Egress {
        from: StopIdx,
        duration_s: u32,
        distance_m: f64,
    },
}

/// A transit journey from the origin to the destination.
#[derive(Debug, Clone, PartialEq)]
pub struct Journey {
    /// Origin departure: the first boarding minus the access walk, so the
    /// traveller does not wait at the first stop.
    pub departure: ServiceTime,
    pub arrival: ServiceTime,
    pub legs: Vec<JourneyLeg>,
}

impl Journey {
    pub fn rides(&self) -> usize {
        self.legs
            .iter()
            .filter(|l| matches!(l, JourneyLeg::Ride { .. }))
            .count()
    }

    pub fn transfers(&self) -> usize {
        self.rides().saturating_sub(1)
    }

    pub fn walk_distance_m(&self) -> f64 {
        self.legs
            .iter()
            .map(|l| match l {
                JourneyLeg::Access { distance_m, .. }
                | JourneyLeg::Transfer { distance_m, .. }
                | JourneyLeg::Egress { distance_m, .. } => *distance_m,
                JourneyLeg::Ride { .. } => 0.0,
            })
            .sum()
    }

    /// Graphs ridden, in order of first use.
    pub fn graphs(&self, store: &PatternStore) -> Vec<GraphIdx> {
        let mut out = Vec::new();
        for l in &self.legs {
            if let JourneyLeg::Ride { pattern, .. } = *l {
                let g = store.pattern(pattern).graph;
                if !out.contains(&g) {
                    out.push(g);
                }
            }
        }
        out
    }

    /// Identity for de-duplication: the trips ridden. The same trips
    /// boarded at another stop do not make a different option.
    pub fn key(&self, store: &PatternStore) -> Vec<String> {
        self.legs
            .iter()
            .filter_map(|l| match *l {
                JourneyLeg::Ride { pattern, trip, .. } => {
                    let p = store.pattern(pattern);
                    Some(format!("{}/{}", p.graph, p.trip_id(trip as usize)))
                }
                _ => None,
            })
            .collect()
    }
}

/// One RAPTOR search from a departure time.
#[derive(Debug)]
pub struct Search<'a> {
    linked: &'a LinkedStops,
    params: RaptorParams,
    /// Egress walk per stop (`None`: destination not reachable on foot).
    egress: Vec<Option<StopWalk>>,
    rides: Vec<Vec<Option<RideLabel>>>,
    walks: Vec<Vec<Option<WalkLabel>>>,
    /// Best arrival by a ride over all rounds so far: prunes rides.
    best_ride: Vec<ServiceTime>,
    /// Best arrival by any means (access, ride, transfer): prunes walks.
    best: Vec<ServiceTime>,
    ready: Vec<Option<Ready>>,
    marked: Vec<StopIdx>,
    round: usize,
    /// Best destination arrival so far (target pruning).
    target_best: ServiceTime,
    /// `(round, egress stop)` of each round that improved the destination.
    results: Vec<(usize, StopIdx)>,
}

impl<'a> Search<'a> {
    /// Round 0: the access walks from the origin, leaving at `departure`.
    pub fn new(
        linked: &'a LinkedStops,
        params: RaptorParams,
        departure: ServiceTime,
        access: &[StopWalk],
        egress: &[StopWalk],
    ) -> Search<'a> {
        let n = linked.stops.len();
        let mut egress_by_stop = vec![None; n];
        for w in egress {
            egress_by_stop[w.stop as usize] = Some(*w);
        }
        let mut search = Search {
            linked,
            params,
            egress: egress_by_stop,
            rides: vec![vec![None; n]],
            walks: vec![vec![None; n]],
            best_ride: vec![INF; n],
            best: vec![INF; n],
            ready: vec![None; n],
            marked: Vec::new(),
            round: 0,
            target_best: INF,
            results: Vec::new(),
        };
        // Walk arrivals (access here, transfers later) never prune rides:
        // the destination is only reached by an egress walk after a ride, so
        // walking to a stop near the destination must not hide the rides to
        // it. (The walk-only journey is offered separately as the direct walk.)
        for w in access {
            let arrival = departure + w.duration_s as ServiceTime;
            let s = w.stop as usize;
            if arrival < search.best[s] {
                search.best[s] = arrival;
                search.walks[0][s] = Some(WalkLabel {
                    arrival,
                    from: None,
                    duration_s: w.duration_s,
                    distance_m: w.distance_m,
                });
                search.ready[s] = Some(Ready {
                    time: arrival,
                    round: 0,
                    via: Via::Walk,
                });
                search.marked.push(w.stop);
            }
        }
        search
    }

    /// The stops marked by the last round, whose patterns the next round
    /// scans; `None` when the search is over.
    pub fn next_round(&self) -> Option<Vec<StopIdx>> {
        if self.marked.is_empty() || self.round >= self.params.max_rounds {
            return None;
        }
        Some(self.marked.clone())
    }

    /// Rounds scanned so far.
    pub fn rounds(&self) -> usize {
        self.round
    }

    /// Scans every pattern in `store` through a marked stop, then relaxes
    /// walking transfers from the stops improved by a ride.
    pub fn scan_round(&mut self, store: &PatternStore) {
        let k = self.round + 1;
        let n = self.linked.stops.len();
        // Pattern -> earliest position of a marked stop.
        let mut queue: BTreeMap<u32, u32> = BTreeMap::new();
        for &s in &self.marked {
            for &(p, pos) in &store.by_stop[s as usize] {
                queue
                    .entry(p)
                    .and_modify(|e| *e = (*e).min(pos))
                    .or_insert(pos);
            }
        }
        let mut rides: Vec<Option<RideLabel>> = vec![None; n];
        let mut in_ride_marked = vec![false; n];
        let mut ride_marked: Vec<StopIdx> = Vec::new();

        for (&p, &start) in &queue {
            let pattern = store.pattern(p);
            // (trip, boarding position, boarded from)
            let mut current: Option<(usize, usize, (u8, Via))> = None;
            for pos in start as usize..pattern.stops.len() {
                let s = pattern.stops[pos];
                if s == UNKNOWN_STOP {
                    continue;
                }
                let su = s as usize;
                if let Some((trip, board_pos, from)) = current.filter(|_| !pattern.no_drop_off(pos)) {
                    let arrival = pattern.arrival(trip, pos);
                    if arrival < self.best_ride[su] && arrival < self.target_best {
                        self.best_ride[su] = arrival;
                        self.best[su] = self.best[su].min(arrival);
                        rides[su] = Some(RideLabel {
                            arrival,
                            pattern: p,
                            trip: trip as u32,
                            board_pos: board_pos as u32,
                            alight_pos: pos as u32,
                            boarded_from: from,
                        });
                        if !in_ride_marked[su] {
                            in_ride_marked[su] = true;
                            ride_marked.push(s);
                        }
                    }
                }
                let Some(ready) = self.ready[su] else {
                    continue;
                };
                if pattern.no_pickup(pos) {
                    continue;
                }
                let can_board =
                    current.is_none_or(|(trip, _, _)| ready.time <= pattern.departure(trip, pos));
                if !can_board {
                    continue;
                }
                let Some(first) = pattern.first_trip_from(pos, ready.time) else {
                    continue;
                };
                let better = current.is_none_or(|(trip, _, _)| {
                    pattern.departure(first, pos) < pattern.departure(trip, pos)
                });
                if better {
                    current = Some((first, pos, (ready.round, ready.via)));
                }
            }
        }

        // Walking transfers from the stops improved by a ride this round.
        let mut walks: Vec<Option<WalkLabel>> = vec![None; n];
        let mut walk_marked: Vec<StopIdx> = Vec::new();
        for &s in &ride_marked {
            let Some(ride) = rides[s as usize] else {
                continue;
            };
            for w in &self.linked.transfers[s as usize] {
                let arrival = ride.arrival + w.duration_s as ServiceTime;
                let t = w.stop as usize;
                if arrival < self.best[t] && arrival < self.target_best {
                    self.best[t] = arrival;
                    walks[t] = Some(WalkLabel {
                        arrival,
                        from: Some(s),
                        duration_s: w.duration_s,
                        distance_m: w.distance_m,
                    });
                    walk_marked.push(w.stop);
                }
            }
        }

        // Destination: egress walks from stops reached by a ride.
        let mut round_best: Option<(ServiceTime, StopIdx)> = None;
        for &s in &ride_marked {
            let (Some(ride), Some(egress)) = (rides[s as usize], self.egress[s as usize]) else {
                continue;
            };
            let arrival = ride.arrival + egress.duration_s as ServiceTime;
            if arrival < self.target_best && round_best.is_none_or(|(b, _)| arrival < b) {
                round_best = Some((arrival, s));
            }
        }
        if let Some((arrival, s)) = round_best {
            self.target_best = arrival;
            self.results.push((k, s));
        }

        // The next round scans the stops whose boarding time improved.
        let mut marked = Vec::with_capacity(ride_marked.len() + walk_marked.len());
        let mut queued = vec![false; n];
        for &s in &ride_marked {
            if let Some(ride) = rides[s as usize] {
                let ready = ride.arrival + self.params.min_transfer_s;
                if self.offer_ready(s, ready, k, Via::Ride) && !queued[s as usize] {
                    queued[s as usize] = true;
                    marked.push(s);
                }
            }
        }
        for &s in &walk_marked {
            if let Some(walk) = walks[s as usize] {
                let ready = walk.arrival + self.params.min_transfer_s;
                if self.offer_ready(s, ready, k, Via::Walk) && !queued[s as usize] {
                    queued[s as usize] = true;
                    marked.push(s);
                }
            }
        }
        self.rides.push(rides);
        self.walks.push(walks);
        self.marked = marked;
        self.round = k;
    }

    /// Records a boarding time at `s`; `true` if it is the best so far.
    fn offer_ready(&mut self, s: StopIdx, time: ServiceTime, round: usize, via: Via) -> bool {
        let slot = &mut self.ready[s as usize];
        if slot.is_some_and(|r| r.time <= time) {
            return false;
        }
        *slot = Some(Ready {
            time,
            round: round as u8,
            via,
        });
        true
    }

    /// The Pareto set over (arrival, rides): one journey per round that
    /// improved the destination arrival, fewest rides first.
    pub fn journeys(&self, store: &PatternStore) -> Vec<Journey> {
        self.results
            .iter()
            .filter_map(|&(k, s)| self.reconstruct(store, k, s))
            .collect()
    }

    fn reconstruct(&self, store: &PatternStore, round: usize, egress: StopIdx) -> Option<Journey> {
        let egress_walk = self.egress[egress as usize]?;
        let mut legs = vec![JourneyLeg::Egress {
            from: egress,
            duration_s: egress_walk.duration_s,
            distance_m: egress_walk.distance_m,
        }];
        let arrival =
            self.rides[round][egress as usize]?.arrival + egress_walk.duration_s as ServiceTime;
        let (mut k, mut s, mut via) = (round, egress, Via::Ride);
        let mut first_board: Option<ServiceTime> = None;
        // At most two labels per round plus the access walk.
        for _ in 0..=(2 * round + 1) {
            match via {
                Via::Ride => {
                    let ride = self.rides[k][s as usize]?;
                    let pattern = store.pattern(ride.pattern);
                    legs.push(JourneyLeg::Ride {
                        pattern: ride.pattern,
                        trip: ride.trip,
                        board_pos: ride.board_pos,
                        alight_pos: ride.alight_pos,
                    });
                    first_board =
                        Some(pattern.departure(ride.trip as usize, ride.board_pos as usize));
                    s = pattern.stops[ride.board_pos as usize];
                    (k, via) = (ride.boarded_from.0 as usize, ride.boarded_from.1);
                }
                Via::Walk => {
                    let walk = self.walks[k][s as usize]?;
                    match walk.from {
                        None => {
                            legs.push(JourneyLeg::Access {
                                to: s,
                                duration_s: walk.duration_s,
                                distance_m: walk.distance_m,
                            });
                            legs.reverse();
                            let departure = first_board? - walk.duration_s as ServiceTime;
                            return Some(Journey {
                                departure,
                                arrival,
                                legs,
                            });
                        }
                        Some(from) => {
                            legs.push(JourneyLeg::Transfer {
                                from,
                                to: s,
                                duration_s: walk.duration_s,
                                distance_m: walk.distance_m,
                            });
                            (s, via) = (from, Via::Ride);
                        }
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stops::LinkParams;
    use tm_contract::graph::{Pattern, PatternTrip, Stop};

    fn stop(id: &str, lat: f64) -> Stop {
        Stop {
            stop_id: id.into(),
            name: id.into(),
            lat,
            lon: 12.24,
            code: None,
            parent_station: None,
        }
    }

    fn trip(id: &str, times: &[ServiceTime]) -> PatternTrip {
        PatternTrip {
            trip_id: id.into(),
            service_date: "2026-11-30".parse().unwrap(),
            headsign: None,
            arrivals: times.to_vec(),
            departures: times.to_vec(),
        }
    }

    fn pattern(id: &str, stops: &[&str], trips: Vec<PatternTrip>) -> Pattern {
        Pattern {
            pattern_id: id.into(),
            route_id: id.split(':').next().unwrap().into(),
            direction_id: Some(0),
            stop_ids: stops.iter().map(|s| s.to_string()).collect(),
            no_pickup: vec![],
            no_drop_off: vec![],
            trips,
        }
    }

    /// Stops A..E far from the fixture streets (unlinked); transfers set by hand.
    fn linked() -> LinkedStops {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/grid.osm.pbf");
        let graph = crate::planner::load_street_graph(fixture.as_ref()).unwrap();
        let stops = ["A", "B", "C", "D", "E"]
            .iter()
            .enumerate()
            .map(|(i, id)| stop(id, 45.0 + i as f64 * 0.01))
            .collect();
        let mut linked = LinkedStops::link(
            &graph,
            stops,
            LinkParams {
                stop_snap_radius_m: 500.0,
                max_transfer_m: 500.0,
                max_cross_transfer_m: 600.0,
                walk_speed_mps: 1.3,
            },
        );
        // C -> D: 100 s walk.
        linked.transfers[2] = vec![StopWalk {
            stop: 3,
            distance_m: 130.0,
            duration_s: 100,
        }];
        linked
    }

    fn walk(stop: StopIdx, duration_s: u32) -> StopWalk {
        StopWalk {
            stop,
            distance_m: duration_s as f64 * 1.3,
            duration_s,
        }
    }

    fn store(linked: &LinkedStops, patterns: Vec<Pattern>) -> PatternStore {
        let mut store = PatternStore::new(linked, "2026-11-30".parse().unwrap(), 0, 99_999);
        let all: Vec<StopIdx> = (0..linked.stops.len() as StopIdx).collect();
        store.add(linked, 0, &all, response(patterns)).unwrap();
        store
    }

    fn run(
        linked: &LinkedStops,
        store: &PatternStore,
        dep: ServiceTime,
        a: &[StopWalk],
        e: &[StopWalk],
    ) -> Vec<Journey> {
        let params = RaptorParams {
            max_rounds: 5,
            min_transfer_s: 60,
        };
        let mut search = Search::new(linked, params, dep, a, e);
        while search.next_round().is_some() {
            search.scan_round(store);
        }
        search.journeys(store)
    }

    #[test]
    fn pareto_over_arrival_and_rides() {
        let linked = linked();
        // Slow direct line A -> E; fast A -> C, walk C -> D, fast D -> E.
        let store = store(
            &linked,
            vec![
                pattern(
                    "SLOW:0",
                    &["A", "B", "E"],
                    vec![trip("s1", &[1000, 2000, 5000])],
                ),
                pattern(
                    "FAST:0",
                    &["A", "C"],
                    vec![trip("f1", &[1000, 1300]), trip("f2", &[1600, 1900])],
                ),
                pattern(
                    "LINK:0",
                    &["D", "E"],
                    vec![trip("l1", &[1350, 1500]), trip("l2", &[1500, 1700])],
                ),
            ],
        );
        let journeys = run(&linked, &store, 900, &[walk(0, 50)], &[walk(4, 20)]);
        assert_eq!(journeys.len(), 2, "{journeys:#?}");
        let direct = &journeys[0];
        assert_eq!(
            (direct.rides(), direct.arrival, direct.departure),
            (1, 5020, 950)
        );
        let fast = &journeys[1];
        assert_eq!(fast.rides(), 2);
        // f1 reaches C at 1300, walk 100 s -> D at 1400, 60 s to change: take l2.
        assert_eq!(fast.arrival, 1720);
        assert!(matches!(
            fast.legs[2],
            JourneyLeg::Transfer { from: 2, to: 3, .. }
        ));
        assert!(matches!(fast.legs[3], JourneyLeg::Ride { trip: 1, .. }));
    }

    #[test]
    fn same_stop_transfer_needs_min_transfer_time() {
        let linked = linked();
        let store = store(
            &linked,
            vec![
                pattern("X:0", &["A", "B"], vec![trip("x1", &[1000, 1200])]),
                // Leaves B 30 s after x1 arrives (too tight), next one 5 min later.
                pattern(
                    "Y:0",
                    &["B", "E"],
                    vec![trip("y1", &[1230, 1500]), trip("y2", &[1500, 1800])],
                ),
            ],
        );
        let journeys = run(&linked, &store, 900, &[walk(0, 10)], &[walk(4, 0)]);
        assert_eq!(journeys.len(), 1);
        assert_eq!(journeys[0].arrival, 1800);
        assert_eq!(journeys[0].legs.len(), 4, "access, x1, y2, egress");
    }

    #[test]
    fn walks_do_not_hide_rides_to_egress_stops() {
        let linked = linked();
        // A (access) -> C by X, then walk C -> D (100 s) arrives at D at
        // 1300; the later ride Y reaching D at 1400 is still the only way
        // to the destination (egress follows a ride).
        let store = store(
            &linked,
            vec![
                pattern("X:0", &["A", "C"], vec![trip("x1", &[1000, 1200])]),
                pattern(
                    "Y:0",
                    &["A", "B", "D"],
                    vec![trip("y1", &[1000, 1100, 1400])],
                ),
            ],
        );
        let journeys = run(&linked, &store, 900, &[walk(0, 10)], &[walk(3, 30)]);
        assert_eq!(journeys.len(), 1, "{journeys:#?}");
        assert_eq!((journeys[0].rides(), journeys[0].arrival), (1, 1430));
        // Same with an access walk straight to the egress stop.
        let journeys = run(
            &linked,
            &store,
            900,
            &[walk(0, 10), walk(3, 5)],
            &[walk(3, 30)],
        );
        assert_eq!(journeys.len(), 1);
    }

    #[test]
    fn nothing_reachable_in_time() {
        let linked = linked();
        let store = store(
            &linked,
            vec![pattern("X:0", &["A", "E"], vec![trip("x1", &[1000, 1200])])],
        );
        assert!(run(&linked, &store, 1001, &[walk(0, 0)], &[walk(4, 0)]).is_empty());
        assert_eq!(
            run(&linked, &store, 1000, &[walk(0, 0)], &[walk(4, 0)]).len(),
            1
        );
    }

    /// Two graphs with the same stop and pattern ids: graph 0 `A -> B`,
    /// graph 1 `A -> B` elsewhere; a hand-set interchange walk from graph
    /// 0's `B` to graph 1's `A`.
    fn two_graphs() -> LinkedStops {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/grid.osm.pbf");
        let graph = crate::planner::load_street_graph(fixture.as_ref()).unwrap();
        let mut linked = LinkedStops::link_graphs(
            &graph,
            vec![
                vec![stop("A", 45.0), stop("B", 45.01)],
                vec![stop("A", 45.02), stop("B", 45.03)],
            ],
            LinkParams {
                stop_snap_radius_m: 500.0,
                max_transfer_m: 500.0,
                max_cross_transfer_m: 600.0,
                walk_speed_mps: 1.3,
            },
        );
        linked.transfers[1] = vec![StopWalk {
            stop: 2,
            distance_m: 130.0,
            duration_s: 100,
        }];
        linked
    }

    fn response(patterns: Vec<Pattern>) -> ValidatedArchive<PatternsByStopsResponse> {
        ValidatedArchive::from_value(&PatternsByStopsResponse {
            date: "2026-11-30".parse().unwrap(),
            feed_version: "test".into(),
            patterns,
            routes: vec![],
            unknown_stop_ids: vec![],
        })
        .unwrap()
    }

    #[test]
    fn rounds_cross_graphs_with_namespaced_ids() {
        let linked = two_graphs();
        assert_eq!((linked.idx(0, "A"), linked.idx(1, "A")), (Some(0), Some(2)));
        assert_eq!(linked.graph(3), 1);
        let mut store = PatternStore::new(&linked, "2026-11-30".parse().unwrap(), 900, 9_000);
        let params = RaptorParams {
            max_rounds: 5,
            min_transfer_s: 60,
        };
        let mut search = Search::new(&linked, params, 900, &[walk(0, 10)], &[walk(3, 20)]);
        let mut calls: Vec<Vec<GraphIdx>> = Vec::new();
        while let Some(marked) = search.next_round() {
            let needed = store.unfetched(&linked, &marked);
            let parts = PatternStore::partition(&linked, &needed);
            calls.push(parts.iter().map(|(g, _)| *g).collect());
            for (g, stops) in parts {
                let request = store.request(&linked, g, &stops);
                // Local ids only, and only this graph's patterns excluded.
                assert!(request.stop_ids.iter().all(|id| id == "A" || id == "B"));
                let own = store.patterns.iter().filter(|p| p.graph == g).count();
                assert_eq!(request.exclude_pattern_ids.len(), own);
                let trips = if g == 0 {
                    vec![trip("g0", &[1000, 1200])]
                } else {
                    vec![trip("g1-early", &[1250, 1400]), trip("g1", &[1400, 1600])]
                };
                let answer = response(vec![pattern("L:0", &["A", "B"], trips)]);
                store.add(&linked, g, &stops, answer).unwrap();
            }
            search.scan_round(&store);
        }
        // Round 1 asks graph 0 only; round 2 has new stops in both graphs
        // (graph 0's B by ride, graph 1's A by the interchange walk): one
        // call per graph, sent together.
        assert_eq!(calls[0], [0]);
        assert_eq!(calls[1], [0, 1]);
        assert!(calls.iter().all(|c| c.len() <= 2));
        assert_eq!(store.pattern_count(), 2, "same pattern id, two graphs");
        let journeys = search.journeys(&store);
        let j = journeys.last().unwrap();
        assert_eq!(j.graphs(&store), [0, 1]);
        // B (graph 0) at 1200 + 100 s walk + 60 s -> A (graph 1) at 1360:
        // g1-early (1250) is missed, g1 (1400) is taken.
        assert_eq!(j.arrival, 1620);
        assert_eq!(j.key(&store), ["0/g0", "1/g1"]);
    }

    #[test]
    fn partition_splits_by_graph_and_offsets_shift_times() {
        let linked = two_graphs();
        let parts = PatternStore::partition(&linked, &[0, 1, 2, 3]);
        assert_eq!(parts, [(0, vec![0, 1]), (1, vec![2, 3])]);
        let mut store = PatternStore::new(&linked, "2026-11-30".parse().unwrap(), 900, 9_000);
        store.set_offset(1, 3600);
        let request = store.request(&linked, 1, &[2]);
        assert_eq!(
            (request.from_time, request.to_time),
            (900 - 3600, 9_000 - 3600)
        );
        let trips = vec![trip("t", &[0, 100]), trip("u", &[60, 160])];
        let answer = response(vec![pattern("L:0", &["A", "B"], trips)]);
        store.add(&linked, 1, &[2], answer).unwrap();
        let p = store.pattern(0);
        assert_eq!((p.departure(0, 0), p.arrival(0, 1)), (3600, 3700));
        assert_eq!(p.first_trip_from(1, 3700), Some(0));
        assert_eq!(p.first_trip_from(1, 3701), Some(1));
        assert_eq!(p.first_trip_from(1, 3761), None);
        store.deactivate(0);
        assert_eq!(store.unfetched(&linked, &[0, 1, 2, 3]), [3]);
    }

    #[test]
    fn answers_with_bad_trips_are_refused_whole() {
        let linked = linked();
        let mut store = PatternStore::new(&linked, "2026-11-30".parse().unwrap(), 0, 99_999);
        let good = pattern("X:0", &["A", "B"], vec![trip("x1", &[1000, 1200])]);
        for trips in [
            vec![trip("late", &[2000, 2100]), trip("early", &[1000, 1100])],
            vec![trip("short", &[1000])],
        ] {
            let answer = response(vec![good.clone(), pattern("Y:0", &["A", "B"], trips)]);
            let error = store.add(&linked, 0, &[0], answer).unwrap_err();
            assert!(error.contains("Y:0"), "{error}");
        }
        assert_eq!(store.pattern_count(), 0);
        assert_eq!(store.unfetched(&linked, &[0]), [0]);
    }
}
