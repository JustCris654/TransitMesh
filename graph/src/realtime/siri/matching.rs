//! From the ids and times of a SIRI document to the stops, routes and trips of
//! the static feed.

use std::collections::HashMap;

use chrono::{DateTime, Days, NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;

use crate::feed::{Feed, PatternRec, DAY};
use crate::realtime::overlay;

/// Planned times this near are the same: some documents leave out the seconds.
pub const SAME_TIME_S: i64 = 60;
/// A time this far from the timetable is about another day.
pub const SAME_DAY_S: i64 = DAY as i64 / 2;

/// One run of a trip of the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub trip: u32,
    pub date: NaiveDate,
}

/// One call as the document tells it. Unix times in seconds.
#[derive(Debug, Clone, Default)]
pub struct Call {
    pub stop: Option<u32>,
    pub aimed_arrival: Option<i64>,
    pub aimed_departure: Option<i64>,
    /// What happened, else what is expected.
    pub arrival: Option<i64>,
    pub departure: Option<i64>,
    pub is_cancelled: bool,
}

impl Call {
    fn aimed(&self) -> Option<i64> {
        self.aimed_departure.or(self.aimed_arrival)
    }
}

/// Lookups that the feed does not have, built once.
pub struct Matcher {
    tz: Tz,
    stops: LocalIds,
    trips: LocalIds,
    routes: LocalIds,
    /// Those with routes, sorted.
    agency_ids: Vec<String>,
    agencies: LocalIds,
    /// In lower case.
    route_names: HashMap<String, Vec<u32>>,
}

/// Who assigned an id, if it says so, and its index. By [`local_id`] in lower
/// case.
type LocalIds = HashMap<String, Vec<(Option<String>, u32)>>;

impl Matcher {
    pub fn new(feed: &Feed) -> Matcher {
        let mut route_names: HashMap<String, Vec<u32>> = HashMap::new();
        for (i, route) in feed.routes.iter().enumerate() {
            if let Some(name) = &route.short_name {
                route_names
                    .entry(name.to_lowercase())
                    .or_default()
                    .push(i as u32);
            }
        }
        let agency_ids = feed.routes.iter().filter_map(|r| r.agency_id.clone());
        let mut agency_ids: Vec<String> = agency_ids.collect();
        agency_ids.sort_unstable();
        agency_ids.dedup();
        Matcher {
            agencies: by_local_id(agency_ids.iter().map(String::as_str)),
            agency_ids,
            tz: feed.info.timezone.parse().unwrap_or(Tz::UTC),
            stops: by_local_id(feed.stops.iter().map(|s| s.stop.stop_id.as_str())),
            trips: by_local_id(feed.trips.iter().map(|t| t.trip_id.as_str())),
            routes: by_local_id(feed.routes.iter().map(|r| r.route_id.as_str())),
            route_names,
        }
    }

    pub fn stop(&self, feed: &Feed, id: &str) -> Option<u32> {
        find(|id| feed.stop_by_id.get(id).copied(), &self.stops, id)
    }

    pub fn trip(&self, feed: &Feed, id: &str) -> Option<u32> {
        find(|id| feed.trip_by_id.get(id).copied(), &self.trips, id)
    }

    pub fn agency(&self, id: &str) -> Option<&str> {
        let by_id = |id: &str| {
            let found = self.agency_ids.binary_search_by(|a| a.as_str().cmp(id));
            found.ok().map(|a| a as u32)
        };
        let agency = find(by_id, &self.agencies, id)?;
        Some(&self.agency_ids[agency as usize])
    }

    /// The routes behind a `LineRef`: the one with that id, else those with that
    /// number or with the published `name`.
    pub fn routes(&self, feed: &Feed, line: &str, name: Option<&str>) -> Vec<u32> {
        let id_of = |route: u32| feed.routes[route as usize].route_id.as_str();
        let by_id = |id: &str| {
            let found = feed
                .routes
                .binary_search_by(|r| r.route_id.as_str().cmp(id));
            found.ok().map(|r| r as u32)
        };
        if let Some(route) = find(by_id, &self.routes, line) {
            return vec![route];
        }
        // Another operator has lines with the same numbers.
        let (authority, number) = local_id(line).unwrap_or((None, line.into()));
        let is_ours = |&route: &u32| {
            local_id(id_of(route)).is_none_or(|(ours, _)| is_same(&ours, &authority))
        };
        let names = [Some(number.as_str()), name].into_iter().flatten();
        let mut routes = names
            .filter_map(|name| self.route_names.get(&name.to_lowercase()))
            .map(|routes| routes.iter().copied().filter(is_ours).collect::<Vec<u32>>());
        routes.find(|r| !r.is_empty()).unwrap_or_default()
    }

    /// Of routes with the same number, the one that serves most of the calls.
    pub fn route_of(&self, feed: &Feed, routes: &[u32], calls: &[Call]) -> Option<u32> {
        if let [route] = routes {
            return Some(*route);
        }
        let served = |route: u32| {
            let patterns = || feed.patterns.iter().filter(|p| p.route == route);
            let is_served = |stop: u32| patterns().any(|p| p.stops.contains(&stop));
            let stops = calls.iter().filter_map(|c| c.stop);
            stops.filter(|&stop| is_served(stop)).count()
        };
        let served = routes.iter().map(|&route| (served(route), route));
        let best = served.rev().max_by_key(|(count, _)| *count)?;
        (best.0 > 0).then_some(best.1)
    }

    /// Unix time of an ISO 8601 timestamp; without an offset it is local time.
    pub fn time(&self, text: &str) -> Option<i64> {
        if let Ok(time) = DateTime::parse_from_rfc3339(text) {
            return Some(time.timestamp());
        }
        let local: NaiveDateTime = text.parse().ok()?;
        let time = self.tz.from_local_datetime(&local).earliest()?;
        Some(time.timestamp())
    }

    pub fn date_of(&self, time: i64) -> Option<NaiveDate> {
        overlay::date_of(time, self.tz)
    }

    pub fn day_start(&self, date: NaiveDate) -> i64 {
        overlay::day_start(date, self.tz)
    }

    /// The run of `trip` on the service day `date`, or on the day before or
    /// after when the first planned time, else the first predicted one, is
    /// nearer to that. `None`: a planned time is `limit` seconds or more away.
    pub fn run_of(
        &self,
        feed: &Feed,
        trip: u32,
        date: NaiveDate,
        calls: &[Call],
        limit: i64,
    ) -> Option<Run> {
        let (pattern, row) = timetable(feed, trip);
        let service = feed.trips[trip as usize].service;
        let runs_on = |day: &NaiveDate| feed.calendar.runs_on(service, *day);
        let predicted = || {
            calls.iter().find_map(|c| {
                let call = Call {
                    aimed_arrival: c.arrival,
                    aimed_departure: c.departure,
                    ..c.clone()
                };
                call.aimed().map(|_| (call, SAME_DAY_S))
            })
        };
        let planned = calls.iter().find(|c| c.aimed().is_some());
        let Some((call, limit)) = planned.map(|c| (c.clone(), limit)).or_else(predicted) else {
            // A run after 24:00 can have the date of the calendar here.
            let night = date.pred_opt();
            let night = night.filter(|_| pattern.first_departure(row) >= DAY);
            let mut days = [Some(date), night].into_iter().flatten();
            return days.find(runs_on).map(|date| Run { trip, date });
        };
        let position = pattern
            .stops
            .iter()
            .position(|&s| same_stop(feed, s, call.stop));
        let distance = |day| {
            distance(
                pattern,
                row,
                position.unwrap_or(0),
                self.day_start(day),
                &call,
            )
        };
        [Some(date), date.pred_opt(), date.succ_opt()]
            .into_iter()
            .flatten()
            .filter(runs_on)
            .filter_map(|day| Some((distance(day)?, day)))
            .filter(|&(distance, _)| distance < limit)
            .min()
            .map(|(_, date)| Run { trip, date })
    }

    /// The only run on `routes` whose timetable has more than half of the calls.
    pub fn run_like(
        &self,
        feed: &Feed,
        routes: &[u32],
        date: NaiveDate,
        calls: &[Call],
    ) -> Option<Run> {
        let first = calls.iter().find_map(Call::aimed)?;
        let last = calls.iter().rev().find_map(Call::aimed)?;
        let mut best = (calls.len() / 2, None);
        for day in (0..3).filter_map(|n| date.pred_opt()?.checked_add_days(Days::new(n))) {
            let active = feed.calendar.active_services(day);
            let start = self.day_start(day);
            for &trip in routes.iter().flat_map(|&r| &feed.route_trips[r as usize]) {
                let (pattern, row) = timetable(feed, trip);
                let is_apart = last < start + pattern.first_departure(row) as i64 - SAME_TIME_S
                    || first > start + pattern.last_arrival(row) as i64 + SAME_TIME_S;
                if !active[feed.trips[trip as usize].service as usize] || is_apart {
                    continue;
                }
                let run = Run { trip, date: day };
                let positions = self.positions(feed, run, calls);
                let agrees = |(call, position): &(&Call, Option<usize>)| {
                    position.is_some_and(|p| {
                        distance(pattern, row, p, start, call).is_some_and(|d| d < SAME_TIME_S)
                    })
                };
                let score = calls.iter().zip(positions).filter(agrees).count();
                if score > best.0 {
                    best = (score, Some(run));
                } else if score == best.0 {
                    best.1 = None;
                }
            }
        }
        best.1
    }

    /// Where each call is in the pattern of the run. A stop served twice is
    /// told apart by the planned time.
    pub fn positions(&self, feed: &Feed, run: Run, calls: &[Call]) -> Vec<Option<usize>> {
        let (pattern, row) = timetable(feed, run.trip);
        let start = self.day_start(run.date);
        let stops = &pattern.stops;
        let mut next = 0;
        let position = |(i, call): (usize, &Call)| {
            let distance = |p: usize| distance(pattern, row, p, start, call);
            // An unknown stop is the next one when its time says so.
            let is_next = || {
                let follower = calls.get(i + 1).and_then(|c| c.stop);
                next < stops.len()
                    && distance(next).is_some_and(|d| d < SAME_TIME_S)
                    && !same_stop(feed, stops[next], follower)
            };
            let found = (next..stops.len())
                .filter(|&p| same_stop(feed, stops[p], call.stop))
                .min_by_key(|&p| distance(p))
                .or_else(|| is_next().then_some(next));
            next = found.map_or(next, |p| p + 1);
            found
        };
        calls.iter().enumerate().map(position).collect()
    }

    /// Unix time of the last arrival of the run.
    pub fn end_of(&self, feed: &Feed, run: Run) -> i64 {
        let (pattern, row) = timetable(feed, run.trip);
        self.day_start(run.date) + pattern.last_arrival(row) as i64
    }
}

/// Seconds between the planned time of the call and that of position `p`.
fn distance(pattern: &PatternRec, row: usize, p: usize, start: i64, call: &Call) -> Option<i64> {
    let (aimed, times) = match call.aimed_departure {
        Some(time) => (time, pattern.departures(row)),
        None => (call.aimed_arrival?, pattern.arrivals(row)),
    };
    Some((start + times[p] as i64 - aimed).abs())
}

fn timetable(feed: &Feed, trip: u32) -> (&PatternRec, usize) {
    let trip = &feed.trips[trip as usize];
    (&feed.patterns[trip.pattern as usize], trip.row as usize)
}

/// The same stop, or another platform of the same station.
fn same_stop(feed: &Feed, stop: u32, other: Option<u32>) -> bool {
    let Some(other) = other else { return false };
    let parent = |s: u32| feed.stops[s as usize].stop.parent_station.as_deref();
    stop == other
        || parent(stop).is_some_and(|p| Some(p) == parent(other) || p == feed.stop_id(other))
}

/// By the id itself, else by the only [`local_id`] like it.
fn find(by_id: impl Fn(&str) -> Option<u32>, by_local_id: &LocalIds, id: &str) -> Option<u32> {
    if let Some(found) = by_id(id) {
        return Some(found);
    }
    let (authority, local) = local_id(id).unwrap_or((None, id.into()));
    let candidates = by_local_id.get(&local.to_lowercase()).into_iter().flatten();
    let mut same = candidates.filter(|(other, _)| is_same(other, &authority));
    match (same.next(), same.next()) {
        (Some(&(_, found)), None) => Some(found),
        (None, _) => by_id(&local),
        _ => None,
    }
}

fn is_same(authority: &Option<String>, other: &Option<String>) -> bool {
    authority.is_none() || other.is_none() || authority == other
}

fn by_local_id<'a>(ids: impl Iterator<Item = &'a str>) -> LocalIds {
    let mut found = LocalIds::new();
    for (i, id) in ids.enumerate() {
        if let Some((authority, local)) = local_id(id) {
            found
                .entry(local.to_lowercase())
                .or_default()
                .push((authority, i as u32));
        }
    }
    found
}

/// Splits a NeTEx or IFOPT id into who assigned it and what is left without
/// that, the type and the version. `ABC:Line:12:3` is `12` of
/// `abc`. `IT:ITH10:ScheduledStopPoint:702:0:9445` is `702:0:9445` of
/// `it:ith10`, and `it:22021:702:0:9445` is that of nobody in particular: a
/// municipality is not an authority. `None`: the id has no such form.
fn local_id(id: &str) -> Option<(Option<String>, String)> {
    const TYPES: [&str; 11] = [
        "Authority",
        "FlexibleLine",
        "Line",
        "Network",
        "Operator",
        "Quay",
        "ScheduledStopPoint",
        "ServiceJourney",
        "StopPlace",
        "StopPoint",
        "VehicleJourney",
    ];
    let parts: Vec<&str> = id.split(':').collect();
    if let Some(kind) = parts.iter().position(|p| TYPES.contains(p)) {
        let local = match &parts[kind + 1..] {
            [] => return None,
            [value, version] if version.bytes().all(|b| b.is_ascii_digit()) => value.to_string(),
            all => all.join(":"),
        };
        return Some((Some(parts[..kind].join(":").to_lowercase()), local));
    }
    let is_ifopt = parts.len() >= 4 && parts[0].len() == 2;
    is_ifopt.then(|| (None, parts[2..].join(":")))
}
