//! RAPTOR over transit data fetched on demand from the graphs
//! (`docs/contracts.md` 2.6 and 4).
//!
//! A search is synchronous and driven round by round by the caller, so the
//! `POST /v1/patterns-by-stops` calls of a round happen outside of it:
//!
//! ```text
//! search.begin(departure, max_rides, latest, 0, None);
//! while !search.marked().is_empty() {
//!     // fetch the patterns of `store.unfetched(search.marked())` into `store`
//!     search.scan_round(&store, None);
//! }
//! ```
//!
//! After round `k` the search knows the earliest arrival at every stop with at
//! most `k` rides and at most one walk between two of them. It runs from the
//! origin forward in time, or from the destination backward. The backward one
//! gives the latest departure for an arrival that a forward one found: it
//! looks only at stops which that one reached in time, so it needs no pattern
//! that is not in the store.

use std::collections::HashSet;

use chrono::NaiveDate;
use tm_contract::graph::{
    ArchivedPattern, Pattern, PatternTrip, PatternsByStopsRequest, PatternsByStopsResponse, Route,
    MAX_STOP_IDS_PER_REQUEST,
};
use tm_contract::wire::{decode, ValidatedArchive};
use tm_contract::{Mode, ServiceTime};

use crate::plan::Effort;
use crate::same_train::{shared_calls, TrainCall};
use crate::stops::{Changes, GraphIdx, LinkedStops, StopIdx, StopWalk};

/// Pattern stop position whose `stop_id` the core does not know (never boarded).
const UNKNOWN_STOP: StopIdx = StopIdx::MAX;
/// Later than any time, with room to add one to it.
const NEVER: ServiceTime = ServiceTime::MAX / 2;
const NONE: u32 = u32::MAX;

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

    pub fn stop_id(&self, pos: usize) -> &'a str {
        &self.archived.stop_ids[pos]
    }

    /// With the trip id it names one run.
    pub fn service_date(&self, trip: usize) -> Option<NaiveDate> {
        let days = self.archived.trips[trip].service_date.to_native();
        NaiveDate::from_num_days_from_ce_opt(days)
    }

    pub fn headsign(&self, trip: usize) -> Option<&'a str> {
        self.archived.trips[trip].headsign.as_deref()
    }

    pub fn trip_short_name(&self, trip: usize) -> Option<&'a str> {
        self.archived.trips[trip].trip_short_name.as_deref()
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

    /// The last trip that reaches stop position `pos` at `time` or earlier.
    #[inline]
    pub fn last_trip_to(&self, pos: usize, time: ServiceTime) -> Option<usize> {
        let time = time - self.offset;
        let trips = &self.archived.trips;
        let after = trips.partition_point(|t| t.arrivals[pos].to_native() <= time);
        after.checked_sub(1)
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
    /// Its stops are here in [`PatternStore::pattern_stops`].
    from: u32,
    to: u32,
    /// The first departure and the last arrival of all its trips.
    first_time: ServiceTime,
    last_time: ServiceTime,
}

/// A visit of a pattern to a stop.
#[derive(Debug, Clone, Copy)]
struct Visit {
    pattern: u32,
    /// Another visit to the stop, or [`NONE`].
    next: u32,
}

/// The run that the traveller is on when the search starts.
#[derive(Debug)]
pub struct RunOnBoard {
    pub graph: GraphIdx,
    pub trip_id: String,
    pub service_date: NaiveDate,
    /// Position of its next stop.
    pub next: usize,
    /// Its departures and stations, by the timetable and as predicted.
    pub calls: [Vec<(ServiceTime, [f64; 2])>; 2],
    /// The number of the train, once a graph's answer had the run.
    pub number: Option<String>,
    /// The run alone in its pattern, once a graph's answer had it, with the
    /// route.
    pub found: Option<(Pattern, Option<Route>)>,
    /// The same train in other feeds and versions that have it going on after the end
    /// of the run.
    pub going_on: Vec<GoingOn>,
}

/// A run alone in its pattern, and what [`shared_calls`] says of it.
#[derive(Debug)]
pub struct GoingOn {
    pub graph: GraphIdx,
    pub run: Pattern,
    pub route: Option<Route>,
    pub ahead: [usize; 2],
    pub end: usize,
}

impl RunOnBoard {
    /// Takes the run out of an answer of graph `g`, whose times are `offset` behind,
    /// and the other versions of its train: in their patterns they would be vehicles to
    /// change to.
    fn take(
        &mut self,
        linked: &LinkedStops,
        g: GraphIdx,
        offset: ServiceTime,
        response: ValidatedArchive<PatternsByStopsResponse>,
    ) -> Result<ValidatedArchive<PatternsByStopsResponse>, String> {
        let trips = || response.patterns.iter().flat_map(|p| p.trips.iter());
        let run = trips().find(|t| g == self.graph && t.trip_id == *self.trip_id);
        if let Some(run) = run {
            self.number = run.trip_short_name.as_deref().map(str::to_string);
        }
        let has_number = |n| trips().any(|t| t.trip_short_name.as_deref() == Some(n));
        if run.is_none() && !self.number.as_deref().is_some_and(has_number) {
            return Ok(response);
        }
        let mut answer = response.to_value().map_err(|e| e.to_string())?;
        for pattern in &mut answer.patterns {
            let route = answer.routes.iter().find(|r| r.route_id == pattern.route_id);
            let mut others = Vec::with_capacity(pattern.trips.len());
            for trip in std::mem::take(&mut pattern.trips) {
                let is_run = g == self.graph
                    && trip.trip_id == self.trip_id
                    && trip.service_date == self.service_date;
                let shared = self.shared_calls(linked, g, offset, &pattern.stop_ids, &trip);
                if !is_run && shared.is_none() {
                    others.push(trip);
                    continue;
                }
                let run = Pattern { trips: vec![trip], ..pattern.clone() };
                let route = route.cloned();
                if is_run {
                    self.found = Some((run, route));
                } else if let Some((ahead, end)) = shared.filter(|s| s.1 + 1 < run.stop_ids.len()) {
                    self.going_on.push(GoingOn { graph: g, run, route, ahead, end });
                }
            }
            pattern.trips = others;
        }
        ValidatedArchive::from_value(&answer).map_err(|e| e.to_string())
    }

    /// [`shared_calls`] of the run and `trip`.
    fn shared_calls(
        &self,
        linked: &LinkedStops,
        g: GraphIdx,
        offset: ServiceTime,
        stop_ids: &[String],
        trip: &PatternTrip,
    ) -> Option<([usize; 2], usize)> {
        let number = trip.trip_short_name.as_deref().filter(|n| self.number.as_deref() == Some(n))?;
        let call = |departure: ServiceTime, station| {
            TrainCall { number, departure: departure.into(), station }
        };
        let calls = stop_ids.iter().zip(&trip.departures).map(|(id, time)| {
            let stop = linked.stop(linked.idx(g, id)?);
            Some(call(time + offset, [stop.lon, stop.lat]))
        });
        let calls = calls.collect::<Option<Vec<_>>>()?;
        self.calls.iter().find_map(|own| {
            let own: Vec<_> = own.iter().map(|&(time, station)| call(time, station)).collect();
            shared_calls(&own, self.next, &calls)
        })
    }
}

/// Patterns fetched so far for one plan (one reference date), from every
/// graph of the plan. Selection is per pattern, so whatever a round fetched is
/// complete for every later round (contract 2.6).
#[derive(Debug)]
pub struct PatternStore {
    pub date: NaiveDate,
    /// Filled for backward searches: with the patterns that can be left at a
    /// stop, and `from_time` and `to_time` are on their negated clock.
    backward: bool,
    /// Trips are held for `[from_time, to_time]`; only [`PatternStore::extend`]
    /// moves the end.
    pub from_time: ServiceTime,
    to_time: ServiceTime,
    /// The graphs' answers, as they arrived.
    batches: Vec<ValidatedArchive<PatternsByStopsResponse>>,
    patterns: Vec<PatternSlot>,
    /// The stops of every pattern, one pattern after the other, and the visit
    /// that each of them is.
    pattern_stops: Vec<StopIdx>,
    visits: Vec<Visit>,
    /// Per stop: a visit to it, or [`NONE`]. The others follow from there.
    visit_of: Vec<u32>,
    /// Stops whose patterns have all been fetched (or will never be).
    fetched: Vec<bool>,
    /// Ids of the patterns held, per graph.
    held: Vec<Vec<String>>,
    /// Per graph: the real-time state of its first answer, which all later
    /// calls of the plan ask for.
    pub realtime_versions: Vec<Option<u32>>,
    /// Per graph: seconds added to its times to put them on the plan
    /// clock (non-zero only for a graph in another timezone).
    offsets: Vec<ServiceTime>,
    /// Graphs taking part in the search.
    active: Vec<bool>,
    /// Patterns of routes of these modes are not taken.
    pub avoid_modes: Vec<Mode>,
    /// Only trips that take a bicycle are asked for.
    pub with_bicycle: bool,
    /// Kept out of the patterns; [`PatternStore::board`] adds it.
    pub on_board: Option<RunOnBoard>,
}

impl PatternStore {
    /// An empty store over every stop of `linked`, all graphs active.
    pub fn new(
        linked: &LinkedStops,
        date: NaiveDate,
        backward: bool,
        from_time: ServiceTime,
        to_time: ServiceTime,
    ) -> PatternStore {
        // One more for `LinkedStops::vehicle`.
        let (stop_count, graphs) = (linked.stops.len() + 1, linked.graph_count().max(1));
        PatternStore {
            date,
            backward,
            from_time,
            to_time,
            batches: Vec::new(),
            patterns: Vec::new(),
            pattern_stops: Vec::new(),
            visits: Vec::new(),
            visit_of: vec![NONE; stop_count],
            fetched: vec![false; stop_count],
            held: vec![Vec::new(); graphs],
            realtime_versions: vec![None; graphs],
            offsets: vec![0; graphs],
            active: vec![true; graphs],
            avoid_modes: Vec::new(),
            with_bicycle: false,
            on_board: None,
        }
    }

    /// Leaves graph `g` out: its stops are never requested again.
    pub fn deactivate(&mut self, g: GraphIdx) {
        self.active[g as usize] = false;
    }

    /// Plan clock = graph clock + `offset` for graph `g`.
    pub fn set_offset(&mut self, g: GraphIdx, offset: ServiceTime) {
        self.offsets[g as usize] = offset;
    }

    /// Plan clock minus graph clock of graph `g`.
    pub fn offset(&self, g: GraphIdx) -> ServiceTime {
        self.offsets[g as usize]
    }

    pub fn to_time(&self) -> ServiceTime {
        self.to_time
    }

    /// Trips that leave after this can be missing. A backward store has those
    /// until the requested arrival.
    pub fn known_until(&self) -> ServiceTime {
        if self.backward {
            ServiceTime::MAX
        } else {
            self.to_time
        }
    }

    /// Moves the end of the window to `to_time`. The trips of the added time
    /// are missing until the stops returned here, sorted, are asked for again
    /// with `added` (see [`PatternStore::request`]) set to the old end.
    pub fn extend(&mut self, linked: &LinkedStops, to_time: ServiceTime) -> Vec<StopIdx> {
        self.to_time = to_time;
        (0..linked.stops.len() as StopIdx)
            .filter(|&s| self.fetched[s as usize] && self.active[linked.graph(s) as usize])
            .collect()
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

    /// The request to graph `g` for its `stops`: the window on the graph's
    /// clock, and every pattern of `g` already held as `exclude_pattern_ids`
    /// (lent to the request until [`PatternStore::add`] gets it back). With
    /// `added` it is for the trips after that time only, of every pattern.
    pub fn request(
        &mut self,
        linked: &LinkedStops,
        g: GraphIdx,
        stops: &[StopIdx],
        added: Option<ServiceTime>,
    ) -> PatternsByStopsRequest {
        let exclude = match added {
            None => std::mem::take(&mut self.held[g as usize]),
            Some(_) => Vec::new(),
        };
        let offset = self.offsets[g as usize];
        let (mut from_time, mut to_time) = (added.unwrap_or(self.from_time), self.to_time);
        if self.backward {
            (from_time, to_time) = (-to_time, -from_time);
        }
        PatternsByStopsRequest {
            stop_ids: stops
                .iter()
                .map(|&s| linked.stop(s).stop_id.clone())
                .collect(),
            date: self.date,
            from_time: from_time - offset,
            to_time: to_time - offset,
            exclude_pattern_ids: exclude,
            alighting: self.backward,
            realtime_version: self.realtime_versions[g as usize],
            bicycles: self.with_bicycle,
        }
    }

    /// Marks `stops` as done without patterns (their graph failed).
    pub fn mark_fetched(&mut self, stops: &[StopIdx]) {
        for &s in stops {
            self.fetched[s as usize] = true;
        }
    }

    /// Adds graph `g`'s answer to `request`, sent for the `requested` stops.
    /// Refuses it, adding nothing, when its trips are not as the contract (2.6)
    /// says.
    pub fn add(
        &mut self,
        linked: &LinkedStops,
        g: GraphIdx,
        requested: &[StopIdx],
        request: PatternsByStopsRequest,
        mut response: ValidatedArchive<PatternsByStopsResponse>,
    ) -> Result<(), String> {
        for pattern in response.patterns.iter() {
            check_trips(pattern)?;
        }
        if let Some(run) = &mut self.on_board {
            response = run.take(linked, g, self.offsets[g as usize], response)?;
        }
        self.mark_fetched(requested);
        let version = response.realtime_version.as_ref().map(|v| v.to_native());
        self.realtime_versions[g as usize] = self.realtime_versions[g as usize].or(version);
        let mut held = request.exclude_pattern_ids;
        held.append(&mut self.held[g as usize]);
        let mut avoided: HashSet<String> = HashSet::new();
        if !self.avoid_modes.is_empty() {
            let routes = response
                .routes
                .iter()
                .filter_map(|r| decode::<Route>(r).ok());
            avoided = routes
                .filter(|r| self.avoid_modes.contains(&r.mode))
                .map(|r| r.route_id)
                .collect();
        }
        for (index, pattern) in response.patterns.iter().enumerate() {
            if avoided.contains(pattern.route_id.as_str()) {
                held.push(pattern.pattern_id.to_string());
                continue;
            }
            let stops = pattern.stop_ids.iter();
            let stops = stops.map(|id| linked.idx(g, id).unwrap_or(UNKNOWN_STOP));
            if self.push(g, index as u32, pattern, stops) {
                held.push(pattern.pattern_id.to_string());
            }
        }
        self.held[g as usize] = held;
        self.batches.push(response);
        Ok(())
    }

    /// Adds `run`, the only trip of its pattern, which leaves from
    /// [`LinkedStops::vehicle`] at stop position `at`.
    pub fn board(
        &mut self,
        linked: &LinkedStops,
        g: GraphIdx,
        run: Pattern,
        route: Option<Route>,
        at: usize,
    ) -> Result<(), String> {
        let answer = PatternsByStopsResponse {
            date: self.date,
            feed_version: String::new(),
            patterns: vec![run],
            routes: route.into_iter().collect(),
            unknown_stop_ids: Vec::new(),
            realtime_version: None,
        };
        let answer = ValidatedArchive::from_value(&answer).map_err(|e| e.to_string())?;
        let pattern = &answer.patterns[0];
        check_trips(pattern)?;
        let stops = pattern.stop_ids.iter().enumerate().map(|(i, id)| match i == at {
            true => linked.vehicle(),
            false => linked.idx(g, id).unwrap_or(UNKNOWN_STOP),
        });
        self.push(g, 0, pattern, stops);
        self.batches.push(answer);
        self.fetched[linked.vehicle() as usize] = true;
        Ok(())
    }

    /// Adds the pattern at `index` of the batch that is about to follow. One
    /// without trips is left out.
    fn push(
        &mut self,
        g: GraphIdx,
        index: u32,
        pattern: &ArchivedPattern,
        stops: impl Iterator<Item = StopIdx>,
    ) -> bool {
        let (Some(first), Some(last)) = (pattern.trips.first(), pattern.trips.last()) else {
            return false;
        };
        let from = self.visits.len() as u32;
        for stop in stops {
            let visit = self.visits.len() as u32;
            let next = match self.visit_of.get_mut(stop as usize) {
                Some(first) => std::mem::replace(first, visit),
                None => NONE,
            };
            self.pattern_stops.push(stop);
            self.visits.push(Visit {
                pattern: self.patterns.len() as u32,
                next,
            });
        }
        let offset = self.offsets[g as usize];
        self.patterns.push(PatternSlot {
            graph: g,
            batch: self.batches.len() as u32,
            index,
            from,
            to: self.visits.len() as u32,
            first_time: first.departures[0].to_native() + offset,
            last_time: last.arrivals[last.arrivals.len() - 1].to_native() + offset,
        });
        true
    }

    #[inline]
    pub fn pattern(&self, p: u32) -> StoredPattern<'_> {
        let slot = &self.patterns[p as usize];
        StoredPattern {
            graph: slot.graph,
            stops: &self.pattern_stops[slot.from as usize..slot.to as usize],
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

    /// The ride of `leg`, `None` for a walk.
    pub fn ride(&self, leg: &JourneyLeg) -> Option<Ride> {
        let JourneyLeg::Ride {
            pattern,
            trip,
            board_pos,
            alight_pos,
        } = *leg
        else {
            return None;
        };
        Some(self.ride_between(pattern, trip, board_pos, alight_pos))
    }

    fn ride_between(&self, pattern: u32, trip: u32, board_pos: u32, alight_pos: u32) -> Ride {
        let p = self.pattern(pattern);
        Ride {
            pattern,
            trip,
            board_pos,
            alight_pos,
            departure: p.departure(trip as usize, board_pos as usize),
            arrival: p.arrival(trip as usize, alight_pos as usize),
        }
    }

    /// The rides on the trips held that leave `from` at `earliest` or later, to
    /// each of the stops `to` on their way.
    pub fn rides<'a>(
        &'a self,
        from: StopIdx,
        to: &'a [StopIdx],
        earliest: ServiceTime,
    ) -> impl Iterator<Item = Ride> + 'a {
        let mut at = self.visit_of[from as usize];
        let visits = std::iter::from_fn(move || {
            let Visit { pattern, next } = *self.visits.get(at as usize)?;
            let pos = at - self.patterns[pattern as usize].from;
            at = next;
            Some((pattern, pos as usize))
        });
        let boarded = visits.filter_map(move |(pattern, board)| {
            let p = self.pattern(pattern);
            let first = p.first_trip_from(board, earliest).filter(|_| !p.no_pickup(board))?;
            Some((pattern, p, board, first as u32..p.trip_count() as u32))
        });
        boarded.flat_map(move |(pattern, p, board, trips)| {
            let ends = board + 1..p.stops.len();
            let ends = ends.filter(move |&i| to.contains(&p.stops[i]) && !p.no_drop_off(i));
            ends.flat_map(move |alight| {
                let ride = move |trip| self.ride_between(pattern, trip, board as u32, alight as u32);
                trips.clone().map(ride)
            })
        })
    }
}

/// A trip of a [`PatternStore`] between two stops of its pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ride {
    pub pattern: u32,
    pub trip: u32,
    pub board_pos: u32,
    pub alight_pos: u32,
    pub departure: ServiceTime,
    pub arrival: ServiceTime,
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

impl JourneyLeg {
    /// Its seconds and what of it is walked, `None` for a ride.
    pub fn way(&self) -> Option<(u32, f64)> {
        match *self {
            JourneyLeg::Access { duration_s, distance_m, .. }
            | JourneyLeg::Transfer { duration_s, distance_m, .. }
            | JourneyLeg::Egress { duration_s, distance_m, .. } => Some((duration_s, distance_m)),
            JourneyLeg::Ride { .. } => None,
        }
    }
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
    /// The journey along `legs`, an access walk first and an egress walk last.
    /// After the first ride every vehicle is the first one that can be caught:
    /// a backward search leaves no time between two rides.
    fn new(
        store: &PatternStore,
        mut legs: Vec<JourneyLeg>,
        change_s: ServiceTime,
    ) -> Option<Journey> {
        let (mut departure, mut time) = (None, 0);
        for leg in &mut legs {
            match leg {
                JourneyLeg::Access { duration_s, .. }
                | JourneyLeg::Transfer { duration_s, .. }
                | JourneyLeg::Egress { duration_s, .. } => time += *duration_s as ServiceTime,
                JourneyLeg::Ride {
                    pattern,
                    trip,
                    board_pos,
                    alight_pos,
                } => {
                    let p = store.pattern(*pattern);
                    let board = *board_pos as usize;
                    if departure.is_none() {
                        departure = Some(p.departure(*trip as usize, board) - time);
                    } else {
                        *trip = p.first_trip_from(board, time + change_s)? as u32;
                    }
                    time = p.arrival(*trip as usize, *alight_pos as usize);
                }
            }
        }
        Some(Journey {
            departure: departure?,
            arrival: time,
            legs,
        })
    }

    pub fn rides(&self) -> usize {
        self.legs
            .iter()
            .filter(|l| matches!(l, JourneyLeg::Ride { .. }))
            .count()
    }

    pub fn walk_distance_m(&self) -> f64 {
        self.legs.iter().filter_map(JourneyLeg::way).map(|(_, distance_m)| distance_m).sum()
    }

    /// Seconds of the longer one of its walks from the origin and to the destination.
    pub fn longest_end_s(&self) -> u32 {
        let ends = [self.legs.first(), self.legs.last()];
        let ways = ends.into_iter().flatten().filter_map(JourneyLeg::way);
        ways.map(|(duration_s, _)| duration_s).max().unwrap_or(0)
    }

    /// What it asks of the traveller. A way without a metre to walk is on a vehicle.
    pub fn effort(&self, store: &PatternStore) -> Effort {
        let ride_s = |leg: &JourneyLeg| {
            let JourneyLeg::Ride { pattern, trip, board_pos, alight_pos } = *leg else {
                return 0;
            };
            let p = store.pattern(pattern);
            let trip = trip as usize;
            p.arrival(trip, alight_pos as usize) - p.departure(trip, board_pos as usize)
        };
        let ways = self.legs.iter().filter_map(JourneyLeg::way);
        let walks = ways.filter(|&(_, distance_m)| distance_m > 0.0);
        Effort {
            duration_s: self.arrival - self.departure,
            ride_s: self.legs.iter().map(ride_s).sum(),
            walk_s: walks.map(|(duration_s, _)| duration_s as ServiceTime).sum(),
        }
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
}

/// A pattern as a search reads it. A backward search is a forward one in a
/// mirror: time is negated, stops are counted from the last one, and getting
/// on and off change places.
#[derive(Clone, Copy)]
struct Line<'a, const BACKWARD: bool>(StoredPattern<'a>);

impl<const BACKWARD: bool> Line<'_, BACKWARD> {
    /// Stop position in the pattern of the `i`-th stop, and the other way round.
    #[inline]
    fn position(&self, i: usize) -> usize {
        if BACKWARD {
            self.0.stops.len() - 1 - i
        } else {
            i
        }
    }

    #[inline]
    fn no_getting_on(&self, i: usize) -> bool {
        let pos = self.position(i);
        if BACKWARD {
            self.0.no_drop_off(pos)
        } else {
            self.0.no_pickup(pos)
        }
    }

    #[inline]
    fn no_getting_off(&self, i: usize) -> bool {
        let pos = self.position(i);
        if BACKWARD {
            self.0.no_pickup(pos)
        } else {
            self.0.no_drop_off(pos)
        }
    }

    /// Time of getting on `trip` at the `i`-th stop.
    #[inline]
    fn on(&self, trip: usize, i: usize) -> ServiceTime {
        let pos = self.position(i);
        if BACKWARD {
            -self.0.arrival(trip, pos)
        } else {
            self.0.departure(trip, pos)
        }
    }

    /// Time of getting off `trip` at the `i`-th stop.
    #[inline]
    fn off(&self, trip: usize, i: usize) -> ServiceTime {
        let pos = self.position(i);
        if BACKWARD {
            -self.0.departure(trip, pos)
        } else {
            self.0.arrival(trip, pos)
        }
    }

    /// The trip just before `trip`.
    #[inline]
    fn trip_before(&self, trip: usize) -> Option<usize> {
        if BACKWARD {
            Some(trip + 1).filter(|&t| t < self.0.trip_count())
        } else {
            trip.checked_sub(1)
        }
    }

    /// The first trip to get on at the `i`-th stop at `time` or later.
    #[inline]
    fn first_trip(&self, i: usize, time: ServiceTime) -> Option<usize> {
        let pos = self.position(i);
        if BACKWARD {
            self.0.last_trip_to(pos, -time)
        } else {
            self.0.first_trip_from(pos, time)
        }
    }
}

/// How a label was reached from the one before it.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// The walk of this index in [`Search::start`].
    Start(u32),
    /// Positions as the search counts them ([`Line`]).
    Ride {
        pattern: u32,
        trip: u32,
        on: u32,
        off: u32,
    },
    /// The way of this kind and index in the [`Changes::ways`] of the stop before.
    Change { kind: u32, way: u32 },
}

#[derive(Debug, Clone, Copy)]
struct Label {
    stop: StopIdx,
    /// The label it continues, [`NONE`] for a start walk.
    from: u32,
    step: Step,
}

/// What a search knows of a stop so far.
#[derive(Debug, Clone, Copy)]
struct StopState {
    /// Earliest end of a ride here, and its label. Rides are compared with
    /// rides only: the destination and other stops are reached on foot from a
    /// ride, never from another walk, so a walk that gets here first must not
    /// hide a ride.
    ride: ServiceTime,
    ride_label: u32,
    /// Earliest time to get on a vehicle here, and the label that gives it.
    ready: ServiceTime,
    ready_label: u32,
}

const UNREACHED: StopState = StopState {
    ride: NEVER,
    ride_label: NONE,
    ready: NEVER,
    ready_label: NONE,
};

/// A way to reach the other end of the search: no other one is there as early
/// with as few rides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    /// On the clock of the search.
    pub time: ServiceTime,
    pub rides: usize,
    /// The last ride.
    label: u32,
}

/// One RAPTOR search at a time, over buffers that the next one reuses. Its
/// clock is the one of the plan, negated for a backward search.
#[derive(Debug)]
pub struct Search<'a> {
    linked: &'a LinkedStops,
    /// Time to change vehicles, on top of the walk.
    change_s: ServiceTime,
    /// The ways between two stops.
    pub changes: Changes<'a>,
    backward: bool,
    /// Walks between stops and the point where the search starts: the access
    /// stops, or the egress stops of a backward search.
    start: &'a [StopWalk],
    /// Walks between stops and the point where it ends.
    end: &'a [StopWalk],
    /// Only walks at the two ends that are shorter than this are taken.
    pub ends_below_s: u32,
    /// Per stop: index of its fastest walk in `end`, or [`NONE`].
    end_of: Vec<u32>,
    stops: Vec<StopState>,
    /// Every label made so far, oldest first; `round_labels` is the first one
    /// of the last round.
    labels: Vec<Label>,
    round_labels: usize,
    /// Stops whose `ready` got better in the last round.
    marked: Vec<StopIdx>,
    round: usize,
    max_rides: usize,
    /// Nothing after this time is of use: the best time found (target
    /// pruning) and `slack`, before that the latest one of interest. What is
    /// there just in time is kept for the opposite search, which may prefer it.
    limit: ServiceTime,
    slack: ServiceTime,
    found: Vec<Found>,
    /// First stop to scan per pattern, [`NONE`] outside of a scan.
    scan_from: Vec<u32>,
}

impl<'a> Search<'a> {
    pub fn new(
        linked: &'a LinkedStops,
        change_s: ServiceTime,
        backward: bool,
        access: &'a [StopWalk],
        egress: &'a [StopWalk],
    ) -> Search<'a> {
        let (start, end) = if backward {
            (egress, access)
        } else {
            (access, egress)
        };
        // One more for `LinkedStops::vehicle`.
        let stop_count = linked.stops.len() + 1;
        let mut end_of = vec![NONE; stop_count];
        for (i, w) in end.iter().enumerate() {
            let best = &mut end_of[w.stop as usize];
            if *best == NONE || w.duration_s < end[*best as usize].duration_s {
                *best = i as u32;
            }
        }
        Search {
            linked,
            change_s,
            changes: Changes::default(),
            backward,
            start,
            end,
            ends_below_s: u32::MAX,
            end_of,
            stops: vec![UNREACHED; stop_count],
            labels: Vec::new(),
            round_labels: 0,
            marked: Vec::new(),
            round: 0,
            max_rides: 0,
            limit: NEVER,
            slack: 0,
            found: Vec::new(),
            scan_from: Vec::new(),
        }
    }

    /// Starts a search at `time` for ways of at most `max_rides` rides that
    /// reach the other end by `latest`. With `slack` it goes on through what is
    /// up to that much later than the best time found. `opposite` is a finished
    /// search of the other direction: stops that it did not reach in time to
    /// continue from here are left out.
    pub fn begin(
        &mut self,
        time: ServiceTime,
        max_rides: usize,
        latest: ServiceTime,
        slack: ServiceTime,
        opposite: Option<&Search>,
    ) {
        for label in self.labels.drain(..) {
            self.stops[label.stop as usize] = UNREACHED;
        }
        self.round_labels = 0;
        self.marked.clear();
        self.found.clear();
        (self.round, self.max_rides) = (0, max_rides);
        (self.limit, self.slack) = (latest.min(NEVER), slack);
        for (i, w) in self.start.iter().enumerate() {
            if w.duration_s >= self.ends_below_s {
                continue;
            }
            let ready = time + w.duration_s as ServiceTime;
            if self.is_useful(w.stop, ready, opposite) {
                self.labels.push(Label {
                    stop: w.stop,
                    from: NONE,
                    step: Step::Start(i as u32),
                });
                self.set_ready(w.stop, ready, self.labels.len() as u32 - 1);
            }
        }
    }

    /// The stops whose patterns the next round scans, none when the search is
    /// over.
    pub fn marked(&self) -> &[StopIdx] {
        if self.round < self.max_rides {
            &self.marked
        } else {
            &[]
        }
    }

    /// Rounds scanned since [`Search::begin`].
    pub fn rounds(&self) -> usize {
        self.round
    }

    /// What was found, fewest rides first, each earlier than the one before.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    /// Scans every pattern in `store` through a marked stop, then the walks
    /// from the stops where a ride got better. `opposite` as in
    /// [`Search::begin`].
    pub fn scan_round(&mut self, store: &PatternStore, opposite: Option<&Search>) {
        if self.backward {
            self.scan::<true>(store, opposite);
        } else {
            self.scan::<false>(store, opposite);
        }
    }

    fn scan<const BACKWARD: bool>(&mut self, store: &PatternStore, opposite: Option<&Search>) {
        let round = self.round + 1;
        self.round = round;
        let marked_from = self.round_labels as u32;
        self.round_labels = self.labels.len();
        self.scan_from.resize(store.pattern_count(), NONE);
        let mut patterns: Vec<u32> = Vec::new();
        for &s in &self.marked {
            let ready = self.stops[s as usize].ready;
            let mut at = store.visit_of[s as usize];
            while at != NONE {
                let Visit { pattern: p, next } = store.visits[at as usize];
                let slot = &store.patterns[p as usize];
                let (i, first_time, last_time) = if BACKWARD {
                    (slot.to - 1 - at, -slot.last_time, -slot.first_time)
                } else {
                    (at - slot.from, slot.first_time, slot.last_time)
                };
                at = next;
                // Every trip is gone, or leaves too late.
                if last_time < ready || first_time > self.limit {
                    continue;
                }
                let first = &mut self.scan_from[p as usize];
                if *first == NONE {
                    patterns.push(p);
                }
                *first = i.min(*first);
            }
        }

        let mut improved: Vec<StopIdx> = Vec::new();
        for p in patterns {
            let first = std::mem::replace(&mut self.scan_from[p as usize], NONE);
            let line = Line::<BACKWARD>(store.pattern(p));
            // (trip, where it was got on, the label before)
            let mut current: Option<(usize, usize, u32)> = None;
            for i in first as usize..line.0.stops.len() {
                let s = line.0.stops[line.position(i)];
                if s == UNKNOWN_STOP {
                    continue;
                }
                let state = &mut self.stops[s as usize];
                if let Some((trip, on, from)) = current {
                    let time = line.off(trip, i);
                    if time < state.ride
                        && time <= self.limit
                        && !line.no_getting_off(i)
                        && opposite.is_none_or(|o| o.stops[s as usize].ready + time <= 0)
                    {
                        if state.ride_label == NONE || state.ride_label < self.round_labels as u32 {
                            improved.push(s);
                        }
                        let label = self.labels.len() as u32;
                        (state.ride, state.ride_label) = (time, label);
                        self.labels.push(Label {
                            stop: s,
                            from,
                            step: Step::Ride {
                                pattern: p,
                                trip: trip as u32,
                                on: on as u32,
                                off: i as u32,
                            },
                        });
                        let walk = self.end.get(self.end_of[s as usize] as usize);
                        if let Some(walk) = walk.filter(|w| w.duration_s < self.ends_below_s) {
                            let time = time + walk.duration_s as ServiceTime;
                            let best = self.found.last().map_or(NEVER, |f| f.time);
                            if time <= self.limit && time < best {
                                self.limit = self.limit.min(time + self.slack);
                                self.found.retain(|f| f.rides < round);
                                self.found.push(Found {
                                    time,
                                    rides: round,
                                    label,
                                });
                            }
                        }
                    }
                }
                // Trips from a stop that is not marked were ridden in an
                // earlier round.
                if state.ready_label == NONE || state.ready_label < marked_from {
                    continue;
                }
                if let Some((trip, _, from)) = current {
                    let is_missed = |trip: usize| line.on(trip, i) < state.ready;
                    if is_missed(trip) {
                        continue;
                    }
                    if line.trip_before(trip).is_none_or(is_missed) {
                        // The same trip. The search that gives the journeys
                        // gets on where that takes less walking.
                        let label = state.ready_label;
                        if opposite.is_some()
                            && self.walk_s(label) < self.walk_s(from)
                            && !line.no_getting_on(i)
                        {
                            current = Some((trip, i, label));
                        }
                        continue;
                    }
                }
                if line.no_getting_on(i) {
                    continue;
                }
                if let Some(trip) = line.first_trip(i, state.ready) {
                    current = Some((trip, i, state.ready_label));
                }
            }
        }

        self.marked.clear();
        let linked = self.linked;
        for s in improved {
            let state = self.stops[s as usize];
            let ready = state.ride + self.change_s;
            if self.is_useful(s, ready, opposite) {
                self.set_ready(s, ready, state.ride_label);
            }
            for (kind, ways) in (0..).zip(self.changes.ways(linked, s, BACKWARD)) {
                for (way, w) in (0..).zip(ways) {
                    let duration_s = w.at_speed(self.changes.walk_mps).duration_s;
                    let ready = ready + duration_s as ServiceTime;
                    if ready > self.limit {
                        break; // fastest first
                    }
                    if self.is_useful(w.stop, ready, opposite) {
                        self.labels.push(Label {
                            stop: w.stop,
                            from: state.ride_label,
                            step: Step::Change { kind, way },
                        });
                        self.set_ready(w.stop, ready, self.labels.len() as u32 - 1);
                    }
                }
            }
        }
    }

    /// Whether getting on a vehicle at `stop` at `ready` is earlier than what
    /// is known, and can still lead to the other end.
    fn is_useful(&self, stop: StopIdx, ready: ServiceTime, opposite: Option<&Search>) -> bool {
        ready < self.stops[stop as usize].ready
            && ready <= self.limit
            && opposite.is_none_or(|o| o.stops[stop as usize].ride + ready <= 0)
    }

    fn set_ready(&mut self, stop: StopIdx, ready: ServiceTime, label: u32) {
        let state = &mut self.stops[stop as usize];
        if state.ready_label == NONE || state.ready_label < self.round_labels as u32 {
            self.marked.push(stop);
        }
        (state.ready, state.ready_label) = (ready, label);
    }

    /// Walked from the start of the search to `label`.
    fn walk_s(&self, mut label: u32) -> u32 {
        let mut walked = 0;
        while label != NONE {
            let Label { from, step, .. } = self.labels[label as usize];
            walked += match step {
                Step::Start(i) => self.start[i as usize].duration_s,
                Step::Ride { .. } => 0,
                Step::Change { kind, way } => self.transfer(from, kind, way).duration_s,
            };
            label = from;
        }
        walked
    }

    /// The way of [`Step::Change`] from the stop of `label`.
    fn transfer(&self, label: u32, kind: u32, way: u32) -> StopWalk {
        let stop = self.labels[label as usize].stop;
        let ways = self.changes.ways(self.linked, stop, self.backward)[kind as usize];
        ways[way as usize].at_speed(self.changes.walk_mps)
    }

    /// The journey of `found`.
    pub fn journey(&self, store: &PatternStore, found: &Found) -> Option<Journey> {
        let mut legs = Vec::with_capacity(2 * found.rides + 1);
        let mut at = found.label;
        let last = self.labels[at as usize].stop;
        let walk = self.end[self.end_of[last as usize] as usize];
        legs.push(self.point_walk(walk, !self.backward));
        while at != NONE {
            let Label {
                stop, from, step, ..
            } = self.labels[at as usize];
            legs.push(match step {
                Step::Start(i) => self.point_walk(self.start[i as usize], self.backward),
                Step::Ride {
                    pattern,
                    trip,
                    on,
                    off,
                } => {
                    let (board_pos, alight_pos) = if self.backward {
                        let last = store.pattern(pattern).stops.len() as u32 - 1;
                        (last - off, last - on)
                    } else {
                        (on, off)
                    };
                    JourneyLeg::Ride {
                        pattern,
                        trip,
                        board_pos,
                        alight_pos,
                    }
                }
                Step::Change { kind, way } => {
                    let before = self.labels[from as usize].stop;
                    let w = self.transfer(from, kind, way);
                    let (from, to) = if self.backward {
                        (stop, before)
                    } else {
                        (before, stop)
                    };
                    JourneyLeg::Transfer {
                        from,
                        to,
                        duration_s: w.duration_s,
                        distance_m: w.distance_m,
                    }
                }
            });
            at = from;
        }
        if !self.backward {
            legs.reverse();
        }
        Journey::new(store, legs, self.change_s)
    }

    fn point_walk(&self, w: StopWalk, egress: bool) -> JourneyLeg {
        if egress {
            JourneyLeg::Egress {
                from: w.stop,
                duration_s: w.duration_s,
                distance_m: w.distance_m,
            }
        } else {
            JourneyLeg::Access {
                to: w.stop,
                duration_s: w.duration_s,
                distance_m: w.distance_m,
            }
        }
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
            trip_short_name: None,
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
        let mut linked = LinkedStops::link_graphs(
            &graph,
            vec![stops],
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
        let mut store = PatternStore::new(linked, "2026-11-30".parse().unwrap(), false, 0, 99_999);
        let all: Vec<StopIdx> = (0..linked.stops.len() as StopIdx).collect();
        let request = store.request(linked, 0, &all, None);
        store
            .add(linked, 0, &all, request, response(patterns))
            .unwrap();
        store
    }

    fn run(
        linked: &LinkedStops,
        store: &PatternStore,
        dep: ServiceTime,
        a: &[StopWalk],
        e: &[StopWalk],
    ) -> Vec<Journey> {
        let mut search = Search::new(linked, 60, false, a, e);
        search.begin(dep, 5, ServiceTime::MAX, 0, None);
        while !search.marked().is_empty() {
            search.scan_round(store, None);
        }
        let found = search.found().iter();
        found
            .map(|f| search.journey(store, f).expect("it can be ridden"))
            .collect()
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
            realtime_version: None,
        })
        .unwrap()
    }

    #[test]
    fn rounds_cross_graphs_with_namespaced_ids() {
        let linked = two_graphs();
        assert_eq!((linked.idx(0, "A"), linked.idx(1, "A")), (Some(0), Some(2)));
        assert_eq!(linked.graph(3), 1);
        let mut store =
            PatternStore::new(&linked, "2026-11-30".parse().unwrap(), false, 900, 9_000);
        let (access, egress) = ([walk(0, 10)], [walk(3, 20)]);
        let mut search = Search::new(&linked, 60, false, &access, &egress);
        search.begin(900, 5, ServiceTime::MAX, 0, None);
        let mut calls: Vec<Vec<GraphIdx>> = Vec::new();
        while !search.marked().is_empty() {
            let needed = store.unfetched(&linked, search.marked());
            let parts = PatternStore::partition(&linked, &needed);
            calls.push(parts.iter().map(|(g, _)| *g).collect());
            for (g, stops) in parts {
                let request = store.request(&linked, g, &stops, None);
                // Local ids only, and only this graph's patterns excluded.
                assert!(request.stop_ids.iter().all(|id| id == "A" || id == "B"));
                let own = store.patterns.iter().filter(|p| p.graph == g).count();
                assert_eq!(request.exclude_pattern_ids.len(), own);
                let trips = if g == 0 {
                    vec![trip("g0", &[1000, 1200])]
                } else {
                    vec![trip("g1-early", &[1250, 1400]), trip("g1", &[1400, 1600])]
                };
                let mut patterns = vec![pattern("L:0", &["A", "B"], trips)];
                patterns.retain(|p| !request.exclude_pattern_ids.contains(&p.pattern_id));
                store
                    .add(&linked, g, &stops, request, response(patterns))
                    .unwrap();
            }
            search.scan_round(&store, None);
        }
        // Round 1 asks graph 0 only; round 2 has new stops in both graphs
        // (graph 0's B by ride, graph 1's A by the interchange walk): one
        // call per graph, sent together.
        assert_eq!(calls[0], [0]);
        assert_eq!(calls[1], [0, 1]);
        assert!(calls.iter().all(|c| c.len() <= 2));
        assert_eq!(store.pattern_count(), 2, "same pattern id, two graphs");
        let j = search.journey(&store, &search.found()[0]).unwrap();
        assert_eq!(j.graphs(&store), [0, 1]);
        // B (graph 0) at 1200 + 100 s walk + 60 s -> A (graph 1) at 1360:
        // g1-early (1250) is missed, g1 (1400) is taken.
        assert_eq!(j.arrival, 1620);
    }

    #[test]
    fn partition_splits_by_graph_and_offsets_shift_times() {
        let linked = two_graphs();
        let parts = PatternStore::partition(&linked, &[0, 1, 2, 3]);
        assert_eq!(parts, [(0, vec![0, 1]), (1, vec![2, 3])]);
        let mut store =
            PatternStore::new(&linked, "2026-11-30".parse().unwrap(), false, 900, 9_000);
        store.set_offset(1, 3600);
        let request = store.request(&linked, 1, &[2], None);
        assert_eq!(
            (request.from_time, request.to_time),
            (900 - 3600, 9_000 - 3600)
        );
        let trips = vec![trip("t", &[0, 100]), trip("u", &[60, 160])];
        let answer = response(vec![pattern("L:0", &["A", "B"], trips)]);
        store.add(&linked, 1, &[2], request, answer).unwrap();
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
        let mut store = PatternStore::new(&linked, "2026-11-30".parse().unwrap(), false, 0, 99_999);
        let good = pattern("X:0", &["A", "B"], vec![trip("x1", &[1000, 1200])]);
        for trips in [
            vec![trip("late", &[2000, 2100]), trip("early", &[1000, 1100])],
            vec![trip("short", &[1000])],
        ] {
            let answer = response(vec![good.clone(), pattern("Y:0", &["A", "B"], trips)]);
            let request = store.request(&linked, 0, &[0], None);
            let error = store.add(&linked, 0, &[0], request, answer).unwrap_err();
            assert!(error.contains("Y:0"), "{error}");
        }
        assert_eq!(store.pattern_count(), 0);
        assert_eq!(store.unfetched(&linked, &[0]), [0]);
    }
}
