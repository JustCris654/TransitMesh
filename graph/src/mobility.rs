//! Trips and the timetable of one stop (contract 2.8 to 2.10), alerts and
//! vehicles (2.12, 2.13), for the public mobility and real-time APIs of the
//! core.

use axum::{
    extract::{rejection::QueryRejection, Path, Query, State},
    routing::get,
    Router,
};
use chrono::{NaiveDate, Utc};
use tm_contract::{
    graph::Route,
    http::{WireFormat, WireResponse},
    mobility::{
        StopDeparture, StopDetail, StopDetailQuery, Trip, TripDetail, TripDetailQuery,
        TripStopTime, TripsQuery, TripsResponse, MAX_TRIPS_PER_REQUEST,
    },
    realtime::{AlertsResponse, RealtimeState, VehiclesResponse},
    ErrorCode, Geometry,
};

use crate::{
    api::{ApiResult, AppState},
    feed::{Feed, TripRec, DAY},
    geometry::segment_geometry,
    query::{invalid_request, query_error, routes_at, stop_and_station, QueryError, Ride},
    realtime::{alerts::Subject, overlay::Overlay},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/trips", get(trips))
        .route("/v1/trips/{trip_id}", get(trip))
        .route("/v1/stops/{stop_id}", get(stop))
        .route("/v1/alerts", get(alerts))
        .route("/v1/vehicles", get(vehicles))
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
    let overlay = state.overlay(None);
    trip_detail(feed, overlay.as_deref(), &trip_id, query.date)
        .map(|found| WireResponse(format, found))
}

async fn stop(
    State(state): State<AppState>,
    format: WireFormat,
    Path(stop_id): Path<String>,
    query: Result<Query<StopDetailQuery>, QueryRejection>,
) -> ApiResult<StopDetail> {
    let feed = state.feed()?;
    let Query(query) = query.map_err(|e| invalid_request(e.body_text()))?;
    let overlay = state.overlay(None);
    stop_detail(feed, overlay.as_deref(), &stop_id, query.date)
        .map(|found| WireResponse(format, found))
}

/// `GET /v1/alerts`: those in force now.
async fn alerts(State(state): State<AppState>, format: WireFormat) -> ApiResult<AlertsResponse> {
    state.feed()?;
    let now = Utc::now().timestamp();
    let alerts = state
        .overlay(None)
        .map_or(Vec::new(), |o| o.alerts.in_force(now));
    Ok(WireResponse(format, AlertsResponse { alerts }))
}

/// `GET /v1/vehicles`.
async fn vehicles(
    State(state): State<AppState>,
    format: WireFormat,
) -> ApiResult<VehiclesResponse> {
    state.feed()?;
    let vehicles = state
        .overlay(None)
        .map_or(Vec::new(), |o| o.vehicles.clone());
    Ok(WireResponse(format, VehiclesResponse { vehicles }))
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
    overlay: Option<&Overlay>,
    trip_id: &str,
    date: Option<NaiveDate>,
) -> Result<TripDetail, QueryError> {
    let ride = Ride::find(feed, overlay, trip_id, date)?;
    if let (None, Some(trip), Some(date)) = (ride.run, ride.trip, date) {
        if !feed.calendar.runs_on(trip.service, date) {
            return Err(query_error(
                ErrorCode::NotFound,
                format!("trip {trip_id:?} does not run on {date}"),
            ));
        }
    }
    let route = feed.routes[ride.route as usize].clone();
    let last = ride.stops.len() - 1;
    let (start_time, end_time) = (ride.expected(0).1, ride.expected(last).0);
    let trip = match ride.trip {
        Some(trip) => trip_summary(feed, trip),
        None => Trip {
            trip_id: trip_id.to_string(),
            route_id: route.route_id.clone(),
            headsign: ride.headsign.cloned(),
            short_name: None,
            direction_id: ride.run.and_then(|r| r.direction_id),
            service_id: String::new(),
            start_time,
            end_time,
        },
    };
    let stop_times = ride
        .stops
        .iter()
        .enumerate()
        .map(|(i, &stop)| {
            let (state, expected) = (ride.state(i), ride.expected(i));
            let (arrival, departure) = ride.planned(i).unwrap_or(expected);
            let is_predicted = matches!(state, RealtimeState::Updated | RealtimeState::Added);
            TripStopTime {
                stop: feed.stops[stop as usize].stop.clone(),
                arrival,
                departure,
                realtime_arrival: is_predicted.then_some(expected.0),
                realtime_departure: is_predicted.then_some(expected.1),
                realtime_state: state,
            }
        })
        .collect();
    let alerts = overlay.map_or(Vec::new(), |overlay| {
        let now = Utc::now().timestamp();
        let during = date.map_or((now, now), |date| {
            let start = overlay.start_of(date);
            (start + i64::from(start_time), start + i64::from(end_time))
        });
        let subject = Subject {
            trip_id: Some(trip_id),
            route_id: Some(&route.route_id),
            stop_ids: None,
            agency_names: route.agency_name.as_deref().into_iter().collect(),
        };
        overlay.alerts.about(&subject, during)
    });
    let (coordinates, _) = segment_geometry(feed, ride.trip, ride.stops, 0, last);
    Ok(TripDetail {
        trip,
        route,
        stop_times,
        geometry: Geometry::LineString { coordinates },
        realtime_state: ride.run.map_or(RealtimeState::Scheduled, |r| r.state),
        alerts,
    })
}

/// `GET /v1/stops/{stop_id}`.
fn stop_detail(
    feed: &Feed,
    overlay: Option<&Overlay>,
    stop_id: &str,
    date: NaiveDate,
) -> Result<StopDetail, QueryError> {
    let stop = feed
        .stop_by_id
        .get(stop_id)
        .copied()
        .filter(|&s| feed.stops[s as usize].is_boarding)
        .ok_or_else(|| not_found("stop_id", stop_id))?;
    let active = feed.calendar.active_services(date);
    let mut routes = routes_at(feed, stop);
    let mut departures: Vec<StopDeparture> = Vec::new();
    for &index in &feed.stop_patterns[stop as usize] {
        let pattern = &feed.patterns[index as usize];
        for &trip in &pattern.trips {
            let trip = &feed.trips[trip as usize];
            let is_listed = active[trip.service as usize]
                && overlay.is_none_or(|o| o.run(&trip.trip_id, date).is_none());
            if is_listed {
                departures.extend(departures_at(feed, &Ride::of_trip(feed, trip), stop));
            }
        }
    }
    for run in overlay.into_iter().flat_map(|o| o.runs_on(date)) {
        if run.stops.contains(&stop) {
            routes.push(run.route);
            departures.extend(departures_at(feed, &Ride::of_run(feed, run), stop));
        }
    }
    // Routes are numbered by `route_id`.
    routes.sort_unstable();
    routes.dedup();
    let routes: Vec<Route> = routes
        .into_iter()
        .map(|r| feed.routes[r as usize].clone())
        .collect();
    departures.sort_by(|a, b| {
        (a.departure, &a.trip_id, a.arrival).cmp(&(b.departure, &b.trip_id, b.arrival))
    });
    let alerts = overlay.map_or(Vec::new(), |overlay| {
        let start = overlay.start_of(date);
        let day = (start, start + i64::from(DAY));
        let subject = Subject {
            stop_ids: Some(stop_and_station(feed, stop).collect()),
            agency_names: routes.iter().filter_map(|r| r.agency_name.as_deref()).collect(),
            ..Subject::default()
        };
        overlay.alerts.about(&subject, day)
    });
    Ok(StopDetail {
        stop: feed.stops[stop as usize].stop.clone(),
        routes,
        departures,
        alerts,
    })
}

fn departures_at(feed: &Feed, ride: &Ride, stop: u32) -> Vec<StopDeparture> {
    let call = |i: usize| {
        let (arrival, departure) = ride.expected(i);
        let (scheduled_arrival, scheduled_departure) = ride.planned(i).unzip();
        StopDeparture {
            trip_id: ride.trip_id.to_string(),
            route_id: feed.routes[ride.route as usize].route_id.clone(),
            headsign: ride.headsign.cloned(),
            arrival,
            departure,
            scheduled_arrival,
            scheduled_departure,
            realtime_state: ride.state(i),
        }
    };
    ride.boarding_positions(stop).into_iter().map(call).collect()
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
