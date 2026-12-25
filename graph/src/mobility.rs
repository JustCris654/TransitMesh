//! Trips, the timetable of one stop and the next departures of several (contract
//! 2.8 to 2.10, 2.14), alerts and vehicles (2.12, 2.13), for the public mobility
//! and real-time APIs of the core.

use std::collections::{BTreeMap, HashMap};
use std::ops::RangeInclusive;
use std::slice::from_ref;

use axum::{
    extract::{rejection::QueryRejection, Path, Query, State},
    routing::{get, post},
    Router,
};
use chrono::{Days, NaiveDate, Utc};
use tm_contract::{
    graph::{Route, MAX_WINDOW_SECONDS},
    http::{WireBody, WireFormat, WireResponse},
    mobility::{
        DatedDeparture, DeparturesRequest, DeparturesResponse, StopDeparture, StopDetail,
        StopDetailQuery, Trip, TripDetail, TripDetailQuery, TripStopTime, TripsQuery,
        TripsResponse, MAX_STOPS_PER_DEPARTURES, MAX_TRIPS_PER_REQUEST,
    },
    realtime::{AlertsResponse, RealtimeState, VehiclesResponse},
    ErrorBody, ErrorCode, Geometry,
};

use crate::{
    api::{ApiResult, AppState},
    feed::{Feed, TripRec, DAY},
    geometry::segment_geometry,
    query::{
        invalid_request, is_copy, routes_at, rows_departing_by, sorted_routes, stop_and_station,
        Ride,
    },
    realtime::{
        alerts::Subject,
        overlay::{date_of, day_start, Overlay, MAX_OFFSET_S},
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/trips", get(trips))
        .route("/v1/trips/{trip_id}", get(trip))
        .route("/v1/stops/{stop_id}", get(stop))
        .route("/v1/alerts", get(alerts))
        .route("/v1/vehicles", get(vehicles))
        .route("/v1/departures", post(departures))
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

async fn departures(
    State(state): State<AppState>,
    format: WireFormat,
    body: Result<WireBody<DeparturesRequest>, ErrorBody>,
) -> ApiResult<DeparturesResponse> {
    let feed = state.feed()?;
    let WireBody(request) = body?;
    let overlay = state.overlay(None);
    next_departures(feed, overlay.as_deref(), &request).map(|found| WireResponse(format, found))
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
fn list_trips(feed: &Feed, query: &TripsQuery) -> Result<TripsResponse, ErrorBody> {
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
            let route =
                feed.route_index(route_id).ok_or_else(|| not_found("route_id", route_id))?;
            let list = &feed.route_trips[route as usize];
            let start = match after {
                None => 0,
                Some(id) => {
                    let after = feed.trip_by_id.get(id).copied();
                    let after = after.filter(|&t| feed.trips[t as usize].route == route);
                    let after = after.ok_or_else(|| {
                        invalid_request(format!("after: no trip {id:?} on route {route_id:?}"))
                    })?;
                    let key = |t: u32| (start_time(feed, &feed.trips[t as usize]), t);
                    list.partition_point(|&t| key(t) <= key(after))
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
) -> Result<TripDetail, ErrorBody> {
    let ride = Ride::find(feed, overlay, trip_id, date)?;
    if let (None, Some(trip), Some(date)) = (ride.run, ride.trip, date) {
        if !feed.calendar.runs_on(trip.service, date) {
            return Err(ErrorBody::new(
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
                scheduled_stop_id: ride.planned_stop(i).map(|s| feed.stop_id(s).to_string()),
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
        bicycles: ride.trip.is_some_and(|t| t.bicycles),
    })
}

/// `GET /v1/stops/{stop_id}`.
fn stop_detail(
    feed: &Feed,
    overlay: Option<&Overlay>,
    stop_id: &str,
    date: NaiveDate,
) -> Result<StopDetail, ErrorBody> {
    let stop = feed
        .stop_by_id
        .get(stop_id)
        .copied()
        .filter(|&s| feed.stops[s as usize].is_boarding)
        .ok_or_else(|| not_found("stop_id", stop_id))?;
    let active = feed.calendar.active_services(date);
    let runs_on = runs_beside(feed, date, NaiveDate::MIN..=NaiveDate::MAX);
    let mut routes = routes_at(feed, stop);
    let mut departures: Vec<StopDeparture> = Vec::new();
    for &index in &feed.stop_patterns[stop as usize] {
        let pattern = &feed.patterns[index as usize];
        for &trip in &pattern.trips {
            let trip = &feed.trips[trip as usize];
            let is_listed = active[trip.service as usize]
                && overlay.is_none_or(|o| o.run(&trip.trip_id, date).is_none())
                && !is_copy(feed, overlay, trip, date, &runs_on, false);
            if is_listed {
                departures.extend(departures_at(feed, &Ride::of_trip(feed, trip), stop));
            }
        }
    }
    for run in overlay.into_iter().flat_map(|o| o.runs_on(date)) {
        let ride = Ride::of_run(feed, run);
        if run.stops.contains(&stop)
            && !ride
                .trip
                .is_some_and(|t| is_copy(feed, overlay, t, date, &runs_on, false))
        {
            routes.push(run.route);
            departures.extend(departures_at(feed, &ride, stop));
        }
    }
    let routes = sorted_routes(feed, routes);
    departures.sort_by(|a, b| {
        (a.departure, &a.trip_id, a.arrival).cmp(&(b.departure, &b.trip_id, b.arrival))
    });
    let alerts = overlay.map_or(Vec::new(), |overlay| {
        let start = overlay.start_of(date);
        let day = (start, start + i64::from(DAY));
        let subject = Subject {
            stop_ids: Some(stop_and_station(feed, stop).collect()),
            agency_names: agencies(&routes),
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

fn departures_at<'a>(
    feed: &'a Feed,
    ride: &'a Ride,
    stop: u32,
) -> impl Iterator<Item = StopDeparture> + 'a {
    (0..ride.stops.len())
        .filter(move |&i| ride.stops[i] == stop && ride.can_board(i))
        .map(|i| departure_at(feed, ride, i))
}

fn departure_at(feed: &Feed, ride: &Ride, position: usize) -> StopDeparture {
    let (arrival, departure) = ride.expected(position);
    let (scheduled_arrival, scheduled_departure) = ride.planned(position).unzip();
    StopDeparture {
        trip_id: ride.trip_id.to_string(),
        route_id: feed.routes[ride.route as usize].route_id.clone(),
        headsign: ride.headsign.cloned(),
        trip_short_name: ride.trip.and_then(|trip| feed.train_number(trip)).map(str::to_string),
        arrival,
        departure,
        scheduled_arrival,
        scheduled_departure,
        realtime_state: ride.state(position),
    }
}

/// A departure of `ride` from one of its stops.
struct Call<'a> {
    /// Unix time.
    at: i64,
    date: NaiveDate,
    position: usize,
    ride: Ride<'a>,
}

/// `POST /v1/departures`.
fn next_departures(
    feed: &Feed,
    overlay: Option<&Overlay>,
    request: &DeparturesRequest,
) -> Result<DeparturesResponse, ErrorBody> {
    let &DeparturesRequest { from, to, max_per_line, .. } = request;
    if request.stop_ids.is_empty() {
        return Err(invalid_request("stop_ids must not be empty"));
    }
    if request.stop_ids.len() > MAX_STOPS_PER_DEPARTURES {
        return Err(ErrorBody::new(
            ErrorCode::PayloadTooLarge,
            format!("at most {MAX_STOPS_PER_DEPARTURES} stop_ids per request"),
        ));
    }
    if !(0..=i64::from(MAX_WINDOW_SECONDS)).contains(&to.saturating_sub(from)) {
        return Err(invalid_request(format!(
            "to - from must be between 0 and {MAX_WINDOW_SECONDS} s"
        )));
    }
    if max_per_line == Some(0) {
        return Err(invalid_request("max_per_line must be at least 1"));
    }

    let ids = request.stop_ids.iter();
    let stops: Vec<Option<u32>> = ids.map(|id| feed.stop_by_id.get(id).copied()).collect();
    let mut calls = calls_between(feed, overlay, stops.iter().flatten().copied(), from, to)
        .ok_or_else(|| invalid_request("from and to must be unix times in seconds"))?;
    for calls in calls.values_mut() {
        calls.sort_unstable_by_key(|c| (c.at, c.ride.trip_id, c.date, c.position));
        if let Some(max) = max_per_line {
            let mut counts: HashMap<_, u32> = HashMap::new();
            calls.retain(|c| {
                let count = counts.entry((c.ride.route, c.ride.headsign)).or_default();
                let has_room = *count < max;
                let runs = c.ride.state(c.position) != RealtimeState::Canceled;
                *count += u32::from(runs);
                has_room
            });
        }
    }

    let routes = sorted_routes(feed, calls.values().flatten().map(|c| c.ride.route).collect());
    let alerts = overlay.map_or(Vec::new(), |overlay| {
        let stop_ids: Vec<&str> =
            calls.keys().flat_map(|&stop| stop_and_station(feed, stop)).collect();
        let subject = |route_id, routes| Subject {
            route_id,
            stop_ids: Some(stop_ids.clone()),
            agency_names: agencies(routes),
            ..Subject::default()
        };
        let mut subjects = vec![subject(None, &routes[..])];
        subjects.extend(routes.iter().map(|r| subject(Some(r.route_id.as_str()), from_ref(r))));
        overlay.alerts.about_any(&subjects, (from, to))
    });
    let dated = |c: &Call| {
        let departure = departure_at(feed, &c.ride, c.position);
        let onward = departure.trip_short_name.as_ref().map(|_| &c.ride.stops[c.position + 1..]);
        DatedDeparture {
            service_date: c.date,
            onward_stop_ids: onward.into_iter().flatten().map(|&s| feed.stop_id(s).to_string()).collect(),
            departure,
        }
    };
    Ok(DeparturesResponse {
        departures: stops
            .iter()
            .map(|stop| stop.iter().flat_map(|stop| &calls[stop]).map(dated).collect())
            .collect(),
        routes,
        alerts,
    })
}

/// The departures from each of `stops` in `from..to` (unix times), in no order.
/// `None` when these are no times of a calendar.
fn calls_between<'a>(
    feed: &'a Feed,
    overlay: Option<&'a Overlay>,
    stops: impl Iterator<Item = u32>,
    from: i64,
    to: i64,
) -> Option<BTreeMap<u32, Vec<Call<'a>>>> {
    let mut calls: BTreeMap<u32, Vec<Call>> =
        stops.map(|stop| (stop, Vec::new())).collect();

    // The first service day that can still have a departure in the window: by
    // its last trip, the largest delay and an hour for a change of the clock. Always
    // the one before: real time can bring runs that these patterns do not have.
    let patterns = calls.keys().flat_map(|&stop| &feed.boarding_patterns[stop as usize]);
    let ends = patterns.filter_map(|&p| feed.patterns[p as usize].max_last_arrival.last());
    let latest = i64::from(ends.max().copied().unwrap_or(0)) + MAX_OFFSET_S + 3600;
    let days_before = Days::new((latest / i64::from(DAY)).max(1) as u64);
    let tz = feed.tz();
    let first = date_of(from, tz)?.checked_sub_days(days_before)?;
    // A service day can start an hour before midnight.
    let last = date_of(to, tz)?.succ_opt()?;

    for date in first.iter_days().take_while(|&date| date <= last) {
        let runs_on = runs_beside(feed, date, first..=last);
        let start = day_start(date, tz);
        let active = feed.calendar.active_services(date);
        for (&stop, calls) in &mut calls {
            for &pattern in &feed.boarding_patterns[stop as usize] {
                let pattern = &feed.patterns[pattern as usize];
                let is_boarding = |&i: &usize| pattern.stops[i] == stop && pattern.can_board(i);
                for position in (0..pattern.stops.len()).filter(is_boarding) {
                    let rows_before = |t| rows_departing_by(pattern, position, t - start - 1);
                    for row in rows_before(from)..rows_before(to) {
                        let trip = &feed.trips[pattern.trips[row] as usize];
                        let is_listed = active[trip.service as usize]
                            && overlay.is_none_or(|o| o.run(&trip.trip_id, date).is_none())
                            && !is_copy(feed, overlay, trip, date, &runs_on, false);
                        if is_listed {
                            calls.push(Call {
                                at: start + i64::from(pattern.departures(row)[position]),
                                date,
                                position,
                                ride: Ride::of_trip(feed, trip),
                            });
                        }
                    }
                }
            }
        }
        for run in overlay.into_iter().flat_map(|o| o.runs_on(date)) {
            for (position, stop) in run.stops.iter().enumerate() {
                let Some(calls) = calls.get_mut(stop) else { continue };
                let ride = Ride::of_run(feed, run);
                if ride.trip.is_some_and(|t| is_copy(feed, overlay, t, date, &runs_on, false)) {
                    continue;
                }
                let at = start + i64::from(ride.expected(position).1);
                if (from..to).contains(&at) && ride.can_board(position) {
                    calls.push(Call { at, date, position, ride });
                }
            }
        }
    }
    Some(calls)
}

/// Whether a service runs on another of the `dates` of a board. Only on those whose shift
/// in the timetable also puts two departures at the same instant.
fn runs_beside(
    feed: &Feed,
    date: NaiveDate,
    dates: RangeInclusive<NaiveDate>,
) -> impl Fn(u32, NaiveDate) -> bool + '_ {
    let tz = feed.tz();
    let start = day_start(date, tz);
    move |service, other| {
        let is_beside = other == date
            || dates.contains(&other)
                && day_start(other, tz) - start == (other - date).num_days() * i64::from(DAY);
        is_beside && feed.calendar.runs_on(service, other)
    }
}

fn agencies(routes: &[Route]) -> Vec<&str> {
    routes.iter().filter_map(|r| r.agency_name.as_deref()).collect()
}

fn start_time(feed: &Feed, trip: &TripRec) -> i32 {
    feed.patterns[trip.pattern as usize].first_departure(trip.row as usize)
}

fn trip_summary(feed: &Feed, trip: &TripRec) -> Trip {
    Trip {
        trip_id: trip.trip_id.clone(),
        route_id: feed.routes[trip.route as usize].route_id.clone(),
        headsign: trip.headsign.clone(),
        short_name: feed.train_number(trip).map(str::to_string),
        direction_id: trip.direction_id,
        service_id: feed.services[trip.service as usize].clone(),
        start_time: start_time(feed, trip),
        end_time: feed.patterns[trip.pattern as usize].last_arrival(trip.row as usize),
    }
}

fn not_found(field: &str, id: &str) -> ErrorBody {
    ErrorBody::new(ErrorCode::NotFound, format!("unknown {field} {id:?}"))
}
