//! Read-only queries over a loaded [`Feed`], one per graph endpoint.

use std::collections::{BTreeMap, HashSet};

use chrono::{Days, NaiveDate};
use tm_contract::{
    graph::{
        CalendarResponse, Pattern, PatternTrip, PatternsByStopsRequest, PatternsByStopsResponse,
        Route, ServiceDay, Stop, StopsInTimezone, StopsResponse, TripSegment, TripSegmentsRequest,
        TripSegmentsResponse, MAX_CALENDAR_DAYS, MAX_SEGMENTS_PER_REQUEST,
        MAX_STOP_IDS_PER_REQUEST, MAX_WINDOW_SECONDS,
    },
    realtime::RealtimeState,
    Bbox, ErrorBody, ErrorCode, Geometry,
};

use crate::{
    feed::{can_board, Feed, PatternRec, StopRec, TripRec, DAY},
    geometry::segment_geometry,
    realtime::{
        alerts::Subject,
        overlay::{Overlay, Run},
    },
};

pub(crate) fn invalid_request(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidRequest, message)
}

/// `GET /v1/stops`: boarding stops, optionally inside `bbox`, by `stop_id`.
pub fn stops_in_bbox(feed: &Feed, bbox: Option<Bbox>) -> StopsResponse {
    let is_inside = |stop: &Stop| {
        bbox.is_none_or(|[min_lon, min_lat, max_lon, max_lat]| {
            (min_lon..=max_lon).contains(&stop.lon) && (min_lat..=max_lat).contains(&stop.lat)
        })
    };
    let mut answer = StopsResponse {
        stops: Vec::new(),
        stop_routes: Vec::new(),
        stop_timezones: Vec::new(),
    };
    let mut by_timezone: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for &s in &feed.boarding_stops {
        let StopRec { stop, timezone, .. } = &feed.stops[s as usize];
        if !is_inside(stop) {
            continue;
        }
        if let Some(timezone) = timezone {
            by_timezone.entry(timezone.name()).or_default().push(answer.stops.len() as u32);
        }
        answer.stops.push(stop.clone());
        answer.stop_routes.push(routes_at(feed, s));
    }
    let named = |(timezone, stops)| StopsInTimezone { timezone: String::from(timezone), stops };
    answer.stop_timezones = by_timezone.into_iter().map(named).collect();
    answer
}

/// The routes with a trip at `stop`, ascending: they are numbered by `route_id`.
pub fn routes_at(feed: &Feed, stop: u32) -> Vec<u32> {
    let patterns = &feed.stop_patterns[stop as usize];
    let mut routes: Vec<u32> = patterns
        .iter()
        .map(|&p| feed.patterns[p as usize].route)
        .collect();
    routes.sort_unstable();
    routes.dedup();
    routes
}

/// `GET /v1/calendar`: one entry per date of `from..=to`.
pub fn calendar_days(
    feed: &Feed,
    from: NaiveDate,
    to: Option<NaiveDate>,
) -> Result<CalendarResponse, ErrorBody> {
    let to = to.unwrap_or(from);
    if to < from {
        return Err(invalid_request("to must be >= from"));
    }
    if (to - from).num_days() > MAX_CALENDAR_DAYS {
        return Err(invalid_request(format!(
            "to must be at most {MAX_CALENDAR_DAYS} days after from"
        )));
    }
    let days = from
        .iter_days()
        .take_while(|d| *d <= to)
        .map(|date| {
            let active = feed.calendar.active_services(date);
            let service_ids = active
                .iter()
                .zip(&feed.services)
                .filter(|(is_active, _)| **is_active)
                .map(|(_, id)| id.clone())
                .collect();
            let trip_count = active
                .iter()
                .zip(&feed.trips_per_service)
                .filter(|(is_active, _)| **is_active)
                .map(|(_, count)| count)
                .sum();
            ServiceDay {
                date,
                in_feed_range: feed.info.valid_from <= date && date <= feed.info.valid_to,
                service_ids,
                trip_count,
            }
        })
        .collect();
    Ok(CalendarResponse { days })
}

/// `POST /v1/patterns-by-stops`: the RAPTOR round call (contract 2.6).
pub fn patterns_by_stops(
    feed: &Feed,
    overlay: Option<&Overlay>,
    request: &PatternsByStopsRequest,
) -> Result<PatternsByStopsResponse, ErrorBody> {
    if request.stop_ids.is_empty() {
        return Err(invalid_request("stop_ids must not be empty"));
    }
    if request.stop_ids.len() > MAX_STOP_IDS_PER_REQUEST {
        return Err(ErrorBody::new(
            ErrorCode::PayloadTooLarge,
            format!("at most {MAX_STOP_IDS_PER_REQUEST} stop_ids per request"),
        ));
    }
    if request.to_time < request.from_time {
        return Err(invalid_request("to_time must be >= from_time"));
    }
    if i64::from(request.to_time) - i64::from(request.from_time) > i64::from(MAX_WINDOW_SECONDS) {
        return Err(invalid_request(format!(
            "to_time - from_time must be at most {MAX_WINDOW_SECONDS} s"
        )));
    }

    let mut unknown_stop_ids = Vec::new();
    let mut seen_unknown = HashSet::new();
    let mut is_wanted = vec![false; feed.patterns.len()];
    let patterns_at = if request.alighting {
        &feed.alighting_patterns
    } else {
        &feed.boarding_patterns
    };
    let mut is_wanted_run = vec![false; overlay.map_or(0, |o| o.patterns.len())];
    for stop_id in &request.stop_ids {
        match feed.stop_by_id.get(stop_id) {
            Some(&stop) => {
                for &pattern in &patterns_at[stop as usize] {
                    is_wanted[pattern as usize] = true;
                }
                for &pattern in overlay.map_or(&[][..], |o| o.patterns_at(stop, request.alighting)) {
                    is_wanted_run[pattern as usize] = true;
                }
            }
            None if seen_unknown.insert(stop_id.as_str()) => unknown_stop_ids.push(stop_id.clone()),
            None => {}
        }
    }
    for pattern_id in &request.exclude_pattern_ids {
        if let Some(&pattern) = feed.pattern_by_id.get(pattern_id) {
            is_wanted[pattern as usize] = false;
        } else if let Some(&pattern) = overlay.and_then(|o| o.pattern_by_id.get(pattern_id)) {
            is_wanted_run[pattern as usize] = false;
        }
    }

    // Trips of service date `date + offset` run `offset` days later on the reference clock.
    let day = |offset| shift_date(request.date, offset).unwrap_or(request.date);
    let service_days = [-1, 0, 1].map(|offset| {
        let date = day(offset);
        let replaced = overlay.and_then(|o| o.replaced_on(date));
        (offset, date, feed.calendar.active_services(date), replaced)
    });
    let runs_on = |service: u32, on| {
        service_days.iter().any(|(_, date, active, _)| *date == on && active[service as usize])
    };
    let (from_time, to_time) = (i64::from(request.from_time), i64::from(request.to_time));

    let mut patterns = Vec::new();
    let mut route_indices = Vec::new();
    // `(first departure, trip, row, shift)` of the trips of one pattern.
    let mut selected: Vec<(i32, u32, usize, i32)> = Vec::new();
    for (pattern, _) in feed.patterns.iter().zip(is_wanted).filter(|(_, w)| *w) {
        selected.clear();
        for (offset, date, active, replaced) in &service_days {
            let shift = offset * DAY;
            let (from, to) = (from_time - i64::from(shift), to_time - i64::from(shift));
            let end = rows_departing_by(pattern, 0, to);
            let start = pattern
                .max_last_arrival
                .partition_point(|&t| i64::from(t) < from)
                .min(end);
            for row in start..end {
                let index = pattern.trips[row];
                let trip = &feed.trips[index as usize];
                if i64::from(pattern.last_arrival(row)) < from
                    || !active[trip.service as usize]
                    || replaced.is_some_and(|r| r[index as usize])
                    || (request.bicycles && !trip.bicycles)
                    || is_copy(feed, overlay, trip, *date, &runs_on, request.bicycles)
                {
                    continue;
                }
                selected.push((
                    pattern.first_departure(row) + shift,
                    index,
                    row,
                    shift,
                ));
            }
        }
        if selected.is_empty() {
            continue;
        }
        selected.sort_unstable_by_key(|&(first_departure, trip, _, _)| (first_departure, trip));
        let trips = selected
            .iter()
            .map(|&(_, trip, row, shift)| {
                let trip = &feed.trips[trip as usize];
                PatternTrip {
                    trip_id: trip.trip_id.clone(),
                    service_date: day(shift / DAY),
                    headsign: trip.headsign.clone(),
                    trip_short_name: feed.train_number(trip).map(str::to_string),
                    arrivals: pattern.arrivals(row).iter().map(|t| t + shift).collect(),
                    departures: pattern.departures(row).iter().map(|t| t + shift).collect(),
                }
            })
            .collect();
        route_indices.push(pattern.route);
        patterns.push(Pattern {
            pattern_id: pattern.pattern_id.clone(),
            route_id: feed.routes[pattern.route as usize].route_id.clone(),
            direction_id: pattern.direction_id,
            stop_ids: pattern
                .stops
                .iter()
                .map(|&s| feed.stop_id(s).to_string())
                .collect(),
            no_pickup: pattern.no_pickup.clone(),
            no_drop_off: pattern.no_drop_off.clone(),
            trips,
        });
    }

    let realtime = overlay.into_iter().flat_map(|o| o.patterns.iter().map(move |p| (o, p)));
    for ((overlay, pattern), _) in realtime.zip(is_wanted_run).filter(|(_, w)| *w) {
        let trips: Vec<PatternTrip> = pattern
            .runs
            .iter()
            .filter_map(|&r| {
                let run = &overlay.runs[r as usize];
                let trip = run.trip.map(|t| &feed.trips[t as usize]);
                if request.bicycles && !trip.is_some_and(|t| t.bicycles) {
                    return None;
                }
                if trip.is_some_and(|t| {
                    is_copy(feed, Some(overlay), t, run.date, &runs_on, request.bicycles)
                }) {
                    return None;
                }
                let days = (run.date - request.date).num_days();
                let shift = (days.abs() <= 1).then_some(days as i32 * DAY)?;
                let arrivals: Vec<i32> = run.arrivals.iter().map(|t| t + shift).collect();
                let departures: Vec<i32> = run.departures.iter().map(|t| t + shift).collect();
                let (first, last) = (departures[0], arrivals[arrivals.len() - 1]);
                let is_inside = first <= request.to_time && last >= request.from_time;
                is_inside.then(|| PatternTrip {
                    trip_id: run.trip_id.clone(),
                    service_date: run.date,
                    headsign: run.headsign.clone(),
                    trip_short_name: trip.and_then(|t| feed.train_number(t)).map(str::to_string),
                    arrivals,
                    departures,
                })
            })
            .collect();
        if trips.is_empty() {
            continue;
        }
        let run = &overlay.runs[pattern.runs[0] as usize];
        route_indices.push(run.route);
        patterns.push(Pattern {
            pattern_id: pattern.pattern_id.clone(),
            route_id: feed.routes[run.route as usize].route_id.clone(),
            direction_id: run.direction_id,
            stop_ids: run.stops.iter().map(|&s| feed.stop_id(s).to_string()).collect(),
            no_pickup: run.no_pickup.clone(),
            no_drop_off: run.no_drop_off.clone(),
            trips,
        });
    }

    Ok(PatternsByStopsResponse {
        date: request.date,
        feed_version: feed.info.feed_version.clone(),
        patterns,
        routes: sorted_routes(feed, route_indices),
        unknown_stop_ids,
        realtime_version: overlay.map(|o| o.version),
    })
}

/// The routes with these indices, each once, by `route_id`.
pub(crate) fn sorted_routes(feed: &Feed, mut routes: Vec<u32>) -> Vec<Route> {
    routes.sort_unstable();
    routes.dedup();
    routes.into_iter().map(|r| feed.routes[r as usize].clone()).collect()
}

/// Number of leading rows whose departure at a stop position is at or before
/// `to`: no trip of a pattern overtakes another.
pub(crate) fn rows_departing_by(pattern: &PatternRec, position: usize, to: i64) -> usize {
    let (mut lo, mut hi) = (0, pattern.trips.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if i64::from(pattern.departures(mid)[position]) <= to {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

/// Whether the run of `trip` on `date` is not to be listed, because another trip has
/// the same times at every stop of the same line: a traveller sees one departure.
/// Rome has the runs after midnight twice, by the timetable of the evening before and
/// by that of the day. Only the runs that `runs_on` knows count, and `with_bicycle` those that
/// take one: the ones that the answer can list.
///
/// Prefer a run that real time knows, then the earliest service date, then the
/// first by `trip_id`. A run that is canceled, also at one stop only, does
/// not stand for one of its own date, which can be a second vehicle.
pub(crate) fn is_copy(
    feed: &Feed,
    overlay: Option<&Overlay>,
    trip: &TripRec,
    date: NaiveDate,
    runs_on: &impl Fn(u32, NaiveDate) -> bool,
    with_bicycle: bool,
) -> bool {
    let live = |trip: &TripRec, date| {
        let run = overlay.and_then(|o| o.run(&trip.trip_id, date));
        run.filter(|r| r.state != RealtimeState::Scheduled)
    };
    if !trip.has_copies {
        return false;
    }
    let current = live(trip, date);
    let pattern = &feed.patterns[trip.pattern as usize];
    let index = |row: usize| pattern.trips[row];
    pattern.copies(trip.row as usize).any(|(row, days)| {
        let other = &feed.trips[index(row) as usize];
        let Some(on) = shift_date(date, -days).filter(|&on| runs_on(other.service, on)) else {
            return false;
        };
        let earlier = (on, index(row)) < (date, index(trip.row as usize));
        (!with_bicycle || other.bicycles)
            // Two trains can go as one.
            && feed.train_number(other) == feed.train_number(trip)
            && match (current, live(other, on)) {
                (Some(_), None) => false,
                (None, Some(run)) => on != date || !run.stop_states.contains(&RealtimeState::Canceled),
                (None, None) => earlier,
                (Some(a), Some(b)) => {
                    // Two predictions can tell the vehicles apart.
                    let a_times = a.arrivals.iter().chain(&a.departures);
                    let b_times = b.arrivals.iter().chain(&b.departures);
                    earlier
                        && a.state == b.state
                        && a.stops == b.stops
                        && a.no_pickup == b.no_pickup
                        && a.no_drop_off == b.no_drop_off
                        && (on != date || !a.stop_states.contains(&RealtimeState::Canceled))
                        && a_times.zip(b_times).all(|(a, b)| a + days * DAY == *b)
                }
            }
    })
}

fn shift_date(date: NaiveDate, offset: i32) -> Option<NaiveDate> {
    let days = Days::new(u64::from(offset.unsigned_abs()));
    if offset < 0 {
        date.checked_sub_days(days)
    } else {
        date.checked_add_days(days)
    }
}

/// A trip on one service date as the real-time data has it, else as the
/// timetable has it.
pub(crate) struct Ride<'a> {
    pub trip_id: &'a str,
    pub headsign: Option<&'a String>,
    pub route: u32,
    pub stops: &'a [u32],
    pub run: Option<&'a Run>,
    /// `None` when the timetable does not have the trip.
    pub trip: Option<&'a TripRec>,
    timetable: Option<(&'a PatternRec, usize)>,
}

impl<'a> Ride<'a> {
    pub fn find(
        feed: &'a Feed,
        overlay: Option<&'a Overlay>,
        trip_id: &str,
        date: Option<NaiveDate>,
    ) -> Result<Ride<'a>, ErrorBody> {
        if let Some(run) = overlay.zip(date).and_then(|(o, date)| o.run(trip_id, date)) {
            return Ok(Ride::of_run(feed, run));
        }
        let &trip = feed.trip_by_id.get(trip_id).ok_or_else(|| {
            ErrorBody::new(ErrorCode::NotFound, format!("unknown trip_id {trip_id:?}"))
        })?;
        Ok(Ride::of_trip(feed, &feed.trips[trip as usize]))
    }

    pub fn of_trip(feed: &'a Feed, trip: &'a TripRec) -> Ride<'a> {
        let pattern = &feed.patterns[trip.pattern as usize];
        Ride {
            trip_id: &trip.trip_id,
            headsign: trip.headsign.as_ref(),
            route: trip.route,
            stops: &pattern.stops,
            run: None,
            trip: Some(trip),
            timetable: Some((pattern, trip.row as usize)),
        }
    }

    pub fn of_run(feed: &'a Feed, run: &'a Run) -> Ride<'a> {
        let trip = run.trip.map(|t| &feed.trips[t as usize]);
        Ride {
            trip_id: &run.trip_id,
            headsign: run.headsign.as_ref(),
            route: run.route,
            stops: &run.stops,
            run: Some(run),
            trip,
            timetable: run.trip.map(|t| feed.timetable(t)),
        }
    }

    pub fn state(&self, stop: usize) -> RealtimeState {
        self.run.map_or(RealtimeState::Scheduled, |r| r.stop_states[stop])
    }

    /// Arrival and departure of the timetable at a stop position.
    pub fn planned(&self, stop: usize) -> Option<(i32, i32)> {
        let (pattern, row) = self.timetable?;
        Some((pattern.arrivals(row)[stop], pattern.departures(row)[stop]))
    }

    /// The stop of the timetable at a stop position where the run has another one.
    pub fn planned_stop(&self, stop: usize) -> Option<u32> {
        let planned = self.timetable?.0.stops[stop];
        (planned != self.stops[stop]).then_some(planned)
    }

    /// Best known arrival and departure at a stop position; those of the
    /// timetable where the run does not stop.
    pub fn expected(&self, stop: usize) -> (i32, i32) {
        let run = self.run.filter(|_| self.state(stop) != RealtimeState::Canceled);
        run.map(|r| (r.arrivals[stop], r.departures[stop]))
            .or(self.planned(stop))
            .expect("a ride is in the timetable or added")
    }

    /// Whether the timetable, or an added run, takes passengers at a stop
    /// position: not where the trip ends, also when real time cuts it short. A
    /// stop that is canceled still counts.
    pub fn can_board(&self, position: usize) -> bool {
        let is_canceled = |i| self.state(i) == RealtimeState::Canceled;
        let is_boarding = match self.timetable {
            Some((pattern, _)) => pattern.can_board(position),
            None => can_board(self.stops, &[], position),
        };
        is_boarding
            && (is_canceled(position)
                || (position + 1..self.stops.len()).any(|i| !is_canceled(i)))
    }
}

/// `POST /v1/trip-segments` (contract 2.7).
pub fn trip_segments(
    feed: &Feed,
    overlay: Option<&Overlay>,
    request: &TripSegmentsRequest,
) -> Result<TripSegmentsResponse, ErrorBody> {
    if request.segments.len() > MAX_SEGMENTS_PER_REQUEST {
        return Err(ErrorBody::new(
            ErrorCode::PayloadTooLarge,
            format!("at most {MAX_SEGMENTS_PER_REQUEST} segments per request"),
        ));
    }
    let segments = request
        .segments
        .iter()
        .map(|segment| {
            let ride = Ride::find(feed, overlay, &segment.trip_id, segment.service_date)?;
            let stops = ride.stops;
            let (from, to) = (segment.from_index as usize, segment.to_index as usize);
            if from >= to || to >= stops.len() {
                return Err(invalid_request(format!(
                    "segment {from}..{to} is outside trip {:?}, whose last index is {}",
                    segment.trip_id,
                    stops.len() - 1
                )));
            }
            let (coordinates, from_shape) = segment_geometry(feed, ride.trip, stops, from, to);
            let ends = [ride.state(from), ride.state(to)];
            let realtime_state = [
                RealtimeState::Canceled,
                RealtimeState::Added,
                RealtimeState::Updated,
            ]
            .into_iter()
            .find(|state| ends.contains(state))
            .unwrap_or_default();
            let (scheduled_departure, scheduled_arrival) = ride
                .planned(from)
                .zip(ride.planned(to))
                .filter(|_| realtime_state == RealtimeState::Updated)
                .map(|(from, to)| (from.1, to.0))
                .unzip();
            let alerts = match overlay.zip(segment.service_date) {
                Some((overlay, date)) => {
                    let start = overlay.start_of(date);
                    let (departure, arrival) = (ride.expected(from).1, ride.expected(to).0);
                    let route = &feed.routes[ride.route as usize];
                    let ends = [stops[from], stops[to]].into_iter();
                    let subject = Subject {
                        trip_id: Some(&segment.trip_id),
                        route_id: Some(&route.route_id),
                        stop_ids: Some(ends.flat_map(|s| stop_and_station(feed, s)).collect()),
                        agency_names: route.agency_name.as_deref().into_iter().collect(),
                    };
                    let during = (start + i64::from(departure), start + i64::from(arrival));
                    overlay.alerts.about(&subject, during)
                }
                None => Vec::new(),
            };
            Ok(TripSegment {
                trip_id: segment.trip_id.clone(),
                from_index: segment.from_index,
                to_index: segment.to_index,
                stop_ids: stops[from..=to]
                    .iter()
                    .map(|&s| feed.stop_id(s).to_string())
                    .collect(),
                geometry: Geometry::LineString { coordinates },
                from_shape,
                realtime_state,
                scheduled_departure,
                scheduled_arrival,
                stop_states: (from..=to).map(|i| ride.state(i)).collect(),
                alerts,
                bicycles: ride.trip.is_some_and(|t| t.bicycles),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(TripSegmentsResponse { segments })
}

/// The ids under which an alert can be about `stop`: its own and that of its
/// station.
pub(crate) fn stop_and_station(feed: &Feed, stop: u32) -> impl Iterator<Item = &str> {
    let stop = &feed.stops[stop as usize].stop;
    [Some(stop.stop_id.as_str()), stop.parent_station.as_deref()]
        .into_iter()
        .flatten()
}
