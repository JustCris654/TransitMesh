//! `MobilityService`: stops, places and routes from the memory of the planner;
//! trips and timetables from the graphs (`docs/contracts.md` 2.8 to 2.10, 2.14).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use chrono::{NaiveDate, Utc};
use chrono_tz::Tz;
use tm_contract::graph::{Route, Stop};
use tm_contract::mobility::{
    DatedDeparture, DeparturesRequest, DeparturesResponse, StopDeparture, Trip, TripStopTime,
    TripsQuery, MAX_STOPS_PER_DEPARTURES,
};
use tm_contract::realtime::{Alert, RealtimeState};
use tm_contract::{check_bbox, Bbox, ErrorCode, LatLon};
use tm_proto::v1;
use tm_proto::v1::departures_warning::Code;
use tm_proto::v1::mobility_service_server::MobilityService;
use tonic::{Request, Response, Status};

use super::convert;
use crate::geo::contains;
use crate::graph_client::{CallStats, GraphError};
use crate::graphs::RegionalGraph;
use crate::plan::{check_point, resolve_departure, ServiceClock};
use crate::same_train::{first_copies, is_same_station, TrainCall};
use crate::stop_search::{place_key, Place};
use crate::{ApiError, AppState, Planner};

const DEFAULT_PAGE_SIZE: usize = 100;
const MAX_STOPS_PER_PAGE: usize = 5000;
const MAX_ROUTES_PER_PAGE: usize = 1000;
const MAX_TRIPS_PER_PAGE: usize = 1000;
const MAX_PLACES_PER_PAGE: usize = 1000;
/// In a request about given stops.
const MAX_STOP_REFS: usize = MAX_STOPS_PER_DEPARTURES;
const DEFAULT_WINDOW_S: u32 = 7200;
const MAX_WINDOW_S: u32 = 86_400;
/// Ids of trips and stops go in the URL of a graph call, and from there in the
/// log when the call fails.
const MAX_ID_BYTES: usize = 1024;

pub struct Mobility(pub AppState);

#[tonic::async_trait]
impl MobilityService for Mobility {
    async fn list_stops(
        &self,
        request: Request<v1::ListStopsRequest>,
    ) -> Result<Response<v1::ListStopsResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_STOPS_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let planner = self.0.planner()?;
        let graphs = graphs_from(&planner, &r.feed_id, token.as_ref())?;
        let (stops, next_page_token) = stops_page(&planner, &graphs, size, |_| true);
        Ok(Response::new(v1::ListStopsResponse {
            stops,
            next_page_token,
        }))
    }

    async fn list_stops_in_bbox(
        &self,
        request: Request<v1::ListStopsInBboxRequest>,
    ) -> Result<Response<v1::ListStopsInBboxResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_STOPS_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let bbox = required(bbox(r.bbox)?)?;
        let planner = self.0.planner()?;
        let graphs = graphs_from(&planner, &r.feed_id, token.as_ref())?;
        let (stops, next_page_token) =
            stops_page(&planner, &graphs, size, |s| contains(bbox, [s.lon, s.lat]));
        Ok(Response::new(v1::ListStopsInBboxResponse {
            stops,
            next_page_token,
        }))
    }

    async fn search_stops(
        &self,
        request: Request<v1::SearchStopsRequest>,
    ) -> Result<Response<v1::SearchStopsResponse>, Status> {
        let r = request.into_inner();
        let limit = match r.limit {
            0 => 10,
            1..=50 => r.limit as usize,
            n => {
                let message = format!("limit must be between 1 and 50, or 0 for 10, got {n}");
                return Err(ApiError::invalid_request(message).into());
            }
        };
        if r.query.chars().count() > 200 {
            return Err(ApiError::invalid_request("query has more than 200 characters").into());
        }
        let near = r.near.map(|p| LatLon { lat: p.lat, lon: p.lon });
        let near = near.map(|p| check_point(p, "near")).transpose()?;
        let planner = self.0.planner()?;
        let places = planner.search.search(&r.query, near, limit).into_iter();
        Ok(Response::new(v1::SearchStopsResponse {
            places: places.map(|p| stop_place(&planner, p)).collect(),
            unavailable_feeds: planner.unavailable.clone(),
        }))
    }

    async fn list_places_in_bbox(
        &self,
        request: Request<v1::ListPlacesInBboxRequest>,
    ) -> Result<Response<v1::ListPlacesInBboxResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_PLACES_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        // The id of a place is whether it has rail, its number of routes and the
        // id of its main stop.
        let after = match &token {
            None => None,
            Some(t) => {
                let key = || {
                    let mut parts = t.last_id.splitn(3, '\0');
                    let has_rail = parts.next()?.parse().ok()?;
                    let routes = parts.next()?.parse().ok()?;
                    Some((Reverse(has_rail), Reverse(routes), t.feed_id.as_str(), parts.next()?))
                };
                Some(key().ok_or_else(invalid_page_token)?)
            }
        };
        let bbox = required(bbox(r.bbox)?)?;
        let planner = self.0.planner()?;
        let feed_ids: Vec<&str> = planner.graphs.iter().map(|g| g.id.as_str()).collect();
        let key = |p| place_key(p, &planner.stops, &feed_ids);
        let (places, next_page_token) =
            page(planner.search.in_bbox(bbox, after, key), size, |p| {
                let (Reverse(has_rail), Reverse(routes), feed_id, stop_id) = key(p);
                PageToken::encode(feed_id, &format!("{has_rail}\0{routes}\0{stop_id}"))
            });
        Ok(Response::new(v1::ListPlacesInBboxResponse {
            places: places.into_iter().map(|p| stop_place(&planner, p)).collect(),
            next_page_token,
            unavailable_feeds: planner.unavailable.clone(),
        }))
    }

    async fn get_places(
        &self,
        request: Request<v1::GetPlacesRequest>,
    ) -> Result<Response<v1::GetPlacesResponse>, Status> {
        let r = request.into_inner();
        check_stop_refs(&r.stops)?;
        let planner = self.0.planner()?;
        let place = |s: &v1::StopRef| {
            let stop = planner.stops.idx(planner.graph_idx(&s.feed_id)?, &s.stop_id)?;
            Some(stop_place(&planner, planner.search.place_of(stop)?))
        };
        Ok(Response::new(v1::GetPlacesResponse {
            places: r.stops.iter().map(|s| place(s).unwrap_or_default()).collect(),
        }))
    }

    async fn get_stop(
        &self,
        request: Request<v1::GetStopRequest>,
    ) -> Result<Response<v1::GetStopResponse>, Status> {
        let r = request.into_inner();
        check_id("feed_id", &r.feed_id)?;
        check_id("stop_id", &r.stop_id)?;
        let date = parse_date(&r.date)?;
        let planner = self.0.planner()?;
        let graph = graph(&planner, &r.feed_id)?;
        let date = date.unwrap_or_else(|| Utc::now().with_timezone(&graph.tz).date_naive());
        let detail = graph
            .client
            .stop_detail(&r.stop_id, date, &mut CallStats::default())
            .await
            .map_err(graph_error)?;
        let zone = planner.zone_of(graph, &r.stop_id);
        Ok(Response::new(v1::GetStopResponse {
            stop: Some(stop(&graph.id, &detail.stop)),
            routes: detail.routes.iter().map(|r| route(&graph.id, r)).collect(),
            date: date.to_string(),
            departures: detail
                .departures
                .into_iter()
                .map(|d| stop_departure(d, date, graph.tz, zone))
                .collect(),
            alerts: alerts(graph, detail.alerts),
        }))
    }

    async fn list_departures(
        &self,
        request: Request<v1::ListDeparturesRequest>,
    ) -> Result<Response<v1::ListDeparturesResponse>, Status> {
        let r = request.into_inner();
        check_stop_refs(&r.stops)?;
        let window_s = r.window_s.unwrap_or(DEFAULT_WINDOW_S);
        if !(1..=MAX_WINDOW_S).contains(&window_s) {
            let message = format!("window_s must be between 1 and {MAX_WINDOW_S}, got {window_s}");
            return Err(ApiError::invalid_request(message).into());
        }
        if r.max_per_line == Some(0) {
            return Err(ApiError::invalid_request("max_per_line must be at least 1").into());
        }
        let planner = self.0.planner()?;
        let from = Some(r.from.as_str()).filter(|from| !from.is_empty());
        let from = resolve_departure(from, planner.tz, Utc::now()).map_err(|_| {
            ApiError::invalid_request(format!(
                "from must be RFC 3339 or a local time like 2026-11-30T06:15:00, got {:?}",
                r.from
            ))
        })?;
        let (date, from) = (from.date_naive(), from.timestamp());

        // Positions in the request. Only the first one of a stop that is repeated:
        // the day of a large station 200 times over would be more than 20 MB.
        let mut by_feed: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut asked = HashSet::new();
        for (i, stop) in r.stops.iter().enumerate() {
            if asked.insert((&stop.feed_id, &stop.stop_id)) {
                by_feed.entry(&stop.feed_id).or_default().push(i);
            }
        }
        let mut answer = v1::ListDeparturesResponse {
            stops: r
                .stops
                .iter()
                .map(|stop| v1::StopDepartures {
                    stop: Some(stop.clone()),
                    departures: Vec::new(),
                })
                .collect(),
            ..Default::default()
        };
        let warning = |code: Code, feed_id: &str, message: String| v1::DeparturesWarning {
            code: code as i32,
            feed_id: Some(feed_id.to_string()),
            message,
        };
        let mut calls = Vec::new();
        for (feed_id, positions) in by_feed {
            let graph = match graph(&planner, feed_id) {
                Ok(graph) => graph,
                Err(e) => {
                    answer.warnings.push(warning(Code::GraphUnavailable, feed_id, e.message));
                    continue;
                }
            };
            // Asked all the same: the last night goes on into the next day, and
            // the window can reach the first one.
            if !graph.valid_on(date) {
                let message = format!(
                    "{date} is outside the timetable validity {}..{} of {feed_id}",
                    graph.feed.valid_from, graph.feed.valid_to
                );
                answer.warnings.push(warning(Code::GraphOutOfRange, feed_id, message));
            }
            let request = DeparturesRequest {
                stop_ids: positions.iter().map(|&i| r.stops[i].stop_id.clone()).collect(),
                from,
                to: from + i64::from(window_s),
                max_per_line: r.max_per_line,
            };
            let client = graph.client.clone();
            let call = tokio::spawn(async move {
                let stats = &mut CallStats::default();
                client.post::<_, DeparturesResponse>("/v1/departures", &request, stats).await
            });
            calls.push((graph, positions, call));
        }
        let mut answers = Vec::new();
        for (graph, positions, call) in calls {
            let found = match call.await.map_err(|e| ApiError::internal(e.to_string()))? {
                Ok(found) => found,
                Err(e) => {
                    tracing::warn!(error = e.for_log(), "departures without a graph");
                    let message = e.to_string();
                    answer.warnings.push(warning(Code::GraphUnavailable, &graph.id, message));
                    continue;
                }
            };
            answers.push((graph, positions, found));
        }
        list_trains_once(&planner, &r.stops, &mut answers);
        for (graph, positions, found) in answers {
            answer.routes.extend(found.routes.iter().map(|r| route(&graph.id, r)));
            answer.alerts.extend(alerts(graph, found.alerts));
            for (i, departures) in positions.into_iter().zip(found.departures) {
                let zone = planner.zone_of(graph, &r.stops[i].stop_id);
                answer.stops[i].departures = departures
                    .into_iter()
                    .map(|d| stop_departure(d.departure, d.service_date, graph.tz, zone))
                    .collect();
            }
        }
        Ok(Response::new(answer))
    }

    async fn list_routes(
        &self,
        request: Request<v1::ListRoutesRequest>,
    ) -> Result<Response<v1::ListRoutesResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_ROUTES_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let planner = self.0.planner()?;
        let graphs = graphs_from(&planner, &r.feed_id, token.as_ref())?;
        let (routes, next_page_token) = page(
            graphs.iter().flat_map(|&(graph, after)| {
                let start = after.map_or(Bound::Unbounded, Bound::Excluded);
                graph
                    .routes
                    .range::<str, _>((start, Bound::Unbounded))
                    .map(move |(_, r)| route(&graph.id, r))
            }),
            size,
            |r| PageToken::encode(&r.feed_id, &r.route_id),
        );
        Ok(Response::new(v1::ListRoutesResponse {
            routes,
            next_page_token,
        }))
    }

    async fn list_trips(
        &self,
        request: Request<v1::ListTripsRequest>,
    ) -> Result<Response<v1::ListTripsResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_TRIPS_PER_PAGE)?;
        let date = parse_date(&r.date)?;
        let token = PageToken::decode(&r.page_token)?;
        let planner = self.0.planner()?;
        // One trip more than the page, to know whether another page follows.
        let mut trips: Vec<v1::Trip> = Vec::new();
        for (graph, after) in graphs_from(&planner, &r.feed_id, token.as_ref())? {
            let query = TripsQuery {
                limit: (size + 1 - trips.len()) as u32,
                date,
                after: after.map(str::to_string),
                ..Default::default()
            };
            let answer = graph.client.trips(&query, &mut CallStats::default()).await;
            let listed = answer.map_err(graph_error)?.trips;
            trips.extend(listed.into_iter().map(|t| trip(&graph.id, t)));
            if trips.len() > size {
                break;
            }
        }
        let (trips, next_page_token) = trips_page(trips, size);
        Ok(Response::new(v1::ListTripsResponse {
            trips,
            next_page_token,
        }))
    }

    async fn get_trip(
        &self,
        request: Request<v1::GetTripRequest>,
    ) -> Result<Response<v1::GetTripResponse>, Status> {
        let r = request.into_inner();
        check_id("feed_id", &r.feed_id)?;
        check_id("trip_id", &r.trip_id)?;
        let date = parse_date(&r.date)?;
        let planner = self.0.planner()?;
        let graph = graph(&planner, &r.feed_id)?;
        let detail = graph
            .client
            .trip_detail(&r.trip_id, date, &mut CallStats::default())
            .await
            .map_err(graph_error)?;
        let clock = date.map(|date| ServiceClock::new(date, graph.tz));
        let has_timetable = detail.realtime_state != RealtimeState::Added;
        let stop_time = |s: &TripStopTime| {
            let zone = planner.zone_of(graph, &s.stop.stop_id);
            let time = |t| clock.map(|clock| convert::time(clock.at(t, zone)));
            let scheduled = |t| time(t).filter(|_| has_timetable);
            v1::StopTime {
                stop: Some(stop(&graph.id, &s.stop)),
                arrival_s: s.arrival,
                departure_s: s.departure,
                arrival: time(s.realtime_arrival.unwrap_or(s.arrival)),
                departure: time(s.realtime_departure.unwrap_or(s.departure)),
                realtime_state: convert::realtime_state(s.realtime_state),
                scheduled_arrival: scheduled(s.arrival),
                scheduled_departure: scheduled(s.departure),
            }
        };
        Ok(Response::new(v1::GetTripResponse {
            trip: Some(trip(&graph.id, detail.trip)),
            route: Some(route(&graph.id, &detail.route)),
            stop_times: detail.stop_times.iter().map(stop_time).collect(),
            geometry: Some(convert::polyline(&detail.geometry)),
            realtime_state: convert::realtime_state(detail.realtime_state),
            alerts: alerts(graph, detail.alerts),
            bicycles: detail.bicycles,
        }))
    }

    async fn list_route_trips(
        &self,
        request: Request<v1::ListRouteTripsRequest>,
    ) -> Result<Response<v1::ListRouteTripsResponse>, Status> {
        let r = request.into_inner();
        // Empty means all feeds only in the calls on the mesh.
        check_id("feed_id", &r.feed_id)?;
        check_id("route_id", &r.route_id)?;
        let size = page_size(r.page_size, MAX_TRIPS_PER_PAGE)?;
        let date = parse_date(&r.date)?;
        let direction_id = match r.direction_id {
            None => None,
            Some(d @ (0 | 1)) => Some(d as u8),
            Some(d) => {
                let message = format!("direction_id must be 0 or 1, got {d}");
                return Err(ApiError::invalid_request(message).into());
            }
        };
        let token = PageToken::decode(&r.page_token)?;
        let planner = self.0.planner()?;
        let graph = graph(&planner, &r.feed_id)?;
        let after = graphs_from(&planner, &r.feed_id, token.as_ref())?[0].1;
        let known = graph.routes.get(&r.route_id).ok_or_else(|| {
            let message = format!("unknown route_id {:?}", r.route_id);
            ApiError::new(ErrorCode::NotFound, message)
        })?;
        let query = TripsQuery {
            limit: size as u32 + 1,
            date,
            route_id: Some(r.route_id),
            direction_id,
            after: after.map(str::to_string),
        };
        let answer = graph.client.trips(&query, &mut CallStats::default()).await;
        let listed = answer.map_err(graph_error)?.trips;
        let trips = listed.into_iter().map(|t| trip(&graph.id, t));
        let (trips, next_page_token) = trips_page(trips, size);
        Ok(Response::new(v1::ListRouteTripsResponse {
            route: Some(route(&graph.id, known)),
            trips,
            next_page_token,
        }))
    }
}

/// The last item of a page; the next page starts after it.
pub(super) struct PageToken {
    pub(super) feed_id: String,
    pub(super) last_id: String,
}

impl PageToken {
    /// Ids may hold any character of a CSV field; feed ids hold no NUL.
    pub(super) fn encode(feed_id: &str, last_id: &str) -> String {
        BASE64_URL_SAFE_NO_PAD.encode(format!("{feed_id}\0{last_id}"))
    }

    /// `None` for an empty token: the first page.
    pub(super) fn decode(raw: &str) -> Result<Option<PageToken>, ApiError> {
        if raw.is_empty() {
            return Ok(None);
        }
        let token = BASE64_URL_SAFE_NO_PAD
            .decode(raw)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| {
                let (feed_id, last_id) = text.split_once('\0')?;
                Some(PageToken {
                    feed_id: feed_id.to_string(),
                    last_id: last_id.to_string(),
                })
            })
            .filter(|token| token.last_id.len() <= MAX_ID_BYTES);
        match token {
            Some(token) => Ok(Some(token)),
            None => Err(invalid_page_token()),
        }
    }
}

fn invalid_page_token() -> ApiError {
    ApiError::invalid_request("invalid page_token")
}

pub(super) fn page_size(requested: i32, max: usize) -> Result<usize, ApiError> {
    match usize::try_from(requested) {
        Ok(0) => Ok(DEFAULT_PAGE_SIZE),
        Ok(size) if size <= max => Ok(size),
        _ => Err(ApiError::invalid_request(format!(
            "page_size must be between 1 and {max}, or 0 for {DEFAULT_PAGE_SIZE}, got {requested}"
        ))),
    }
}

pub(super) fn check_id(field: &str, id: &str) -> Result<(), ApiError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        let message = format!("{field} must be 1 to {MAX_ID_BYTES} bytes long");
        return Err(ApiError::invalid_request(message));
    }
    Ok(())
}

/// Whether the feeds have these stops is not checked: a client can have saved
/// them long ago.
fn check_stop_refs(stops: &[v1::StopRef]) -> Result<(), ApiError> {
    if !(1..=MAX_STOP_REFS).contains(&stops.len()) {
        let message = format!("stops must be 1 to {MAX_STOP_REFS}, got {}", stops.len());
        return Err(ApiError::invalid_request(message));
    }
    stops.iter().try_for_each(|s| {
        check_id("feed_id", &s.feed_id)?;
        check_id("stop_id", &s.stop_id)
    })
}

pub(super) fn bbox(bbox: Option<v1::BoundingBox>) -> Result<Option<Bbox>, ApiError> {
    let checked = bbox.map(|b| check_bbox([b.min_lon, b.min_lat, b.max_lon, b.max_lat]));
    checked.transpose().map_err(ApiError::invalid_request)
}

fn required(bbox: Option<Bbox>) -> Result<Bbox, ApiError> {
    bbox.ok_or_else(|| ApiError::invalid_request("bbox is required"))
}

/// `YYYY-MM-DD`; `None` when empty.
pub(super) fn parse_date(raw: &str) -> Result<Option<NaiveDate>, ApiError> {
    if raw.is_empty() {
        return Ok(None);
    }
    match raw.parse::<NaiveDate>() {
        // chrono also reads forms like `2026-1-5`.
        Ok(date) if raw.len() == 10 => Ok(Some(date)),
        _ => Err(ApiError::invalid_request(format!(
            "date must be a day like 2026-11-30, got {raw:?}"
        ))),
    }
}

fn graph<'a>(planner: &'a Planner, feed_id: &str) -> Result<&'a RegionalGraph, ApiError> {
    planner
        .graph_idx(feed_id)
        .map(|g| &planner.graphs[g as usize])
        .ok_or_else(|| {
            ApiError::new(ErrorCode::NotFound, format!("unknown feed_id {feed_id:?}"))
        })
}

/// The graphs a page can take items from, by `feed_id`: all of them, or the
/// one of `feed_id`, without those the earlier pages have finished. The first
/// one comes with the id after which the page starts.
pub(super) fn graphs_from<'a>(
    planner: &'a Planner,
    feed_id: &str,
    token: Option<&'a PageToken>,
) -> Result<Vec<(&'a RegionalGraph, Option<&'a str>)>, ApiError> {
    let mut graphs: Vec<&RegionalGraph> = if feed_id.is_empty() {
        planner.graphs.iter().collect()
    } else {
        vec![graph(planner, feed_id).map_err(|e| ApiError::invalid_request(e.message))?]
    };
    graphs.sort_by(|a, b| a.id.cmp(&b.id));
    if let Some(token) = token {
        if !feed_id.is_empty() && token.feed_id != feed_id {
            let message = "page_token belongs to a request with another feed_id";
            return Err(ApiError::invalid_request(message));
        }
        graphs.retain(|g| g.id >= token.feed_id);
    }
    let after = |g: &RegionalGraph| token.filter(|t| t.feed_id == g.id).map(|t| &*t.last_id);
    Ok(graphs.into_iter().map(|g| (g, after(g))).collect())
}

/// The first `size` items, and the token of the last one if more follow.
pub(super) fn page<T>(
    items: impl IntoIterator<Item = T>,
    size: usize,
    token: impl Fn(&T) -> String,
) -> (Vec<T>, String) {
    let mut items = items.into_iter();
    let page: Vec<T> = items.by_ref().take(size).collect();
    let next = match page.last() {
        Some(last) if items.next().is_some() => token(last),
        _ => String::new(),
    };
    (page, next)
}

fn trips_page(trips: impl IntoIterator<Item = v1::Trip>, size: usize) -> (Vec<v1::Trip>, String) {
    page(trips, size, |t| PageToken::encode(&t.feed_id, &t.trip_id))
}

fn stops_page(
    planner: &Planner,
    graphs: &[(&RegionalGraph, Option<&str>)],
    size: usize,
    is_listed: impl Fn(&Stop) -> bool,
) -> (Vec<v1::Stop>, String) {
    let stops = graphs.iter().flat_map(|&(graph, after)| {
        // The graph lists its stops by `stop_id`, and the core keeps that order.
        let range = planner.stops.ranges[graph.idx as usize].clone();
        let stops = &planner.stops.stops[range.start as usize..range.end as usize];
        let start = after.map_or(0, |id| stops.partition_point(|s| s.stop_id.as_str() <= id));
        stops[start..].iter().map(move |s| (graph, s))
    });
    let listed = stops
        .filter(|(_, s)| is_listed(s))
        .map(|(graph, s)| stop(&graph.id, s));
    page(listed, size, |s| PageToken::encode(&s.feed_id, &s.stop_id))
}

/// What the graph refused (an unknown id, a cursor it does not know) is the
/// caller's error; anything else makes the graph unavailable.
pub(super) fn graph_error(e: GraphError) -> ApiError {
    match e.answer {
        Some(a) if matches!(a.code, ErrorCode::NotFound | ErrorCode::InvalidRequest) => {
            ApiError::new(a.code, a.message)
        }
        _ => e.into(),
    }
}

fn alerts(graph: &RegionalGraph, alerts: Vec<Alert>) -> Vec<v1::Alert> {
    let alerts = alerts.into_iter();
    alerts.map(|a| convert::alert(graph, a)).collect()
}

fn stop(feed_id: &str, s: &Stop) -> v1::Stop {
    v1::Stop {
        feed_id: feed_id.to_string(),
        stop_id: s.stop_id.clone(),
        name: s.name.clone(),
        lat: s.lat,
        lon: s.lon,
        code: s.code.clone(),
        parent_station_id: s.parent_station.clone(),
    }
}

/// What one graph answered, with the positions of its stops in the request.
type Answer<'a> = (&'a RegionalGraph, Vec<usize>, DeparturesResponse);

/// Leaves out the trains that are there from another feed too, or in another
/// version. What tells the most stays: what is known in real time, then the train
/// with more stops ahead (a feed can end at a border), then the one with a
/// headsign, then the first by `feed_id` and `trip_id`.
fn list_trains_once(planner: &Planner, stops: &[v1::StopRef], answers: &mut [Answer]) {
    struct Listed<'a> {
        graph: &'a RegionalGraph,
        dated: &'a DatedDeparture,
        call: TrainCall<'a>,
        /// Which answer, stop and departure it is.
        at: [usize; 3],
    }
    let point = |graph: &RegionalGraph, stop_id: &str| {
        let stop = planner.stops.stop(planner.stops.idx(graph.idx, stop_id)?);
        Some([stop.lon, stop.lat])
    };
    let mut by_number: HashMap<&str, Vec<Listed>> = HashMap::new();
    for (a, (graph, positions, found)) in answers.iter().enumerate() {
        for (s, (&position, departures)) in positions.iter().zip(&found.departures).enumerate() {
            let Some(station) = point(graph, &stops[position].stop_id) else { continue };
            for (d, dated) in departures.iter().enumerate() {
                let StopDeparture { trip_short_name, scheduled_departure, .. } = &dated.departure;
                let (Some(number), Some(time)) = (trip_short_name, *scheduled_departure) else {
                    continue;
                };
                let clock = ServiceClock::new(dated.service_date, graph.tz);
                let departure = clock.at(time, graph.tz).timestamp();
                let call = TrainCall { number, departure, station };
                let listed = Listed { graph, dated, call, at: [a, s, d] };
                by_number.entry(number).or_default().push(listed);
            }
        }
    }
    let rank = |l: &Listed| {
        let DatedDeparture { departure: d, onward_stop_ids, .. } = l.dated;
        let is_scheduled = d.realtime_state == RealtimeState::Scheduled;
        let ids = (l.graph.id.clone(), d.trip_id.clone());
        (is_scheduled, Reverse(onward_stop_ids.len()), d.headsign.is_none(), ids)
    };
    // One of them ends where the other calls too. Parts of a train that split on
    // the way do not, and each is the only one to its end.
    let ends_on = |a: &Listed, b: &Listed| {
        let end = a.dated.onward_stop_ids.last().and_then(|id| point(a.graph, id));
        let mut calls = b.dated.onward_stop_ids.iter().filter_map(|id| point(b.graph, id));
        end.is_some_and(|end| calls.any(|call| is_same_station(end, call)))
    };
    // A feed can cancel one version of a train and run another. A second feed says
    // that the train runs only with a prediction, not with its timetable.
    let only_one_runs = |a: &Listed, b: &Listed| {
        let states = [a, b].map(|l| l.dated.departure.realtime_state);
        let canceled = states.map(|state| state == RealtimeState::Canceled);
        canceled[0] != canceled[1]
            && (a.graph.idx == b.graph.idx || states.contains(&RealtimeState::Updated))
    };
    let is_same = |a: &Listed, b: &Listed| {
        // One train can call at two of the stops.
        let run = |l: &Listed| (l.graph.idx, l.dated.departure.trip_id.clone());
        a.call.agrees_with(&b.call)
            && run(a) != run(b)
            && (ends_on(a, b) || ends_on(b, a))
            && !only_one_runs(a, b)
    };
    let mut copies: HashSet<[usize; 3]> = HashSet::new();
    for trains in by_number.values().filter(|trains| trains.len() > 1) {
        let shown = first_copies(trains, rank, is_same);
        copies.extend(trains.iter().zip(shown).filter(|(_, shown)| !shown).map(|(t, _)| t.at));
    }
    for (a, (.., found)) in answers.iter_mut().enumerate() {
        for (s, departures) in found.departures.iter_mut().enumerate() {
            let mut d = 0..;
            departures.retain(|_| !copies.contains(&[a, s, d.next().unwrap_or_default()]));
        }
        let left = found.departures.iter().flatten();
        let used: HashSet<&str> = left.map(|d| &*d.departure.route_id).collect();
        found.routes.retain(|r| used.contains(&*r.route_id));
    }
}

/// `tz` is the timezone of the graph, `zone` that of the stop.
fn stop_departure(
    d: StopDeparture,
    service_date: NaiveDate,
    tz: Tz,
    zone: Tz,
) -> v1::StopDeparture {
    let clock = ServiceClock::new(service_date, tz);
    let time = |t| convert::time(clock.at(t, zone));
    v1::StopDeparture {
        trip_id: d.trip_id,
        route_id: d.route_id,
        headsign: d.headsign,
        arrival: time(d.arrival),
        departure: time(d.departure),
        scheduled_arrival: d.scheduled_arrival.map(time),
        scheduled_departure: d.scheduled_departure.map(time),
        realtime_state: convert::realtime_state(d.realtime_state),
        service_date: Some(service_date.to_string()),
        trip_short_name: d.trip_short_name,
    }
}

fn stop_place(planner: &Planner, p: &Place) -> v1::StopPlace {
    let feed_id = |s| &planner.graphs[planner.stops.graph(s) as usize].id;
    let stops = p.stops.iter().map(|&s| stop(feed_id(s), planner.stops.stop(s)));
    v1::StopPlace {
        name: p.name.to_string(),
        position: Some(v1::LatLon { lat: p.point[1], lon: p.point[0] }),
        modes: p.modes.iter().map(|&m| convert::mode(m) as i32).collect(),
        stops: stops.collect(),
        route_count: p.routes,
        locality: p.town.as_ref().map(|town| town.name.to_string()),
    }
}

fn route(feed_id: &str, r: &Route) -> v1::Route {
    v1::Route {
        feed_id: feed_id.to_string(),
        route_id: r.route_id.clone(),
        short_name: r.short_name.clone(),
        long_name: r.long_name.clone(),
        mode: convert::mode(r.mode) as i32,
        route_type: r.route_type,
        agency_name: r.agency_name.clone(),
        color: r.color.clone(),
        text_color: r.text_color.clone(),
    }
}

fn trip(feed_id: &str, t: Trip) -> v1::Trip {
    v1::Trip {
        feed_id: feed_id.to_string(),
        trip_id: t.trip_id,
        route_id: t.route_id,
        headsign: t.headsign,
        short_name: t.short_name,
        direction_id: t.direction_id.map(u32::from),
        service_id: t.service_id,
        start_time_s: t.start_time,
        end_time_s: t.end_time,
    }
}
