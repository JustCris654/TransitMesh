//! Trips and the timetable of one stop (contract 2.8 to 2.10), for the public
//! mobility API of the core.

use axum::{
    extract::{rejection::QueryRejection, Path, Query, State},
    routing::get,
    Router,
};
use chrono::NaiveDate;
use tm_contract::{
    http::{WireFormat, WireResponse},
    mobility::{
        StopDeparture, StopDetail, StopDetailQuery, Trip, TripDetail, TripDetailQuery,
        TripStopTime, TripsQuery, TripsResponse, MAX_TRIPS_PER_REQUEST,
    },
    ErrorCode, Geometry,
};

use crate::{
    api::{ApiResult, AppState},
    feed::{Feed, TripRec},
    geometry::segment_geometry,
    query::{invalid_request, query_error, QueryError},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/trips", get(trips))
        .route("/v1/trips/{trip_id}", get(trip))
        .route("/v1/stops/{stop_id}", get(stop))
}

async fn trips(
    State(state): State<AppState>,
    format: WireFormat,
    query: Result<Query<TripsQuery>, QueryRejection>,
) -> ApiResult<TripsResponse> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    list_trips(feed, &query).map(|found| WireResponse(format, found))
}

async fn trip(
    State(state): State<AppState>,
    format: WireFormat,
    Path(trip_id): Path<String>,
    query: Result<Query<TripDetailQuery>, QueryRejection>,
) -> ApiResult<TripDetail> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    trip_detail(feed, &trip_id, query.date).map(|found| WireResponse(format, found))
}

async fn stop(
    State(state): State<AppState>,
    format: WireFormat,
    Path(stop_id): Path<String>,
    query: Result<Query<StopDetailQuery>, QueryRejection>,
) -> ApiResult<StopDetail> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    stop_detail(feed, &stop_id, query.date).map(|found| WireResponse(format, found))
}

/// `GET /v1/trips`: by `trip_id`, or by start time then `trip_id` for a route.
fn list_trips(feed: &Feed, query: &TripsQuery) -> Result<TripsResponse, QueryError> {
    if !(1..=MAX_TRIPS_PER_REQUEST).contains(&query.limit) {
        return Err(invalid_request(format!(
            "limit must be between 1 and {MAX_TRIPS_PER_REQUEST}"
        )));
    }
    if query.direction_id.is_some_and(|d| d > 1) {
        return Err(invalid_request("direction_id must be 0 or 1"));
    }
    let after = query.after.as_deref();
    let active = query.date.map(|date| feed.calendar.active_services(date));
    let collect = |candidates: &mut dyn Iterator<Item = &TripRec>| {
        candidates
            .filter(|t| active.as_ref().is_none_or(|a| a[t.service as usize]))
            .filter(|t| query.direction_id.is_none() || t.direction_id == query.direction_id)
            .take(query.limit as usize)
            .map(|t| trip_summary(feed, t))
            .collect()
    };
    let trips = match &query.route_id {
        None => {
            // `feed.trips` is sorted by `trip_id`.
            let start = after.map_or(0, |id| {
                feed.trips.partition_point(|t| t.trip_id.as_str() <= id)
            });
            collect(&mut feed.trips[start..].iter())
        }
        Some(route_id) => {
            let route = feed
                .routes
                .binary_search_by(|r| r.route_id.cmp(route_id))
                .map_err(|_| not_found("route_id", route_id))?;
            let list = &feed.route_trips[route];
            let start = match after {
                None => 0,
                Some(id) => {
                    let after = find_trip(feed, id)
                        .filter(|t| t.route as usize == route)
                        .ok_or_else(|| {
                            invalid_request(format!("after: no trip {id:?} on route {route_id:?}"))
                        })?;
                    let key = |t: &TripRec| (start_time(feed, t), t.id_rank);
                    list.partition_point(|&t| key(&feed.trips[t as usize]) <= key(after))
                }
            };
            collect(&mut list[start..].iter().map(|&t| &feed.trips[t as usize]))
        }
    };
    Ok(TripsResponse { trips })
}

/// `GET /v1/trips/{trip_id}`.
fn trip_detail(
    feed: &Feed,
    trip_id: &str,
    date: Option<NaiveDate>,
) -> Result<TripDetail, QueryError> {
    let trip = find_trip(feed, trip_id).ok_or_else(|| not_found("trip_id", trip_id))?;
    if let Some(date) = date {
        if !feed.calendar.active_services(date)[trip.service as usize] {
            return Err(query_error(
                ErrorCode::NotFound,
                format!("trip {trip_id:?} does not run on {date}"),
            ));
        }
    }
    let pattern = &feed.patterns[trip.pattern as usize];
    let row = trip.row as usize;
    let stop_times = pattern
        .stops
        .iter()
        .zip(pattern.arrivals(row).iter().zip(pattern.departures(row)))
        .map(|(&stop, (&arrival, &departure))| TripStopTime {
            stop: feed.stops[stop as usize].stop.clone(),
            arrival,
            departure,
        })
        .collect();
    let (coordinates, _) = segment_geometry(feed, trip, 0, pattern.stops.len() - 1);
    Ok(TripDetail {
        trip: trip_summary(feed, trip),
        route: feed.routes[trip.route as usize].clone(),
        stop_times,
        geometry: Geometry::LineString { coordinates },
    })
}

/// `GET /v1/stops/{stop_id}`.
fn stop_detail(feed: &Feed, stop_id: &str, date: NaiveDate) -> Result<StopDetail, QueryError> {
    let stop = feed
        .stop_by_id
        .get(stop_id)
        .copied()
        .filter(|&s| feed.stops[s as usize].is_boarding)
        .ok_or_else(|| not_found("stop_id", stop_id))?;
    let active = feed.calendar.active_services(date);
    let mut routes = Vec::new();
    // `(departure, trip, arrival)`: trips are numbered by `trip_id`.
    let mut calls: Vec<(i32, u32, i32)> = Vec::new();
    for &index in &feed.stop_patterns[stop as usize] {
        let pattern = &feed.patterns[index as usize];
        routes.push(pattern.route);
        let positions: Vec<usize> = (0..pattern.stops.len())
            .filter(|&i| pattern.stops[i] == stop && pattern.can_board(i))
            .collect();
        for (row, &trip) in pattern.trips.iter().enumerate() {
            if active[feed.trips[trip as usize].service as usize] {
                calls.extend(
                    positions
                        .iter()
                        .map(|&i| (pattern.departures(row)[i], trip, pattern.arrivals(row)[i])),
                );
            }
        }
    }
    // Routes are numbered by `route_id`.
    routes.sort_unstable();
    routes.dedup();
    calls.sort_unstable();
    Ok(StopDetail {
        stop: feed.stops[stop as usize].stop.clone(),
        routes: routes
            .into_iter()
            .map(|r| feed.routes[r as usize].clone())
            .collect(),
        departures: calls
            .into_iter()
            .map(|(departure, trip, arrival)| {
                let trip = &feed.trips[trip as usize];
                StopDeparture {
                    trip_id: trip.trip_id.clone(),
                    route_id: feed.routes[trip.route as usize].route_id.clone(),
                    headsign: trip.headsign.clone(),
                    arrival,
                    departure,
                }
            })
            .collect(),
    })
}

fn find_trip<'a>(feed: &'a Feed, trip_id: &str) -> Option<&'a TripRec> {
    let &index = feed.trip_by_id.get(trip_id)?;
    Some(&feed.trips[index as usize])
}

fn start_time(feed: &Feed, trip: &TripRec) -> i32 {
    feed.patterns[trip.pattern as usize].first_departure(trip.row as usize)
}

fn trip_summary(feed: &Feed, trip: &TripRec) -> Trip {
    Trip {
        trip_id: trip.trip_id.clone(),
        route_id: feed.routes[trip.route as usize].route_id.clone(),
        headsign: trip.headsign.clone(),
        short_name: trip.short_name.clone(),
        direction_id: trip.direction_id,
        service_id: feed.services[trip.service as usize].clone(),
        start_time: start_time(feed, trip),
        end_time: feed.patterns[trip.pattern as usize].last_arrival(trip.row as usize),
    }
}

fn not_found(field: &str, id: &str) -> QueryError {
    query_error(ErrorCode::NotFound, format!("unknown {field} {id:?}"))
}
