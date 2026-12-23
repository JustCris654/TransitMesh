//! Read-only queries over a loaded [`Feed`], one per graph endpoint.

use std::collections::HashSet;

use chrono::{Days, NaiveDate};
use tm_contract::{
    graph::{
        CalendarResponse, Pattern, PatternTrip, PatternsByStopsRequest, PatternsByStopsResponse,
        ServiceDay, Stop, StopsResponse, TripSegment, TripSegmentsRequest, TripSegmentsResponse,
        MAX_CALENDAR_DAYS, MAX_SEGMENTS_PER_REQUEST, MAX_STOP_IDS_PER_REQUEST, MAX_WINDOW_SECONDS,
    },
    Bbox, ErrorCode, Geometry,
};

use crate::{
    feed::{Feed, PatternRec, DAY},
    geometry::segment_geometry,
};

/// A request the graph refuses; maps 1:1 onto the contract's error body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError {
    pub code: ErrorCode,
    pub message: String,
}

pub fn invalid_request(message: impl Into<String>) -> QueryError {
    QueryError {
        code: ErrorCode::InvalidRequest,
        message: message.into(),
    }
}

pub(crate) fn query_error(code: ErrorCode, message: impl Into<String>) -> QueryError {
    QueryError {
        code,
        message: message.into(),
    }
}

/// `GET /v1/stops`: boarding stops, optionally inside `bbox`, by `stop_id`.
pub fn stops_in_bbox(feed: &Feed, bbox: Option<Bbox>) -> StopsResponse {
    let is_inside = |stop: &Stop| {
        bbox.is_none_or(|[min_lon, min_lat, max_lon, max_lat]| {
            (min_lon..=max_lon).contains(&stop.lon) && (min_lat..=max_lat).contains(&stop.lat)
        })
    };
    let (stops, stop_routes) = feed
        .boarding_stops
        .iter()
        .map(|&s| (s, &feed.stops[s as usize].stop))
        .filter(|(_, stop)| is_inside(stop))
        .map(|(s, stop)| (stop.clone(), routes_at(feed, s)))
        .unzip();
    StopsResponse { stops, stop_routes }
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
) -> Result<CalendarResponse, QueryError> {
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
    request: &PatternsByStopsRequest,
) -> Result<PatternsByStopsResponse, QueryError> {
    if request.stop_ids.is_empty() {
        return Err(invalid_request("stop_ids must not be empty"));
    }
    if request.stop_ids.len() > MAX_STOP_IDS_PER_REQUEST {
        return Err(query_error(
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
    for stop_id in &request.stop_ids {
        match feed.stop_by_id.get(stop_id) {
            Some(&stop) => {
                for &pattern in &patterns_at[stop as usize] {
                    is_wanted[pattern as usize] = true;
                }
            }
            None if seen_unknown.insert(stop_id.as_str()) => unknown_stop_ids.push(stop_id.clone()),
            None => {}
        }
    }
    for pattern_id in &request.exclude_pattern_ids {
        if let Some(&pattern) = feed.pattern_by_id.get(pattern_id) {
            is_wanted[pattern as usize] = false;
        }
    }

    // Trips of service date `date + offset` run `offset` days later on the reference clock.
    let service_days: Vec<(i32, Vec<bool>)> = [-1i32, 0, 1]
        .into_iter()
        .filter_map(|offset| {
            let date = shift_date(request.date, offset)?;
            Some((offset, feed.calendar.active_services(date)))
        })
        .collect();
    let (from_time, to_time) = (i64::from(request.from_time), i64::from(request.to_time));

    let mut patterns = Vec::new();
    let mut route_indices = Vec::new();
    // `(first departure, trip, row, shift)` of the trips of one pattern.
    let mut selected: Vec<(i32, u32, usize, i32)> = Vec::new();
    for (pattern, _) in feed.patterns.iter().zip(is_wanted).filter(|(_, w)| *w) {
        selected.clear();
        for (offset, active) in &service_days {
            let shift = offset * DAY;
            let (from, to) = (from_time - i64::from(shift), to_time - i64::from(shift));
            let end = rows_departing_by(pattern, to);
            let start = pattern
                .max_last_arrival
                .partition_point(|&t| i64::from(t) < from)
                .min(end);
            for row in start..end {
                let trip = &feed.trips[pattern.trips[row] as usize];
                if i64::from(pattern.last_arrival(row)) < from || !active[trip.service as usize] {
                    continue;
                }
                selected.push((
                    pattern.first_departure(row) + shift,
                    trip.id_rank,
                    row,
                    shift,
                ));
            }
        }
        if selected.is_empty() {
            continue;
        }
        selected.sort_unstable_by_key(|&(first_departure, rank, _, _)| (first_departure, rank));
        let service_date =
            |shift: i32| shift_date(request.date, shift / DAY).unwrap_or(request.date);
        let trips = selected
            .iter()
            .map(|&(_, _, row, shift)| {
                let trip = &feed.trips[pattern.trips[row] as usize];
                PatternTrip {
                    trip_id: trip.trip_id.clone(),
                    service_date: service_date(shift),
                    headsign: trip.headsign.clone(),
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
    route_indices.sort_unstable();
    route_indices.dedup();

    Ok(PatternsByStopsResponse {
        date: request.date,
        feed_version: feed.info.feed_version.clone(),
        patterns,
        routes: route_indices
            .into_iter()
            .map(|r| feed.routes[r as usize].clone())
            .collect(),
        unknown_stop_ids,
    })
}

/// Number of leading rows whose first departure is at or before `to`.
fn rows_departing_by(pattern: &PatternRec, to: i64) -> usize {
    let (mut lo, mut hi) = (0, pattern.trips.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if i64::from(pattern.first_departure(mid)) <= to {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

fn shift_date(date: NaiveDate, offset: i32) -> Option<NaiveDate> {
    let days = Days::new(u64::from(offset.unsigned_abs()));
    if offset < 0 {
        date.checked_sub_days(days)
    } else {
        date.checked_add_days(days)
    }
}

/// `POST /v1/trip-segments` (contract 2.7).
pub fn trip_segments(
    feed: &Feed,
    request: &TripSegmentsRequest,
) -> Result<TripSegmentsResponse, QueryError> {
    if request.segments.len() > MAX_SEGMENTS_PER_REQUEST {
        return Err(query_error(
            ErrorCode::PayloadTooLarge,
            format!("at most {MAX_SEGMENTS_PER_REQUEST} segments per request"),
        ));
    }
    let segments = request
        .segments
        .iter()
        .map(|segment| {
            let &trip_index = feed.trip_by_id.get(&segment.trip_id).ok_or_else(|| {
                query_error(
                    ErrorCode::NotFound,
                    format!("unknown trip_id {:?}", segment.trip_id),
                )
            })?;
            let trip = &feed.trips[trip_index as usize];
            let stops = &feed.patterns[trip.pattern as usize].stops;
            let (from, to) = (segment.from_index as usize, segment.to_index as usize);
            if from >= to || to >= stops.len() {
                return Err(invalid_request(format!(
                    "trip {:?}: need from_index < to_index <= {}, got {from} and {to}",
                    segment.trip_id,
                    stops.len() - 1
                )));
            }
            let (coordinates, from_shape) = segment_geometry(feed, trip, from, to);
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
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(TripSegmentsResponse { segments })
}
