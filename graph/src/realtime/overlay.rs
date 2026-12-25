//! The [`Snapshot`]s of all sources laid over the timetable.
//!
//! Built once per change, off the request path, and never changed again. The
//! runs it knows are left out of the patterns of the [`Feed`] on their service
//! date; those that still run come back in patterns of their own.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use chrono_tz::Tz;
use tm_contract::realtime::{self as wire, RealtimeState};
use tm_contract::{Mode, ServiceTime};

use super::alerts::Alerts;
use super::{
    CallUpdate, Prediction, Snapshot, TripChange, TripRef, TripUpdate, Vehicle, MAX_AGE,
};
use crate::feed::{Feed, TripRec, DAY};
use crate::geometry::metres;

/// A prediction farther than this from the timetable is a mistake of its
/// source (`time: 0`, another day), and so is an update without a date for a
/// trip that does not run this close to now.
pub(crate) const MAX_OFFSET_S: i64 = 12 * 3600;

/// How close to now a run has to be to count as the one that a source gives the
/// date of the next day.
const NEAR_S: i64 = 3600;

/// A position older than this does not tell which stops the vehicle has passed:
/// those that it left since then would still be ahead of it.
const POSITION_AGE_S: i64 = 180;

/// A vehicle this near a stop is at it.
const AT_STOP_M: f64 = 50.0;

/// A vehicle that comes nearer to its first stop does so by this much between two positions.
const NEARER_M: f64 = 20.0;

/// A vehicle is not faster than this as the crow flies, unless the timetable has it so.
const FASTEST_MPS: f64 = 17.0;

/// A vehicle on its way to a stop stands there for so long at least.
const STAND_S: ServiceTime = 15;

/// A source can name the same stop still when its vehicle is on its way to the third one
/// after it, most of all where it did not stop.
const BEHIND: usize = 3;

/// A vehicle is not this early: its source names a stop much later in the trip, one near by
/// or the last one before the start.
const TOO_EARLY_S: ServiceTime = 1200;

/// How long after its position a vehicle leaves its first stop, and a ferry any stop,
/// at the earliest: they wait there, a bus at a later stop is about to leave.
const WAIT_S: ServiceTime = 60;

/// A run does not come back to a stop that it left longer ago than this: what a source
/// then says is about the next round of its vehicle.
const AGAIN_S: ServiceTime = 600;

/// For so long what a source said last about a run is nearer to the truth than the
/// timetable. Most of the runs that a source loses are back before.
const KEEP_S: i64 = 600;

/// A vehicle that its source loses at the first stop is still there: the source has it
/// again when it leaves. This long after the plan the source has given the run up.
const GIVEN_UP_S: ServiceTime = 1200;

/// A ferry leaves so long before its planned departure at most, whatever its source predicts.
/// They wait at the pier, but often leave within the last minute.
const EARLY_FERRY_S: ServiceTime = 60;

/// A ferry this far from its timetable is on another run than its source says.
const FERRY_OFFSET_S: ServiceTime = 1800;

/// One run of a trip as the real-time data has it, on the clock of its
/// service date. Every list has one entry per stop.
#[derive(Debug, Clone)]
pub struct Run {
    pub trip_id: String,
    pub date: NaiveDate,
    /// The trip of the timetable; `None` for an added one.
    pub trip: Option<u32>,
    pub state: RealtimeState,
    /// The furthest stop that a position had the vehicle at or on its way to, since the
    /// second answer with the run.
    reached: usize,
    /// The vehicle whose position counted last, and its place then.
    seen: Option<(String, Place)>,
    /// Unix time of the last answer of a source that had it.
    said_at: i64,
    /// That source, or none for a run known only from a position.
    source: Option<usize>,
    pub route: u32,
    pub direction_id: Option<u8>,
    pub headsign: Option<String>,
    pub stops: Vec<u32>,
    pub arrivals: Vec<ServiceTime>,
    pub departures: Vec<ServiceTime>,
    /// `Canceled` where the run does not stop.
    pub stop_states: Vec<RealtimeState>,
    /// As in [`crate::feed::PatternRec`], with the stops the run skips.
    pub no_pickup: Vec<u32>,
    pub no_drop_off: Vec<u32>,
}

/// Runs with one stop sequence and the same restrictions, in an order in which
/// none overtakes another.
#[derive(Debug)]
pub struct RunPattern {
    pub pattern_id: String,
    /// Indices of [`Overlay::runs`].
    pub runs: Vec<u32>,
}

#[derive(Debug)]
pub struct Overlay {
    pub version: u32,
    tz: Tz,
    /// Sorted by service date, then `trip_id`.
    pub runs: Vec<Run>,
    pub patterns: Vec<RunPattern>,
    /// Indices of `patterns` per `pattern_id`.
    pub pattern_by_id: HashMap<String, u32>,
    /// Indices of `patterns` per stop, as in [`Feed`].
    boarding_patterns: HashMap<u32, Vec<u32>>,
    alighting_patterns: HashMap<u32, Vec<u32>>,
    /// Indices of `runs` per `trip_id`.
    by_trip: HashMap<String, Vec<u32>>,
    /// Per service date, one flag per trip of the feed: its run is not the one
    /// of the timetable.
    replaced: HashMap<NaiveDate, Vec<bool>>,
    /// Runs that the sources do not have and that are not kept any more, as they were in
    /// the last state with them. They are forgotten [`MAX_AGE`] after their end.
    left_out: Vec<Run>,
    pub vehicles: Vec<wire::Vehicle>,
    pub alerts: Alerts,
    /// Trips of the sources that are in the timetable or could be added to it,
    /// and those that are neither.
    pub matched: usize,
    pub unmatched: usize,
}

impl Overlay {
    /// `before` is the current one.
    pub fn build(
        feed: &Feed,
        snapshots: &[Arc<Snapshot>],
        before: Option<&Overlay>,
        version: u32,
        now: DateTime<Utc>,
    ) -> Overlay {
        let clock = Clock {
            tz: feed.tz(),
            now,
        };
        let mut vehicles: BTreeMap<&str, &Vehicle> = BTreeMap::new();
        for vehicle in snapshots.iter().flat_map(|s| &s.vehicles) {
            let known = vehicles.entry(&vehicle.vehicle_id).or_insert(vehicle);
            if known.measured_at < vehicle.measured_at {
                *known = vehicle;
            }
        }
        // Of several vehicles of a run the last one under way counts: one at the first stop can
        // have been left there.
        let mut places: HashMap<(u32, NaiveDate), (&str, Place)> = HashMap::new();
        for vehicle in vehicles.values() {
            if now.timestamp() - vehicle.measured_at > POSITION_AGE_S {
                continue;
            }
            let run = vehicle.trip.as_ref().and_then(|r| find_run(feed, &clock, r));
            let Some(run) = run else { continue };
            if let Some(place) = place_of(feed, &clock, run, vehicle, before) {
                let found = (vehicle.vehicle_id.as_str(), place);
                let known = places.entry(run).or_insert(found);
                let order = |p: Place| (p.next_stop == 0, p.next_stop, p.seen_at);
                if order(place) < order(known.1) {
                    *known = found;
                }
            }
        }
        // The last update of a run counts, and one with an id of the feed more
        // than one that is matched by route and start.
        let is_known = |(_, u): &(usize, &TripUpdate)| {
            let id = u.trip.trip_id.as_ref();
            id.is_some_and(|id| feed.trip_by_id.contains_key(id))
        };
        let updates = snapshots.iter().enumerate();
        let updates = updates.flat_map(|(source, s)| s.trips.iter().map(move |u| (source, u)));
        let (known, others): (Vec<_>, Vec<_>) = updates.partition(is_known);
        let mut found: BTreeMap<(NaiveDate, String), Run> = BTreeMap::new();
        let mut mistaken = HashSet::new();
        let (mut matched, mut unmatched) = (0, 0);
        for (source, update) in others.into_iter().chain(known) {
            match read_run(feed, &clock, update, &places, before, &mut mistaken) {
                Some(run) => {
                    let run = Run {
                        said_at: snapshots[source].at,
                        source: Some(source),
                        ..run
                    };
                    found.insert((run.date, run.trip_id.clone()), run);
                    matched += 1;
                }
                None => unmatched += 1,
            }
        }
        // Sources lose a run for some minutes, with its vehicle on its way all the time. When
        // all of them are silent its trip has the timetable again. A canceled or added one does
        // not get old: only its own source takes it back, with an answer without it.
        let max_age = MAX_AGE.as_secs() as i64;
        // A source that has stopped can still answer, with an old message without anything.
        let is_silent = |s: &Arc<Snapshot>| {
            let renewed = if s.renewed_at == 0 {
                s.at
            } else {
                s.renewed_at
            };
            s.trips.is_empty() && now.timestamp() - renewed > max_age
        };
        let is_answered = snapshots.iter().any(|s| s.at > 0 && !is_silent(s));
        let mut left_out = Vec::new();
        for run in before.iter().flat_map(|b| b.runs.iter().chain(&b.left_out)) {
            let Some(source) = run.source else { continue };
            let key = (run.date, run.trip_id.clone());
            let is_mistaken = run.trip.is_some_and(|t| mistaken.contains(&(t, run.date)));
            if is_mistaken || found.contains_key(&key) {
                continue;
            }
            let end = clock.start_of(run.date) + run.arrivals.last().map_or(0, |&t| i64::from(t));
            let is_updated = run.state == RealtimeState::Updated;
            let is_kept = if is_updated {
                is_answered && now.timestamp() - run.said_at <= KEEP_S
            } else {
                snapshots.get(source).is_some_and(is_silent) && now.timestamp() <= end
            };
            if is_kept {
                let mut run = run.clone();
                let seen = run.trip.filter(|_| is_updated).and_then(|t| {
                    let &(id, place) = places.get(&(t, run.date))?;
                    let (pattern, row) = feed.timetable(t);
                    let at = (now.timestamp() - clock.start_of(run.date)) as ServiceTime;
                    (!next_round(&run, pattern.departures(row), place.next_stop, at))
                        .then_some((id, place))
                });
                if let Some((vehicle_id, place)) = seen {
                    apply_calls(feed, &clock, &mut run, &[], Some(place), None);
                    run.reached = run.reached.max(place.next_stop);
                    run.seen = Some((vehicle_id.to_string(), place));
                }
                wait_at_first_stop(feed, &clock, &mut run);
                found.insert(key, run);
            } else if is_updated && now.timestamp() - end <= max_age {
                // It can still come back, without the stops passed meanwhile.
                left_out.push(run.clone());
            }
        }
        // A position alone can show that a departure is over or still to come.
        // It neither brings a canceled run back nor renews an old prediction.
        for (&(trip, date), &(_, place)) in &places {
            let (pattern, row) = feed.timetable(trip);
            let planned = pattern.departures(row);
            // A vehicle can stay signed on to an old run while it is parked.
            let given_up = place.seen_at - planned[place.next_stop] > GIVEN_UP_S;
            if given_up || !place.changes_departure(&planned[..planned.len() - 1]) {
                continue;
            }
            let id = &feed.trips[trip as usize].trip_id;
            let key = (date, id.clone());
            if found.contains_key(&key) || mistaken.contains(&(trip, date)) {
                continue;
            }
            let update = TripUpdate {
                trip: TripRef {
                    trip_id: Some(id.clone()),
                    start_date: Some(date),
                    is_date_exact: true,
                    ..TripRef::default()
                },
                change: TripChange::Updated,
                calls: Vec::new(),
            };
            let previous = before.filter(|o| o.run(id, date).is_some_and(|r| r.source.is_none()));
            if let Some(run) = read_run(feed, &clock, &update, &places, previous, &mut mistaken) {
                let changed = |i| run.departures[i] != planned[i] && pattern.can_board(i);
                if !(0..planned.len() - 1).any(changed) {
                    continue;
                }
                found.insert(key, run);
            }
        }
        let runs: Vec<Run> = found.into_values().collect();

        let mut by_trip: HashMap<String, Vec<u32>> = HashMap::new();
        let mut replaced: HashMap<NaiveDate, Vec<bool>> = HashMap::new();
        let mut moved = Vec::new();
        for (index, run) in runs.iter().enumerate() {
            by_trip
                .entry(run.trip_id.clone())
                .or_default()
                .push(index as u32);
            if is_on_time(feed, run) {
                continue;
            }
            // An added run can stand in for one of the timetable.
            if let Some(&trip) = feed.trip_by_id.get(&run.trip_id) {
                replaced
                    .entry(run.date)
                    .or_insert_with(|| vec![false; feed.trips.len()])[trip as usize] = true;
            }
            if run.state != RealtimeState::Canceled {
                moved.push(index as u32);
            }
        }
        let patterns = group_runs(feed, &runs, moved, version);
        let mut boarding_patterns: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut alighting_patterns = boarding_patterns.clone();
        for (index, pattern) in (0..).zip(&patterns) {
            let run = &runs[pattern.runs[0] as usize];
            let last = run.stops.len() as u32 - 1;
            for (position, &stop) in (0..).zip(&run.stops) {
                let can_board = position < last && !run.no_pickup.contains(&position);
                let can_leave = position > 0 && !run.no_drop_off.contains(&position);
                for (map, is_possible) in [
                    (&mut boarding_patterns, can_board),
                    (&mut alighting_patterns, can_leave),
                ] {
                    if is_possible {
                        let list: &mut Vec<u32> = map.entry(stop).or_default();
                        if list.last() != Some(&index) {
                            list.push(index);
                        }
                    }
                }
            }
        }
        let vehicles: Vec<wire::Vehicle> = vehicles
            .into_values()
            .map(|v| wire_vehicle(feed, &clock, &by_trip, &runs, &mistaken, v))
            .collect();
        let alerts = Alerts::new(feed, &clock, snapshots.iter().flat_map(|s| &s.alerts));
        tracing::debug!(
            version,
            runs = runs.len(),
            unmatched,
            patterns = patterns.len(),
            vehicles = vehicles.len(),
            vehicles_on_a_trip = vehicles.iter().filter(|v| v.trip_id.is_some()).count(),
            alerts = alerts.len(),
            "real-time state"
        );
        Overlay {
            version,
            tz: clock.tz,
            runs,
            pattern_by_id: patterns
                .iter()
                .zip(0..)
                .map(|(p, index)| (p.pattern_id.clone(), index))
                .collect(),
            patterns,
            boarding_patterns,
            alighting_patterns,
            by_trip,
            replaced,
            left_out,
            vehicles,
            alerts,
            matched,
            unmatched,
        }
    }

    /// Unix time of the start of a service day.
    pub fn start_of(&self, date: NaiveDate) -> i64 {
        day_start(date, self.tz)
    }

    /// The run of a trip on one service date, if the real-time data has it.
    pub fn run(&self, trip_id: &str, date: NaiveDate) -> Option<&Run> {
        let runs = self.by_trip.get(trip_id)?;
        runs.iter()
            .map(|&r| &self.runs[r as usize])
            .find(|r| r.date == date)
    }

    /// The same, or as it was before the sources left it out.
    fn last_known(&self, trip_id: &str, date: NaiveDate) -> Option<&Run> {
        let is_it = |r: &&Run| r.date == date && r.trip_id == trip_id;
        self.run(trip_id, date).or_else(|| self.left_out.iter().find(is_it))
    }

    /// Every run of one service date, by `trip_id`.
    pub fn runs_on(&self, date: NaiveDate) -> &[Run] {
        let start = self.runs.partition_point(|r| r.date < date);
        let count = self.runs[start..].partition_point(|r| r.date == date);
        &self.runs[start..start + count]
    }

    /// The trips of the feed whose timetable does not hold on `date`.
    pub fn replaced_on(&self, date: NaiveDate) -> Option<&[bool]> {
        self.replaced.get(&date).map(Vec::as_slice)
    }

    /// Indices of the [`Overlay::patterns`] that can be boarded at `stop`, or
    /// left there with `alighting`.
    pub fn patterns_at(&self, stop: u32, alighting: bool) -> &[u32] {
        let patterns = if alighting {
            &self.alighting_patterns
        } else {
            &self.boarding_patterns
        };
        patterns.get(&stop).map_or(&[], Vec::as_slice)
    }
}

/// Service days and unix times in the timezone of the feed.
pub(super) struct Clock {
    tz: Tz,
    now: DateTime<Utc>,
}

impl Clock {
    pub(super) fn start_of(&self, date: NaiveDate) -> i64 {
        day_start(date, self.tz)
    }

    fn date_of(&self, at: i64) -> Option<NaiveDate> {
        date_of(at, self.tz)
    }
}

pub(crate) fn date_of(at: i64, tz: Tz) -> Option<NaiveDate> {
    Some(tz.timestamp_opt(at, 0).single()?.date_naive())
}

/// Unix time of second 0 of a service day: noon minus 12 hours.
pub(crate) fn day_start(date: NaiveDate, tz: Tz) -> i64 {
    let noon = date.and_hms_opt(12, 0, 0).expect("noon exists");
    let noon = tz
        .from_local_datetime(&noon)
        .earliest()
        .unwrap_or_else(|| tz.from_utc_datetime(&noon));
    (noon - Duration::hours(12)).timestamp()
}

/// The run of an update. One that is `mistaken` for the run of its vehicle goes there.
fn read_run(
    feed: &Feed,
    clock: &Clock,
    update: &TripUpdate,
    places: &HashMap<(u32, NaiveDate), (&str, Place)>,
    before: Option<&Overlay>,
    mistaken: &mut HashSet<(u32, NaiveDate)>,
) -> Option<Run> {
    if update.change == TripChange::Added {
        return added_run(feed, clock, update);
    }
    let (trip, date) = find_run(feed, clock, &update.trip)?;
    let mut run = timetable_run(feed, trip, date);
    // Nobody predicts times that early: the source means the run of another day.
    // That a stop will be skipped can be known long before.
    let starts_in = clock.start_of(date) + i64::from(run.departures[0]) - clock.now.timestamp();
    let is_prediction =
        update.change == TripChange::Updated && !update.calls.iter().any(|c| c.skipped);
    if is_prediction && !update.trip.is_date_exact && starts_in > MAX_OFFSET_S {
        return None;
    }
    match update.change {
        TripChange::Canceled => cancel(&mut run),
        _ => {
            let seen = places.get(&(trip, date));
            let place = seen.map(|&(_, place)| place);
            let before = before.and_then(|o| o.last_known(&run.trip_id, date));
            let before = before.filter(|b| b.trip == run.trip);
            let (pattern, row) = feed.timetable(trip);
            let planned = pattern.departures(row);
            let now = (clock.now.timestamp() - clock.start_of(date)) as ServiceTime;
            // Before its planned departure only the position tells that a run has left.
            let has_left = planned[0] <= now || place.is_some_and(|p| p.next_stop > 0);
            let kept = before.filter(|_| has_left);
            apply_calls(feed, clock, &mut run, &update.calls, place, kept);

            let to_come = run.departures.partition_point(|&t| t <= now).min(planned.len() - 1);
            let offset = run.departures[to_come] - planned[to_come];
            if is_ferry(feed, run.route) && offset.abs() > FERRY_OFFSET_S {
                mistaken.insert((trip, date));
                return None;
            }
            if !has_left {
                // It waits. What the source has before the timetable is as much later, up to
                // the timetable.
                let wait = planned[0] - run.departures[0];
                let times = run.arrivals.iter_mut().chain(&mut run.departures);
                for (time, &planned) in times.zip(pattern.arrivals(row).iter().chain(planned)) {
                    *time = planned.min(*time + wait).max(*time);
                }
            }
            let next = place.map_or(to_come, |p| p.next_stop);
            if let Some(before) = before.filter(|b| next_round(b, planned, next, now)) {
                return Some(before.clone());
            }
            // Without earlier times the end of a round can be taken for its start, and the
            // start for the end.
            let reached = place.map_or(0, |p| p.next_stop);
            run.reached = before.map_or(0, |b| b.reached.max(reached));
            let seen = seen.map(|&(vehicle_id, place)| (vehicle_id.to_string(), place));
            run.seen = seen.or_else(|| before?.seen.clone());
        }
    }
    Some(run)
}

/// The trip (its index) and the service date an update is about. An id that the
/// feed does not have can be the one of another version of it.
fn find_run(feed: &Feed, clock: &Clock, r: &TripRef) -> Option<(u32, NaiveDate)> {
    let trip = |t: u32| &feed.trips[t as usize];
    let runs_on = |t: u32, date| feed.calendar.runs_on(trip(t).service, date);
    let times = |t: u32| {
        let (pattern, row) = feed.timetable(t);
        (pattern.first_departure(row), pattern.last_arrival(row))
    };
    // Seconds from now to the run: 0 when it is under way.
    let distance = |(t, date): (u32, NaiveDate)| {
        let (first, last) = times(t);
        let since_start = clock.now.timestamp() - clock.start_of(date);
        (i64::from(first) - since_start)
            .max(since_start - i64::from(last))
            .max(0)
    };
    let known = r.trip_id.as_ref().and_then(|id| feed.trip_by_id.get(id));
    let on = |date| {
        if let Some(&trip) = known {
            return runs_on(trip, date).then_some((trip, date));
        }
        // Without a known id the rest must name one trip.
        let start = r.start_time?;
        let route = feed.route_index(r.route_id.as_deref()?)?;
        let trips = &feed.route_trips[route as usize];
        let is_direction =
            |t: u32| r.direction_id.is_none() || trip(t).direction_id == r.direction_id;
        let first = trips.partition_point(|&t| times(t).0 < start);
        let mut found = trips[first..]
            .iter()
            .copied()
            .take_while(|&t| times(t).0 == start)
            .filter(|&t| is_direction(t) && runs_on(t, date));
        let trip = found.next()?;
        found.next().is_none().then_some((trip, date))
    };
    if let Some(date) = r.start_date {
        if r.is_date_exact {
            return on(date);
        }
        // Some sources give a run that starts after 24:00 the date of the
        // calendar, a day after its service date.
        let before = date.pred_opt().and_then(on);
        let is_meant = |run: &(u32, NaiveDate)| times(run.0).0 >= DAY && distance(*run) <= NEAR_S;
        return before.filter(is_meant).or_else(|| on(date));
    }
    known?;
    let today = clock.now.with_timezone(&clock.tz).date_naive();
    [Some(today), today.pred_opt(), today.succ_opt()]
        .into_iter()
        .flatten()
        .filter_map(on)
        .filter(|&run| distance(run) <= MAX_OFFSET_S)
        .min_by_key(|&run| distance(run))
}

/// A vehicle with the ids that the feed or an added run has.
fn wire_vehicle(
    feed: &Feed,
    clock: &Clock,
    by_trip: &HashMap<String, Vec<u32>>,
    runs: &[Run],
    mistaken: &HashSet<(u32, NaiveDate)>,
    v: &Vehicle,
) -> wire::Vehicle {
    let found = v.trip.as_ref().and_then(|r| {
        let named = r.trip_id.as_ref().and_then(|id| by_trip.get(id));
        let mut named = named.into_iter().flatten().map(|&r| &runs[r as usize]);
        let is_added = |run: &&Run| {
            run.trip.is_none() && r.start_date.is_none_or(|date| date == run.date)
        };
        if let Some(run) = named.find(is_added) {
            return Some((&run.trip_id, run.route, Some(run.date)));
        }
        if let Some((t, date)) = find_run(feed, clock, r) {
            if mistaken.contains(&(t, date)) {
                return None;
            }
            let trip = &feed.trips[t as usize];
            return Some((&trip.trip_id, trip.route, Some(date)));
        }
        let id = r.trip_id.as_ref()?;
        let &trip = feed.trip_by_id.get(id)?;
        Some((id, feed.trips[trip as usize].route, None))
    });
    let route = found.map(|(_, route, _)| route);
    let stated = || feed.route_index(v.trip.as_ref()?.route_id.as_deref()?);
    wire::Vehicle {
        vehicle_id: v.vehicle_id.clone(),
        label: v.label.clone(),
        lat: v.lat,
        lon: v.lon,
        bearing: v.bearing,
        route_id: route
            .or_else(stated)
            .map(|r| feed.routes[r as usize].route_id.clone()),
        trip_id: found.map(|(id, ..)| id.clone()),
        service_date: found.and_then(|(.., date)| date),
        stop_id: v.stop_id.clone().filter(|id| feed.stop_by_id.contains_key(id)),
        measured_at: v.measured_at,
    }
}

fn is_ferry(feed: &Feed, route: u32) -> bool {
    feed.routes[route as usize].mode == Mode::Ferry
}

fn timetable_run(feed: &Feed, index: u32, date: NaiveDate) -> Run {
    let trip = &feed.trips[index as usize];
    let (pattern, row) = feed.timetable(index);
    Run {
        trip_id: trip.trip_id.clone(),
        date,
        trip: Some(index),
        state: RealtimeState::Scheduled,
        reached: 0,
        seen: None,
        said_at: 0,
        source: None,
        route: trip.route,
        direction_id: trip.direction_id,
        headsign: trip.headsign.clone(),
        stops: pattern.stops.clone(),
        arrivals: pattern.arrivals(row).to_vec(),
        departures: pattern.departures(row).to_vec(),
        stop_states: vec![RealtimeState::Scheduled; pattern.stops.len()],
        no_pickup: pattern.no_pickup.clone(),
        no_drop_off: pattern.no_drop_off.clone(),
    }
}

fn cancel(run: &mut Run) {
    run.state = RealtimeState::Canceled;
    run.stop_states.fill(RealtimeState::Canceled);
}

/// A vehicle that has gone back to a stop long past is on its next round.
fn next_round(run: &Run, planned: &[ServiceTime], next: usize, now: ServiceTime) -> bool {
    run.reached > next + 1 && now - planned[next].max(run.departures[next]) > AGAIN_S
}

/// A run that its source has lost while it waits at its first stop: it leaves in a minute.
fn wait_at_first_stop(feed: &Feed, clock: &Clock, run: &mut Run) {
    let (Some(trip), Some((_, place))) = (run.trip, &run.seen) else { return };
    let (pattern, row) = feed.timetable(trip);
    let planned = pattern.first_departure(row);
    let on_clock = |at: i64| (at - clock.start_of(run.date)) as ServiceTime;
    let now = on_clock(clock.now.timestamp());
    let is_waiting = run.reached == 0
        && place.next_stop == 0
        && place.leaves_at.is_some()
        && i64::from(on_clock(run.said_at) - place.seen_at) <= POSITION_AGE_S
        && now - planned <= GIVEN_UP_S;
    let late = now + WAIT_S - run.departures[0];
    if !is_waiting || late <= 0 {
        return;
    }
    for time in run.departures.iter_mut().chain(&mut run.arrivals[1..]) {
        *time += late;
    }
    for state in run.stop_states.iter_mut().filter(|s| **s == RealtimeState::Scheduled) {
        *state = RealtimeState::Updated;
    }
}

/// Whether the timetable still tells when and where the run stops.
fn is_on_time(feed: &Feed, run: &Run) -> bool {
    let Some((pattern, row)) = run.trip.map(|t| feed.timetable(t)) else {
        return false;
    };
    !run.stop_states.contains(&RealtimeState::Canceled)
        && run.stops == pattern.stops
        && run.arrivals == pattern.arrivals(row)
        && run.departures == pattern.departures(row)
}

/// Where the vehicle of a run was. Times are on the clock of the run.
#[derive(Debug, Clone, Copy)]
struct Place {
    /// `[lon, lat]`
    point: [f64; 2],
    /// The position in the trip of the stop where it was, or else was on its way to.
    next_stop: usize,
    seen_at: ServiceTime,
    /// Before this it does not leave `next_stop`, if it was there.
    leaves_at: Option<ServiceTime>,
    /// Before this it is not at the stop that it comes to next.
    comes_at: Option<ServiceTime>,
}

impl Place {
    /// The departures are in order. Only the last stop behind the vehicle and the
    /// next two can force a change. The caller leaves out the terminal.
    fn changes_departure(self, times: &[ServiceTime]) -> bool {
        let next = self.next_stop;
        let ahead = next + usize::from(self.leaves_at.is_some());
        let earlier = |i, at| times.get(i).is_some_and(|&t| t < at);
        next > 0 && times[next - 1] > self.seen_at
            || earlier(next, self.leaves_at.unwrap_or(self.seen_at))
            || self.comes_at.is_some_and(|at| earlier(ahead, at + STAND_S))
    }
}

/// Some sources name the last stop until the vehicle is at the next one or longer, others
/// the next one while it is still at the last: its coordinates decide, with those before.
fn place_of(
    feed: &Feed,
    clock: &Clock,
    (trip, date): (u32, NaiveDate),
    vehicle: &Vehicle,
    before: Option<&Overlay>,
) -> Option<Place> {
    let seen_at = vehicle.measured_at.min(clock.now.timestamp()) - clock.start_of(date);
    let seen_at = seen_at as ServiceTime;
    let (pattern, row) = feed.timetable(trip);
    let trip = &feed.trips[trip as usize];
    let planned = pattern.departures(row);
    let known = before.and_then(|o| o.last_known(&trip.trip_id, date));
    let known = known.filter(|k| k.stops.len() == planned.len());
    let last = known.and_then(|k| k.seen.as_ref());
    let is_fresh = |place: &Place| i64::from(seen_at - place.seen_at) <= POSITION_AGE_S;
    let last = last.filter(|(id, place)| *id == vehicle.vehicle_id && is_fresh(place));
    let last = last.map(|&(_, place)| place);
    if last.is_some_and(|l| l.seen_at == seen_at) {
        return last;
    }
    let departures = known.map_or(planned, |k| &k.departures);
    let last_stop = last.map(|l| l.next_stop);
    let named = position_in_trip(feed, trip, vehicle, seen_at, departures, last_stop);
    // Without a stop of the trip it goes on from its last place.
    let named = named.or(last_stop)?;
    let point = |i: usize| {
        let stop = &feed.stops[pattern.stops[i] as usize].stop;
        [stop.lon, stop.lat]
    };
    let here = [vehicle.lon, vehicle.lat];
    let to = |i: usize| metres(point(i), here);
    let is_at = |i: usize| to(i) <= AT_STOP_M;
    // It does not go back.
    let last_stop = last_stop.filter(|&l| l <= named + BEHIND && !is_at(named));
    let by_source = named;
    let named = by_source.max(last_stop.unwrap_or(0));
    // How much longer the way between a stop and `named` is by the vehicle, without the
    // part from there to `named`.
    let detour = |i: usize| to(i) - metres(point(i), point(named));
    // On its way to a stop before `named` it can come by there without serving it yet.
    let has_passed =
        || last.is_some_and(|l| l.next_stop >= named && passes(l.point, here, point(named)));
    let is_beyond = || match named {
        // It can come from anywhere to its first stop.
        0 => planned[0] <= seen_at && (detour(1) < 0.0 || has_passed()),
        // Wrong where a line turns back, and ahead of the source it would go wrong again
        // with every position.
        _ => named == by_source && detour(named + 1) < detour(named - 1) || has_passed(),
    };
    let next_stop = if is_at(named) {
        named
    } else if named > 0 && is_at(named - 1) {
        named - 1
    } else {
        named + usize::from(named + 1 < planned.len() && is_beyond())
    };
    if planned[next_stop] - seen_at > TOO_EARLY_S {
        return None;
    }
    let waits = next_stop == 0 || is_ferry(feed, trip.route);
    let leaves_at = seen_at + if waits { WAIT_S } else { 0 };
    let leaves_at = is_at(next_stop).then_some(leaves_at);
    // The rest of the way takes as long as in the timetable, between a minute and the time
    // at the highest speed: how late it is the source knows better, and the times of some
    // timetables are whole minutes.
    let next = next_stop + usize::from(leaves_at.is_some());
    // To its first stop only a vehicle that comes nearer is on its way: others stand or run
    // elsewhere, some for hours, and the source has them on this run.
    let comes_nearer = || last.is_some_and(|l| metres(l.point, point(0)) - to(0) >= NEARER_M);
    let comes_at = (next < planned.len() && (next > 0 || comes_nearer())).then(|| {
        let fastest = to(next) / FASTEST_MPS;
        let time = if next == 0 {
            fastest
        } else {
            let time = pattern.arrivals(row)[next] - planned[next - 1];
            f64::from(time) * to(next) / (to(next) + to(next - 1)).max(1.0)
        };
        seen_at + time.clamp(fastest.min(60.0), fastest.max(60.0)) as ServiceTime
    });
    Some(Place {
        point: here,
        next_stop,
        seen_at,
        leaves_at,
        comes_at,
    })
}

/// Whether the straight way from `a` to `b` leads by a stop.
fn passes(a: [f64; 2], b: [f64; 2], stop: [f64; 2]) -> bool {
    let (way, from_a, from_b) = (metres(a, b), metres(a, stop), metres(b, stop));
    // Where the nearest point of it is, from 0 at `a` to 1 at `b`.
    let part = (way * way + from_a * from_a - from_b * from_b) / (2.0 * way * way).max(1.0);
    let at = |i: usize| a[i] + part.clamp(0.0, 1.0) * (b[i] - a[i]);
    metres([at(0), at(1)], stop) <= AT_STOP_M
}

/// The position in its trip of the stop that a vehicle names. `departures` are the
/// best known ones, `last` is the stop where it was or was on its way to.
fn position_in_trip(
    feed: &Feed,
    trip: &TripRec,
    vehicle: &Vehicle,
    seen_at: ServiceTime,
    departures: &[ServiceTime],
    last: Option<usize>,
) -> Option<usize> {
    let stops = &feed.patterns[trip.pattern as usize].stops;
    let id = vehicle.stop_id.as_deref();
    let is_there =
        |&i: &usize| i < stops.len() && id.is_none_or(|id| feed.stop_id(stops[i]) == id);
    let by_sequence = vehicle.stop_sequence.and_then(|s| trip.position_of(s)).filter(is_there);
    by_sequence.or_else(|| {
        id?;
        // The run can come there twice, as at both ends of a round.
        let visits = (0..stops.len()).filter(is_there);
        // Of two visits close to each other the times do not tell which one it is. A last
        // stop can be the wrong end of the round.
        let last = last.filter(|l| l + 1 < stops.len());
        let near = last.and_then(|l| {
            let near = visits.clone().filter(|i| i.abs_diff(l) <= BEHIND);
            near.min_by_key(|i| i.abs_diff(l))
        });
        near.or_else(|| visits.min_by_key(|&i| (departures[i] - seen_at).abs()))
    })
}

/// Predicted times for a run of the timetable: a stop without a prediction has
/// the delay of the last one before it, and gives way to the next one. Times never
/// go back along the run.
///
/// Sources leave out the stops that the vehicle has passed, but some also those
/// whose predicted time has gone by with the vehicle still on its way. So, once a
/// run has left, a stop before the first prediction keeps the time that it had
/// `before`, which is the last prediction of its own. `place` limits every time, also a
/// prediction: the vehicle left the stops behind it before it was seen, and leaves the
/// one where it was and comes to those ahead after that. While it waits at a stop the
/// next ones become as late, and to the next one it needs the time for the way.
fn apply_calls(
    feed: &Feed,
    clock: &Clock,
    run: &mut Run,
    calls: &[CallUpdate],
    place: Option<Place>,
    before: Option<&Run>,
) {
    let next_stop = place.map(|p| p.next_stop);
    let day_start = clock.start_of(run.date);
    let now = (clock.now.timestamp() - day_start) as ServiceTime;
    let predict = |prediction: Option<Prediction>, scheduled: ServiceTime| {
        let delay = match prediction? {
            Prediction::At(at) => at - day_start - i64::from(scheduled),
            Prediction::Delay(delay) => i64::from(delay),
        };
        (delay.abs() <= MAX_OFFSET_S).then_some(delay as ServiceTime)
    };
    let count = run.stops.len();
    // Without a position the vehicle has passed the stops whose time has gone by.
    let passed = before.map_or(0, |b| b.departures.partition_point(|&t| t <= now));
    let reached = next_stop.unwrap_or(passed);
    let mut updates: Vec<Option<&CallUpdate>> = vec![None; count];
    let mut next = 0;
    for call in calls {
        if let Some(position) = position_of(feed, run, call, next, reached) {
            updates[position] = Some(call);
            next = position + usize::from(call.stop_sequence.is_some() || call.stop_id.is_some());
        }
    }

    let predicted = |i: usize, update: Option<&CallUpdate>| {
        let call = update.filter(|c| !c.skipped)?;
        let at = |p, scheduled| Some(scheduled + predict(p, scheduled)?);
        at(call.arrival, run.arrivals[i]).or(at(call.departure, run.departures[i]))
    };
    // Some sources keep old predictions behind the vehicle.
    if let Some(place) = place {
        for (i, update) in updates.iter_mut().enumerate().take(place.next_stop) {
            *update = update.filter(|u| predicted(i, Some(u)) <= Some(place.seen_at));
        }
    }
    // NO_DATA withdraws predictions only from the vehicle on. A stop
    // behind it keeps the last time the source gave for it.
    let no_data = |u: &CallUpdate| !u.skipped && u.arrival.is_none() && u.departure.is_none();
    let withdrawn = |i: usize| i >= reached && updates[i].is_some_and(no_data);
    let first = (0..count).find(|&i| withdrawn(i) || predicted(i, updates[i]).is_some());
    let first = first.unwrap_or(next_stop.map_or(passed, |next| next + 1));

    let is_ferry = is_ferry(feed, run.route);
    // Arrival and departure of every stop in one list.
    let mut times = Vec::with_capacity(2 * count);
    let mut is_predicted = Vec::with_capacity(2 * count);
    let mut delay: Option<ServiceTime> = None;
    for (i, update) in updates.iter().enumerate() {
        let scheduled = [run.arrivals[i], run.departures[i]];
        let predictions = match update {
            None => [None, None],
            Some(call) if call.skipped => {
                run.stop_states[i] = RealtimeState::Canceled;
                [None, None]
            }
            Some(call) => {
                let known = [
                    predict(call.arrival, scheduled[0]),
                    predict(call.departure, scheduled[1]),
                ];
                if withdrawn(i) {
                    delay = None;
                }
                if let Some(stop) = other_platform(feed, run.stops[i], call) {
                    run.stops[i] = stop;
                    run.stop_states[i] = RealtimeState::Updated;
                }
                known
            }
        };
        let mut kept = None;
        if let Some(before) = before.filter(|_| i < first) {
            kept = Some([before.arrivals[i], before.departures[i]]);
            // Also when the last prediction was that it is on time.
            let was_live = before.stop_states[i] == RealtimeState::Updated;
            if was_live && run.stop_states[i] == RealtimeState::Scheduled {
                run.stop_states[i] = RealtimeState::Updated;
            }
        }
        for (n, prediction) in predictions.into_iter().enumerate() {
            delay = prediction.or(delay);
            if delay.is_some() && run.stop_states[i] == RealtimeState::Scheduled {
                run.stop_states[i] = RealtimeState::Updated;
            }
            let mut time = match (kept, delay) {
                (Some(kept), None) => kept[n],
                // The vehicle still waits at a stop before.
                (Some(kept), Some(delay)) => kept[n].max(scheduled[n] + delay),
                (None, _) => scheduled[n] + delay.unwrap_or(0),
            };
            match place {
                Some(p) if i < p.next_stop => time = time.min(p.seen_at),
                Some(Place { next_stop, leaves_at: Some(leaves_at), .. }) if i == next_stop => {
                    if n == 1 && time < leaves_at {
                        time = leaves_at;
                        // So the stops after it are as late, until the next prediction.
                        delay = Some(time - scheduled[n]);
                    }
                }
                Some(p) => {
                    time = time.max(p.seen_at);
                    // Without stop predictions the next arrival also tells
                    // how late the vehicle is at the stops after it.
                    let ahead = p.next_stop + usize::from(p.leaves_at.is_some());
                    if calls.is_empty() && i == ahead && n == 0 {
                        if let Some(at) = p.comes_at.filter(|&at| at > time) {
                            time = at;
                            delay = Some(at - scheduled[n]);
                        }
                    }
                }
                None => {}
            }
            times.push(time);
            is_predicted.push(prediction.is_some());
        }
    }
    // A time that is only derived gives way to the prediction after it.
    for i in (0..times.len() - 1).rev().filter(|&i| !is_predicted[i]) {
        times[i] = times[i].min(times[i + 1]);
    }
    // But a vehicle that is still at a stop has not left it, and one on its way to a stop
    // is not there, whatever comes after.
    if let Some(p) = place {
        let mut limit = |i: usize, earliest: ServiceTime| {
            if let Some(time) = times.get_mut(i) {
                *time = (*time).max(earliest);
            }
        };
        // A ferry waits also when a fresh prediction has it leave earlier.
        if is_ferry {
            for i in p.next_stop..count - 1 {
                if run.stop_states[i] != RealtimeState::Canceled {
                    limit(2 * i + 1, run.departures[i] - EARLY_FERRY_S);
                }
            }
        }
        if let Some(leaves_at) = p.leaves_at {
            limit(2 * p.next_stop + 1, leaves_at);
        }
        if let Some(comes_at) = p.comes_at {
            let next = 2 * (p.next_stop + usize::from(p.leaves_at.is_some()));
            limit(next, comes_at);
            limit(next + 1, comes_at + STAND_S);
        }
    }
    for i in 1..times.len() {
        times[i] = times[i].max(times[i - 1]);
    }
    for (i, pair) in times.chunks_exact(2).enumerate() {
        let is_moved = [run.arrivals[i], run.departures[i]] != *pair;
        if is_moved && run.stop_states[i] == RealtimeState::Scheduled {
            run.stop_states[i] = RealtimeState::Updated;
        }
        (run.arrivals[i], run.departures[i]) = (pair[0], pair[1]);
    }

    let is_skipped = |i: &u32| run.stop_states[*i as usize] == RealtimeState::Canceled;
    let skipped: Vec<u32> = (0..count as u32).filter(is_skipped).collect();
    if skipped.len() + 2 > count {
        return cancel(run);
    }
    let last = count as u32 - 1;
    restrict(&mut run.no_pickup, skipped.iter().filter(|&&i| i != last));
    restrict(&mut run.no_drop_off, skipped.iter().filter(|&&i| i != 0));
    if run.stop_states.iter().any(|s| *s != RealtimeState::Scheduled) {
        run.state = RealtimeState::Updated;
    }
}

fn restrict<'a>(positions: &mut Vec<u32>, more: impl Iterator<Item = &'a u32>) {
    positions.extend(more);
    positions.sort_unstable();
    positions.dedup();
}

/// The stop an update is about, at `next` or after it. When the sequence
/// number and the stop disagree, an assigned platform goes by the number,
/// even on a trip that calls there again. Otherwise the stop counts when
/// known: the number may come from another version of the trip.
/// A trip delay without a stop applies at `reached`.
fn position_of(
    feed: &Feed,
    run: &Run,
    call: &CallUpdate,
    next: usize,
    reached: usize,
) -> Option<usize> {
    let trip: &TripRec = &feed.trips[run.trip? as usize];
    let is_stop = |i: usize, id: &str| feed.stop_id(run.stops[i]) == id;
    let by_sequence = call
        .stop_sequence
        .and_then(|s| trip.position_of(s))
        .filter(|i| (next..run.stops.len()).contains(i));
    match (&call.stop_id, by_sequence) {
        (Some(id), Some(i))
            if is_stop(i, id)
                || call.is_assigned && other_platform(feed, run.stops[i], call).is_some() =>
        {
            Some(i)
        }
        (Some(id), _) => (next..run.stops.len())
            .find(|&i| is_stop(i, id))
            .or(by_sequence.filter(|&i| {
                !feed.stop_by_id.contains_key(id)
                    || other_platform(feed, run.stops[i], call).is_some()
            })),
        (None, _) if call.stop_sequence.is_some() => by_sequence,
        (None, _) => (next == 0 && reached < run.stops.len()).then_some(reached),
    }
}

/// The stop of `call` when it is another platform of the station of `planned`.
fn other_platform(feed: &Feed, planned: u32, call: &CallUpdate) -> Option<u32> {
    let &stop = feed.stop_by_id.get(call.stop_id.as_deref()?)?;
    let station = |s: u32| feed.stops[s as usize].stop.parent_station.as_deref();
    let is_platform = feed.stops[stop as usize].is_boarding && station(stop).is_some();
    (stop != planned && is_platform && station(stop) == station(planned)).then_some(stop)
}

/// A run that the timetable does not have: at least two known stops with
/// absolute times, on a known route.
fn added_run(feed: &Feed, clock: &Clock, update: &TripUpdate) -> Option<Run> {
    let trip_id = update.trip.trip_id.clone()?;
    let planned = feed.trip_by_id.get(&trip_id);
    let planned = planned.map(|&t| &feed.trips[t as usize]);
    let route = match &update.trip.route_id {
        Some(id) => feed.route_index(id)?,
        None => planned?.route,
    };
    let at = |prediction| match prediction {
        Some(Prediction::At(at)) if at > 0 => Some(at),
        _ => None,
    };
    let mut stops = Vec::new();
    let mut times: Vec<i64> = Vec::new();
    for call in update.calls.iter().filter(|c| !c.skipped) {
        let stop = call.stop_id.as_ref().and_then(|id| feed.stop_by_id.get(id));
        let stop = stop.filter(|&&s| feed.stops[s as usize].is_boarding);
        let (arrival, departure) = (at(call.arrival), at(call.departure));
        if let (Some(&stop), Some(first)) = (stop, arrival.or(departure)) {
            stops.push(stop);
            times.extend([first, departure.unwrap_or(first)]);
        }
    }
    if stops.len() < 2 {
        return None;
    }
    for i in 1..times.len() {
        times[i] = times[i].max(times[i - 1]);
    }
    // Every service date with a changed run costs memory.
    if (times[0] - clock.now.timestamp()).abs() > i64::from(3 * DAY) {
        return None;
    }
    // It can stand in for a run of the timetable, which has its date.
    let date = find_run(feed, clock, &update.trip)
        .map(|(_, date)| date)
        .or(update.trip.start_date)
        .or_else(|| clock.date_of(times[0]))?;
    let start = clock.start_of(date);
    let times: Vec<ServiceTime> = times
        .into_iter()
        .map(|t| i32::try_from(t - start).ok().filter(|t| t.abs() <= 3 * DAY))
        .collect::<Option<_>>()?;
    let last_stop = &feed.stops[stops[stops.len() - 1] as usize].stop;
    Some(Run {
        trip_id,
        date,
        trip: None,
        state: RealtimeState::Added,
        reached: 0,
        seen: None,
        said_at: 0,
        source: None,
        route,
        direction_id: update
            .trip
            .direction_id
            .or_else(|| planned?.direction_id),
        headsign: planned
            .and_then(|t| t.headsign.clone())
            .or_else(|| Some(last_stop.name.clone())),
        arrivals: times.iter().step_by(2).copied().collect(),
        departures: times.iter().skip(1).step_by(2).copied().collect(),
        stop_states: vec![RealtimeState::Added; stops.len()],
        stops,
        no_pickup: Vec::new(),
        no_drop_off: Vec::new(),
    })
}

/// Groups the runs `moved` into patterns in which no run overtakes another,
/// whatever their service dates.
fn group_runs(feed: &Feed, runs: &[Run], mut moved: Vec<u32>, version: u32) -> Vec<RunPattern> {
    let run = |r: u32| &runs[r as usize];
    // Seconds on one clock for all dates, the one on which the core compares
    // them: a service day is 86,400 s after the one before (contract 2.6).
    let shift = |r: u32| i64::from(run(r).date.num_days_from_ce()) * i64::from(DAY);
    moved.sort_by_key(|&r| (shift(r) + i64::from(run(r).departures[0]), &run(r).trip_id));
    let precedes = |a: u32, b: u32| {
        let (a, b, shift) = (run(a), run(b), shift(b) - shift(a));
        let ordered = |a: &[i32], b: &[i32]| {
            let mut pairs = a.iter().zip(b);
            pairs.all(|(&a, &b)| i64::from(a) <= i64::from(b) + shift)
        };
        ordered(&a.departures, &b.departures) && ordered(&a.arrivals, &b.arrivals)
    };
    type Key<'a> = (u32, Option<u8>, [&'a [u32]; 3]);
    let mut groups: BTreeMap<Key, Vec<Vec<u32>>> = BTreeMap::new();
    for r in moved {
        let lists = [&run(r).stops, &run(r).no_pickup, &run(r).no_drop_off];
        let key = (run(r).route, run(r).direction_id, lists.map(Vec::as_slice));
        let lanes = groups.entry(key).or_default();
        // The runs come by first departure: only the last one of a lane counts.
        match lanes.iter_mut().find(|l| precedes(l[l.len() - 1], r)) {
            Some(lane) => lane.push(r),
            None => lanes.push(vec![r]),
        }
    }
    groups
        .into_iter()
        .flat_map(|((route, ..), lanes)| lanes.into_iter().map(move |runs| (route, runs)))
        .enumerate()
        .map(|(n, (route, runs))| RunPattern {
            pattern_id: format!("{}:rt{version}.{n}", feed.routes[route as usize].route_id),
            runs,
        })
        .collect()
}
