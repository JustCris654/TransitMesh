//! Loaded planner state and the `/plan` flow, over one or more regional
//! graphs (`docs/internals/search.md`).

mod round_trip;

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use chrono_tz::Tz;
use tm_contract::graph::{
    FeedInfo, Pattern, PatternTrip, Route, Stop, StopsInTimezone, StopsResponse, TripSegment,
    TripSegmentRef, TripSegmentsRequest, MAX_SEGMENTS_PER_REQUEST,
};
use tm_contract::mobility::{TripDetail, TripStopTime};
use tm_contract::plan::{
    self, FeedSummary, GraphPlanStatus, GraphRole, GraphTiming, InfoResponse, Itinerary, Leg,
    LegAlternative, MapStop, Place, PlanRequest, PlanResponse, PlanWarning, Timing, VehicleUse,
    WarningCode,
};
use tm_contract::realtime::RealtimeState;
use tm_contract::{Bbox, ErrorCode, Mode, ServiceTime};

use crate::alternatives::{Alternatives, Departures, Other};
use crate::bicycles::BicycleStops;
use crate::config::{GraphSpec, Params};
use crate::error::ApiError;
use crate::fleets::{saves_time, Fed, Feeder, Feeders, Fleets, Rental, When};
use crate::geo::{contains, haversine_m, line_length_m};
use crate::graph_client::{CallStats, GraphClient, GraphError};
use crate::graphs::{adjacency, graphs_in_corridor, select_graphs, CalendarCache, RegionalGraph};
use crate::locality::Localities;
use crate::no_bicycles::NoBicycles;
use crate::osm::read_pbf;
use crate::own::{self, Own};
use crate::parking::{ParkingPlaces, Parkings};
use crate::plan::{
    check_feed_date, check_own_vehicle, check_point, is_worth_its_effort, is_worth_offering,
    itinerary, leg_route, place_at, realtime_of, resolve_departure, stop_place, street_leg,
    transit_leg, DirectWalk, Selection, ServiceClock, MIN_GAIN_PER_CHANGE_S,
};
use crate::raptor::{
    GoingOn, Journey, JourneyLeg, PatternStore, Ride, RunOnBoard, Search,
};
use crate::ride::Places;
use crate::same_train::drop_copies;
use crate::sharing::{Modes, RentalMode};
use crate::steps::walk_steps;
use crate::stops::{Changes, GraphIdx, LinkedStops, StopIdx, StopWalk};
use crate::stop_search::StopSearch;
use crate::street::{Snap, StreetGraph};
use crate::walk::{shortest_path, walk_duration_s, WalkPath};
use crate::zones::zone_of_place;

/// A later departure leaves at least this much after the one before. What is
/// closer is hardly another choice, often the same vehicle in two feeds.
const MIN_HEADWAY_S: ServiceTime = 120;

/// Hours of timetable that a search starts with: this, and some per metre
/// between the two ends (30 km/h). Most plans need no more, also for their later
/// departures; asking for more of it later takes longer than having it from the start.
const SPAN_S: ServiceTime = 3 * 3600;
const SPAN_S_PER_M: f64 = 0.12;

/// Hours of timetable added when they do not suffice. The search starts again then, so
/// it is better to do it once.
const MORE_SPAN_S: ServiceTime = 2 * 3600;

/// An option may arrive this much after the fastest one for every change it has
/// less.
const MAX_DELAY_PER_CHANGE_S: ServiceTime = 1800;

/// The first search goes on this much past the best arrival, to ask for the stops of
/// the later departures along with its own. Their searches would ask for them one
/// round after the other.
const NEXT_STOPS_S: ServiceTime = 1200;

/// How late the vehicle of a traveller on board can be for its patterns to be
/// asked for.
const MAX_LATE_S: ServiceTime = 6 * 3600;

/// Most searches of a plan for every itinerary asked for.
const MAX_SEARCHES: usize = 8;

/// Vehicles are looked for this long after the requested departure.
const LAST_BOARDING_S: ServiceTime = 86_400;

pub const OSM_ATTRIBUTION: &str = "© OpenStreetMap contributors (ODbL)";

/// Everything `/plan` needs: one immutable planner generation. A registry
/// change builds a new generation next to the serving one and swaps it in
/// (`crate::registry`); requests keep the generation they started with.
#[derive(Debug)]
pub struct Planner {
    /// Built once at startup and shared by every generation.
    pub street: Arc<StreetGraph>,
    /// Stops of every graph, in one global index space.
    pub stops: LinkedStops,
    /// The same stops, for the searches with a shared vehicle.
    pub stop_places: Places,
    /// Finds stops by name.
    pub search: StopSearch,
    /// Read once at startup and shared by every generation.
    pub parking_places: Arc<ParkingPlaces>,
    /// Those near a stop.
    pub parkings: Parkings,
    pub bicycles: BicycleStops,
    /// In registry order (static graphs in configuration order, then
    /// registered ones in first-registration order); `graphs[g].idx == g`.
    pub graphs: Vec<RegionalGraph>,
    /// Optional static graphs that did not answer before the startup deadline.
    pub unavailable: Vec<String>,
    /// Per graph: the box of its linked stops.
    coverage: Vec<Option<Bbox>>,
    /// Graphs linked by at least one interchange walk.
    pub adjacency: Vec<BTreeSet<GraphIdx>>,
    /// Plan timezone: the first graph's.
    pub tz: Tz,
    /// Per stop: the timezone of the place (`crate::zones`).
    stop_zones: Vec<Tz>,
    pub params: Params,
}

/// Street-side preparation of a plan.
pub(crate) struct Prepared {
    /// Not set for a plan from on board.
    pub origin: Option<Snap>,
    on_board: Option<OnBoard>,
    pub destination: Snap,
    pub places: EndPlaces,
    pub access: Vec<StopWalk>,
    pub egress: Vec<StopWalk>,
    walk: Option<WalkPath>,
    sharing: Option<Sharing>,
    /// The trips on shared vehicles from door to door.
    rentals: Vec<Rental>,
    /// The stops where a shared vehicle is better than walking, from the origin
    /// and to the destination.
    feeders: [Feeders; 2],
    /// With a bicycle on board of every ride: the longest way on it, in seconds.
    max_bicycle_s: Option<u32>,
}

impl Prepared {
    /// For journeys by public transport between these stops, and nothing else.
    fn new(
        origin: Option<Snap>,
        destination: Snap,
        places: EndPlaces,
        [access, egress]: [Vec<StopWalk>; 2],
    ) -> Prepared {
        Prepared {
            origin,
            on_board: None,
            destination,
            places,
            access,
            egress,
            walk: None,
            sharing: None,
            rentals: Vec::new(),
            feeders: Default::default(),
            max_bicycle_s: None,
        }
    }

    /// The same ends with other stops.
    fn between(&self, stops: [Vec<StopWalk>; 2], max_bicycle_s: Option<u32>) -> Prepared {
        let same_ends = Prepared::new(self.origin, self.destination, self.places.clone(), stops);
        Prepared { max_bicycle_s, ..same_ends }
    }

    /// The stops at each end that can be walked to or that a vehicle feeds: one
    /// that is there now, or later, as `soon` says for the end.
    fn fed_stops(&self, soon: [bool; 2]) -> [Vec<StopWalk>; 2] {
        let with = |walks: &[StopWalk], feeders: Vec<StopWalk>| [walks, &feeders].concat();
        let [access, egress] = &self.feeders;
        [with(&self.access, access.walks(soon[0])), with(&self.egress, egress.walks(soon[1]))]
    }

    /// The vehicles at the ends of a journey between `fed_stops(soon)`, and when
    /// the way at each end starts.
    fn feeders_of(
        &self,
        journey: &Journey,
        soon: [bool; 2],
    ) -> ([Option<Feeder>; 2], [ServiceTime; 2]) {
        let [access, egress] = &self.feeders;
        let first = match journey.legs.first() {
            Some(&JourneyLeg::Access { to, duration_s, .. }) => access.get(soon[0], to, duration_s),
            _ => None,
        };
        let (last, last_s) = match journey.legs.last() {
            Some(&JourneyLeg::Egress { from, duration_s, .. }) => {
                (egress.get(soon[1], from, duration_s), duration_s as ServiceTime)
            }
            _ => (None, 0),
        };
        ([first, last], [journey.departure, journey.arrival - last_s])
    }
}

/// The stops of the places that a request names as origin and destination. Each
/// of them is the end itself.
type EndPlaces = [Vec<StopIdx>; 2];

/// The vehicle that the traveller is on.
struct OnBoard {
    graph: GraphIdx,
    date: NaiveDate,
    /// Position of its next stop.
    next: usize,
    detail: TripDetail,
}

impl OnBoard {
    fn stop(&self, pos: usize) -> &Stop {
        &self.detail.stop_times[pos].stop
    }

    /// Where the traveller can get off first: skipped stops do not count, unless
    /// the whole trip is said not to run.
    fn first_stop(&self) -> &Stop {
        let is_served = |&pos: &usize| !self.is_skipped(pos);
        self.stop((self.next..self.detail.stop_times.len()).find(is_served).unwrap_or(self.next))
    }

    fn is_skipped(&self, pos: usize) -> bool {
        self.detail.realtime_state != RealtimeState::Canceled
            && self.detail.stop_times[pos].realtime_state == RealtimeState::Canceled
    }

    /// The run as `trip_detail` has it, on the clock of `date`, for when no pattern
    /// has it: it is said not to run, or takes nobody on from here.
    fn run(&self, date: NaiveDate) -> (Pattern, Option<Route>) {
        let TripDetail { trip, route, stop_times, .. } = &self.detail;
        let shift = (self.date - date).num_days() as ServiceTime * 86_400;
        let mut calls: Vec<(ServiceTime, ServiceTime)> = Vec::with_capacity(stop_times.len());
        for (pos, s) in stop_times.iter().enumerate().rev() {
            calls.push(match calls.last() {
                // Its times are those of the timetable: it is passed on the way.
                Some(&(arrival, _)) if self.is_skipped(pos) => (arrival, arrival),
                _ => (
                    s.realtime_arrival.unwrap_or(s.arrival) + shift,
                    s.realtime_departure.unwrap_or(s.departure) + shift,
                ),
            });
        }
        let (arrivals, departures) = calls.into_iter().rev().unzip();
        let positions = 0..stop_times.len() as u32;
        let run = Pattern {
            pattern_id: String::new(),
            route_id: route.route_id.clone(),
            direction_id: trip.direction_id,
            stop_ids: stop_times.iter().map(|s| s.stop.stop_id.clone()).collect(),
            no_pickup: Vec::new(),
            no_drop_off: positions.filter(|&pos| self.is_skipped(pos as usize)).collect(),
            trips: vec![PatternTrip {
                trip_id: trip.trip_id.clone(),
                service_date: self.date,
                headsign: trip.headsign.clone(),
                // `trip` has it for buses too: only a pattern says what to show.
                trip_short_name: None,
                arrivals,
                departures,
            }],
        };
        (run, Some(route.clone()))
    }
}

/// The legs that a journey has in place of a walk, by the position of the walk.
pub(crate) type WayLegs = HashMap<usize, Vec<Leg>>;

/// A journey with the vehicles that the search took at its ends.
type FedOption = (Journey, [Option<Feeder>; 2]);

/// The shared vehicles of a plan.
#[derive(Clone)]
struct Sharing {
    fleets: Arc<Fleets>,
    modes: Modes,
    when: When,
}

/// The times of a plan, on the clock of the searches that find its options:
/// the plan's clock, negated with `arrive_by`, where they go back in time.
/// What is said of departures here is then about arrivals, and the reverse.
#[derive(Debug, Clone, Copy)]
struct Times {
    arrive_by: bool,
    /// The requested departure.
    start: ServiceTime,
    /// Itineraries leave from `start` to here.
    window_end: ServiceTime,
    /// The search can extend its timetable up to this time.
    end: ServiceTime,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlanKind {
    OneWay,
    Outbound,
    Return,
    /// Find a return before this many seconds from the first possible start.
    EarlierReturn(ServiceTime),
}

impl PlanKind {
    /// Keep a wider choice until we know which journeys have a return.
    fn candidate_cap(self, limit: usize) -> usize {
        if self == Self::Outbound { 2 * limit } else { limit }
    }
}

/// A plan as it was asked for.
struct Asked {
    kind: PlanKind,
    request: PlanRequest,
    clock: ServiceClock,
    /// The requested departure, or arrival, on `clock`.
    requested: ServiceTime,
    from: [f64; 2],
    to: [f64; 2],
    window_s: ServiceTime,
    /// Most itineraries.
    cap: usize,
    /// The whole way on foot.
    walk: Option<DirectWalk>,
}

impl Asked {
    /// The two ends, as the answer has them. No leg starts at the origin when that is a
    /// vehicle.
    fn ends(&self) -> [Place; 2] {
        [place_at("Origin", self.from), place_at("Destination", self.to)]
    }

    /// Train copies can reach the destination or depart from it at
    /// different times. For round trips, compare them only after pairing.
    fn select_itineraries(&self, itineraries: &mut Vec<Itinerary>) {
        if self.kind == PlanKind::OneWay {
            drop_copies(itineraries);
        }
        if matches!(self.kind, PlanKind::OneWay | PlanKind::Outbound) {
            itineraries.truncate(self.cap);
        }
    }

    /// Whether `journey` is inside the search window.
    fn is_in_window(&self, journey: &Journey) -> bool {
        match self.request.arrive_by {
            false => journey.departure <= self.requested + self.window_s,
            true => journey.arrival >= self.requested - self.window_s,
        }
    }
}

/// The searches of a plan between the same two ends.
struct PlanSearches<'a> {
    /// From a departure. It is the one that may call graphs.
    there: Search<'a>,
    /// Back from an arrival, for the latest departure.
    back: Search<'a>,
    /// Back from the end of `window`, for the latest time to be at each stop.
    latest: Search<'a>,
    window: Option<Window>,
}

/// What a large search saw in full: the journeys that leave after `from` and arrive by
/// `until`. A later departure among them needs no search of that size: a search back from
/// `until` tells which stops are still in time, and they are few.
struct Window {
    from: ServiceTime,
    until: ServiceTime,
    /// The search back has run.
    is_traced: bool,
}

/// A journey to offer, unless a later one is much easier.
struct Held {
    /// Where the search that found it started.
    from: ServiceTime,
    journey: Journey,
}

/// A search to repeat. A search finds the first arrival only. When that is not worth its
/// effort, it may have hidden a later one with shorter walks at the ends.
struct Hidden {
    from: ServiceTime,
    ends_below_s: u32,
}

/// Outcome of the transit search.
struct TransitResult {
    store: PatternStore,
    selection: Selection,
    /// The journeys that take a shared vehicle to the first stop or from the
    /// last one.
    fed: Vec<Fed>,
    /// Rounds of the searches that may call graphs.
    rounds: usize,
    /// For each leg of each of [`Self::journeys`] its other departures, if they were
    /// asked for.
    others: Vec<Vec<Vec<Other>>>,
    segments: Segments,
}

impl TransitResult {
    fn journeys(&self) -> impl Iterator<Item = &Journey> {
        self.selection.journeys.iter().chain(self.fed.iter().map(|f| &f.journey))
    }

    /// A trip spanning two timetable intervals can appear in both batches
    /// under different pattern indices. Compare the actual segments before
    /// offering a second return for the same set of rides.
    fn add_options(&mut self, selection: Selection, fed: Vec<Fed>) {
        if self.selection.journeys.is_empty() && self.fed.is_empty() && !self.selection.include_walk {
            self.selection = selection;
            self.fed = fed;
            return;
        }
        let store = &self.store;
        let same_leg = |(a, b): (&JourneyLeg, &JourneyLeg)| {
            a == b || match (store.ride(a), store.ride(b)) {
                (Some(a), Some(b)) => segment_ref(store, &a) == segment_ref(store, &b),
                _ => false,
            }
        };
        let same = |a: &Journey, b: &Journey| {
            a.departure == b.departure && a.arrival == b.arrival
                && a.legs.len() == b.legs.len()
                && a.legs.iter().zip(&b.legs).all(same_leg)
        };
        self.selection.include_walk |= selection.include_walk;
        for journey in selection.journeys {
            if !self.selection.journeys.iter().any(|j| same(j, &journey)) {
                self.selection.journeys.push(journey);
            }
        }
        for option in fed {
            if !self.fed.iter().any(|f| same(&f.journey, &option.journey)) {
                self.fed.push(option);
            }
        }
    }
}

/// The search for the journeys with the own vehicle in one of its uses. It is apart from
/// that for the others, so that those are the ones of a plan without the vehicle, also when
/// this one fails.
struct OwnSearch {
    vehicle_use: VehicleUse,
    prepared: Prepared,
    found: Option<TransitResult>,
    pg: PlanGraphs,
    stats: CallStats,
}

impl OwnSearch {
    fn new(vehicle_use: VehicleUse, prepared: Prepared, graph_count: usize) -> OwnSearch {
        let (pg, stats) = (PlanGraphs::new(graph_count), CallStats::default());
        OwnSearch { vehicle_use, prepared, found: None, pg, stats }
    }

    async fn run(search: &mut Option<OwnSearch>, planner: &Planner, asked: &Asked) {
        let Some(OwnSearch { prepared, found, pg, stats, .. }) = search else { return };
        *found = planner.by_transit(asked, prepared, None, &[], pg, stats).await.ok().flatten();
    }

    async fn describe(search: &mut Option<OwnSearch>, planner: &Planner, asked: &Asked) {
        let Some(OwnSearch { prepared, found, pg, stats, .. }) = search else { return };
        if planner.describe(asked, prepared, found, pg, stats).await.is_err() {
            *found = None;
        }
    }
}

/// What the graphs say of the rides of an answer.
pub(crate) type Segments = HashMap<(GraphIdx, TripSegmentRef), TripSegment>;

/// Per-plan bookkeeping of the graphs: role, status, warnings, wall time.
pub(crate) struct PlanGraphs {
    roles: Vec<Option<GraphRole>>,
    status: Vec<Option<GraphPlanStatus>>,
    warnings: Vec<PlanWarning>,
    /// First failure, answered as 502 when no graph of the plan is left.
    first_error: Option<GraphError>,
    /// The graphs at an end of the journey where the date is in the validity of none:
    /// there is no journey by public transport. Of two such ends the one whose
    /// timetable ends first.
    without_date: BTreeSet<GraphIdx>,
    wall: Duration,
}

/// The modes of a request.
fn sharing_modes(requested: &[Mode]) -> Result<Modes, ApiError> {
    let known = |&mode: &Mode| {
        RentalMode::of(mode).ok_or_else(|| {
            let message = format!("sharing_modes must be of shared vehicles, got {mode:?}");
            ApiError::invalid_request(message)
        })
    };
    requested.iter().map(known).collect()
}

impl PlanGraphs {
    pub(crate) fn new(n: usize) -> PlanGraphs {
        PlanGraphs {
            roles: vec![None; n],
            status: vec![None; n],
            warnings: Vec::new(),
            first_error: None,
            without_date: BTreeSet::new(),
            wall: Duration::ZERO,
        }
    }

    fn fail(&mut self, g: &RegionalGraph, error: GraphError) {
        tracing::warn!(graph = %g.id, error = error.for_log(), "graph call failed; planning without it");
        if self.status[g.idx as usize] != Some(GraphPlanStatus::Failed) {
            self.warnings.push(PlanWarning {
                code: WarningCode::GraphUnavailable,
                graph_id: Some(g.id.clone()),
                message: error.to_string(),
            });
        }
        self.status[g.idx as usize] = Some(GraphPlanStatus::Failed);
        self.first_error.get_or_insert(error);
    }

    fn failed(&self, g: GraphIdx) -> bool {
        self.status[g as usize] == Some(GraphPlanStatus::Failed)
    }

    /// Adds what another search of the same plan, at the same time, says of them.
    fn merge(&mut self, other: PlanGraphs) {
        let endpoint = Some(GraphRole::Endpoint);
        for (role, more) in self.roles.iter_mut().zip(other.roles) {
            *role = if more == endpoint { more } else { role.or(more) };
        }
        let failed = Some(GraphPlanStatus::Failed);
        for (status, more) in self.status.iter_mut().zip(other.status) {
            *status = if more == failed { more } else { status.or(more) };
        }
        self.first_error = self.first_error.take().or(other.first_error);
        merge_warnings(&mut self.warnings, other.warnings);
        if self.without_date.is_empty() {
            self.without_date = other.without_date;
        }
        self.wall = self.wall.max(other.wall);
    }

    /// 502 when graphs were called and every one of them failed.
    fn check_any_left(&self) -> Result<(), ApiError> {
        let answered = self.status.iter().any(|s| {
            matches!(
                s,
                Some(GraphPlanStatus::Used) | Some(GraphPlanStatus::NoService)
            )
        });
        match &self.first_error {
            Some(e) if !answered => Err(ApiError::from(e.clone())),
            _ => Ok(()),
        }
    }
}

/// Report a problem only once when it affects several searches.
fn merge_warnings(warnings: &mut Vec<PlanWarning>, others: Vec<PlanWarning>) {
    for warning in others {
        let same = |w: &PlanWarning| w.code == warning.code && w.graph_id == warning.graph_id;
        if !warnings.iter().any(same) {
            warnings.push(warning);
        }
    }
}

/// Transit data the core fetches from a graph at startup or registration.
#[derive(Debug, Clone)]
pub struct GraphSnapshot {
    pub feed: FeedInfo,
    pub stops: Vec<Stop>,
    /// For each of `stops`, positions in `routes`.
    pub stop_routes: Vec<Vec<u32>>,
    pub stop_timezones: Vec<StopsInTimezone>,
    pub routes: Vec<Route>,
}

impl GraphSnapshot {
    /// For each stop, the mode and the position in `routes` of its routes.
    fn modes_by_stop(&self) -> impl Iterator<Item = Vec<(Mode, u32)>> + '_ {
        let route = |&r: &u32| self.routes.get(r as usize).map(|route| (route.mode, r));
        (0..self.stops.len()).map(move |i| {
            let positions = self.stop_routes.get(i).into_iter().flatten();
            positions.filter_map(route).collect()
        })
    }

    /// The timezone of the feed. Whoever fetches a snapshot makes sure that it is a
    /// known one, so that a bad graph fails alone.
    pub fn timezone(&self) -> Result<Tz, String> {
        let FeedInfo { feed_id, timezone, .. } = &self.feed;
        timezone.parse().map_err(|e| format!("feed {feed_id} timezone {timezone:?}: {e}"))
    }
}

/// One graph of a planner build.
#[derive(Debug, Clone)]
pub struct GraphInput {
    pub client: GraphClient,
    pub snapshot: Arc<GraphSnapshot>,
    /// A new empty cache, or the previous generation's when the graph's
    /// `(feed_id, feed_version)` is unchanged.
    pub calendar: CalendarCache,
}

/// Reads the OSM extract and builds the walk graph (CPU bound; call from a
/// blocking thread).
pub fn load_street_graph(path: &Path) -> Result<StreetGraph, String> {
    load_streets(path, NoBicycles::default())
}

/// [`load_street_graph`] with the areas where nobody may take a bicycle.
pub fn load_streets(path: &Path, no_bicycles: NoBicycles) -> Result<StreetGraph, String> {
    let started = Instant::now();
    let mut raw = read_pbf(path)?;
    raw.no_bicycles = no_bicycles;
    let (raw_nodes, ways) = (raw.points.len(), raw.way_ends.len());
    let read_ms = started.elapsed().as_millis();
    let graph = StreetGraph::build(raw);
    let stats = graph.stats();
    tracing::info!(
        path = %path.display(),
        raw_nodes,
        walkable_ways = ways,
        nodes = stats.nodes,
        edges = stats.edges,
        components = stats.components,
        largest_component = stats.largest_component_nodes,
        heap_mb = stats.approx_heap_bytes / 1_000_000,
        read_ms,
        total_ms = started.elapsed().as_millis(),
        "street graph built"
    );
    Ok(graph)
}

/// `GET /v1/feed`, `/v1/stops` and `/v1/routes`.
pub async fn fetch_graph_snapshot(client: &GraphClient) -> Result<GraphSnapshot, GraphError> {
    let mut stats = CallStats::default();
    let feed = client.feed(&mut stats).await?;
    let StopsResponse { stops, stop_routes, stop_timezones } =
        client.stops(&mut stats).await?;
    let routes = client.routes(&mut stats).await?.routes;
    tracing::info!(
        url = %client.base_url(),
        feed_id = %feed.feed_id,
        feed_version = %feed.feed_version,
        stops = stops.len(),
        routes = routes.len(),
        graph_ms = stats.elapsed_ms(),
        "graph snapshot fetched"
    );
    Ok(GraphSnapshot {
        feed,
        stops,
        stop_routes,
        stop_timezones,
        routes,
    })
}

/// Fetches one graph's snapshot, retrying every `params.graph_retry`:
/// forever for a required graph, up to `params.optional_graph_wait` for an
/// optional one (`None` then).
pub async fn fetch_with_retry(
    spec: &GraphSpec,
    client: &GraphClient,
    params: &Params,
) -> Option<GraphSnapshot> {
    let retry = async {
        loop {
            match fetch_graph_snapshot(client).await {
                Ok(s) => return s,
                Err(e) => {
                    tracing::warn!(error = %e, url = %client.base_url(), optional = spec.optional, "graph not available yet, retrying");
                    tokio::time::sleep(params.graph_retry).await;
                }
            }
        }
    };
    if spec.optional {
        tokio::time::timeout(params.optional_graph_wait, retry)
            .await
            .ok()
    } else {
        Some(retry.await)
    }
}

/// Fetches every static graph in parallel ([`fetch_with_retry`]), in
/// configuration order. A graph whose `feed_id` is not its configured id, or
/// two graphs reporting one `feed_id`, is a startup error.
pub async fn fetch_static_graphs(
    specs: &[GraphSpec],
    params: &Params,
) -> Result<Vec<Option<GraphSnapshot>>, String> {
    let params = *params;
    let fetches: Vec<_> = specs
        .iter()
        .cloned()
        .map(|spec| {
            tokio::spawn(async move {
                let mut client = GraphClient::new(&spec.url, params.graph_timeout);
                if let Some(id) = &spec.id {
                    client = client.labelled(id);
                }
                fetch_with_retry(&spec, &client, &params).await
            })
        })
        .collect();
    let mut out: Vec<Option<GraphSnapshot>> = Vec::with_capacity(fetches.len());
    for (spec, fetch) in specs.iter().zip(fetches) {
        let snapshot = fetch.await.map_err(|e| e.to_string())?;
        match &snapshot {
            Some(s) => {
                if let Some(id) = spec.id.as_deref().filter(|id| *id != s.feed.feed_id) {
                    return Err(format!(
                        "graph {} at {} reports feed_id {:?}, expected {id:?}",
                        id, spec.url, s.feed.feed_id
                    ));
                }
                if out.iter().flatten().any(|o| o.feed.feed_id == s.feed.feed_id) {
                    return Err(format!("two graphs report feed_id {:?}", s.feed.feed_id));
                }
                s.timezone()?;
            }
            None => {
                tracing::error!(graph = %spec.display_id(), url = %spec.url, wait_s = params.optional_graph_wait.as_secs_f64(), "optional graph did not answer; planning without it");
            }
        }
        out.push(snapshot);
    }
    Ok(out)
}

impl Planner {
    /// Links the stops of every graph to the shared `street` network and
    /// precomputes transfers (CPU bound). `graphs` are in planner order
    /// (the first one sets the plan timezone), non-empty, with unique
    /// `feed_id`s.
    pub fn build(
        street: Arc<StreetGraph>,
        localities: &Localities,
        parking_places: Arc<ParkingPlaces>,
        graphs: Vec<GraphInput>,
        unavailable: Vec<String>,
        params: Params,
    ) -> Result<Planner, String> {
        if graphs.is_empty() {
            return Err("no graph available".into());
        }
        let mut regional: Vec<RegionalGraph> = Vec::with_capacity(graphs.len());
        let mut per_graph_stops = Vec::with_capacity(graphs.len());
        let mut routes_of = Vec::new();
        let mut takes_bicycle: Vec<bool> = Vec::new();
        let mut stop_zones: Vec<Tz> = Vec::new();
        for (i, input) in graphs.into_iter().enumerate() {
            let GraphInput {
                client,
                snapshot,
                calendar,
            } = input;
            let feed = snapshot.feed.clone();
            let tz = snapshot.timezone()?;
            let mesh = regional.first().map_or(tz, |first| first.tz);
            let zone = zone_of_place(&[Some(tz)], mesh);
            let first = stop_zones.len();
            stop_zones.resize(first + snapshot.stops.len(), zone);
            for StopsInTimezone { timezone, stops } in &snapshot.stop_timezones {
                let zone = zone_of_place(&[timezone.parse().ok(), Some(tz)], mesh);
                for &stop in stops {
                    if let Some(of_stop) = stop_zones.get_mut(first + stop as usize) {
                        *of_stop = zone;
                    }
                }
            }
            per_graph_stops.push(snapshot.stops.clone());
            for routes in snapshot.modes_by_stop() {
                let takes_it = |(_, r): &(Mode, u32)| snapshot.routes[*r as usize].bicycles;
                takes_bicycle.push(routes.iter().any(takes_it));
                routes_of.push(routes);
            }
            regional.push(RegionalGraph {
                idx: i as GraphIdx,
                id: feed.feed_id.clone(),
                client: client.labelled(&feed.feed_id),
                routes: snapshot
                    .routes
                    .iter()
                    .map(|r| (r.route_id.clone(), r.clone()))
                    .collect(),
                feed,
                tz,
                zone,
                calendar,
            });
        }
        let started = Instant::now();
        let stops = LinkedStops::link_graphs(&street, per_graph_stops, &params);
        for g in &regional {
            tracing::info!(
                graph = %g.id,
                stops = stops.ranges[g.idx as usize].len(),
                linked = stops.linked_in(g.idx).count(),
                "graph stops linked"
            );
        }
        for ((a, b), pairs) in stops.cross_transfer_counts() {
            tracing::info!(
                from = %regional[a as usize].id,
                to = %regional[b as usize].id,
                pairs,
                "cross-graph transfers"
            );
        }
        tracing::info!(
            stops = stops.stops.len(),
            linked = stops.linked_count(),
            transfers = stops.transfer_count(),
            ms = started.elapsed().as_millis(),
            "stops linked"
        );
        let adjacency = adjacency(&stops);
        let started = Instant::now();
        let feed_ids: Vec<&str> = regional.iter().map(|g| g.id.as_str()).collect();
        let search = StopSearch::build(&stops, &feed_ids, &routes_of, localities);
        tracing::info!(
            places = search.place_count(),
            heap_kb = search.approx_heap_bytes() / 1000,
            ms = started.elapsed().as_millis(),
            "stop search built"
        );
        let coverage = (0..stops.graph_count() as GraphIdx)
            .map(|g| stops.coverage_bbox(g))
            .collect();
        let tz = regional[0].tz;
        let stop_places = Places::new(&street, stops.snaps.clone());
        let station_of = |stop| search.place_of(stop).map(|place| place.stops[0]);
        let parkings = Parkings::link(
            &street,
            &stops,
            &routes_of,
            station_of,
            &parking_places,
            params.walk_speed_mps,
        );
        let bicycles = BicycleStops::link(&street, &stops, &takes_bicycle, params.walk_speed_mps);
        Ok(Planner {
            street,
            stops,
            stop_places,
            search,
            parking_places,
            parkings,
            bicycles,
            graphs: regional,
            unavailable,
            coverage,
            adjacency,
            tz,
            stop_zones,
            params,
        })
    }

    pub fn graph_id(&self, g: GraphIdx) -> &str {
        &self.graphs[g as usize].id
    }

    /// The graph with this id.
    pub fn graph(&self, id: &str) -> Option<&RegionalGraph> {
        self.graphs.iter().find(|g| g.id == id)
    }

    /// The timezone of the place where a stop is.
    pub fn zone(&self, stop: StopIdx) -> Tz {
        self.stop_zones[stop as usize]
    }

    /// The same for a stop as `graph` names it.
    pub fn zone_of(&self, graph: &RegionalGraph, stop_id: &str) -> Tz {
        self.stops.idx(graph.idx, stop_id).map_or(graph.zone, |stop| self.zone(stop))
    }

    /// `GET /stops`: loaded stops inside `bbox` (inclusive, linked or not),
    /// optionally of one graph, sorted by `feed_id` then `stop_id`.
    pub fn stops_in_bbox(&self, bbox: Bbox, graph: Option<GraphIdx>) -> plan::StopsResponse {
        let mut stops: Vec<MapStop> = (0..self.stops.stops.len() as StopIdx)
            .filter(|&i| graph.is_none_or(|g| self.stops.graph(i) == g))
            .filter(|&i| contains(bbox, self.stops.point(i)))
            .map(|i| {
                let s = self.stops.stop(i);
                MapStop {
                    stop_id: s.stop_id.clone(),
                    name: s.name.clone(),
                    lat: s.lat,
                    lon: s.lon,
                    feed_id: self.graph_id(self.stops.graph(i)).to_string(),
                }
            })
            .collect();
        stops.sort_by(|a, b| (&a.feed_id, &a.stop_id).cmp(&(&b.feed_id, &b.stop_id)));
        plan::StopsResponse { stops }
    }

    pub fn info(&self) -> InfoResponse {
        let feeds = self
            .graphs
            .iter()
            .map(|g| {
                let modes: BTreeSet<Mode> = g.routes.values().map(|r| r.mode).collect();
                FeedSummary {
                    feed_id: g.id.clone(),
                    name: g.feed.name.clone(),
                    valid_from: g.feed.valid_from,
                    valid_to: g.feed.valid_to,
                    licence: g.feed.licence.clone(),
                    bbox: self.coverage[g.idx as usize],
                    stop_count: self.stops.linked_in(g.idx).count() as u32,
                    modes: modes.into_iter().collect(),
                    connected_feeds: self.adjacency[g.idx as usize]
                        .iter()
                        .map(|&h| self.graph_id(h).to_string())
                        .collect(),
                    bicycles: g.takes_bicycles(),
                }
            })
            .collect();
        let mut attributions = vec![OSM_ATTRIBUTION.to_string()];
        for g in &self.graphs {
            if !attributions.contains(&g.feed.licence.attribution) {
                attributions.push(g.feed.licence.attribution.clone());
            }
        }
        InfoResponse {
            bbox: self.street.bbox(),
            timezone: self.graphs[0].feed.timezone.clone(),
            feeds,
            attributions,
            own_vehicles: own::known_uses(self),
            unavailable_graphs: self.unavailable.clone(),
        }
    }

    /// Snaps a request point, or 422 `outside_coverage`.
    pub fn snap_request_point(&self, p: [f64; 2], which: &str) -> Result<Snap, ApiError> {
        self.street
            .snap(p, self.params.snap_radius_m)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorCode::OutsideCoverage,
                    format!(
                        "{which} is more than {} m from the street network",
                        self.params.snap_radius_m
                    ),
                )
            })
    }

    /// `POST /plan`: direct walk plus a RAPTOR search over patterns
    /// fetched round by round from the graphs selected for this plan
    /// (`docs/contracts.md` 3.3, `docs/internals/search.md`).
    pub async fn plan(
        self: Arc<Self>,
        request: PlanRequest,
        now: DateTime<Utc>,
        fleets: Arc<Fleets>,
    ) -> Result<PlanResponse, ApiError> {
        self.plan_journey(request, now, fleets, PlanKind::OneWay).await
    }

    /// Validate the request and find the ways to and from stops before searching
    /// the timetable.
    async fn prepare_plan(
        self: &Arc<Self>,
        request: PlanRequest,
        now: DateTime<Utc>,
        fleets: Arc<Fleets>,
        kind: PlanKind,
        stats: &mut CallStats,
    ) -> Result<(Asked, Prepared, Option<Own>), ApiError> {
        let limit = usize::from(request.itinerary_cap().map_err(ApiError::invalid_request)?);
        let cap = kind.candidate_cap(limit);
        let window_s = request.search_window().map_err(ApiError::invalid_request)?;
        let access_m: f64 = request.access_limit().map_err(ApiError::invalid_request)?.into();
        let walk_mps = request.walk_speed().map_err(ApiError::invalid_request)?;
        if let Some(mode) = request.avoid_modes.iter().find(|m| !Mode::TRANSIT.contains(m)) {
            let message = format!("avoid_modes must be of public transport, got {mode:?}");
            return Err(ApiError::invalid_request(message));
        }
        let modes = sharing_modes(&request.sharing_modes)?;
        if let Some(own) = &request.own_vehicle {
            check_own_vehicle(own)?;
            if request.on_board.is_some() {
                let message = "own_vehicle cannot be used with on_board";
                return Err(ApiError::invalid_request(message));
            }
        }
        let to = check_point(request.to, "to")?;
        if request.arrive_by && request.departure.is_none() {
            return Err(ApiError::invalid_request("arrive_by needs a departure"));
        }
        if request.arrive_by && request.on_board.is_some() {
            return Err(ApiError::invalid_request("arrive_by cannot be used with on_board"));
        }
        let departure = resolve_departure(request.departure.as_deref(), self.tz, now)?;
        check_feed_date(&departure, self.graphs.iter().map(|g| &g.feed))?;
        let (clock, requested) = ServiceClock::of(&departure);
        let arrive_by = request.arrive_by;
        let when = When { now, requested: departure.fixed_offset(), arrive_by };
        let sharing = (!modes.is_empty()).then_some(Sharing { fleets, modes, when });
        let on_board = match &request.on_board {
            Some(asked) => Some(self.on_board(asked, stats).await?),
            None => None,
        };
        let from = match (&on_board, request.from) {
            (Some(b), _) => [b.first_stop().lon, b.first_stop().lat],
            (None, Some(from)) => check_point(from, "from")?,
            (None, None) => return Err(ApiError::invalid_request("from is required")),
        };

        let places = [&request.from_place, &request.to_place]
            .map(|named| named.as_ref().map_or(Vec::new(), |stop| self.stops_of_place(stop)));

        let planner = self.clone();
        let own_vehicle = request.own_vehicle.clone();
        let prepare = move || {
            let prepared = match on_board {
                Some(on_board) => planner.prepare_on_board(on_board, to, places, access_m, walk_mps),
                None => planner.prepare(from, to, places, access_m, walk_mps, sharing),
            }?;
            let own = own_vehicle
                .and_then(|asked| Own::new(&planner, &asked, &prepared, access_m, walk_mps));
            Ok::<_, ApiError>((prepared, own))
        };
        let (prepared, own) = tokio::task::spawn_blocking(prepare)
            .await
            .map_err(|e| ApiError::internal(e.to_string()))??;
        let direct = prepared.walk.as_ref().map(|w| DirectWalk {
            distance_m: w.distance_m,
            duration_s: walk_duration_s(w.distance_m, walk_mps),
        });
        let window_s = window_s as ServiceTime;
        let asked = Asked { kind, request, clock, requested, from, to, window_s, cap, walk: direct };

        Ok((asked, prepared, own))
    }

    async fn plan_journey(
        self: &Arc<Self>,
        request: PlanRequest,
        now: DateTime<Utc>,
        fleets: Arc<Fleets>,
        kind: PlanKind,
    ) -> Result<PlanResponse, ApiError> {
        let started = Instant::now();
        let mut stats = CallStats::default();
        let (asked, prepared, mut own) =
            self.prepare_plan(request, now, fleets, kind, &mut stats).await?;
        let direct = asked.walk;
        let [mut parked, mut carried] = own.as_mut().map_or([None, None], |own| {
            let search = |vehicle_use, stops: Option<_>, max_bicycle_s| {
                let prepared = prepared.between(stops?, max_bicycle_s);
                Some(OwnSearch::new(vehicle_use, prepared, self.graphs.len()))
            };
            [
                search(VehicleUse::Park, own.park.take(), None),
                search(VehicleUse::OnBoard, own.on_board.take(), Some(own.max_ride_s)),
            ]
        });
        let stop_counts = |p: &Prepared| [p.access.len(), p.egress.len()];
        tracing::debug!(
            stops = ?stop_counts(&prepared),
            parked = ?parked.as_ref().map(|search| stop_counts(&search.prepared)),
            carried = ?carried.as_ref().map(|search| stop_counts(&search.prepared)),
            walk_m = prepared.walk.as_ref().map(|w| w.distance_m),
            "access/egress stops"
        );
        let mut pg = PlanGraphs::new(self.graphs.len());
        // The call about the vehicle of the traveller, if there was one.
        pg.wall = stats.elapsed;
        let (transit, ..) = tokio::join!(
            self.by_transit(&asked, &prepared, direct, &[], &mut pg, &mut stats),
            OwnSearch::run(&mut parked, self, &asked),
            OwnSearch::run(&mut carried, self, &asked),
        );
        let mut transit = transit?;
        if let Some(own) = &own {
            let walked = transit.as_ref().map_or(&[][..], |t| &t.selection.journeys);
            // The next departure is an answer only when nothing else is one.
            let is_answered = direct.is_some()
                || own.without_transit(direct).is_some()
                || walked.iter().any(|j| asked.is_in_window(j));
            // Keeps what is worth it: true when that is nothing of what was found.
            let sift = |search: &mut Option<OwnSearch>| {
                let Some(OwnSearch { vehicle_use, found: Some(found), .. }) = search else {
                    return false;
                };
                let journeys = &mut found.selection.journeys;
                let had_any = !journeys.is_empty();
                journeys.retain(|j| {
                    (!is_answered || asked.is_in_window(j))
                        && (kind == PlanKind::Outbound
                            || own.is_worth_it(*vehicle_use, j, walked, direct))
                });
                had_any && journeys.is_empty()
            };
            sift(&mut carried);
            // The search takes a long way on the vehicle to be there a minute earlier. One
            // with short ways only can still be worth it.
            if sift(&mut parked) && !own.is_parked() {
                if let Some(OwnSearch { prepared, pg, .. }) = &mut parked {
                    prepared.access.retain(|way| way.duration_s <= own.max_ride_s / 2);
                    *pg = PlanGraphs::new(self.graphs.len());
                }
                OwnSearch::run(&mut parked, self, &asked).await;
                sift(&mut parked);
            }
        }
        let (described, ..) = tokio::join!(
            self.describe(&asked, &prepared, &mut transit, &mut pg, &mut stats),
            OwnSearch::describe(&mut parked, self, &asked),
            OwnSearch::describe(&mut carried, self, &asked),
        );
        described?;
        let mut own_found: Vec<(VehicleUse, Prepared, TransitResult)> = Vec::new();
        for search in parked.into_iter().chain(carried) {
            pg.merge(search.pg);
            stats.merge(search.stats);
            own_found.extend(search.found.map(|found| (search.vehicle_use, search.prepared, found)));
        }
        let found = || transit.iter().chain(own_found.iter().map(|(.., found)| found));
        let rounds: usize = found().map(|t| t.rounds).sum();
        let is_multi_graph = |t: &TransitResult, j: &Journey| {
            let rides = j.legs.iter().filter_map(|leg| t.store.ride(leg));
            let mut graphs = rides.map(|ride| t.store.pattern(ride.pattern).graph);
            let first = graphs.next();
            graphs.any(|g| Some(g) != first)
        };
        let multi_graph: usize =
            found().map(|t| t.journeys().filter(|j| is_multi_graph(t, j)).count()).sum();

        let departure = asked.clock.at(asked.requested, self.tz).with_timezone(&self.tz);
        let planner = self.clone();
        let itineraries = tokio::task::spawn_blocking(move || {
            let mut itineraries = planner.assemble(&asked, &prepared, transit.as_ref());
            if let Some(own) = &own {
                itineraries.extend(planner.with_own_vehicle(&asked, &prepared, own, &own_found));
            }
            if asked.request.arrive_by {
                itineraries.sort_by_key(|it| (Reverse(it.departure), it.transfers, it.arrival));
            } else {
                itineraries.sort_by_key(|it| (it.arrival, it.transfers, it.departure));
            }
            itineraries
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
        if kind == PlanKind::Outbound && itineraries.is_empty() {
            pg.check_any_left()?;
        }
        if itineraries.is_empty() && !pg.without_date.is_empty() {
            let graphs = pg.without_date.iter().map(|&g| &self.graphs[g as usize]);
            check_feed_date(&departure, graphs.map(|g| &g.feed))?;
        }

        let per_graph = stats.per_graph();
        let graphs: Vec<GraphTiming> = self
            .graphs
            .iter()
            .filter_map(|g| {
                let role = pg.roles[g.idx as usize]?;
                let (calls, ms) = per_graph.get(&g.id).copied().unwrap_or_default();
                Some(GraphTiming {
                    graph_id: g.id.clone(),
                    role,
                    status: pg.status[g.idx as usize].unwrap_or(GraphPlanStatus::Used),
                    calls,
                    ms: ms.as_millis() as u64,
                })
            })
            .collect();
        let timing = Timing {
            total_ms: started.elapsed().as_millis() as u64,
            graph_ms: stats.elapsed_ms(),
            graph_calls: stats.calls,
            graph_wall_ms: pg.wall.as_millis() as u64,
            rounds: rounds as u32,
            graphs,
        };
        let used: Vec<String> = timing
            .graphs
            .iter()
            .map(|g| format!("{}:{:?}:{:?}", g.graph_id, g.role, g.status).to_lowercase())
            .collect();
        tracing::info!(
            total_ms = timing.total_ms,
            graph_ms = timing.graph_ms,
            graph_wall_ms = timing.graph_wall_ms,
            graph_calls = timing.graph_calls,
            rounds,
            itineraries = itineraries.len(),
            multi_graph,
            graphs = %used.join(","),
            warnings = pg.warnings.len(),
            calls = %stats.breakdown(),
            "plan"
        );
        Ok(PlanResponse {
            itineraries,
            timing,
            warnings: pg.warnings,
        })
    }

    /// The journeys by public transport between the stops of `p`, `None` when there can
    /// be none. `direct` is the whole way on foot, if that is an answer too.
    /// For a round trip, `later` holds the other times the traveller could be
    /// ready to leave the destination, on the same service clock.
    async fn by_transit(
        &self,
        asked: &Asked,
        p: &Prepared,
        direct: Option<DirectWalk>,
        later: &[ServiceTime],
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<Option<TransitResult>, ApiError> {
        if !self.transit_worth_searching(p) && !self.feeders_worth_searching(p) {
            return Ok(None);
        }
        let Asked { ref request, ref clock, requested, from, to, window_s, .. } = *asked;
        let arrive_by = request.arrive_by;
        self.select(p, from, to, clock.date, pg);
        let start = if arrive_by { -requested } else { requested };
        // From on board there is no later departure.
        let window_end = match p.on_board {
            Some(_) => start,
            None => start + window_s,
        };
        let span_s = SPAN_S + (haversine_m(from, to) * SPAN_S_PER_M) as ServiceTime;
        // Without a direct walk, look for the next departure even if it
        // is hours away. Share the horizon of the last start so an empty
        // timetable needs only one final extension.
        let mut upper = match asked.kind {
            PlanKind::EarlierReturn(span) => Some(start + span - 1),
            _ => None,
        };
        let last_start = upper.or_else(|| later.last().copied()).unwrap_or(start);
        let end = match direct {
            Some(_) => window_end + span_s + (last_start - start),
            None => last_start + LAST_BOARDING_S,
        };
        let last = if arrive_by { requested } else { end };
        let active = self.service_check(clock.date, last, pg, stats).await;
        pg.check_any_left()?;
        if active.is_empty() {
            return Ok(None);
        }
        let mut store = self.pattern_store(clock, arrive_by, start, end.min(start + span_s));
        store.avoid_modes.clone_from(&request.avoid_modes);
        store.with_bicycle = p.max_bicycle_s.is_some();
        for g in self.graphs.iter().filter(|g| !active.contains(&g.idx)) {
            store.deactivate(g.idx);
        }
        if let Some(on_board) = &p.on_board {
            self.board(on_board, start, &mut store, pg, stats).await?;
        }
        let mut found = TransitResult {
            store,
            selection: Selection::default(),
            fed: Vec::new(),
            rounds: 0,
            others: Vec::new(),
            segments: Segments::new(),
        };
        let mut searching = self.searches(request, p, &p.access, &p.egress);
        let mut later = later.iter().copied();
        let mut at = start;
        loop {
            let times = Times {
                start: at,
                window_end: window_end + (at - start),
                end,
                arrive_by,
            };
            // A later start can be past the whole interval loaded so far.
            let known = found.store.to_time();
            if known <= at {
                let stops = found.store.extend(&self.stops, end.min(at + span_s));
                self.fetch(&stops, Some(known), &mut found.store, pg, stats).await?;
            }
            self.transit_search(asked, times, p, direct, &mut searching, &mut found, pg, stats)
                .await?;
            if let Some(last) = upper.as_mut() {
                // A return at t can serve any earlier start. Bisect the remaining
                // interval to avoid scanning every departure on a busy line.
                // At most 16 bisections cover a window of 43,200 seconds.
                let times = found.journeys().map(|j| j.departure).filter(|&t| t <= *last);
                let Some(best) = times.max() else { break };
                if best < at {
                    *last = at - 1;
                }
                if best >= *last {
                    break;
                }
                at = best + (*last - best + 1) / 2;
            } else {
                // An exhaustive search with no service also rules out later starts.
                if direct.is_none() && p.sharing.is_none() && found.selection.journeys.is_empty() {
                    break;
                }
                let Some(next) = later.next() else { break };
                at = next;
            }
        }
        Ok(Some(found))
    }

    /// Adds what the legs of the journeys of `found`, a search between the stops of `p`,
    /// have to show: their other departures, and what the graphs say of the rides.
    async fn describe(
        &self,
        asked: &Asked,
        p: &Prepared,
        found: &mut Option<TransitResult>,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<(), ApiError> {
        let Some(found) = found else {
            return Ok(());
        };
        if asked.request.leg_alternatives {
            let alternatives = self.alternatives(asked, p, &found.store);
            found.others = found.journeys().map(|j| alternatives.of(j)).collect();
        }
        let legs = found.journeys().flat_map(|j| &j.legs);
        let shown = legs.filter_map(|leg| found.store.ride(leg));
        let others = found.others.iter().flatten().flatten().map(|other| other.ride);
        let rides: Vec<Ride> = shown.chain(others).collect();
        found.segments = self.trip_segments(&found.store, rides, pg, stats).await?;
        Ok(())
    }

    /// The stops of the place that `named` belongs to. None when the feed has no
    /// such stop, or not any more.
    pub(crate) fn stops_of_place(&self, named: &plan::StopRef) -> Vec<StopIdx> {
        let graph = self.graph(&named.feed_id);
        let stop = graph.and_then(|graph| self.stops.idx(graph.idx, &named.stop_id));
        let place = stop.and_then(|stop| self.search.place_of(stop));
        place.map_or(Vec::new(), |place| place.stops.to_vec())
    }

    /// The stops of the `place` at an end of the journey, then those in walking
    /// distance of the point `end`, nearest first.
    pub(crate) fn stops_near(
        &self,
        end: &Snap,
        place: &[StopIdx],
        max_access_m: f64,
        walk_mps: f64,
    ) -> Vec<StopWalk> {
        let mut walks = self.stops.walks_from(&self.street, end, max_access_m, walk_mps);
        if !place.is_empty() {
            walks.retain(|w| !place.contains(&w.stop));
            walks.splice(0..0, place.iter().map(|&stop| StopWalk::none(stop)));
        }
        walks
    }

    /// The vehicle that the traveller says to be on.
    async fn on_board(
        &self,
        asked: &plan::OnBoard,
        stats: &mut CallStats,
    ) -> Result<OnBoard, ApiError> {
        let graph = self.graph(&asked.feed_id).ok_or_else(|| {
            ApiError::invalid_request(format!("unknown feed_id {:?}", asked.feed_id))
        })?;
        let detail = graph.client.trip_detail(&asked.trip_id, Some(asked.service_date), stats).await;
        let detail = detail.map_err(|e| match e.answer {
            Some(a) if a.code == ErrorCode::NotFound => ApiError::new(a.code, a.message),
            _ => e.into(),
        })?;
        let (next, last) = (asked.next_index as usize, detail.stop_times.len().saturating_sub(1));
        if !(1..=last).contains(&next) {
            let message = format!("next_index must be between 1 and {last}, got {next}");
            return Err(ApiError::invalid_request(message));
        }
        Ok(OnBoard { graph: graph.idx, date: asked.service_date, next, detail })
    }

    /// As [`Self::prepare`] for a plan from on board: the vehicle takes the place
    /// of the access stops, and there is no way without it.
    fn prepare_on_board(
        &self,
        on_board: OnBoard,
        to: [f64; 2],
        places: EndPlaces,
        max_access_m: f64,
        walk_mps: f64,
    ) -> Result<Prepared, ApiError> {
        let destination = self.snap_request_point(to, "destination")?;
        let egress = self.stops_near(&destination, &places[1], max_access_m, walk_mps);
        let access = vec![StopWalk::none(self.stops.vehicle())];
        let prepared = Prepared::new(None, destination, places, [access, egress]);
        Ok(Prepared { on_board: Some(on_board), ..prepared })
    }

    /// Snaps the request points, finds access/egress stops within
    /// `max_access_m`, the direct walk and what shared vehicles can do.
    fn prepare(
        &self,
        from: [f64; 2],
        to: [f64; 2],
        places: EndPlaces,
        max_access_m: f64,
        walk_mps: f64,
        sharing: Option<Sharing>,
    ) -> Result<Prepared, ApiError> {
        let origin = self.snap_request_point(from, "origin")?;
        let destination = self.snap_request_point(to, "destination")?;
        let mut access = self.stops_near(&origin, &places[0], max_access_m, walk_mps);
        let mut egress = self.stops_near(&destination, &places[1], max_access_m, walk_mps);
        let walk = shortest_path(
            &self.street,
            &origin,
            &destination,
            self.params.max_direct_walk_m,
        );
        // A journey whose access or egress alone walks as far as the direct
        // walk is never offered (`is_worth_offering`), so it must not prune
        // the search either. Within a place there is only the direct walk.
        let is_within = !places[0].is_empty() && places[0] == places[1];
        let direct_m = walk.as_ref().map_or(f64::INFINITY, |w| w.distance_m);
        let limit_m = if is_within { 0.0 } else { direct_m };
        // Nobody takes a vehicle at a stop of the place where they go, or gets off
        // at one of that where they start.
        access.retain(|a| a.distance_m() < limit_m && !places[1].contains(&a.stop));
        egress.retain(|e| e.distance_m() < limit_m && !places[0].contains(&e.stop));
        let (rentals, feeders) = match &sharing {
            None => Default::default(),
            Some(Sharing { fleets, modes, when }) => {
                let walk_ms = walk
                    .as_ref()
                    .map(|w| 1000 * walk_duration_s(w.distance_m, walk_mps));
                let ends = [&origin, &destination];
                let started = Instant::now();
                let (rentals, feeders) = rayon::join(
                    || fleets.direct(&self.street, ends, *modes, when, walk_ms),
                    || {
                        let (stops, walks) = (&self.stop_places, [&access[..], &egress[..]]);
                        fleets.feeders(&self.street, stops, ends, walks, walk_mps, *modes, when)
                    },
                );
                tracing::debug!(
                    us = started.elapsed().as_micros(),
                    trips = rentals.len(),
                    access = feeders[0].stops().count(),
                    egress = feeders[1].stops().count(),
                    "shared vehicles"
                );
                (rentals, feeders)
            }
        };
        let prepared = Prepared::new(Some(origin), destination, places, [access, egress]);
        Ok(Prepared { walk, sharing, rentals, feeders, ..prepared })
    }

    /// No transit journey can beat walking when its shortest possible walk
    /// (nearest access plus nearest egress stop) is already as long as the
    /// direct walk; origin = destination is the extreme case.
    fn transit_worth_searching(&self, p: &Prepared) -> bool {
        let (Some(a), Some(e)) = (p.access.first(), p.egress.first()) else {
            return false;
        };
        p.walk
            .as_ref()
            .is_none_or(|w| a.distance_m() + e.distance_m() < w.distance_m)
    }

    /// Whether a shared vehicle at one end or both can lead to a journey.
    fn feeders_worth_searching(&self, p: &Prepared) -> bool {
        let [access, egress] = p.feeders.each_ref().map(|f| f.stops().next().is_some());
        (access || egress) && (access || !p.access.is_empty()) && (egress || !p.egress.is_empty())
    }

    /// Chooses the graphs of this plan (`crate::graphs`). Selected graphs
    /// whose validity does not include `date` get `OutOfRange` and a warning. When
    /// they are all that one end has, nothing can be found.
    fn select(
        &self,
        p: &Prepared,
        from: [f64; 2],
        to: [f64; 2],
        date: NaiveDate,
        pg: &mut PlanGraphs,
    ) {
        // From on board: where the traveller can get off first, and what is near.
        let first = p.on_board.as_ref().and_then(|b| self.stops.idx(b.graph, &b.first_stop().stop_id));
        let near = first.map_or(&[][..], |stop| self.stops.transfers_from(stop));
        let access = if p.on_board.is_some() { near } else { &p.access };
        let has_bicycle = p.max_bicycle_s.is_some();
        let is_usable = |g: &GraphIdx| !has_bicycle || self.graphs[*g as usize].takes_bicycles();
        let graphs = |walks: &[StopWalk], fed: &Feeders| -> BTreeSet<GraphIdx> {
            let stops = walks.iter().map(|w| w.stop).chain(fed.stops());
            stops.map(|stop| self.stops.graph(stop)).filter(is_usable).collect()
        };
        let mut ends = [graphs(access, &p.feeders[0]), graphs(&p.egress, &p.feeders[1])];
        ends[0].extend(first.map(|stop| self.stops.graph(stop)));
        let endpoint = || ends.iter().flatten().copied();
        let corridor = graphs_in_corridor(
            &self.stops,
            &self.coverage,
            from,
            to,
            self.params.corridor_detour,
            self.params.corridor_margin_m,
        );
        // A bicycle comes farther from one graph to another than a walk.
        let all_linked = has_bicycle.then(|| {
            let all = 0..self.graphs.len() as GraphIdx;
            vec![all.filter(is_usable).collect::<BTreeSet<_>>(); self.graphs.len()]
        });
        let adjacency = all_linked.as_ref().unwrap_or(&self.adjacency);
        let all = vec![true; self.graphs.len()];
        let ignoring_dates =
            select_graphs(endpoint(), &corridor, adjacency, &all);
        let valid: Vec<bool> = self.graphs.iter().map(|g| g.valid_on(date)).collect();
        let is_closed = |end: &&BTreeSet<GraphIdx>| {
            !end.is_empty() && end.iter().all(|&g| !valid[g as usize])
        };
        let last_day = |end: &&BTreeSet<GraphIdx>| {
            end.iter().map(|&g| self.graphs[g as usize].feed.valid_to).max()
        };
        let closed = ends.iter().filter(is_closed);
        pg.without_date = closed.min_by_key(last_day).cloned().unwrap_or_default();
        pg.roles = select_graphs(endpoint(), &corridor, adjacency, &valid);
        for g in &self.graphs {
            let gi = g.idx as usize;
            if let (Some(role), false) = (ignoring_dates[gi], valid[gi]) {
                pg.roles[gi] = Some(role);
                pg.status[gi] = Some(GraphPlanStatus::OutOfRange);
                pg.warnings.push(PlanWarning {
                    code: WarningCode::GraphOutOfRange,
                    graph_id: Some(g.id.clone()),
                    message: format!(
                        "{date} is outside the timetable validity {}..{} of {}",
                        g.feed.valid_from, g.feed.valid_to, g.id
                    ),
                });
            }
        }
        tracing::debug!(?corridor, roles = ?pg.roles, "graph selection");
    }

    /// Whether any trip of each selected graph can run until `last`: the
    /// services of `date - 1` (after-midnight trips), `date`, and `date + 1`
    /// when `last` is after midnight. One
    /// `GET /v1/calendar` per graph not cached yet, all in parallel. Returns
    /// the graphs to search.
    async fn service_check(
        &self,
        date: NaiveDate,
        last: ServiceTime,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Vec<GraphIdx> {
        let mut days = vec![date - chrono::Duration::days(1), date];
        if last >= 86_400 {
            days.push(date + chrono::Duration::days(1));
        }
        let cached = |g: &RegionalGraph| -> Option<bool> {
            let cache = g.calendar.lock().expect("calendar lock");
            days.iter()
                .map(|d| cache.get(d).map(|s| s.trip_count > 0))
                .try_fold(false, |any, has| Some(any || has?))
        };
        let mut answers: Vec<(GraphIdx, bool)> = Vec::new();
        let mut tasks = Vec::new();
        for g in &self.graphs {
            if pg.roles[g.idx as usize].is_none() || pg.status[g.idx as usize].is_some() {
                continue;
            }
            match cached(g) {
                Some(answer) => answers.push((g.idx, answer)),
                None => {
                    let (client, from, to) = (g.client.clone(), days[0], *days.last().unwrap());
                    let idx = g.idx;
                    tasks.push(tokio::spawn(async move {
                        let mut s = CallStats::default();
                        let r = client.calendar(from, to, &mut s).await;
                        (idx, r, s)
                    }));
                }
            }
        }
        let waited = Instant::now();
        for task in tasks {
            let Ok((g, result, s)) = task.await else {
                continue;
            };
            stats.merge(s);
            let graph = &self.graphs[g as usize];
            match result {
                Ok(response) => {
                    let mut cache = graph.calendar.lock().expect("calendar lock");
                    for day in response.days {
                        cache.insert(day.date, day);
                    }
                    drop(cache);
                    answers.push((g, cached(graph).unwrap_or(false)));
                }
                Err(e) => pg.fail(graph, e),
            }
        }
        pg.wall += waited.elapsed();
        answers.sort_unstable();
        answers
            .into_iter()
            .filter_map(|(g, has)| {
                pg.status[g as usize] = Some(if has {
                    GraphPlanStatus::Used
                } else {
                    GraphPlanStatus::NoService
                });
                has.then_some(g)
            })
            .collect()
    }

    /// Add transit options from `times.start` to the journeys already found.
    ///
    /// The first search gives the earliest arrival per number of rides, and a
    /// search back from each of these the latest departure for it. Then
    /// searches from just after the fastest option fill the free slots with
    /// later departures in the same way, up to the end of the window.
    ///
    /// When an option of interest could arrive after the timetable in the
    /// store, or there is none, the store gets later trips and the search runs
    /// again.
    #[allow(clippy::too_many_arguments)]
    async fn transit_search(
        &self,
        asked: &Asked,
        times: Times,
        p: &Prepared,
        direct: Option<DirectWalk>,
        searching: &mut PlanSearches<'_>,
        found: &mut TransitResult,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<(), ApiError> {
        let Asked { ref request, ref clock, cap, .. } = *asked;
        let Times { arrive_by, start, window_end, .. } = times;
        let max_rides = self.max_rides(request);
        let store = &mut found.store;
        // Departure and arrival on the clock of the searches.
        let ends = |j: &Journey| match arrive_by {
            false => (j.departure, j.arrival),
            true => (-j.arrival, -j.departure),
        };
        let mut rounds = 0;
        // Shared vehicles go first: the store then has every trip from `start`.
        let mut fed: Vec<FedOption> = Vec::new();
        if let (Some(sharing), true) = (&p.sharing, self.feeders_worth_searching(p)) {
            let mut when = sharing.when;
            if !arrive_by {
                when.requested = clock.at(start, self.tz);
            }
            fed = self
                .fed_options(
                    &when,
                    request,
                    clock,
                    times,
                    p,
                    store,
                    &mut rounds,
                    pg,
                    stats,
                )
                .await?;
        }
        let walks = self.transit_worth_searching(p);
        // The walk is offered when it is short or gets there first.
        let includes_walk = |held: &[Held]| {
            let first = held.iter().map(|h| ends(&h.journey).1).min();
            direct.is_some_and(|w| {
                w.distance_m <= self.params.walk_itinerary_max_m
                    || first.is_none_or(|t| start + w.duration_s as ServiceTime <= t)
            })
        };
        // One of two copies of a train goes when the timetable of both is known.
        let slots = |store: &PatternStore, held: &[Held]| {
            let is_copy = |&i: &usize| {
                held[..i].iter().any(|h| is_same_train(store, &h.journey, &held[i].journey))
            };
            cap + (0..held.len()).filter(is_copy).count() - includes_walk(held) as usize
        };
        let mut held: Vec<Held> = Vec::new();
        let mut hidden: Vec<Hidden> = Vec::new();
        let (mut departure, mut searches, mut is_beyond) = (start, 0, false);
        let budget = match asked.kind {
            PlanKind::EarlierReturn(_) => 1,
            _ => MAX_SEARCHES * cap,
        };
        while walks && searches < budget {
            let is_first = searches == 0;
            let next = hidden.pop();
            let is_later = next.is_none();
            // One more than there is room for: next to it the last one may not be worth its
            // effort, or be the worse copy of a train.
            let passed = held.iter().filter(|h| ends(&h.journey).0 < departure).count();
            if is_later && (departure > window_end || passed > slots(store, &held)) {
                break;
            }
            let Hidden { from, ends_below_s } =
                next.unwrap_or(Hidden { from: departure, ends_below_s: u32::MAX });
            searches += 1;
            searching.there.ends_below_s = ends_below_s;
            searching.back.ends_below_s = ends_below_s;
            let mut options = self
                .options(searching, store, times, from, max_rides, &mut rounds, pg, stats)
                .await?;
            if is_later {
                let Some(fastest) = options.last() else {
                    break;
                };
                departure = ends(fastest).0 + MIN_HEADWAY_S;
            }
            // Without anything to offer in the window, the next departure is
            // the answer.
            let in_window = |j: &Journey| ends(j).0 <= window_end;
            if is_first {
                is_beyond = direct.is_none() && !options.iter().any(in_window);
            }
            if !is_beyond {
                options.retain(in_window);
            }
            for journey in options {
                let is_worth_it = |j: &Journey, other: &Journey| {
                    is_worth_its_effort(j, other, |j| j.effort(store))
                };
                // Even a minute can decide whether the traveller catches the last
                // return. A later arrival cannot rule out an earlier outbound.
                let competes = |a: &Journey, b: &Journey| {
                    asked.kind != PlanKind::Outbound || b.arrival <= a.arrival
                };
                let mut others = held.iter().map(|h| &h.journey).filter(|j| competes(&journey, j));
                if !is_worth_offering(&journey, others.clone(), direct) {
                    continue;
                }
                let ends_below_s = journey.longest_end_s();
                if !others.all(|other| is_worth_it(&journey, other)) {
                    hidden.push(Hidden { from, ends_below_s });
                    continue;
                }
                // It can be so much easier that one from before is not worth it any more.
                held.retain(|h| {
                    let stays = !competes(&h.journey, &journey)
                        || is_same_train(store, &h.journey, &journey)
                        || is_worth_offering(&h.journey, [&journey], None)
                            && is_worth_it(&h.journey, &journey);
                    if !stays {
                        let ends_below_s = h.journey.longest_end_s();
                        hidden.push(Hidden { from: h.from, ends_below_s });
                    }
                    stays
                });
                held.push(Held { from, journey });
            }
            let slots = slots(store, &held);
            if is_first && held.len() > slots {
                // The fewest changes and the earliest arrivals.
                held.drain(1..=held.len() - slots);
            }
        }
        held.sort_by_key(|h| h.from);
        held.truncate(slots(store, &held));
        let include_walk = includes_walk(&held);
        let journeys: Vec<Journey> = held.into_iter().map(|h| h.journey).collect();
        // The next departure is an answer only when nothing else is one.
        let is_answered = direct.is_some() || !journeys.is_empty() || !p.rentals.is_empty();
        fed.retain(|(j, _)| !is_answered || ends(j).0 <= window_end);
        // Those of several searches as if they were of one.
        fed.sort_by_key(|(j, _)| (j.rides(), ends(j).1));
        let fed = self.with_vehicles(fed, &journeys, direct, p);
        tracing::debug!(
            searches,
            rounds,
            patterns = store.pattern_count(),
            hours = (store.to_time() - start) as f64 / 3600.0,
            journeys = journeys.len(),
            fed = fed.len(),
            "transit search"
        );
        found.rounds += rounds;
        found.add_options(Selection { journeys, include_walk }, fed);
        Ok(())
    }

    /// Puts the traveller, at `now`, on their vehicle.
    ///
    /// It is a ride like the others, with one trip in its pattern and a place of
    /// its own to get on, [`LinkedStops::vehicle`], where the search starts. Its
    /// times are those of the patterns, so that they are from the same state of
    /// the real-time data as the rest. The search needs the patterns at its stops
    /// anyway.
    async fn board(
        &self,
        on_board: &OnBoard,
        now: ServiceTime,
        store: &mut PatternStore,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<(), ApiError> {
        let OnBoard { graph, date, next, detail } = on_board;
        let shift = (*date - store.date).num_days() as ServiceTime * 86_400 + store.offset(*graph);
        // By its timetable a late run can be over: these calls ask for it too.
        let TripStopTime { arrival, realtime_arrival, .. } = &detail.stop_times[*next];
        let predicted = realtime_arrival.unwrap_or(*arrival);
        let late_s = predicted.max(now - shift) - predicted.min(*arrival);
        if (0..MAX_LATE_S).contains(&late_s) {
            store.from_time -= late_s;
        }
        let calls = |departure: fn(&TripStopTime) -> ServiceTime| {
            let call = |s: &TripStopTime| (departure(s) + shift, [s.stop.lon, s.stop.lat]);
            detail.stop_times.iter().map(call).collect()
        };
        store.on_board = Some(RunOnBoard {
            graph: *graph,
            trip_id: detail.trip.trip_id.clone(),
            service_date: *date,
            next: *next,
            calls: [
                calls(|s| s.departure),
                calls(|s| s.realtime_departure.unwrap_or(s.departure)),
            ],
            number: None,
            found: None,
            going_on: Vec::new(),
        });
        // The stop before the next one has the pattern of a run that ends next. Where
        // nobody gets on any more, a stop behind has it: the traveller got on.
        let ids = detail.stop_times.iter().map(|s| &s.stop.stop_id);
        let stops: Vec<_> = ids.map(|id| self.stops.idx(*graph, id)).collect();
        let (behind, ahead) = stops.split_at(*next - 1);
        for stops in [ahead, behind] {
            if store.on_board.as_ref().is_some_and(|run| run.found.is_none()) {
                let stops: Vec<_> = stops.iter().flatten().copied().collect();
                let stops = store.unfetched(&self.stops, &stops);
                self.fetch(&stops, None, store, pg, stats).await?;
            }
        }
        // Another feed can have a train going on, from a stop near the last one.
        let is_train = store.on_board.as_ref().is_some_and(|run| run.number.is_some());
        if let Some(last) = stops[stops.len() - 1].filter(|_| is_train) {
            let near: Vec<_> = self.stops.transfers_from(last).iter().map(|w| w.stop).collect();
            let near = store.unfetched(&self.stops, &near);
            self.fetch(&near, None, store, pg, stats).await?;
        }
        let (found, mut going_on) = store.on_board.as_mut().map_or((None, Vec::new()), |run| {
            (run.found.take(), std::mem::take(&mut run.going_on))
        });
        let found = found.filter(|(run, _)| run.stop_ids.len() == detail.stop_times.len());
        let (mut run, route) = found.unwrap_or_else(|| on_board.run(store.date));
        let now = now - store.offset(*graph);
        let at = sit_down(&mut run, *next, now);
        let PatternTrip { arrivals, departures, .. } = &mut run.trips[0];
        departures[at] = departures[at].clamp(now, arrivals[*next]);
        let departure = departures[at];
        let last = run.stop_ids.len() - 1;
        // First those with a stop behind: they say when the train leaves the last stop of
        // the run, where others start.
        going_on.sort_by_key(|other| (other.ahead[1] == 0, other.ahead[0]));
        for GoingOn { graph: g, run: other, ahead: [own, next], end, .. } in &mut going_on {
            // It leaves with the run, is at least as late, and of use after its end.
            other.no_drop_off.extend(0..=*end as u32);
            let shift = store.offset(*graph) - store.offset(*g);
            let PatternTrip { arrivals, departures, .. } = &mut run.trips[0];
            let there = if *next > 0 { arrivals[*own] } else { departures[*own] };
            let at = sit_down(other, *next, there + shift);
            let leaves = &mut other.trips[0].departures;
            leaves[at] = departure + shift;
            if *next > 0 {
                departures[last] = departures[last].max(leaves[*end] - shift);
            }
        }
        // Of equal rides the search takes the one boarded last.
        for GoingOn { graph: g, run: other, route, ahead, .. } in going_on.into_iter().rev() {
            let at = ahead[1].saturating_sub(1);
            store.board(&self.stops, g, other, route, at).map_err(ApiError::internal)?;
        }
        store.board(&self.stops, *graph, run, route, at).map_err(ApiError::internal)
    }

    /// An empty store for trips from `from_time` to `to_time` on `clock`.
    pub(crate) fn pattern_store(
        &self,
        clock: &ServiceClock,
        backward: bool,
        from_time: ServiceTime,
        to_time: ServiceTime,
    ) -> PatternStore {
        let mut store = PatternStore::new(&self.stops, clock.date, backward, from_time, to_time);
        for g in self.graphs.iter().filter(|g| g.tz != self.tz) {
            let graph_clock = ServiceClock::new(clock.date, g.tz);
            store.set_offset(g.idx, clock.offset_of(&graph_clock));
        }
        store
    }

    /// How a journey changes between two rides, at a walking speed, or with a bicycle
    /// that is on board of them and the longest way on it.
    pub(crate) fn changes(&self, walk_mps: Option<f64>, max_bicycle_s: Option<u32>) -> Changes<'_> {
        Changes {
            walk_mps: walk_mps.filter(|_| max_bicycle_s.is_none()),
            bicycle: max_bicycle_s.map(|max_s| (&self.bicycles, max_s)),
        }
    }

    /// The searches between the stops of `access` and `egress`.
    fn searches<'a>(
        &'a self,
        request: &PlanRequest,
        p: &Prepared,
        access: &'a [StopWalk],
        egress: &'a [StopWalk],
    ) -> PlanSearches<'a> {
        let change_s = self.params.min_transfer_s as ServiceTime;
        let search = |backward| {
            let mut search = Search::new(&self.stops, change_s, backward, access, egress);
            search.changes = self.changes(request.walk_speed_mps, p.max_bicycle_s);
            search
        };
        let (there, mut back) = (search(request.arrive_by), search(!request.arrive_by));
        back.gives_journeys = true;
        PlanSearches { there, back, latest: search(!request.arrive_by), window: None }
    }

    /// The most rides that a journey of `request` can have.
    fn max_rides(&self, request: &PlanRequest) -> usize {
        let asked = request.max_transfers.unwrap_or(u32::MAX);
        asked.min(self.params.max_transfers) as usize + 1
    }

    /// The options from the start of `times` that take a shared vehicle to the
    /// first stop, from the last one, or both.
    ///
    /// What can be taken at a stop depends on when the journey is there. So a
    /// search takes for each end what is there now or what can be expected
    /// later, first as `when` guesses. Journeys that are there at another time
    /// do not count, and lead to a search with what is there then. If nothing
    /// is found the other combinations have their turn.
    #[allow(clippy::too_many_arguments)]
    async fn fed_options(
        &self,
        when: &When,
        request: &PlanRequest,
        clock: &ServiceClock,
        times: Times,
        p: &Prepared,
        store: &mut PatternStore,
        rounds: &mut usize,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<Vec<FedOption>, ApiError> {
        let mut fed: Vec<FedOption> = Vec::new();
        let mut tried: Vec<[bool; 2]> = Vec::new();
        let distance_m = p.origin.map_or(0.0, |o| haversine_m(o.query, p.destination.query));
        let mut next = vec![when.guess_soon(distance_m)];
        while let Some(soon) = next.pop() {
            if tried.contains(&soon) {
                continue;
            }
            tried.push(soon);
            let [access, egress] = p.fed_stops(soon);
            let mut found: Vec<Journey> = Vec::new();
            // The first search also tells when the journeys are at the stops.
            let has_vehicle = (0..2).any(|end| !p.feeders[end].is_empty(soon[end]));
            if (has_vehicle || tried.len() == 1) && !access.is_empty() && !egress.is_empty() {
                let mut searches = self.searches(request, p, &access, &egress);
                // What is there later is not there before.
                let wait_s = if soon[0] || times.arrive_by { 0 } else { when.soon_s() };
                let times = Times { start: times.start + wait_s, ..times };
                let max_rides = self.max_rides(request);
                found = self
                    .options(
                        &mut searches,
                        store,
                        times,
                        times.start,
                        max_rides,
                        rounds,
                        pg,
                        stats,
                    )
                    .await?;
            }
            if found.is_empty() {
                let all = [[true, true], [true, false], [false, false]];
                next.extend(all.into_iter().find(|soon| !tried.contains(soon)));
            }
            for journey in found {
                let (feeders, starts) = p.feeders_of(&journey, soon);
                let is_soon = starts.map(|time| when.is_soon(clock.at(time, self.tz)));
                let is_there = |end: usize| feeders[end].is_none() || is_soon[end] == soon[end];
                // The same again where another search has no vehicles either.
                let suits = |end: usize| match feeders[end] {
                    None if p.feeders[end].is_empty(is_soon[end]) => soon[end],
                    _ => is_soon[end],
                };
                next.push([suits(0), suits(1)]);
                if feeders.iter().any(Option::is_some) && is_there(0) && is_there(1) {
                    fed.push((journey, feeders));
                }
            }
        }
        Ok(fed)
    }

    /// The options from `departure` on, fewest rides first, each earlier than
    /// the one before and with the latest departure for its arrival. After the
    /// first departure of `times` it is one option at most.
    #[allow(clippy::too_many_arguments)]
    async fn options(
        &self,
        PlanSearches { there, back, latest, window }: &mut PlanSearches<'_>,
        store: &mut PatternStore,
        Times { start, end, window_end, .. }: Times,
        departure: ServiceTime,
        max_rides: usize,
        rounds: &mut usize,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<Vec<Journey>, ApiError> {
        let is_first = departure == start;
        // An option may arrive after the fastest one if it has fewer changes.
        // Later searches add one option each, so there it has to be about as
        // early.
        let per_change = if is_first {
            MAX_DELAY_PER_CHANGE_S
        } else {
            MIN_GAIN_PER_CHANGE_S
        };
        let needed = |there: &Search| {
            let fastest = there.found().last()?;
            Some(fastest.time + (fastest.rides - 1) as ServiceTime * per_change)
        };
        let mut is_found = false;
        if let Some(window) = window.as_mut().filter(|w| w.from <= departure) {
            if !window.is_traced {
                latest.begin(-window.until, max_rides, -window.from, ServiceTime::MAX, Some(there));
                latest.scan_all(store, there);
                window.is_traced = true;
            }
            there.begin(departure, max_rides, window.until, 0, Some(latest));
            there.scan_all(store, latest);
            *rounds += there.rounds();
            is_found = needed(there).is_some_and(|time| time <= window.until);
        }
        let has_next = window_end > start && (is_first || window.is_some());
        let slack = if has_next { NEXT_STOPS_S } else { 0 };
        while !is_found {
            there.begin(departure, max_rides, ServiceTime::MAX, slack, None);
            self.fetch_and_scan(there, store, pg, stats).await?;
            *rounds += there.rounds();
            let known = store.to_time();
            let needed = needed(there).unwrap_or(2 * known - start);
            is_found = known >= needed.min(end);
            if is_found {
                let is_large = there.label_count() >= self.params.large_search;
                let is_window = is_large && has_next && there.ends_below_s == u32::MAX;
                *window = there.seen_until().filter(|_| is_window).map(|until| Window {
                    from: departure,
                    until: until.min(known),
                    is_traced: false,
                });
            } else {
                let to_time = needed.max(known + MORE_SPAN_S).min(end);
                let stops = store.extend(&self.stops, to_time);
                self.fetch(&stops, Some(known), store, pg, stats).await?;
            }
        }
        let found = there.found();
        let mut options: Vec<Journey> = Vec::new();
        for option in found {
            let fastest = found[found.len() - 1];
            let changes = (fastest.rides - option.rides) as ServiceTime;
            if option.time - fastest.time > changes * per_change
                || !is_first && !options.is_empty()
            {
                continue;
            }
            back.begin(-option.time, option.rides, -departure, 0, Some(there));
            back.scan_all(store, there);
            let latest = back.found().last();
            match latest.and_then(|f| back.journey(store, f)) {
                Some(journey) => options.push(journey),
                None => tracing::warn!(rides = option.rides, "no way back from an option"),
            }
        }
        Ok(options)
    }

    /// Those of `options` that are worth taking a shared vehicle for, next to
    /// the journeys that walk instead and to the trips from door to door.
    fn with_vehicles(
        &self,
        options: Vec<FedOption>,
        walked: &[Journey],
        walk: Option<DirectWalk>,
        p: &Prepared,
    ) -> Vec<Fed> {
        let Some(Sharing { fleets, .. }) = &p.sharing else {
            return Vec::new();
        };
        let mut fed: Vec<Fed> = Vec::new();
        for (journey, feeders) in options {
            let others = fed.iter().map(|f| &f.journey);
            if saves_time(&journey, walked, walk) && is_worth_offering(&journey, others, None) {
                fed.extend(self.with_vehicle(journey, feeders, fleets, p));
            }
        }
        fed.retain(|f| f.spares_effort(&p.rentals));
        fed
    }

    /// `journey` with the ways of the vehicles at its ends.
    fn with_vehicle(
        &self,
        journey: Journey,
        [access, egress]: [Option<Feeder>; 2],
        fleets: &Fleets,
        p: &Prepared,
    ) -> Option<Fed> {
        let snap = |stop: StopIdx| self.stops.snaps[stop as usize].as_ref();
        let (first, last) = (journey.legs.first(), journey.legs.last());
        let mut ends = [None, None];
        if let (Some(feeder), Some(&JourneyLeg::Access { to, .. })) = (access, first) {
            ends[0] = Some(fleets.feeder_trip(&self.street, feeder, p.origin.as_ref()?, snap(to)?)?);
        }
        if let (Some(feeder), Some(&JourneyLeg::Egress { from, .. })) = (egress, last) {
            ends[1] = Some(fleets.feeder_trip(&self.street, feeder, snap(from)?, &p.destination)?);
        }
        Some(Fed { journey, ends })
    }

    /// Runs `search` to its end. Each round first gets the patterns of the
    /// marked stops that were not asked for yet.
    async fn fetch_and_scan(
        &self,
        search: &mut Search<'_>,
        store: &mut PatternStore,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<(), ApiError> {
        while !search.marked().is_empty() {
            let needed = store.unfetched(&self.stops, search.marked());
            self.fetch(&needed, None, store, pg, stats).await?;
            search.scan_round(store, None);
        }
        Ok(())
    }

    /// Gets the patterns of `stops` (sorted) into `store`, or with `added`
    /// their trips after that time, with one `/v1/patterns-by-stops` per
    /// graph, all in parallel. A graph that fails is dropped from the rest of
    /// the plan with a warning; 502 if none is left.
    pub(crate) async fn fetch(
        &self,
        stops: &[StopIdx],
        added: Option<ServiceTime>,
        store: &mut PatternStore,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<(), ApiError> {
        let tasks: Vec<_> = PatternStore::partition(&self.stops, stops)
            .into_iter()
            .map(|(g, stops)| {
                let request = store.request(&self.stops, g, &stops, added);
                let client = self.graphs[g as usize].client.clone();
                tokio::spawn(async move {
                    let mut s = CallStats::default();
                    let r = client.patterns_by_stops(&request, &mut s).await;
                    (g, stops, request, r, s)
                })
            })
            .collect();
        let waited = Instant::now();
        for task in tasks {
            let (g, stops, request, result, s) =
                task.await.map_err(|e| ApiError::internal(e.to_string()))?;
            stats.merge(s);
            let graph = &self.graphs[g as usize];
            let added = result.and_then(|response| {
                if response.feed_version != *graph.feed.feed_version {
                    tracing::warn!(
                        graph = %graph.id,
                        startup = %graph.feed.feed_version,
                        now = %response.feed_version,
                        "graph feed_version changed; its stops reload when it registers again"
                    );
                    graph.calendar.lock().expect("calendar lock").clear();
                }
                store
                    .add(&self.stops, g, &stops, request, response)
                    .map_err(|e| graph.client.bad_body("/v1/patterns-by-stops", e))
            });
            if let Err(e) = added {
                store.deactivate(g);
                store.mark_fetched(&stops);
                pg.fail(graph, e);
            }
        }
        pg.wall += waited.elapsed();
        pg.check_any_left()
    }

    /// One `POST /v1/trip-segments` per graph for `rides`, graphs in parallel. A
    /// failing graph's legs fall back to straight lines between stops and to no
    /// real-time data (with a warning); 502 only if every graph of the plan has
    /// failed.
    pub(crate) async fn trip_segments(
        &self,
        store: &PatternStore,
        rides: impl IntoIterator<Item = Ride>,
        pg: &mut PlanGraphs,
        stats: &mut CallStats,
    ) -> Result<Segments, ApiError> {
        let mut refs: Vec<Vec<TripSegmentRef>> = vec![Vec::new(); self.graphs.len()];
        for ride in rides {
            let (graph, r) = segment_ref(store, &ride);
            let list = &mut refs[graph as usize];
            if !list.contains(&r) {
                list.push(r);
            }
        }
        let mut tasks = Vec::new();
        for (g, list) in refs.into_iter().enumerate() {
            if list.is_empty() || pg.failed(g as GraphIdx) {
                continue;
            }
            let client = self.graphs[g].client.clone();
            let realtime_version = store.realtime_versions[g];
            tasks.push(tokio::spawn(async move {
                let mut s = CallStats::default();
                let mut out = Vec::new();
                for chunk in list.chunks(MAX_SEGMENTS_PER_REQUEST) {
                    let request = TripSegmentsRequest {
                        segments: chunk.to_vec(),
                        realtime_version,
                    };
                    match client.trip_segments(&request, &mut s).await {
                        // The answer has the order of the request.
                        Ok(r) => out.extend(chunk.iter().cloned().zip(r.segments)),
                        Err(e) => return (g as GraphIdx, Err(e), s),
                    }
                }
                (g as GraphIdx, Ok(out), s)
            }));
        }
        let waited = Instant::now();
        let mut out = HashMap::new();
        for task in tasks {
            let (g, result, s) = task.await.map_err(|e| ApiError::internal(e.to_string()))?;
            stats.merge(s);
            match result {
                Ok(segments) => {
                    out.extend(segments.into_iter().map(|(r, segment)| ((g, r), segment)));
                }
                Err(e) => pg.fail(&self.graphs[g as usize], e),
            }
        }
        pg.wall += waited.elapsed();
        pg.check_any_left()?;
        Ok(out)
    }

    /// The itineraries without an own vehicle (walk geometry by A*).
    fn assemble(
        &self,
        asked: &Asked,
        prepared: &Prepared,
        transit: Option<&TransitResult>,
    ) -> Vec<Itinerary> {
        let Asked { ref request, ref clock, requested, .. } = *asked;
        let [origin, destination] = &asked.ends();
        let mut itineraries: Vec<Itinerary> = Vec::new();
        // Without transit the walk is all there is.
        if transit.is_none_or(|t| t.selection.include_walk) {
            if let Some((path, walk)) = prepared.walk.clone().zip(asked.walk) {
                let duration_s = walk.duration_s as ServiceTime;
                let departure = requested - if request.arrive_by { duration_s } else { 0 };
                let leg = self.walk_leg(
                    request.walk_steps,
                    origin.clone(),
                    destination.clone(),
                    path,
                    [departure, departure + duration_s].map(|t| clock.at(t, self.tz)),
                );
                itineraries.extend(itinerary(vec![leg]));
            }
        }
        if let Some(found) = transit {
            let mut assembled = self.assembler(asked, prepared, found);
            let walked = found.selection.journeys.iter();
            itineraries.extend(walked.filter_map(|j| assembled(j, Some(WayLegs::new()))));
            asked.select_itineraries(&mut itineraries);
            let fed = found.fed.iter().map(|f| (&f.journey, self.rental_legs(asked, f)));
            itineraries.extend(fed.filter_map(|(j, legs)| assembled(j, Some(legs))));
            if asked.kind == PlanKind::OneWay {
                drop_copies(&mut itineraries);
            }
        }
        if let Some(Sharing { when, .. }) = &prepared.sharing {
            let street = request.walk_steps.then_some(&*self.street);
            itineraries.extend(prepared.rentals.iter().filter_map(|rental| {
                let start = when.start(rental.ms());
                let (from, to) = (origin.clone(), destination.clone());
                itinerary(rental.legs(from, to, start, self.tz, street))
            }));
        }
        itineraries
    }

    /// The itineraries with the traveller's vehicle: the one without public transport, and
    /// those of the searches.
    fn with_own_vehicle(
        &self,
        asked: &Asked,
        prepared: &Prepared,
        own: &Own,
        searches: &[(VehicleUse, Prepared, TransitResult)],
    ) -> Vec<Itinerary> {
        let Asked { ref request, ref clock, requested, .. } = *asked;
        let [origin, destination] = &asked.ends();
        let without_transit = own.without_transit(asked.walk).and_then(|(vehicle_use, duration_s)| {
            let start = requested - if request.arrive_by { duration_s as ServiceTime } else { 0 };
            let at = |after_s: u32| clock.at(start + after_s as ServiceTime, self.tz);
            let from = (prepared.origin.as_ref()?, origin.clone());
            let to = destination.clone();
            let legs = own.legs_from(self, from, duration_s, to, at, request.walk_steps)?;
            Some(Itinerary { vehicle_use: Some(vehicle_use), ..itinerary(legs)? })
        });
        let mut itineraries: Vec<Itinerary> = Vec::new();
        for (vehicle_use, prepared, found) in searches {
            let mut assembled = self.assembler(asked, prepared, found);
            let with_it = found.selection.journeys.iter().filter_map(|journey| {
                let (ends, lists_steps) = ([origin, destination], request.walk_steps);
                let legs = match vehicle_use {
                    VehicleUse::OnBoard => {
                        own.ridden_legs(self, &found.store, journey, ends, clock, lists_steps)
                    }
                    _ => own.end_legs(self, journey, ends, clock, lists_steps),
                };
                Some(Itinerary { vehicle_use: Some(*vehicle_use), ..assembled(journey, legs)? })
            });
            let mut with_it: Vec<Itinerary> = with_it.collect();
            asked.select_itineraries(&mut with_it);
            itineraries.append(&mut with_it);
        }
        itineraries.extend(without_transit);
        itineraries
    }

    /// Puts together the itineraries of the journeys of `found`, which it takes one
    /// after the other, each with its [`WayLegs`], `None` when there is no such way.
    fn assembler<'a>(
        &'a self,
        asked: &'a Asked,
        prepared: &'a Prepared,
        found: &'a TransitResult,
    ) -> impl FnMut(&Journey, Option<WayLegs>) -> Option<Itinerary> + 'a {
        let alternatives = self.alternatives(asked, prepared, &found.store);
        let ends = asked.ends();
        let mut others = found.others.iter();
        move |journey, way_legs| {
            let others = others.next().map_or(&[][..], |others| others);
            let legs = way_legs.and_then(|way_legs| {
                self.journey_legs(
                    journey,
                    way_legs,
                    found,
                    asked,
                    prepared,
                    &ends,
                    &alternatives,
                    others,
                )
            });
            let itinerary = legs.and_then(itinerary);
            if itinerary.is_none() {
                tracing::warn!(rides = journey.rides(), "could not assemble journey");
            }
            itinerary
        }
    }

    /// The legs with the shared vehicles of `fed`.
    fn rental_legs(&self, asked: &Asked, fed: &Fed) -> WayLegs {
        let [origin, destination] = asked.ends();
        let street = asked.request.walk_steps.then_some(&*self.street);
        let legs = |rental: &Rental, from, to, start, stop| {
            let zone = self.zone(stop);
            rental.legs(from, to, asked.clock.at(start, zone), zone, street)
        };
        let Fed { journey, ends: [access, egress] } = fed;
        let mut found = WayLegs::new();
        if let (Some(rental), Some(&JourneyLeg::Access { to, .. })) = (access, journey.legs.first()) {
            found.insert(0, legs(rental, origin, self.stop_place(to), journey.departure, to));
        }
        if let (Some(rental), Some(&JourneyLeg::Egress { from, duration_s, .. })) =
            (egress, journey.legs.last())
        {
            let start = journey.arrival - duration_s as ServiceTime;
            let ridden = legs(rental, self.stop_place(from), destination, start, from);
            found.insert(journey.legs.len() - 1, ridden);
        }
        found
    }

    /// What the alternatives of the rides of a plan depend on.
    fn alternatives<'a>(
        &'a self,
        asked: &Asked,
        prepared: &'a Prepared,
        store: &'a PatternStore,
    ) -> Alternatives<'a> {
        let [earliest, latest] = match asked.request.arrive_by {
            false => [asked.requested, ServiceTime::MAX / 2],
            true => [ServiceTime::MIN / 2, asked.requested],
        };
        Alternatives {
            departures: Departures {
                linked: &self.stops,
                places: &self.search,
                store,
                changes: self.changes(asked.request.walk_speed_mps, prepared.max_bicycle_s),
                latest,
            },
            change_s: self.params.min_transfer_s as ServiceTime,
            access: &prepared.access,
            egress: &prepared.egress,
            earliest,
        }
    }

    /// `others` has the other departures of each leg, or nothing.
    #[allow(clippy::too_many_arguments)]
    fn journey_legs(
        &self,
        journey: &Journey,
        mut way_legs: WayLegs,
        TransitResult { store, segments, .. }: &TransitResult,
        Asked { request, clock, .. }: &Asked,
        prepared: &Prepared,
        [origin, destination]: &[Place; 2],
        alternatives: &Alternatives,
        others: &[Vec<Other>],
    ) -> Option<Vec<Leg>> {
        let mut legs: Vec<Leg> = Vec::with_capacity(journey.legs.len());
        let mut time = journey.departure;
        // A walk has at each end the timezone of the stop there, and at the origin
        // and the destination that of its other end.
        let walk = |times: [ServiceTime; 2], [from, to]: [(&Snap, Place); 2], at: [StopIdx; 2]| {
            let times = [0, 1].map(|end| clock.at(times[end], self.zone(at[end])));
            let path = self.walk_path(from.0, to.0, &from.1, &to.1);
            self.walk_leg(request.walk_steps, from.1, to.1, path, times)
        };
        let at_stop = |stop| Some((self.stops.snaps[stop as usize].as_ref()?, self.stop_place(stop)));
        for (i, leg) in journey.legs.iter().enumerate() {
            let start = time;
            if let Some((duration_s, _)) = leg.way() {
                time += duration_s as ServiceTime;
                if let Some(mut instead) = way_legs.remove(&i) {
                    legs.append(&mut instead);
                    continue;
                }
            }
            let times = [start, time];
            let built = match *leg {
                JourneyLeg::Access { to, .. } if to == self.stops.vehicle() => continue,
                JourneyLeg::Access { to, .. } => {
                    let origin = (prepared.origin.as_ref()?, origin);
                    let from = self.end_at(to, &prepared.places[0], origin)?;
                    walk(times, [from, at_stop(to)?], [to, to])
                }
                JourneyLeg::Transfer { from, to, .. } => {
                    walk(times, [at_stop(from)?, at_stop(to)?], [from, to])
                }
                JourneyLeg::Egress { from, .. } => {
                    let destination = (&prepared.destination, destination);
                    let to = self.end_at(from, &prepared.places[1], destination)?;
                    walk(times, [at_stop(from)?, to], [from, from])
                }
                JourneyLeg::Ride {
                    pattern,
                    trip,
                    board_pos,
                    alight_pos,
                } => {
                    let p = store.pattern(pattern);
                    let trip = trip as usize;
                    let known = |s: StopIdx| {
                        Some((self.stops.stops.get(s as usize)?, self.zone(s)))
                    };
                    let mut stops: Vec<_> = p.stops.iter().map(|&s| known(s)).collect();
                    if p.stops[board_pos as usize] == self.stops.vehicle() {
                        let stop = self.stops.idx(p.graph, p.stop_id(board_pos as usize));
                        stops[board_pos as usize] = stop.and_then(known);
                    }
                    time = p.arrival(trip, alight_pos as usize);
                    let segment = segments.get(&segment_ref(store, &store.ride(leg)?)).cloned();
                    let mut leg = transit_leg(
                        self.graph_id(p.graph),
                        clock,
                        store.route(pattern),
                        p,
                        trip,
                        &stops,
                        board_pos as usize,
                        alight_pos as usize,
                        segment,
                        self.graphs[p.graph as usize].tz,
                    )?;
                    // The graph was asked for such rides, also when it fails now.
                    leg.bicycles |= prepared.max_bicycle_s.is_some();
                    leg.tight_change = alternatives.is_tight(journey, i);
                    let others = others.get(i).into_iter().flatten();
                    let listed = others.map(|o| self.leg_alternative(store, clock, o, segments));
                    leg.alternatives = listed.collect();
                    leg
                }
            };
            legs.push(built);
        }
        Some(legs)
    }

    pub(crate) fn walk_leg(
        &self,
        lists_steps: bool,
        from: Place,
        to: Place,
        path: WalkPath,
        [departure, arrival]: [DateTime<FixedOffset>; 2],
    ) -> Leg {
        let steps = if lists_steps { walk_steps(&self.street, &path) } else { Vec::new() };
        Leg { steps, ..street_leg(Mode::Walk, from, to, path, departure, arrival) }
    }

    pub(crate) fn leg_alternative(
        &self,
        store: &PatternStore,
        clock: &ServiceClock,
        other: &Other,
        segments: &Segments,
    ) -> LegAlternative {
        let Other { ride, keeps_connections, before_s, onward_s } = *other;
        let (p, trip) = (store.pattern(ride.pattern), ride.trip as usize);
        let route = store.route(ride.pattern);
        let [from, to] = [ride.board_pos, ride.alight_pos].map(|pos| p.stops[pos as usize]);
        let service_date = p.service_date(trip);
        let own_clock = service_date.map(|d| ServiceClock::new(d, self.graphs[p.graph as usize].tz));
        let zones = [from, to].map(|stop| self.zone(stop));
        let segment = segments.get(&segment_ref(store, &ride));
        let (realtime_state, [scheduled_departure, scheduled_arrival]) =
            realtime_of(segment, own_clock, zones);
        LegAlternative {
            mode: route.as_ref().map_or(Mode::Bus, |r| r.mode),
            feed_id: self.graph_id(p.graph).to_string(),
            from: self.stop_place(from),
            to: self.stop_place(to),
            departure: clock.at(ride.departure, self.zone(from)),
            arrival: clock.at(ride.arrival, self.zone(to)),
            route: leg_route(&p, route),
            trip_id: p.trip_id(trip).to_string(),
            service_date,
            headsign: p.headsign(trip).map(str::to_string),
            trip_short_name: p.trip_short_name(trip).map(str::to_string),
            realtime_state,
            scheduled_departure,
            scheduled_arrival,
            from_index: ride.board_pos,
            to_index: ride.alight_pos,
            walk_before_s: before_s as u32,
            walk_after_s: onward_s as u32,
            keeps_connections,
        }
    }

    pub(crate) fn stop_place(&self, s: StopIdx) -> Place {
        stop_place(self.stops.stop(s), self.graph_id(self.stops.graph(s)))
    }

    /// The end of a journey whose first ride starts, or last one ends, at `stop`:
    /// the point `end` of the request, or the stop itself when it is one of the
    /// `place` there.
    fn end_at<'a>(
        &'a self,
        stop: StopIdx,
        place: &[StopIdx],
        (snap, end): (&'a Snap, &Place),
    ) -> Option<(&'a Snap, Place)> {
        if !place.contains(&stop) {
            return Some((snap, end.clone()));
        }
        let Stop { lat, lon, .. } = *self.stops.stop(stop);
        Some((self.stops.snaps[stop as usize].as_ref()?, Place { lat, lon, ..end.clone() }))
    }

    /// A* walk between two snaps; a straight line if none is found (the
    /// search found one, so this only guards against float edge cases).
    pub(crate) fn walk_path(&self, from: &Snap, to: &Snap, a: &Place, b: &Place) -> WalkPath {
        shortest_path(&self.street, from, to, f64::INFINITY).unwrap_or_else(|| {
            let geometry = vec![[a.lon, a.lat], [b.lon, b.lat]];
            WalkPath {
                distance_m: line_length_m(&geometry),
                geometry,
                edges: Vec::new(),
            }
        })
    }
}

/// Whether both journeys are on the same trains by their numbers, perhaps of two feeds.
fn is_same_train(store: &PatternStore, a: &Journey, b: &Journey) -> bool {
    let numbers = train_numbers(store, a);
    numbers.iter().any(Option::is_some) && numbers == train_numbers(store, b)
}

/// The number of the train of each ride, `None` for another vehicle. Once for a
/// train that goes on as another copy of it.
fn train_numbers<'a>(store: &'a PatternStore, journey: &Journey) -> Vec<Option<&'a str>> {
    let rides = journey.legs.iter().filter_map(|leg| store.ride(leg));
    let number = |r: Ride| store.pattern(r.pattern).trip_short_name(r.trip as usize);
    let mut numbers: Vec<_> = rides.map(number).collect();
    numbers.dedup_by(|a, b| a.is_some() && a == b);
    numbers
}

/// Puts the traveller on the only trip of `run`, whose `next` stop is not left before
/// `there`, whatever the timetable says: the vehicle may stand there. Returns the
/// position of the stop where the ride starts, the one before.
fn sit_down(run: &mut Pattern, next: usize, there: ServiceTime) -> usize {
    // The traveller is on it, wherever it takes passengers.
    run.no_pickup.clear();
    let PatternTrip { arrivals, departures, .. } = &mut run.trips[0];
    let late_s = (there - departures[next]).max(0);
    for time in arrivals[next + 1..].iter_mut().chain(&mut departures[next..]) {
        *time += late_s;
    }
    arrivals[next] = arrivals[next].max(there);
    next.saturating_sub(1)
}

/// Names a ride in `POST /v1/trip-segments` of its graph.
fn segment_ref(store: &PatternStore, ride: &Ride) -> (GraphIdx, TripSegmentRef) {
    let (p, trip) = (store.pattern(ride.pattern), ride.trip as usize);
    let named = TripSegmentRef {
        trip_id: p.trip_id(trip).to_string(),
        service_date: p.service_date(trip),
        from_index: ride.board_pos,
        to_index: ride.alight_pos,
    };
    (p.graph, named)
}
