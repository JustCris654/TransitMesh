//! A fake graph service implementing the graph API (`docs/contracts.md`,
//! section 2) over in-memory data. Used by tests and by the
//! `tm-mock-graph` binary so the core can run without the real graph.
//!
//! Simplification: every trip runs on every date of the feed validity except
//! `no_service_dates`, with the same service-day times. Like the real graph,
//! `/v1/patterns-by-stops` returns the trips of `date - 1`, `date` and
//! `date + 1` shifted onto the reference date.
//!
//! Of the endpoints behind the mobility API (2.8 to 2.10, 2.14) only one trip is
//! there, for the plans from on board: the test of the others
//! (`tests/grpc_mobility.rs`) runs the real graph.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::NaiveDate;
use tm_contract::graph::{
    CalendarQuery, CalendarResponse, FeedCounts, FeedInfo, Licence, Pattern, PatternTrip,
    PatternsByStopsRequest, PatternsByStopsResponse, Route, RoutesResponse, ServiceDay, Stop,
    StopsQuery, StopsResponse, TripSegment, TripSegmentsRequest, TripSegmentsResponse,
    MAX_CALENDAR_DAYS, MAX_SEGMENTS_PER_REQUEST, MAX_STOP_IDS_PER_REQUEST, MAX_WINDOW_SECONDS,
};
use tm_contract::http::{WireBody, WireFormat, WireResponse, SCHEMA_HEADER};
use tm_contract::mobility::{Trip, TripDetail, TripDetailQuery, TripStopTime};
use tm_contract::realtime::RealtimeState;
use tm_contract::{
    parse_bbox, BicycleRule, BicycleState, ErrorBody, ErrorCode, Geometry, Health, HealthStatus,
    Mode,
};

/// What the fake graph serves.
#[derive(Debug, Clone)]
pub struct MockGraphData {
    pub feed: FeedInfo,
    pub stops: Vec<Stop>,
    pub routes: Vec<Route>,
    pub patterns: Vec<Pattern>,
    /// Dates inside the validity on which nothing runs.
    pub no_service_dates: Vec<NaiveDate>,
    /// Paths (e.g. `/v1/patterns-by-stops`) answered with 500 `internal`.
    pub failing_paths: Vec<String>,
    /// Paths answered only after a delay (to observe parallel calls).
    pub delayed_paths: Vec<(String, Duration)>,
    /// What is known of bicycles on board, by `trip_id`: nothing of the others.
    pub bicycles: HashMap<String, BicycleRule>,
}

impl MockGraphData {
    /// Whether the fixture trips run on `date`.
    pub fn runs_on(&self, date: NaiveDate) -> bool {
        (self.feed.valid_from..=self.feed.valid_to).contains(&date)
            && !self.no_service_dates.contains(&date)
    }

    fn bicycles_on(&self, trip_id: &str) -> BicycleRule {
        self.bicycles.get(trip_id).cloned().unwrap_or_default()
    }

    /// The routes, with what their trips say of bicycles.
    fn routes(&self) -> impl Iterator<Item = Route> + '_ {
        self.routes.iter().map(|route| {
            let patterns = self.patterns.iter().filter(|p| p.route_id == route.route_id);
            let trips = patterns.flat_map(|p| &p.trips);
            let states = trips.map(|t| self.bicycles_on(&t.trip_id).state);
            Route { bicycles: BicycleState::best(states), ..route.clone() }
        })
    }

    /// The same data under another `feed_id` (graph id).
    pub fn with_feed_id(mut self, feed_id: &str) -> Self {
        self.feed.feed_id = feed_id.into();
        self.feed.name = format!("Mock feed {feed_id}");
        self.feed.licence.attribution = format!("Mock data: {feed_id}");
        self
    }

    /// Recomputes `feed.counts` and `feed.bbox` from the data.
    pub fn with_derived_feed_fields(mut self) -> Self {
        self.stops.sort_by(|a, b| a.stop_id.cmp(&b.stop_id));
        self.feed.counts = FeedCounts {
            stops: self.stops.len() as u32,
            routes: self.routes.len() as u32,
            trips: self.patterns.iter().map(|p| p.trips.len() as u32).sum(),
            patterns: self.patterns.len() as u32,
        };
        if !self.stops.is_empty() {
            let fold = |f: fn(f64, f64) -> f64, init: f64, get: fn(&Stop) -> f64| {
                self.stops.iter().map(get).fold(init, f)
            };
            self.feed.bbox = [
                fold(f64::min, f64::INFINITY, |s| s.lon),
                fold(f64::min, f64::INFINITY, |s| s.lat),
                fold(f64::max, f64::NEG_INFINITY, |s| s.lon),
                fold(f64::max, f64::NEG_INFINITY, |s| s.lat),
            ];
        }
        self
    }
}

/// Which version of the wire format (contract 1.3) the fake graph plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MockWire {
    /// rkyv and JSON, like a graph of this version.
    #[default]
    Current,
    /// rkyv of another schema and JSON.
    OtherSchema,
    /// JSON whatever the headers say, like a graph from before rkyv.
    JsonOnly,
}

/// A running fake graph.
#[derive(Debug)]
pub struct MockGraph {
    pub addr: SocketAddr,
    /// Requests served so far (all paths).
    pub calls: Arc<AtomicU32>,
    /// While set, every request is answered 503 (a graph that went down).
    pub down: Arc<AtomicBool>,
    wire: Arc<Mutex<MockWire>>,
    task: tokio::task::JoinHandle<()>,
}

impl MockGraph {
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn call_count(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }

    /// Simulates the graph going down (or coming back).
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// Simulates a restart in another version.
    pub fn set_wire(&self, wire: MockWire) {
        *self.wire.lock().expect("wire lock") = wire;
    }
}

impl Drop for MockGraph {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone)]
struct MockState {
    data: Arc<MockGraphData>,
    calls: Arc<AtomicU32>,
    down: Arc<AtomicBool>,
    wire: Arc<Mutex<MockWire>>,
}

/// Serves `data` on `bind` (use `127.0.0.1:0` for a free port).
pub async fn spawn(data: MockGraphData, bind: &str) -> std::io::Result<MockGraph> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let addr = listener.local_addr()?;
    let state = MockState {
        data: Arc::new(data),
        calls: Arc::default(),
        down: Arc::default(),
        wire: Arc::default(),
    };
    let app = router(state.clone());
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok(MockGraph {
        addr,
        calls: state.calls,
        down: state.down,
        wire: state.wire,
        task,
    })
}

fn router(state: MockState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/v1/feed", get(feed))
        .route("/v1/stops", get(stops))
        .route("/v1/routes", get(routes))
        .route("/v1/calendar", get(calendar))
        .route("/v1/patterns-by-stops", post(patterns_by_stops))
        .route("/v1/trip-segments", post(trip_segments))
        .route("/v1/trips/{trip_id}", get(trip))
        .fallback(|| async { error(ErrorCode::NotFound, "no such endpoint") })
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            before_each,
        ))
        .with_state(state)
}

async fn before_each(
    State(state): State<MockState>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    state.calls.fetch_add(1, Ordering::SeqCst);
    if state.down.load(Ordering::SeqCst) {
        return error(ErrorCode::NotReady, "mock graph is down");
    }
    let delay = state
        .data
        .delayed_paths
        .iter()
        .find(|(p, _)| p == request.uri().path())
        .map(|(_, d)| *d);
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    if state
        .data
        .failing_paths
        .iter()
        .any(|p| p == request.uri().path())
    {
        return error(ErrorCode::Internal, "injected failure");
    }
    let wire = *state.wire.lock().expect("wire lock");
    let headers = request.headers_mut();
    match wire {
        MockWire::Current => {}
        MockWire::OtherSchema => {
            headers.insert(SCHEMA_HEADER, HeaderValue::from_static("other"));
        }
        MockWire::JsonOnly => {
            headers.remove(header::ACCEPT);
            headers.remove(header::CONTENT_TYPE);
        }
    }
    next.run(request).await
}

fn error(code: ErrorCode, message: impl Into<String>) -> Response {
    ErrorBody::new(code, message).into_response()
}

async fn health() -> Json<Health> {
    Json(Health {
        status: HealthStatus::Ok,
        service: "graph".into(),
        version: "mock".into(),
    })
}

async fn feed(State(s): State<MockState>, format: WireFormat) -> WireResponse<FeedInfo> {
    WireResponse(format, s.data.feed.clone())
}

async fn stops(
    State(s): State<MockState>,
    format: WireFormat,
    Query(q): Query<StopsQuery>,
) -> Response {
    let bbox = match q.bbox.as_deref().map(parse_bbox).transpose() {
        Ok(b) => b,
        Err(e) => return error(ErrorCode::InvalidRequest, e),
    };
    let stops: Vec<Stop> = s
        .data
        .stops
        .iter()
        .filter(|st| {
            bbox.is_none_or(|b| {
                st.lon >= b[0] && st.lat >= b[1] && st.lon <= b[2] && st.lat <= b[3]
            })
        })
        .cloned()
        .collect();
    let calls_at = |route: &Route, stop: &Stop| {
        let mut patterns = s.data.patterns.iter();
        patterns.any(|p| p.route_id == route.route_id && p.stop_ids.contains(&stop.stop_id))
    };
    let stop_routes = stops
        .iter()
        .map(|stop| {
            let routes = (0..).zip(&s.data.routes);
            routes.filter(|(_, r)| calls_at(r, stop)).map(|(i, _)| i).collect()
        })
        .collect();
    let stop_timezones = Vec::new();
    WireResponse(format, StopsResponse { stops, stop_routes, stop_timezones }).into_response()
}

async fn routes(State(s): State<MockState>, format: WireFormat) -> WireResponse<RoutesResponse> {
    WireResponse(format, RoutesResponse { routes: s.data.routes().collect() })
}

async fn calendar(
    State(s): State<MockState>,
    format: WireFormat,
    Query(q): Query<CalendarQuery>,
) -> Response {
    let to = q.to.unwrap_or(q.from);
    let span = (to - q.from).num_days();
    if !(0..=MAX_CALENDAR_DAYS).contains(&span) {
        return error(
            ErrorCode::InvalidRequest,
            "to must be within 31 days after from",
        );
    }
    let feed = &s.data.feed;
    let trips = s.data.patterns.iter().map(|p| p.trips.len() as u32).sum();
    let days = q
        .from
        .iter_days()
        .take(span as usize + 1)
        .map(|date| {
            let runs = s.data.runs_on(date);
            ServiceDay {
                date,
                in_feed_range: (feed.valid_from..=feed.valid_to).contains(&date),
                service_ids: if runs { vec!["MOCK".into()] } else { vec![] },
                trip_count: if runs { trips } else { 0 },
            }
        })
        .collect();
    WireResponse(format, CalendarResponse { days }).into_response()
}

async fn patterns_by_stops(
    State(s): State<MockState>,
    format: WireFormat,
    WireBody(req): WireBody<PatternsByStopsRequest>,
) -> Response {
    if req.stop_ids.is_empty() {
        return error(ErrorCode::InvalidRequest, "stop_ids must not be empty");
    }
    if req.stop_ids.len() > MAX_STOP_IDS_PER_REQUEST {
        return error(ErrorCode::PayloadTooLarge, "too many stop_ids");
    }
    if req.to_time < req.from_time || req.to_time - req.from_time > MAX_WINDOW_SECONDS {
        return error(ErrorCode::InvalidRequest, "invalid time window");
    }
    let data = &s.data;
    let service_dates: Vec<(NaiveDate, i32)> = [(-1i64, -86_400), (0, 0), (1, 86_400)]
        .into_iter()
        .map(|(days, shift)| (req.date + chrono::Duration::days(days), shift))
        .filter(|&(date, _)| data.runs_on(date))
        .collect();
    let patterns: Vec<Pattern> = data
        .patterns
        .iter()
        .filter(|p| !req.exclude_pattern_ids.contains(&p.pattern_id))
        .filter(|p| {
            let (without, end) = if req.alighting {
                (&p.no_drop_off, 0)
            } else {
                (&p.no_pickup, p.stop_ids.len() - 1)
            };
            p.stop_ids.iter().enumerate().any(|(i, id)| {
                i != end && !without.contains(&(i as u32)) && req.stop_ids.contains(id)
            })
        })
        .map(|p| Pattern {
            trips: service_dates
                .iter()
                .flat_map(|&(service_date, shift)| {
                    p.trips.iter().map(move |t| PatternTrip {
                        service_date,
                        arrivals: t.arrivals.iter().map(|a| a + shift).collect(),
                        departures: t.departures.iter().map(|d| d + shift).collect(),
                        ..t.clone()
                    })
                })
                .filter(|t| trip_overlaps(t, req.from_time, req.to_time))
                .filter(|t| {
                    let state = data.bicycles_on(&t.trip_id).state;
                    req.bicycles.is_empty() || req.bicycles.contains(&state)
                })
                .collect(),
            ..p.clone()
        })
        .filter(|p| !p.trips.is_empty())
        .collect();
    let routes = data
        .routes()
        .filter(|r| patterns.iter().any(|p| p.route_id == r.route_id))
        .collect();
    let unknown_stop_ids = req
        .stop_ids
        .iter()
        .filter(|id| !data.stops.iter().any(|st| &st.stop_id == *id))
        .cloned()
        .collect();
    let found = PatternsByStopsResponse {
        date: req.date,
        feed_version: data.feed.feed_version.clone(),
        patterns,
        routes,
        unknown_stop_ids,
        realtime_version: None,
    };
    WireResponse(format, found).into_response()
}

fn trip_overlaps(trip: &PatternTrip, from: i32, to: i32) -> bool {
    let (Some(&start), Some(&end)) = (trip.departures.first(), trip.arrivals.last()) else {
        return false;
    };
    start <= to && end >= from
}

async fn trip_segments(
    State(s): State<MockState>,
    format: WireFormat,
    WireBody(req): WireBody<TripSegmentsRequest>,
) -> Response {
    if req.segments.len() > MAX_SEGMENTS_PER_REQUEST {
        return error(ErrorCode::PayloadTooLarge, "too many segments");
    }
    let mut out = Vec::with_capacity(req.segments.len());
    for seg in &req.segments {
        let Some(pattern) = s
            .data
            .patterns
            .iter()
            .find(|p| p.trips.iter().any(|t| t.trip_id == seg.trip_id))
        else {
            return error(
                ErrorCode::NotFound,
                format!("unknown trip_id {}", seg.trip_id),
            );
        };
        let (from, to) = (seg.from_index as usize, seg.to_index as usize);
        if from >= to || to >= pattern.stop_ids.len() {
            return error(
                ErrorCode::InvalidRequest,
                "need from_index < to_index <= last",
            );
        }
        let stop_ids: Vec<String> = pattern.stop_ids[from..=to].to_vec();
        let coordinates = stop_ids
            .iter()
            .filter_map(|id| s.data.stops.iter().find(|st| &st.stop_id == id))
            .map(|st| [st.lon, st.lat])
            .collect();
        out.push(TripSegment {
            trip_id: seg.trip_id.clone(),
            from_index: seg.from_index,
            to_index: seg.to_index,
            stop_ids,
            geometry: Geometry::LineString { coordinates },
            from_shape: false,
            realtime_state: RealtimeState::Scheduled,
            scheduled_departure: None,
            scheduled_arrival: None,
            stop_states: Vec::new(),
            alerts: Vec::new(),
            bicycles: s.data.bicycles_on(&seg.trip_id),
        });
    }
    WireResponse(format, TripSegmentsResponse { segments: out }).into_response()
}

async fn trip(
    State(s): State<MockState>,
    format: WireFormat,
    Path(trip_id): Path<String>,
    Query(q): Query<TripDetailQuery>,
) -> Response {
    let data = &s.data;
    let of = |p: &'_ Pattern| p.trips.iter().find(|t| t.trip_id == trip_id).cloned();
    let known = data.patterns.iter().find_map(|p| Some((p, of(p)?)));
    let runs = q.date.is_none_or(|date| data.runs_on(date));
    let Some((pattern, times)) = known.filter(|_| runs) else {
        return error(ErrorCode::NotFound, format!("unknown trip_id {trip_id}"));
    };
    let calls = pattern.stop_ids.iter().zip(times.arrivals.iter().zip(&times.departures));
    let stop_times: Vec<TripStopTime> = calls
        .filter_map(|(id, (&arrival, &departure))| {
            Some(TripStopTime {
                stop: data.stops.iter().find(|s| s.stop_id == *id)?.clone(),
                scheduled_stop_id: None,
                arrival,
                departure,
                realtime_arrival: None,
                realtime_departure: None,
                realtime_state: RealtimeState::Scheduled,
            })
        })
        .collect();
    let route = data.routes.iter().find(|r| r.route_id == pattern.route_id);
    let (Some(route), Some(first), Some(last)) = (route, stop_times.first(), stop_times.last())
    else {
        return error(ErrorCode::Internal, "a pattern without route or stops");
    };
    let found = TripDetail {
        bicycles: data.bicycles_on(&trip_id),
        trip: Trip {
            trip_id,
            route_id: pattern.route_id.clone(),
            headsign: times.headsign.clone(),
            short_name: None,
            direction_id: pattern.direction_id,
            service_id: "MOCK".into(),
            start_time: first.departure,
            end_time: last.arrival,
        },
        route: route.clone(),
        geometry: Geometry::LineString {
            coordinates: stop_times.iter().map(|s| [s.stop.lon, s.stop.lat]).collect(),
        },
        stop_times,
        realtime_state: RealtimeState::Scheduled,
        alerts: Vec::new(),
    };
    WireResponse(format, found).into_response()
}

/// Builds a [`MockGraphData`] around `stops`, with the ACTV feed metadata of
/// the contract examples and no transit service.
pub fn data_with_stops(stops: Vec<Stop>) -> MockGraphData {
    MockGraphData {
        feed: FeedInfo {
            feed_id: "actv-aut".into(),
            name: "ACTV automobilistico (bus + tram)".into(),
            publisher_name: "ACTV S.p.a".into(),
            publisher_url: Some("http://www.actv.it/".into()),
            timezone: "Europe/Rome".into(),
            lang: Some("it".into()),
            bbox: [0.0; 4],
            valid_from: NaiveDate::from_ymd_opt(2026, 11, 16).expect("valid date"),
            valid_to: NaiveDate::from_ymd_opt(2027, 1, 15).expect("valid date"),
            feed_version: "mock00000000".into(),
            licence: Licence {
                name: "IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)".into(),
                url:
                    "https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf"
                        .into(),
                attribution: "Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia".into(),
            },
            counts: FeedCounts {
                stops: 0,
                routes: 0,
                trips: 0,
                patterns: 0,
            },
        },
        stops,
        routes: Vec::new(),
        patterns: Vec::new(),
        no_service_dates: Vec::new(),
        failing_paths: Vec::new(),
        delayed_paths: Vec::new(),
        bicycles: HashMap::new(),
    }
    .with_derived_feed_fields()
}

fn stop(stop_id: &str, name: &str, lat: f64, lon: f64) -> Stop {
    Stop {
        stop_id: stop_id.into(),
        name: name.into(),
        lat,
        lon,
        code: Some(stop_id.into()),
        parent_station: None,
    }
}

fn route(route_id: &str, short_name: &str, long_name: &str, color: &str) -> Route {
    Route {
        route_id: route_id.into(),
        agency_id: Some("ACTV".into()),
        agency_name: Some("ACTVs.p.a".into()),
        short_name: Some(short_name.into()),
        long_name: Some(long_name.into()),
        route_type: 3,
        mode: Mode::Bus,
        color: Some(color.into()),
        text_color: Some("#FFFFFF".into()),
        bicycles: BicycleState::Unknown,
    }
}

/// Trips `{prefix}{i:02}` leaving every 10 min from `first`, `step` s between stops.
fn trips(
    prefix: &str,
    first: i32,
    count: i32,
    stops: i32,
    step: i32,
    headsign: &str,
) -> Vec<PatternTrip> {
    (0..count)
        .map(|i| {
            let start = first + i * 600;
            let times: Vec<i32> = (0..stops).map(|k| start + step * k).collect();
            PatternTrip {
                trip_id: format!("{prefix}{i:02}"),
                service_date: NaiveDate::from_ymd_opt(2026, 11, 30).expect("valid date"),
                headsign: Some(headsign.into()),
                trip_short_name: None,
                arrivals: times.clone(),
                departures: times,
            }
        })
        .collect()
}

/// Stops and two bus lines laid over `core/tests/fixtures/grid.osm` (a 4 x 4
/// street grid in Mestre, nodes 0.001 deg lat / 0.0014 deg lon apart from
/// 45.490, 12.240; row 0 south, column 0 west). `FAR` is too far from any
/// street to be linked.
///
/// - Line `1` (`R1:0`): S1 (NW corner) -> S2 (centre) -> S3 (SE corner),
///   trips `T00`..`T17` every 10 min from 06:00 (2 min per stop), plus
///   `TN` at 24:30 (after-midnight service, seen the next day at 00:30).
/// - Line `2` (`R2:0`): S5 (east edge, ~120 m walk from S3) -> S4 (NE
///   corner), trips `U00`..`U17` every 10 min from 06:06:40 (1 min ride),
///   so S1 -> S4 is fastest with line 1, a walk at S3/S5 and line 2.
pub fn fixture() -> MockGraphData {
    let stops = vec![
        stop("S1", "Fixture Nord", 45.4931, 12.2400),
        stop("S2", "Fixture Centro", 45.4911, 12.2421),
        stop("S3", "Fixture Sud", 45.4899, 12.2442),
        stop("S4", "Fixture Nord Est", 45.4930, 12.2441),
        stop("S5", "Fixture Est", 45.4910, 12.2443),
        stop("FAR", "Fixture Lontana", 45.5200, 12.3000),
    ];
    let mut line1 = trips("T", 6 * 3600, 18, 3, 120, "Fixture Sud");
    line1.extend(trips("TN", 24 * 3600 + 1800, 1, 3, 120, "Fixture Sud"));
    line1[18].trip_id = "TN".into();
    MockGraphData {
        routes: vec![
            route("R1", "1", "Fixture Nord - Fixture Sud", "#5B5B5B"),
            route("R2", "2", "Fixture Est - Fixture Nord Est", "#E31E24"),
        ],
        patterns: vec![
            Pattern {
                pattern_id: "R1:0".into(),
                route_id: "R1".into(),
                direction_id: Some(0),
                stop_ids: vec!["S1".into(), "S2".into(), "S3".into()],
                no_pickup: vec![],
                no_drop_off: vec![],
                trips: line1,
            },
            Pattern {
                pattern_id: "R2:0".into(),
                route_id: "R2".into(),
                direction_id: Some(0),
                stop_ids: vec!["S5".into(), "S4".into()],
                no_pickup: vec![],
                no_drop_off: vec![],
                trips: trips("U", 6 * 3600 + 400, 18, 2, 60, "Fixture Nord Est"),
            },
        ],
        ..data_with_stops(stops)
    }
    .with_derived_feed_fields()
}

/// Three graphs over the same street grid, for multi-graph tests. Stop,
/// route and pattern ids deliberately collide across graphs (`"1"`, `"2"`,
/// `"A"`, `"A:0"`): only the graph tells them apart.
///
/// - `bus-a` (bus): `1` at the NW corner -> `2` at the SE corner, trips
///   `BA00`.. every 10 min from 06:00, 4 min ride.
/// - `rail-b` (rail, `route_type` 2): `1` at the SE corner (~20 m from
///   `bus-a` `2`, a cross-graph transfer) -> `2` at the SW corner, trips
///   `RB00`.. every 10 min from 06:06, 1 min ride.
/// - `far-c` (bus): two stops 15 km away, never linked to the grid.
///
/// NW -> SW (west edge of the grid) by transit therefore needs both
/// `bus-a` and `rail-b`.
pub fn multi_fixture() -> [MockGraphData; 3] {
    let line = |id: &str, stops: [&str; 2], trips: Vec<PatternTrip>| Pattern {
        pattern_id: format!("{id}:0"),
        route_id: id.into(),
        direction_id: Some(0),
        stop_ids: stops.iter().map(|s| s.to_string()).collect(),
        no_pickup: vec![],
        no_drop_off: vec![],
        trips,
    };
    let bus = MockGraphData {
        routes: vec![Route {
            agency_name: Some("Bus A S.p.A.".into()),
            ..route("A", "A", "Nord Ovest - Sud Est", "#0000AA")
        }],
        patterns: vec![line(
            "A",
            ["1", "2"],
            trips("BA", 6 * 3600, 18, 2, 240, "Sud Est"),
        )],
        ..data_with_stops(vec![
            stop("1", "Bus Nord Ovest", 45.4931, 12.2400),
            stop("2", "Bus Sud Est", 45.4899, 12.2442),
        ])
    }
    .with_feed_id("bus-a")
    .with_derived_feed_fields();
    let rail = MockGraphData {
        routes: vec![Route {
            agency_name: Some("Rail B".into()),
            route_type: 2,
            mode: Mode::Rail,
            ..route("A", "R", "Sud Est - Sud Ovest", "#AA0000")
        }],
        patterns: vec![line(
            "A",
            ["1", "2"],
            trips("RB", 6 * 3600 + 360, 18, 2, 60, "Sud Ovest"),
        )],
        ..data_with_stops(vec![
            stop("1", "Stazione Sud Est", 45.4900, 12.2444),
            stop("2", "Stazione Sud Ovest", 45.4900, 12.2400),
        ])
    }
    .with_feed_id("rail-b")
    .with_derived_feed_fields();
    let far = MockGraphData {
        routes: vec![route("A", "F", "Lontano", "#00AA00")],
        patterns: vec![line(
            "A",
            ["1", "2"],
            trips("FC", 6 * 3600, 18, 2, 300, "Lontano 2"),
        )],
        ..data_with_stops(vec![
            stop("1", "Lontano 1", 45.6000, 12.4000),
            stop("2", "Lontano 2", 45.6100, 12.4100),
        ])
    }
    .with_feed_id("far-c")
    .with_derived_feed_fields();
    [bus, rail, far]
}
