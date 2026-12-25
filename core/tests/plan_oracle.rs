//! `/plan` against an exhaustive reference search on small random networks.
//!
//! Every seed gives two graphs with random bus lines over the fixture street
//! grid, served by the mock graph and planned through the HTTP router. At some
//! stops of a line nobody may get on, or off. Some requests allow fewer changes,
//! avoid a mode or walk at another speed. The separate footway of the
//! fixture (nodes 301-302) is an island: no street leads there, so journeys to
//! and from it need the lines. [`reference`] lists every possible boarding by
//! brute force and shares no code with the planner. A failure prints the seed
//! and the request. Other requests start on board a vehicle of the network, on
//! time or late, name places of one or two stops as their ends, or take a bicycle
//! along on the trips that allow it.

mod common;

use std::cmp::Ordering;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::{Arc, LazyLock};

use axum::http::StatusCode;
use chrono::DateTime;
use common::{config, fixture_path, grid, post_json, send, spawn, start_core};
use tm_contract::graph::{Pattern, PatternTrip, Route, Stop};
use tm_contract::plan::{Itinerary, Leg, Place, PlanResponse, VehicleUse};
use tm_contract::Mode;
use tm_core::access::Profile;
use tm_core::geo::haversine_m;
use tm_core::mock_graph::{self, MockGraph, MockGraphData};
use tm_core::ride::{Anchor, Paces, Router, Travel, VertexSet};

const SEEDS: usize = 150;
/// Networks planned at the same time.
const TASKS: usize = 12;
const QUERIES: usize = 10;
const MAX_ITINERARIES: usize = 5;
const FEEDS: [&str; 2] = ["net-a", "net-b"];
/// 2026-11-30 00:00 in Rome, as Unix time. Times in this file are Unix seconds.
const DAY0: i64 = 1_795_993_200;
const DAY: i64 = 86_400;

/// Short limits, so that a journey needs several rides on a 330 m wide grid:
/// one street block for access, egress and transfers in a graph, two blocks
/// between graphs.
const ACCESS_M: f64 = 150.0;
const TRANSFER_M: f64 = 150.0;
const CROSS_TRANSFER_M: f64 = 240.0;
/// Time to change vehicles, on top of the walk.
const CHANGE_S: i64 = 60;
/// What an itinerary has to save for every change it has more than another.
const GAIN_PER_CHANGE_S: i64 = 120;
/// The effort that it may ask for more, for every second that it saves.
const EFFORT_PER_GAIN: i64 = 2;
/// How much later than the fastest it may arrive for every change less.
const DELAY_PER_CHANGE_S: i64 = 1800;
const WINDOW_S: i64 = 10_800;

struct Rng(u64);

impl Rng {
    /// Uniform in `0..n` (xorshift64).
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n
    }

    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + self.below((high - low + 1) as usize) as i64
    }
}

// ---------- streets ----------

/// Grid nodes `4 * row + col`, then the ends of the two separate footways.
const NODES: usize = 20;
const ISLAND: [usize; 2] = [16, 17];
/// Another footway on its own, only for the lines of the second graph in the plans with a
/// bicycle: from one island to the other nobody has a single ride.
const OTHER_ISLAND: [usize; 2] = [18, 19];

fn coord(node: usize) -> [f64; 2] {
    match node {
        16 => [12.2470, 45.4915],
        17 => [12.2470, 45.4925],
        18 => [12.2470, 45.4901],
        19 => [12.2470, 45.4909],
        n => grid(n as u32 / 4, n as u32 % 4),
    }
}

/// Street distances between all nodes (Floyd-Warshall over the fixture ways).
fn street_distances() -> Vec<Vec<f64>> {
    let mut d = vec![vec![f64::INFINITY; NODES]; NODES];
    let mut edges = vec![(5, 10), (16, 17), (18, 19)];
    for r in 0..4 {
        for c in 0..4 {
            let n = 4 * r + c;
            if c < 3 {
                edges.push((n, n + 1));
            }
            if r < 3 {
                edges.push((n, n + 4));
            }
        }
    }
    for (n, row) in d.iter_mut().enumerate() {
        row[n] = 0.0;
    }
    for (a, b) in edges {
        let length = haversine_m(coord(a), coord(b));
        (d[a][b], d[b][a]) = (length, length);
    }
    for k in 0..NODES {
        for a in 0..NODES {
            for b in 0..NODES {
                d[a][b] = d[a][b].min(d[a][k] + d[k][b]);
            }
        }
    }
    d
}

/// Seconds on a bicycle between all nodes: to a stop, and to the end of a journey, where
/// it can be left for a last walk. Most streets are oneway.
static BICYCLE_S: LazyLock<[Vec<Vec<Option<i64>>>; 2]> = LazyLock::new(|| {
    let streets = common::fixture_graph();
    [Travel::Ride, Travel::RideThenWalk].map(|travel| {
        let paces = Paces::new(Profile::Bicycle, DEFAULTS.walk_mps);
        let nowhere = &VertexSet::EMPTY;
        let router = Router { graph: &streets, paces: &paces, travel, no_ride: nowhere, no_return: nowhere };
        let way_s = |from: usize, to: usize| {
            let start = streets.snap_ride(coord(from), Profile::Bicycle, 100.0)?;
            let end = match travel {
                Travel::Ride => streets.snap_ride(coord(to), Profile::Bicycle, 100.0)?,
                _ => streets.snap(coord(to), 100.0)?,
            };
            let [start, end] = [start, end].map(|snap| [Anchor { snap, ms: 0 }]);
            Some(i64::from(router.path(&start, &end, 900_000)?.ms.div_ceil(1000)))
        };
        (0..NODES).map(|from| (0..NODES).map(|to| way_s(from, to)).collect()).collect()
    })
});

/// Between a platform and the street with a bicycle.
const PLATFORM_S: i64 = 60;

fn stop_id(node: usize) -> String {
    format!("N{node:02}")
}

/// What a request asks of its journeys.
#[derive(Debug, Clone, Copy)]
struct Options {
    max_transfers: usize,
    avoid: Option<Mode>,
    walk_mps: f64,
    /// It is on board of every ride, and who has it in hand walks at the usual speed.
    with_bicycle: bool,
    /// Time goes back, and ways lead the other way round.
    is_mirrored: bool,
}

/// Those of a request without any.
const DEFAULTS: Options = Options {
    max_transfers: 10,
    avoid: None,
    walk_mps: 1.3,
    with_bicycle: false,
    is_mirrored: false,
};

impl Options {
    fn random(rng: &mut Rng) -> Options {
        Options {
            max_transfers: [10, 10, 10, 5, 1, 0][rng.below(6)],
            avoid: [None, None, None, Some(Mode::Bus), Some(Mode::Tram)][rng.below(5)],
            walk_mps: [1.3, 1.3, 0.7, 2.0][rng.below(4)],
            ..DEFAULTS
        }
    }

    fn walk_s(&self, distance_m: f64) -> i64 {
        let mps = if self.with_bicycle { DEFAULTS.walk_mps } else { self.walk_mps };
        (distance_m / mps).ceil() as i64
    }

    /// The faster of a walk and, with a bicycle, a way on it.
    fn fastest(&self, walk_s: Option<i64>, ride_s: impl Fn() -> Option<i64>) -> Option<i64> {
        let ride_s = if self.with_bicycle { ride_s() } else { None };
        walk_s.into_iter().chain(ride_s).min()
    }
}

// ---------- networks ----------

/// A timetabled trip, times in seconds of the service day.
struct Trip {
    graph: usize,
    route: String,
    mode: Mode,
    pattern: String,
    id: String,
    takes_bicycle: bool,
    nodes: Vec<usize>,
    /// Positions in `nodes` where nobody gets on, or off.
    no_pickup: Vec<u32>,
    no_drop_off: Vec<u32>,
    arrivals: Vec<i64>,
    departures: Vec<i64>,
}

/// A trip on one service day.
#[derive(Clone)]
struct Run {
    /// From [`DAY0`].
    day: i64,
    graph: usize,
    id: String,
    nodes: Vec<usize>,
    no_pickup: Vec<u32>,
    no_drop_off: Vec<u32>,
    arrivals: Vec<i64>,
    departures: Vec<i64>,
}

impl Run {
    /// The calls at `stop` without those `closed` to getting on or off.
    fn calls<'a>(&'a self, stop: usize, closed: &'a [u32]) -> impl Iterator<Item = usize> + 'a {
        (0..self.nodes.len()).filter(move |&i| self.nodes[i] == stop && !closed.contains(&(i as u32)))
    }

    /// The run seen with time going back.
    fn mirrored(self) -> Run {
        let back = |times: Vec<i64>| times.into_iter().rev().map(|t| -t).collect();
        let last = self.nodes.len() as u32 - 1;
        let opposite = |stops: Vec<u32>| stops.into_iter().map(|i| last - i).collect();
        Run {
            nodes: self.nodes.into_iter().rev().collect(),
            no_pickup: opposite(self.no_drop_off),
            no_drop_off: opposite(self.no_pickup),
            arrivals: back(self.departures),
            departures: back(self.arrivals),
            ..self
        }
    }
}

/// Every node has one stop, `N<node>`, in the graph `owner[node]`: a change
/// between graphs always walks at least one block.
struct Network {
    owner: Vec<usize>,
    /// The number in the name of each stop: two with the same one are a place.
    names: Vec<usize>,
    trips: Vec<Trip>,
    /// Start of the service: 07:00, or 23:00 with trips after midnight.
    start: i64,
    walk_m: Vec<Vec<f64>>,
}

impl Network {
    fn random(rng: &mut Rng) -> Network {
        let start = [7, 23][rng.below(2)] * 3600;
        let mut owner: Vec<usize> = (0..=ISLAND[1]).map(|_| rng.below(2)).collect();
        owner.extend([1; 2]);
        // Few short lines (journeys with many changes) or many long and slow
        // ones (a choice between fast and direct).
        let (lines, stops, island_lines, slowest) = [(3, 1, 1, 200), (5, 2, 2, 900)][rng.below(2)];
        let mut trips = Vec::new();
        for graph in 0..2 {
            for line in 0..rng.between(lines, 6) {
                let mut free: Vec<usize> = (0..ISLAND[0]).filter(|&n| owner[n] == graph).collect();
                let mut nodes = Vec::new();
                for _ in 0..rng.between(stops, 3) {
                    if !free.is_empty() {
                        nodes.push(free.swap_remove(rng.below(free.len())));
                    }
                }
                for n in ISLAND {
                    if line < island_lines && owner[n] == graph {
                        nodes.insert(rng.below(nodes.len() + 1), n);
                    }
                }
                if nodes.len() < 2 {
                    continue;
                }
                if nodes.len() > 2 && rng.below(4) == 0 {
                    nodes.push(nodes[0]); // a loop line
                }
                let last = nodes.len() as u32 - 1;
                let no_pickup: Vec<u32> = (0..last).filter(|_| rng.below(8) == 0).collect();
                let no_drop_off: Vec<u32> = (1..=last).filter(|_| rng.below(8) == 0).collect();
                let first = start + rng.between(0, 900);
                let headway = rng.between(300, 1200);
                let steps: Vec<(i64, i64)> = nodes[1..]
                    .iter()
                    .map(|_| (rng.between(60, slowest), rng.between(0, 1) * 30))
                    .collect();
                let mut add = |variant: &str, first: i64, steps: &[(i64, i64)]| {
                    let route = format!("L{line}");
                    for i in 0..6000 / headway {
                        let mut time = first + i * headway;
                        let (mut arrivals, mut departures) = (vec![time], vec![time]);
                        for (ride, dwell) in steps {
                            arrivals.push(time + ride);
                            time += ride + dwell;
                            departures.push(time);
                        }
                        trips.push(Trip {
                            graph,
                            route: route.clone(),
                            mode: Mode::TRANSIT[line as usize % 4],
                            pattern: format!("{route}:{variant}"),
                            id: format!("{route}{variant}-{i}"),
                            takes_bicycle: false,
                            nodes: nodes.clone(),
                            no_pickup: no_pickup.clone(),
                            no_drop_off: no_drop_off.clone(),
                            arrivals,
                            departures,
                        });
                    }
                };
                add("slow", first, &steps);
                if line == 0 {
                    // Leaves later, overtakes the slow trip on the way.
                    let fast: Vec<_> = steps.iter().map(|(ride, _)| (ride / 3, 0)).collect();
                    add("fast", first + 90, &fast);
                }
            }
        }
        Network {
            owner,
            names: (0..NODES).collect(),
            trips,
            start,
            walk_m: street_distances(),
        }
    }

    /// Makes places of random pairs of stops.
    fn join_stops(&mut self, rng: &mut Rng) {
        let mut alone: Vec<usize> = (0..=ISLAND[1]).collect();
        while alone.len() > 6 {
            let a = alone.swap_remove(rng.below(alone.len()));
            let near = |&i: &usize| haversine_m(coord(a), coord(alone[i])) < 290.0;
            let near: Vec<usize> = (0..alone.len()).filter(near).collect();
            if !near.is_empty() {
                self.names[a] = alone.swap_remove(near[rng.below(near.len())]);
            }
        }
    }

    /// The stops of the place of `node`, empty when no trip calls there.
    fn place(&self, node: usize) -> Vec<usize> {
        let is_served = |n: usize| self.trips.iter().any(|t| t.nodes.contains(&n));
        let is_member = |&n: &usize| self.names[n] == self.names[node] && is_served(n);
        (0..NODES).filter(|_| is_served(node)).filter(is_member).collect()
    }

    /// What the mock graph `graph` serves.
    fn graph_data(&self, graph: usize) -> MockGraphData {
        let stops = (0..NODES)
            .filter(|&n| self.owner[n] == graph)
            .map(|n| Stop {
                stop_id: stop_id(n),
                name: format!("Node {}", self.names[n]),
                lat: coord(n)[1],
                lon: coord(n)[0],
                code: None,
                parent_station: None,
            })
            .collect();
        let mut routes: Vec<Route> = Vec::new();
        let mut patterns: Vec<Pattern> = Vec::new();
        for trip in self.trips.iter().filter(|t| t.graph == graph) {
            if routes.last().is_none_or(|r| r.route_id != trip.route) {
                routes.push(Route {
                    route_id: trip.route.clone(),
                    agency_id: None,
                    agency_name: None,
                    short_name: Some(trip.route.clone()),
                    long_name: None,
                    route_type: 3,
                    mode: trip.mode,
                    color: None,
                    text_color: None,
                    bicycles: false,
                });
            }
            if patterns.last().is_none_or(|p| p.pattern_id != trip.pattern) {
                patterns.push(Pattern {
                    pattern_id: trip.pattern.clone(),
                    route_id: trip.route.clone(),
                    direction_id: None,
                    stop_ids: trip.nodes.iter().map(|&n| stop_id(n)).collect(),
                    no_pickup: trip.no_pickup.clone(),
                    no_drop_off: trip.no_drop_off.clone(),
                    trips: Vec::new(),
                });
            }
            let times = |v: &[i64]| v.iter().map(|&t| t as i32).collect();
            patterns.last_mut().unwrap().trips.push(PatternTrip {
                trip_id: trip.id.clone(),
                service_date: "2026-11-30".parse().unwrap(),
                headsign: None,
                trip_short_name: None,
                arrivals: times(&trip.arrivals),
                departures: times(&trip.departures),
            });
        }
        let with_bicycles = self.trips.iter().filter(|t| t.graph == graph && t.takes_bicycle);
        MockGraphData {
            routes,
            patterns,
            with_bicycles: with_bicycles.map(|t| t.id.clone()).collect(),
            ..mock_graph::data_with_stops(stops)
        }
        .with_feed_id(FEEDS[graph])
    }

    /// Seconds to change from a stop to another (or the same) stop.
    fn change_s(&self, options: &Options, from: usize, to: usize) -> Option<i64> {
        let limit = if self.owner[from] == self.owner[to] {
            TRANSFER_M
        } else {
            CROSS_TRANSFER_M
        };
        let distance = self.walk_m[from][to];
        let walk_s = (distance <= limit).then(|| options.walk_s(distance));
        let (from, to) = if options.is_mirrored { (to, from) } else { (from, to) };
        let ride_s = || Some(BICYCLE_S[0][from][to]? + 2 * PLATFORM_S);
        options.fastest(walk_s, ride_s).map(|s| s + CHANGE_S)
    }

    fn access_m(&self, end: &End, stop: usize) -> Option<f64> {
        if end.closed.contains(&stop) {
            return None;
        }
        if end.place.contains(&stop) {
            return Some(0.0);
        }
        Some(self.walk_m[end.node][stop]).filter(|&distance| distance <= ACCESS_M)
    }

    fn access_s(&self, options: &Options, end: &End, stop: usize) -> Option<i64> {
        let walk_s = self.access_m(end, stop).map(|distance| options.walk_s(distance));
        let ride_s = || {
            let ride_s = match end.is_destination {
                true => BICYCLE_S[1][stop][end.node],
                false => BICYCLE_S[0][end.node][stop],
            };
            Some(ride_s.filter(|_| !end.closed.contains(&stop))? + PLATFORM_S)
        };
        options.fastest(walk_s, ride_s)
    }

    /// The trips of the given service days that can be taken, with Unix times.
    fn runs(&self, days: impl Iterator<Item = i64>, options: &Options) -> Vec<Run> {
        let at = |midnight: i64, times: &[i64]| times.iter().map(|t| midnight + t).collect();
        days.flat_map(|day| self.trips.iter().map(move |t| (t, day, DAY0 + day * DAY)))
            .filter(|(trip, ..)| Some(trip.mode) != options.avoid)
            .filter(|(trip, ..)| trip.takes_bicycle || !options.with_bicycle)
            .map(|(trip, day, midnight)| Run {
                day,
                graph: trip.graph,
                id: trip.id.clone(),
                nodes: trip.nodes.clone(),
                no_pickup: trip.no_pickup.clone(),
                no_drop_off: trip.no_drop_off.clone(),
                arrivals: at(midnight, &trip.arrivals),
                departures: at(midnight, &trip.departures),
            })
            .collect()
    }
}

// ---------- reference search ----------

/// A best journey: no other one arrives as early with as few rides. The
/// `departure` is the latest one that still makes this arrival.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Best {
    arrival: i64,
    rides: usize,
    departure: i64,
    way: Way,
}

/// How to get somewhere with one last departure from the origin. Of several such ways the
/// most seconds between stops and to the ends, and the fewest in vehicles.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Way {
    left: i64,
    on_foot: i64,
    ride: i64,
}

impl Way {
    /// The one that leaves later.
    fn or(self, other: Way) -> Way {
        match self.left.cmp(&other.left) {
            Ordering::Less => other,
            Ordering::Greater => self,
            Ordering::Equal => Way {
                left: self.left,
                on_foot: self.on_foot.max(other.on_foot),
                ride: self.ride.min(other.ride),
            },
        }
    }

    fn walking(self, seconds: i64) -> Way {
        Way { on_foot: self.on_foot + seconds, ..self }
    }

    fn riding(self, seconds: i64) -> Way {
        Way { ride: self.ride + seconds, ..self }
    }
}

/// The vehicle that a traveller is on, with the times it has from now on, and the
/// position of its next stop.
struct OnBoard {
    run: Run,
    next: usize,
}

/// An end of a journey: the point, and the stops of the place that the request
/// names there. They need no walk. The `closed` stops are of no use at this end:
/// those of the place at the other one, and all between two stops of one place.
struct End {
    node: usize,
    place: Vec<usize>,
    closed: Vec<usize>,
    is_destination: bool,
}

impl From<usize> for End {
    fn from(node: usize) -> End {
        End { node, place: Vec::new(), closed: Vec::new(), is_destination: false }
    }
}

/// Where a journey starts.
enum Start<'a> {
    End(&'a End),
    OnBoard(&'a OnBoard),
}

/// The Pareto set over (rides, arrival) of the journeys that leave at
/// `departure` or later, fewest rides first.
fn reference(
    net: &Network,
    runs: &[Run],
    options: &Options,
    start: Start,
    to: &End,
    departure: i64,
) -> Vec<Best> {
    let mut out: Vec<Best> = Vec::new();
    // Rides that end somewhere, as (arrival, stop, way).
    let mut alighted: Vec<(i64, usize, Way)> = Vec::new();
    for rides in 1..=options.max_transfers + 1 {
        let mut next = Vec::new();
        let (from, runs) = match start {
            Start::End(from) => (Some(from), runs),
            // The first ride is the one that is under way.
            Start::OnBoard(OnBoard { run, next: first }) if rides == 1 => {
                let stops = (*first..run.nodes.len()).filter(|&i| !run.no_drop_off.contains(&(i as u32)));
                let left = run.departures[first - 1];
                let way = Way { left, on_foot: 0, ride: -left };
                next.extend(stops.map(|i| (run.arrivals[i], run.nodes[i], way.riding(run.arrivals[i]))));
                (None, &runs[..0])
            }
            Start::OnBoard(_) => (None, runs),
        };
        for trip in runs {
            // The best way to be on board, its ride without the end.
            let mut on_board: Option<Way> = None;
            for (i, &node) in trip.nodes.iter().enumerate() {
                if let Some(way) = on_board.filter(|_| !trip.no_drop_off.contains(&(i as u32))) {
                    next.push((trip.arrivals[i], node, way.riding(trip.arrivals[i])));
                }
                if trip.no_pickup.contains(&(i as u32)) {
                    continue;
                }
                let boarding = trip.departures[i];
                let way = if let Some(from) = from.filter(|_| rides == 1) {
                    net.access_s(options, from, node)
                        .map(|walk| Way { left: boarding - walk, on_foot: walk, ride: 0 })
                        .filter(|way| way.left >= departure)
                } else {
                    alighted
                        .iter()
                        .filter_map(|&(arrival, stop, way)| {
                            let change = net.change_s(options, stop, node)?;
                            (arrival + change <= boarding).then_some(way.walking(change))
                        })
                        .reduce(Way::or)
                };
                on_board = on_board.into_iter().chain(way.map(|w| w.riding(-boarding))).reduce(Way::or);
            }
        }
        let best = next
            .iter()
            .filter_map(|&(arrival, stop, way)| {
                let egress = net.access_s(options, to, stop)?;
                Some((arrival + egress, way.walking(egress)))
            })
            .reduce(|a, b| match a.0.cmp(&b.0) {
                Ordering::Less => a,
                Ordering::Greater => b,
                Ordering::Equal => (a.0, a.1.or(b.1)),
            });
        if let Some((arrival, way)) = best {
            if out.last().is_none_or(|b| arrival < b.arrival) {
                out.push(Best {
                    arrival,
                    rides,
                    departure: way.left,
                    way,
                });
            }
        }
        alighted = next;
    }
    out
}

// ---------- cases ----------

struct Case {
    seed: u64,
    net: Arc<Network>,
    /// The stop before the next one from on board.
    from: End,
    on_board: Option<OnBoard>,
    to: End,
    /// The requested time.
    at: i64,
    arrive_by: bool,
    options: Options,
    /// With a bicycle only the itineraries that take it along.
    plan: PlanResponse,
    /// Whether another itinerary is inside the search window.
    is_answered: bool,
    expected: Vec<Best>,
    /// What is wrong with the plan.
    wrong: Option<String>,
}

/// Seconds on foot and in vehicles of public transport.
fn effort(it: &Itinerary) -> (i64, i64) {
    let seconds = |of: fn(&Leg) -> bool| {
        it.legs.iter().filter(|l| of(l)).map(|l| (l.arrival - l.departure).num_seconds()).sum()
    };
    (seconds(|l| l.mode == Mode::Walk && l.distance_m > 0), seconds(|l| l.feed_id.is_some()))
}

fn is_walk(it: &Itinerary) -> bool {
    it.legs.iter().all(|l| l.mode == Mode::Walk)
}

/// A time in Rome; a mirrored one is negative.
fn hms(time: i64) -> String {
    let local = DateTime::from_timestamp(time.abs() + 3600, 0).unwrap();
    local.format("%dT%H:%M:%S").to_string()
}

/// With `arrive_by` a case is checked in a mirror: time goes back, from the
/// destination to the origin, and the same rules hold.
impl Case {
    /// The requested departure.
    fn departure(&self) -> i64 {
        if self.arrive_by {
            -self.at
        } else {
            self.at
        }
    }

    /// `(departure, arrival, transfers)` of an itinerary.
    fn key(&self, it: &Itinerary) -> (i64, i64, usize) {
        let (left, arrival) = (it.departure.timestamp(), it.arrival.timestamp());
        if self.arrive_by {
            (-arrival, -left, it.transfers as usize)
        } else {
            (left, arrival, it.transfers as usize)
        }
    }

    fn keys(&self) -> Vec<(i64, i64, usize)> {
        self.transit().map(|it| self.key(it)).collect()
    }

    /// The best journeys from a departure, among the trips that the core looks
    /// at: those of the service days around the requested
    /// one that start in the next 24 h.
    fn best_from(&self, departure: i64) -> Vec<Best> {
        let day = (self.at - DAY0).div_euclid(DAY);
        let mut runs = self.runs(day - 1..=day + 1);
        let (mut from, mut to) = (&self.from, &self.to);
        if self.arrive_by {
            runs = runs.into_iter().map(Run::mirrored).collect();
            (from, to) = (to, from);
        }
        runs.retain(|r| r.departures[0] <= self.departure() + DAY);
        let start = self.on_board.as_ref().map_or(Start::End(from), Start::OnBoard);
        let options = Options { is_mirrored: self.arrive_by, ..self.options };
        reference(&self.net, &runs, &options, start, to, departure)
    }

    /// The trips that can be taken. That a traveller is on is not among them.
    fn runs(&self, days: impl Iterator<Item = i64>) -> Vec<Run> {
        let mut runs = self.net.runs(days, &self.options);
        if let Some(OnBoard { run, .. }) = &self.on_board {
            runs.retain(|r| (r.day, r.graph, &r.id) != (run.day, run.graph, &run.id));
        }
        runs
    }

    /// Whether an itinerary next to `best`, with no more changes, is so much easier that
    /// `best` is not worth its effort.
    fn is_too_hard(&self, best: &Best) -> bool {
        self.transit().any(|it| {
            let (left, arrival, transfers) = self.key(it);
            let (walk_s, ride_s) = effort(it);
            let saved = (best.departure - left).max(0) + (arrival - best.arrival).max(0);
            let longer = best.arrival - best.departure - (arrival - left);
            let more = longer - (best.way.ride - ride_s).max(0) + best.way.on_foot - walk_s;
            transfers < best.rides && more > EFFORT_PER_GAIN * saved
        })
    }

    fn transit(&self) -> impl Iterator<Item = &Itinerary> {
        self.plan.itineraries.iter().filter(|it| !is_walk(it))
    }

    /// The walk from one end to the other (infinite: no way).
    fn direct_m(&self) -> f64 {
        match self.on_board {
            Some(_) => f64::INFINITY,
            None => self.net.walk_m[self.from.node][self.to.node],
        }
    }

    /// Arrival of a walk from the origin at `departure`, `i64::MAX` without a way.
    fn walk_arrival(&self, departure: i64) -> i64 {
        let distance = self.direct_m();
        if distance.is_finite() {
            departure + self.options.walk_s(distance)
        } else {
            i64::MAX
        }
    }

    /// Seconds between an end and `stop`, another one than `known`, which a journey
    /// has there. None when that is as far as the other end.
    fn access_s(&self, end: &End, stop: usize, known: usize) -> Option<i64> {
        let walk_m = self.net.access_m(end, stop);
        let is_near = stop == known || walk_m.is_none_or(|m| m < self.direct_m());
        self.net.access_s(&self.options, end, stop).filter(|_| is_near)
    }

    /// The reference options that the response has to hold: those that do not
    /// arrive too late for the changes they spare, leave in the search window
    /// (without any, and without a way to walk, the next ones), save enough
    /// for the changes they have more, and arrive before the direct walk. When
    /// they do not all fit, the fewest changes and the earliest arrivals.
    fn expected(&self) -> Vec<Best> {
        let mut options = self.best_from(self.departure());
        if let Some(fastest) = options.last().copied() {
            options.retain(|b| {
                let changes = (fastest.rides - b.rides) as i64;
                b.arrival - fastest.arrival <= changes * DELAY_PER_CHANGE_S
            });
        }
        let in_window = |b: &Best| b.departure <= self.departure() + WINDOW_S;
        let can_walk = self.direct_m().is_finite();
        if can_walk || self.is_answered || options.iter().any(in_window) {
            options.retain(in_window);
        }
        let mut best: Vec<Best> = Vec::new();
        for option in options {
            let pays = |other: &Best| {
                let later = (option.departure - other.departure).max(0);
                let changes = (option.rides - other.rides) as i64;
                later + other.arrival - option.arrival >= changes * GAIN_PER_CHANGE_S
            };
            if best.iter().all(pays) {
                best.push(option);
            }
        }
        let walks = self.plan.itineraries.iter().filter(|it| is_walk(it));
        let slots = MAX_ITINERARIES - walks.count();
        if best.len() > slots {
            best.drain(1..=best.len() - slots);
        }
        best.retain(|b| b.arrival < self.walk_arrival(self.departure()));
        best
    }

    fn describe(&self) -> String {
        let mut out = format!(
            "seed {} node {} -> node {} {} {} {:?}\n",
            self.seed,
            self.from.node,
            self.to.node,
            if self.arrive_by {
                "arriving by"
            } else {
                "from"
            },
            hms(self.at),
            self.options
        );
        for (what, End { place, .. }) in [("from", &self.from), ("to", &self.to)] {
            if !place.is_empty() {
                writeln!(out, "  {what} the place of {place:?}").unwrap();
            }
        }
        if let Some(OnBoard { run, next }) = &self.on_board {
            let times: Vec<_> = run.arrivals.iter().map(|&t| hms(t)).collect();
            writeln!(out, "  on {} before stop {next} of {:?} {times:?}", run.id, run.nodes).unwrap();
        }
        for best in &self.expected {
            let (left, arrival) = (hms(best.departure), hms(best.arrival));
            writeln!(out, "  expected {left} - {arrival} rides {}", best.rides).unwrap();
        }
        for it in &self.plan.itineraries {
            let (left, arrival, _) = self.key(it);
            write!(out, "  returned {} - {}", hms(left), hms(arrival)).unwrap();
            for leg in &it.legs {
                let way = if leg.own_vehicle.is_some() { "bicycle" } else { "walk" };
                let ride = leg.trip_id.as_deref().unwrap_or(way);
                write!(out, " | {ride} to {}", leg.to.name).unwrap();
            }
            out.push('\n');
        }
        out
    }
}

/// A core over the two graphs of `net`. The graphs stop when dropped.
async fn serve(net: &Network) -> (Vec<MockGraph>, axum::Router) {
    let mocks = vec![spawn(net.graph_data(0)).await, spawn(net.graph_data(1)).await];
    let graphs = [0, 1].map(|graph: usize| (FEEDS[graph], mocks[graph].url()));
    let mut config = config(&graphs, fixture_path());
    config.params.max_transfer_m = TRANSFER_M;
    config.params.max_cross_transfer_m = CROSS_TRANSFER_M;
    if net.trips.len() % 2 == 0 {
        // Later departures as after a search over a whole country.
        config.params.large_search = 0;
    }
    (mocks, tm_core::app(start_core(config).await))
}

async fn ask(
    router: &axum::Router,
    net: &Arc<Network>,
    seed: u64,
    (from, to): (impl Into<End>, impl Into<End>),
    at: i64,
    arrive_by: bool,
    options: Options,
) -> Case {
    ask_from(router, net, seed, (from.into(), None), to.into(), at, arrive_by, options).await
}

#[allow(clippy::too_many_arguments)]
async fn ask_from(
    router: &axum::Router,
    net: &Arc<Network>,
    seed: u64,
    (mut from, on_board): (End, Option<OnBoard>),
    mut to: End,
    at: i64,
    arrive_by: bool,
    options: Options,
) -> Case {
    let point = |n: usize| serde_json::json!({ "lat": coord(n)[1], "lon": coord(n)[0] });
    let mut body = serde_json::json!({
        "to": point(to.node),
        "departure": DateTime::from_timestamp(at, 0).unwrap().to_rfc3339(),
        "arrive_by": arrive_by,
        "max_itineraries": MAX_ITINERARIES,
        "search_window_s": WINDOW_S,
        "max_access_m": ACCESS_M as u32,
        "leg_alternatives": true,
    });
    match &on_board {
        None => body["from"] = point(from.node),
        Some(OnBoard { run, next }) => {
            body["on_board"] = serde_json::json!({
                "feed_id": FEEDS[run.graph],
                "trip_id": run.id,
                "service_date": "2026-11-30",
                "next_index": next,
            });
        }
    }
    for (field, End { place, .. }) in [("from_place", &from), ("to_place", &to)] {
        if let Some(&stop) = place.last() {
            let feed_id = FEEDS[net.owner[stop]];
            body[field] = serde_json::json!({ "feed_id": feed_id, "stop_id": stop_id(stop) });
        }
    }
    if options.max_transfers != DEFAULTS.max_transfers {
        body["max_transfers"] = options.max_transfers.into();
    }
    if options.walk_mps != DEFAULTS.walk_mps {
        body["walk_speed_mps"] = options.walk_mps.into();
    }
    if let Some(mode) = options.avoid {
        body["avoid_modes"] = serde_json::json!([mode]);
    }
    if options.with_bicycle {
        body["own_vehicle"] = serde_json::json!({ "mode": "bicycle", "uses": ["on_board"] });
    }
    let (status, _, json) = send(router, post_json("/plan", &body.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let mut plan: PlanResponse = serde_json::from_value(json).expect("matches the contract");
    let mut is_answered = false;
    if options.with_bicycle {
        plan.itineraries.retain(|it| {
            is_answered |= it.vehicle_use.is_none()
                && match arrive_by {
                    true => it.arrival.timestamp() >= at - WINDOW_S,
                    false => it.departure.timestamp() <= at + WINDOW_S,
                };
            it.vehicle_use == Some(VehicleUse::OnBoard)
        });
    }
    let is_within = !from.place.is_empty() && from.place == to.place;
    let closed = |other: &End| if is_within { (0..NODES).collect() } else { other.place.clone() };
    (from.closed, to.closed) = (closed(&to), closed(&from));
    to.is_destination = true;
    let mut case = Case {
        seed,
        net: net.clone(),
        from,
        on_board,
        to,
        at,
        arrive_by,
        options,
        plan,
        is_answered,
        expected: Vec::new(),
        wrong: None,
    };
    case.expected = case.expected();
    let checks = [
        feasible,
        worth_offering,
        best_journeys,
        no_better_one,
        alternatives,
    ];
    let wrong = checks.iter().find_map(|check| check(&case).err());
    case.wrong = wrong.map(|what| format!("{what}\n{}", case.describe()));
    case
}

/// The `cases_of` so many random networks, a few networks at a time.
async fn random_cases<F>(seeds: usize, cases_of: impl Fn(u64) -> F + Copy + Send + 'static) -> Vec<Case>
where
    F: Future<Output = Vec<Case>> + Send,
{
    let every = move |first| (first..=seeds).step_by(TASKS);
    let tasks: Vec<_> = (1..=TASKS)
        .map(|first| {
            tokio::spawn(async move {
                let mut cases = Vec::new();
                for seed in every(first) {
                    cases.extend(cases_of(seed as u64).await);
                }
                cases
            })
        })
        .collect();
    let mut out = Vec::new();
    for task in tasks {
        out.extend(task.await.unwrap());
    }
    out
}

/// A random network and, with `are_places`, some places in it.
fn network(seed: u64, are_places: bool) -> (Rng, Arc<Network>) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut net = Network::random(&mut rng);
    if are_places {
        net.join_stops(&mut rng);
    }
    (rng, Arc::new(net))
}

/// Plans `QUERIES` random requests on a random network, with `are_places` between
/// places.
async fn point_cases(seed: u64, are_places: bool) -> Vec<Case> {
    let (mut rng, net) = network(seed, are_places);
    let (_mocks, router) = serve(&net).await;
    let mut out = Vec::new();
    for query in 0..QUERIES {
        // Mostly to or from the island, where the direct walk is no help.
        let (mut from, mut to) = (rng.below(16), rng.below(16));
        match query % 5 {
            0 => {}
            1 | 2 => from = ISLAND[rng.below(2)],
            _ => to = ISLAND[rng.below(2)],
        }
        let at = DAY0 + net.start + rng.between(-600, 5400);
        let options = Options::random(&mut rng);
        // One end or both.
        let is_place = if are_places { [[true, true], [true, false], [false, true]][rng.below(3)] } else { [false; 2] };
        for (at, arrive_by) in [(at, false), (at + 1800, true)] {
            let end = |i: usize, node: usize| End { place: if is_place[i] { net.place(node) } else { vec![] }, ..node.into() };
            out.push(ask(&router, &net, seed, (end(0, from), end(1, to)), at, arrive_by, options).await);
        }
    }
    out
}

/// Fails with the number of wrong plans and the first ones in full.
fn report(cases: &[Case]) {
    let wrong: Vec<&String> = cases.iter().filter_map(|c| c.wrong.as_ref()).collect();
    assert!(
        wrong.is_empty(),
        "{} of {} plans are wrong. The first ones:\n\n{}",
        wrong.len(),
        cases.len(),
        wrong
            .iter()
            .take(3)
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

// ---------- properties ----------

#[tokio::test(flavor = "multi_thread")]
async fn random_plans_hold_the_best_journeys() {
    let cases = random_cases(SEEDS, |seed| point_cases(seed, false)).await;
    report(&cases);

    // The random networks do ask the hard questions, in both directions.
    for arrive_by in [false, true] {
        let cases: Vec<&Case> = cases.iter().filter(|c| c.arrive_by == arrive_by).collect();
        let choices = cases.iter().filter(|c| c.expected.len() > 1).count();
        let expected = cases.iter().flat_map(|c| &c.expected);
        let many_rides = expected.filter(|b| b.rides > 2).count();
        let after_midnight = cases
            .iter()
            .filter(|c| c.at >= DAY0 + DAY && c.transit().next().is_some())
            .count();
        let both_graphs = |it: &&Itinerary| {
            let uses = |feed: &str| it.legs.iter().any(|l| l.feed_id.as_deref() == Some(feed));
            FEEDS.iter().all(|feed| uses(feed))
        };
        let itineraries = cases.iter().flat_map(|c| c.transit());
        let interchanges = itineraries.filter(both_graphs).count();
        let next_day = cases
            .iter()
            .filter(|c| (c.expected.iter()).any(|b| b.departure > c.departure() + WINDOW_S))
            .count();
        let hard = [choices, many_rides, after_midnight, interchanges, next_day];
        assert!(
            hard.iter()
                .zip([20, 20, 50, 200, 10])
                .all(|(n, least)| *n >= least),
            "arrive_by {arrive_by}: (choices, 3+ rides, after midnight, both graphs, \
             next day) = {hard:?}"
        );
    }
}

/// The same between places.
#[tokio::test(flavor = "multi_thread")]
async fn plans_between_places_hold_the_best_journeys() {
    let cases = random_cases(SEEDS / 2, |seed| point_cases(seed, true)).await;
    report(&cases);

    let count = |is: &dyn Fn(&Case) -> bool| cases.iter().filter(|c| is(c)).count();
    let is_far = |c: &Case, node: usize| c.net.walk_m[c.to.node][node] > ACCESS_M;
    let hard = [
        count(&|c| c.transit().any(|it| at_other_stop(&c.from, &it.legs[0].from))),
        count(&ends_at_other_stop),
        count(&|c| ends_at_other_stop(c) && c.to.place.iter().all(|&n| n == c.to.node || is_far(c, n))),
        count(&|c| !c.to.place.is_empty() && c.from.place == c.to.place),
    ];
    assert!(
        hard.iter().zip([50, 50, 20, 5]).all(|(n, least)| *n >= least),
        "(starts at the other stop, ends there, too far to walk to, within a place) = {hard:?}"
    );
}

/// Whether `at` is the stop of the place whose point the request does not have.
fn at_other_stop(end: &End, at: &Place) -> bool {
    end.place.iter().any(|&n| n != end.node && coord(n) == [at.lon, at.lat])
}

fn ends_at_other_stop(case: &Case) -> bool {
    case.transit().any(|it| at_other_stop(&case.to, &it.legs.last().unwrap().to))
}

/// The same with a bicycle on board of every ride, for which a journey to or from the
/// island has no whole way.
#[tokio::test(flavor = "multi_thread")]
async fn plans_with_a_bicycle_on_board_hold_the_best_journeys() {
    let cases = random_cases(SEEDS / 2, bicycle_cases).await;
    report(&cases);

    let node = |p: &Place| (0..NODES).find(|&n| coord(n) == [p.lon, p.lat]).unwrap();
    let is_ridden = |leg: &&Leg| leg.own_vehicle.is_some();
    for arrive_by in [false, true] {
        let cases = || cases.iter().filter(|c| c.arrive_by == arrive_by);
        let legs = || cases().flat_map(Case::transit).flat_map(|it| &it.legs);
        let between_rides = |leg: &&Leg| leg.from.stop_id.is_some() && leg.to.stop_id.is_some();
        // In the other direction the way takes another time.
        let is_oneway = |leg: &&Leg| {
            let [from, to] = [&leg.from, &leg.to].map(node);
            BICYCLE_S[0][from][to] != BICYCLE_S[0][to][from]
        };
        let hard = [
            legs().filter(is_ridden).filter(between_rides).count(),
            legs().filter(is_ridden).filter(between_rides).filter(is_oneway).count(),
            legs().filter(|leg| leg.mode == Mode::Walk && leg.distance_m > 0).count(),
            cases().filter(|c| c.from.place.len() + c.to.place.len() > 0 && !c.expected.is_empty()).count(),
        ];
        assert!(
            hard.iter().zip([30, 30, 300, 50]).all(|(n, least)| *n >= least),
            "arrive_by {arrive_by}: (rides to the next train, on a oneway, walks, places) = {hard:?}"
        );
    }
}

async fn bicycle_cases(seed: u64) -> Vec<Case> {
    let are_places = seed % 2 == 0;
    let (mut rng, net) = network(seed, are_places);
    let mut net = Arc::try_unwrap(net).ok().unwrap();
    for trip in &mut net.trips {
        trip.takes_bicycle = rng.below(3) > 0;
        let island = trip.nodes.iter_mut().filter(|n| trip.graph == 1 && ISLAND.contains(n));
        island.for_each(|n| *n += 2);
    }
    let net = Arc::new(net);
    let (_mocks, router) = serve(&net).await;
    let mut out = Vec::new();
    for query in 0..QUERIES {
        let island = ISLAND[rng.below(2)];
        let mut elsewhere = [rng.below(16), OTHER_ISLAND[rng.below(2)]][rng.below(2)];
        if are_places && query == 0 {
            // To the other stop of the same place, if there is one.
            let place = net.place(island).into_iter().find(|&n| n != island);
            elsewhere = place.unwrap_or(elsewhere);
        }
        let mut nodes = [island, elsewhere];
        nodes.rotate_left(query % 2);
        let at = DAY0 + net.start + rng.between(-600, 5400);
        let options = Options { with_bicycle: true, ..Options::random(&mut rng) };
        for (at, arrive_by) in [(at, false), (at + 1800, true)] {
            let place = |node| if are_places { net.place(node) } else { vec![] };
            let ends = nodes.map(|node| End { place: place(node), ..node.into() });
            out.push(ask(&router, &net, seed, ends.into(), at, arrive_by, options).await);
        }
    }
    out
}

/// The same from on board of random vehicles, to points and to places.
#[tokio::test(flavor = "multi_thread")]
async fn plans_from_on_board_hold_the_best_journeys() {
    let cases = random_cases(2 * SEEDS, |seed| on_board_cases(seed, seed > SEEDS as u64)).await;
    report(&cases);

    let count = |is: &dyn Fn(&Case) -> bool| cases.iter().filter(|c| is(c)).count();
    let of = |c: &Case, rides: usize| c.transit().any(|it| it.transfers as usize + 1 == rides);
    let late = |c: &Case| {
        let OnBoard { run, .. } = c.on_board.as_ref().unwrap();
        let mut trips = c.net.trips.iter().filter(|t| (t.graph, &t.id) == (run.graph, &run.id));
        trips.any(|t| t.arrivals.last().map(|t| DAY0 + t) != run.arrivals.last().copied())
    };
    let hard = [
        count(&|c| of(c, 1)),
        count(&|c| of(c, 3)),
        count(&|c| c.at >= DAY0 + DAY && of(c, 2)),
        count(&|c| late(c) && of(c, 2)),
        count(&|c| c.expected.len() > 1),
        count(&ends_at_other_stop),
    ];
    assert!(
        hard.iter().zip([400, 150, 150, 200, 30, 50]).all(|(n, least)| *n >= least),
        "(stay on board, 3 rides, after midnight, late, choices, other stop) = {hard:?}"
    );
}

/// With `is_to_place` the destination is a place.
async fn on_board_cases(seed: u64, is_to_place: bool) -> Vec<Case> {
    let (mut rng, net) = network(seed, is_to_place);
    let (_mocks, router) = serve(&net).await;
    let mut out = Vec::new();
    for _ in 0..QUERIES {
        let mut run = net.runs(0..=0, &DEFAULTS).swap_remove(rng.below(net.trips.len()));
        let next = 1 + rng.below(run.nodes.len() - 1);
        // The traveller has got on somewhere.
        if (0..next as u32).all(|i| run.no_pickup.contains(&i)) {
            continue;
        }
        // Between two stops, standing at the next one, or later than the vehicle
        // should have left it.
        let late_s = [0, 0, rng.between(0, 900)][rng.below(3)];
        let at = rng.between(run.departures[next - 1], run.departures[next]) + late_s;
        let delay_s = (at - run.departures[next]).max(0);
        let later = run.departures[next..].iter_mut().chain(&mut run.arrivals[next + 1..]);
        later.for_each(|time| *time += delay_s);
        run.arrivals[next] = run.arrivals[next].max(at);
        run.departures[next - 1] = at;
        let to = if rng.below(3) == 0 { ISLAND[rng.below(2)] } else { rng.below(16) };
        let from = (run.nodes[next - 1].into(), Some(OnBoard { run, next }));
        let options = Options::random(&mut rng);
        let to = End { place: if is_to_place { net.place(to) } else { vec![] }, ..to.into() };
        out.push(ask_from(&router, &net, seed, from, to, at, false, options).await);
    }
    out
}

/// Every expected option is in the response, and leaves as late as it can.
fn best_journeys(case: &Case) -> Result<(), String> {
    for best in &case.expected {
        let expected = (best.departure, best.arrival, best.rides - 1);
        if !case.keys().contains(&expected) && !case.is_too_hard(best) {
            let arrival = hms(best.arrival);
            return Err(format!("missing {arrival} with {} rides", best.rides));
        }
    }
    Ok(())
}

/// No journey that leaves as late or later than a returned one, with as few
/// rides, arrives earlier or can leave later. A journey slower than walking
/// is left out: it can lose to one that walks too far to be offered. So is one that
/// loses to a journey that is not worth its effort.
fn no_better_one(case: &Case) -> Result<(), String> {
    for (left, arrival, transfers) in case.keys() {
        if arrival >= case.walk_arrival(left) {
            continue;
        }
        let options = case.best_from(left);
        let best = options.iter().rfind(|b| b.rides <= transfers + 1).unwrap();
        if (best.arrival, best.departure) != (arrival, left) && !case.is_too_hard(best) {
            return Err(format!(
                "{} - {} is possible instead of {} - {}",
                hms(best.departure),
                hms(best.arrival),
                hms(left),
                hms(arrival)
            ));
        }
    }
    Ok(())
}

/// Next to an itinerary with no more changes, every other one saves time, and
/// enough of it for the changes and the effort it has more. None goes from a place to
/// itself.
fn worth_offering(case: &Case) -> Result<(), String> {
    for it in case.transit().filter(|_| case.on_board.is_none()) {
        let is_closed = |end: &End, stop: &Place| end.closed.iter().any(|&n| coord(n) == [stop.lon, stop.lat]);
        if is_closed(&case.from, &it.legs[0].to) || is_closed(&case.to, &it.legs.last().unwrap().from) {
            return Err("a ride from a place to itself".into());
        }
    }
    let itineraries: Vec<_> = case.transit().map(|it| (case.key(it), effort(it))).collect();
    for (i, (a, (a_walk_s, a_ride_s))) in itineraries.iter().enumerate() {
        for (j, (b, (b_walk_s, b_ride_s))) in itineraries.iter().enumerate() {
            let saved = (a.0 - b.0).max(0) + (b.1 - a.1).max(0);
            let longer = (a.1 - a.0) - (b.1 - b.0) - (a_ride_s - b_ride_s).max(0);
            let more = longer + a_walk_s - b_walk_s;
            if i != j
                && a.2 >= b.2
                && (saved == 0
                    || saved < (a.2 - b.2) as i64 * GAIN_PER_CHANGE_S
                    || more > EFFORT_PER_GAIN * saved)
            {
                return Err(format!(
                    "{} - {} with {} transfers is not worth it next to {} - {} with {}",
                    hms(a.0),
                    hms(a.1),
                    a.2,
                    hms(b.0),
                    hms(b.1),
                    b.2
                ));
            }
        }
    }
    Ok(())
}

/// The alternatives of a ride are other trips between the places of its two stops,
/// up to four, which say whether they miss what comes next. No trip after the ride
/// arrives before those listed after it. A tight change has little time to spare and
/// nothing to fall back on.
fn alternatives(case: &Case) -> Result<(), String> {
    let (net, options) = (&case.net, &case.options);
    let mut runs = case.runs(-1..=3);
    // Instead of a later ride the traveller can stay on board.
    let on_board = case.on_board.iter().map(|b| b.run.clone());
    runs.extend(on_board.map(|run| Run { no_pickup: vec![], ..run }));
    let node = |p: &Place| (0..NODES).find(|&n| coord(n) == [p.lon, p.lat]).unwrap();
    // The stops of the same place and feed that can be walked to, `stop` first.
    let place = |stop: usize| {
        let mut stops = net.place(stop);
        stops.retain(|&s| net.owner[s] == net.owner[stop] && net.walk_m[stop][s] <= TRANSFER_M);
        stops.sort_by_key(|&s| s != stop);
        stops
    };
    for it in case.transit() {
        let rides: Vec<&Leg> = it.legs.iter().filter(|l| l.trip_id.is_some()).collect();
        // The core holds the trips that are on their way in this time.
        let held = match case.arrive_by {
            true => it.departure.timestamp().max(case.at - DAY)..=case.at,
            false => case.at..=it.arrival.timestamp().min(case.at + DAY),
        };
        for (i, ride) in rides.iter().enumerate() {
            if i == 0 && case.on_board.is_some() {
                if ride.tight_change || !ride.alternatives.is_empty() {
                    return Err("another ride for the one under way".into());
                }
                continue;
            }
            let (from, to) = (node(&ride.from), node(&ride.to));
            let last = i.checked_sub(1).map(|before| rides[before]);
            let before_s = |stop| match last {
                Some(last) => Some(net.change_s(options, node(&last.to), stop)? - CHANGE_S),
                None => case.access_s(&case.from, stop, from),
            };
            let start = match last {
                Some(last) => last.arrival.timestamp() + CHANGE_S,
                None => if case.arrive_by { i64::MIN / 2 } else { case.at },
            };
            let ready = |stop| Some(start + before_s(stop)?);
            let next = rides.get(i + 1);
            let onward_s = |stop| match next {
                Some(next) => net.change_s(options, stop, node(&next.from)),
                None => case.access_s(&case.to, stop, to),
            };
            let due = match next {
                Some(next) => next.departure.timestamp(),
                None if case.arrive_by => case.at,
                None => i64::MAX,
            };
            // (is held, departure, arrival, time after the way onward, trip, stops) of
            // the rides. Nobody walks to the other stop for a vehicle that comes by.
            let (starts, ends) = (place(from), place(to));
            let mut trips = Vec::new();
            for run in &runs {
                let is_held = run.departures[0] <= *held.end()
                    && *run.arrivals.last().unwrap() >= *held.start();
                let known = trips.len();
                for &start in &starts {
                    if trips.len() > known {
                        break;
                    }
                    let Some(ready) = ready(start) else { continue };
                    for b in run.calls(start, &run.no_pickup).filter(|&b| ready <= run.departures[b]) {
                        trips.extend(ends.iter().filter_map(|&end| {
                            let arrival = run.arrivals[run.calls(end, &run.no_drop_off).find(|&a| a > b)?];
                            let there = arrival + onward_s(end)?;
                            Some((is_held, run.departures[b], arrival, there, run.id.as_str(), [start, end]))
                        }));
                    }
                }
            }
            let shown = (ride.departure.timestamp(), ride.arrival.timestamp());
            let mut after = i64::MAX;
            for a in &ride.alternatives {
                let (left, arrival) = (a.departure.timestamp(), a.arrival.timestamp());
                let ends = [node(&a.from), node(&a.to)];
                let listed = (left, arrival, a.trip_id.as_str(), ends);
                let Some(trip) = trips.iter().find(|t| (t.1, t.2, t.4, t.5) == listed) else {
                    return Err(format!("no such ride: {a:?} for {ride:?}"));
                };
                let is_wrong_walk = before_s(ends[0]) != Some(a.walk_before_s.into())
                    || next.is_none() && trip.3 - arrival != i64::from(a.walk_after_s);
                if a.keeps_connections != (trip.3 <= due) || is_wrong_walk {
                    return Err(format!("wrong alternative {a:?} of {ride:?}"));
                }
                if left > shown.0 {
                    after = after.min(trip.3);
                }
            }
            if ride.alternatives.len() > 4 {
                return Err(format!("too many alternatives of {ride:?}"));
            }
            if ride.tight_change {
                let spare_s = shown.0 - ready(from).unwrap() + CHANGE_S;
                let there = shown.1 + onward_s(to).unwrap();
                let next = trips.iter().filter(|t| t.1 > shown.0).map(|t| t.3).min();
                if i == 0 || spare_s >= 300 || next.is_some_and(|next| next <= there + 1800) {
                    return Err(format!("not a tight change to {ride:?}"));
                }
            }
            let known = trips.iter().filter(|t| t.0 && t.1 > shown.0);
            let best = known.map(|t| t.3).min();
            if best.is_some_and(|best| best < after) {
                return Err(format!(
                    "no departure after {ride:?} that is there at {best:?}"
                ));
            }
        }
    }
    Ok(())
}

/// A plan from node 3 to node 16 at 7:00 with these buses, each with its stops and the
/// seconds from then on. Those with the same first letter are of one line.
async fn plan_with(buses: &[(&str, &[(usize, i64)])]) -> Case {
    let start = 7 * 3600;
    let trip = |&(id, calls): &(&str, &[(usize, i64)])| {
        let times: Vec<i64> = calls.iter().map(|(_, t)| start + t).collect();
        Trip {
            graph: 0,
            route: id[..1].into(),
            mode: Mode::Bus,
            pattern: id[..1].into(),
            id: id.into(),
            takes_bicycle: false,
            nodes: calls.iter().map(|&(n, _)| n).collect(),
            no_pickup: vec![],
            no_drop_off: vec![],
            arrivals: times.clone(),
            departures: times,
        }
    };
    let net = Arc::new(Network {
        owner: vec![0; NODES],
        names: (0..NODES).collect(),
        trips: buses.iter().map(trip).collect(),
        start,
        walk_m: street_distances(),
    });
    let (_mocks, router) = serve(&net).await;
    ask(&router, &net, 0, (3, 16), DAY0 + start, false, DEFAULTS).await
}

/// The bus goes from node 1 to node 0 by a detour: who gets off and walks the
/// block catches the next bus there, who rides on misses it by 10 s.
#[tokio::test]
async fn walking_can_beat_riding_on() {
    let case = plan_with(&[
        ("A1", &[(3, 300), (1, 600), (0, 710)]),
        ("B1", &[(0, 760), (16, 960)]),
        ("B2", &[(0, 1360), (16, 1560)]),
    ])
    .await;
    assert_eq!(case.expected.len(), 1);
    report(&[case]);
}

/// Line A arrives first and has the most to walk. Next to the direct D it is not worth its
/// effort, but B and C, which arrive after it, are.
#[tokio::test]
async fn what_a_dropped_journey_hides_is_found() {
    let case = plan_with(&[
        ("A1", &[(2, 690), (17, 1290)]),
        ("B1", &[(3, 605), (12, 900)]),
        ("C1", &[(12, 1000), (16, 1345)]),
        ("D1", &[(3, 900), (16, 1500)]),
    ])
    .await;
    let start = case.at;
    assert_eq!(case.keys(), [(start + 605, start + 1345, 1), (start + 900, start + 1500, 0)]);
    report(&[case]);
}

/// A and B arrive first, after a long wait. They are not worth it next to C, and the
/// search goes on after them, not after C.
#[tokio::test]
async fn no_departure_is_skipped_after_a_dropped_journey() {
    let case = plan_with(&[
        ("A1", &[(3, 300), (12, 600)]),
        ("B1", &[(12, 2400), (16, 2520)]),
        ("C1", &[(3, 1800), (16, 3000)]),
        ("E1", &[(3, 1200), (1, 1500)]),
        ("H1", &[(1, 2400), (16, 2640)]),
    ])
    .await;
    let start = case.at;
    assert_eq!(case.keys(), [(start + 1200, start + 2640, 1), (start + 1800, start + 3000, 0)]);
    report(&[case]);
}

/// A late vehicle is not where its timetable says: who gets off and walks a block
/// must not find it there as another one, five minutes earlier.
#[tokio::test]
async fn a_late_vehicle_cannot_be_overtaken_by_itself() {
    let start = 7 * 3600;
    let times: Vec<i64> = [0, 300, 1200, 1300].iter().map(|t| start + t).collect();
    let net = Arc::new(Network {
        owner: vec![0; NODES],
        names: (0..NODES).collect(),
        trips: vec![Trip {
            graph: 0,
            route: "A".into(),
            mode: Mode::Bus,
            pattern: "A".into(),
            id: "A1".into(),
            takes_bicycle: false,
            nodes: vec![3, 1, 0, 16],
            no_pickup: vec![],
            no_drop_off: vec![],
            arrivals: times.clone(),
            departures: times,
        }],
        start,
        walk_m: street_distances(),
    });
    let (_mocks, router) = serve(&net).await;
    let mut run = net.runs(0..=0, &DEFAULTS).remove(0);
    let at = run.arrivals[1] + 300;
    for i in 1..4 {
        run.arrivals[i] += 300;
        run.departures[i] += 300;
    }
    run.departures[0] = at;
    let from = (3.into(), Some(OnBoard { run, next: 1 }));
    let case = ask_from(&router, &net, 0, from, 16.into(), at, false, DEFAULTS).await;
    assert_eq!(case.expected.len(), 1);
    report(&[case]);
}

fn feasible(case: &Case) -> Result<(), String> {
    if case.plan.itineraries.len() > MAX_ITINERARIES {
        return Err("too many itineraries".into());
    }
    let order = |it: &Itinerary| match case.arrive_by {
        true => (-it.departure.timestamp(), it.transfers),
        false => (it.arrival.timestamp(), it.transfers),
    };
    if !case.plan.itineraries.is_sorted_by_key(order) {
        return Err("not sorted".into());
    }
    let mut itineraries = case.plan.itineraries.iter();
    itineraries.try_for_each(|it| can_be_travelled(case, it))
}

/// Follows an itinerary leg by leg through the timetable and the streets.
fn can_be_travelled(case: &Case, it: &Itinerary) -> Result<(), String> {
    let net = &case.net;
    let check = |ok: bool, what: &str| if ok { Ok(()) } else { Err(what.to_string()) };
    let node = |p: &Place| (0..NODES).find(|&n| coord(n) == [p.lon, p.lat]);
    let walks = |l: &Leg| l.trip_id.is_none();
    let (first, last) = (&it.legs[0], it.legs.last().unwrap());
    // At a stop of the place without a way to it, or at the point.
    let is_end = |end: &End, at: &Place, stop: &Place| match node(stop) {
        Some(stop) if !is_walk(it) && end.place.contains(&stop) => node(at) == Some(stop),
        _ => node(at) == Some(end.node),
    };
    check(is_end(&case.from, &first.from, &first.to), "starts elsewhere")?;
    check(is_end(&case.to, &last.to, &last.from), "ends elsewhere")?;
    check(
        it.departure == first.departure,
        "departure is not the first leg's",
    )?;
    check(it.arrival == last.arrival, "arrival is not the last leg's")?;
    check(
        case.key(it).0 >= case.departure(),
        "leaves too early (arrives too late)",
    )?;
    let rides = it.legs.iter().filter(|l| !walks(l)).count();
    check(
        it.transfers as usize == rides.saturating_sub(1),
        "wrong transfers",
    )?;
    check(rides <= case.options.max_transfers + 1, "too many rides")?;
    for pair in it.legs.windows(2) {
        let wait = (pair[1].departure - pair[0].arrival).num_seconds();
        check(pair[0].to == pair[1].from, "legs do not touch")?;
        check(wait >= 0, "time goes back between legs")?;
        check(!(walks(&pair[0]) && walks(&pair[1])), "two walks in a row")?;
    }
    let (mut alighted, mut walked) = (None, 0);
    for leg in &it.legs {
        if walks(leg) {
            walked = i64::from(leg.duration_s);
            continue;
        }
        let change = alighted.map(|t: i64| leg.departure.timestamp() - t - walked);
        check(change.is_none_or(|s| s >= CHANGE_S), "change under 60 s")?;
        (alighted, walked) = (Some(leg.arrival.timestamp()), 0);
    }
    for (i, leg) in it.legs.iter().enumerate() {
        let (left, arrival) = (leg.departure.timestamp(), leg.arrival.timestamp());
        let (Some(from), Some(to)) = (node(&leg.from), node(&leg.to)) else {
            return Err("a leg is not between known places".into());
        };
        if let Some(own) = &leg.own_vehicle {
            check(case.options.with_bicycle && leg.mode == Mode::Bicycle, "whose vehicle?")?;
            let is_last = i == it.legs.len() - 1;
            let around_s = [(i > 0) as u32, !is_last as u32].map(|s| s * PLATFORM_S as u32);
            check([own.take_s, own.leave_s] == around_s, "no time to get to a platform or off it")?;
            let ride_s = BICYCLE_S[is_last as usize][from][to].unwrap_or(i64::MAX);
            let around_s = i64::from(around_s[0] + around_s[1]);
            check(arrival - left - around_s == ride_s, "a wrong time on the bicycle")?;
            continue;
        }
        if walks(leg) {
            let distance = net.walk_m[from][to];
            check(
                arrival - left >= case.options.walk_s(distance),
                "walk faster than possible",
            )?;
            let limit = match (it.legs.len(), i) {
                (1, _) => f64::INFINITY,
                (n, i) if i == 0 || i == n - 1 => ACCESS_M,
                _ if net.owner[from] == net.owner[to] => TRANSFER_M,
                _ => CROSS_TRANSFER_M,
            };
            check(distance <= limit, "walk over the limit")?;
            continue;
        }
        let calls: Vec<Option<usize>> = std::iter::once(from)
            .map(Some)
            .chain(
                leg.intermediate_stops
                    .iter()
                    .map(|s| (0..NODES).find(|&n| coord(n) == [s.lon, s.lat])),
            )
            .chain([Some(to)])
            .collect();
        let mut runs = case.runs(-1..=2);
        if let Some(OnBoard { run, next }) = case.on_board.as_ref().filter(|_| i == 0) {
            let is_run = leg.trip_id.as_ref() == Some(&run.id);
            check(is_run && leg.from_index == Some(*next as u32 - 1), "starts on another vehicle")?;
            runs = vec![Run { no_pickup: vec![], ..run.clone() }];
        }
        let served = runs.iter().any(|trip| {
            leg.trip_id.as_ref() == Some(&trip.id)
                && leg.feed_id.as_deref() == Some(FEEDS[trip.graph])
                && (0..trip.nodes.len().saturating_sub(calls.len() - 1)).any(|board| {
                    let alight = board + calls.len() - 1;
                    !trip.no_pickup.contains(&(board as u32))
                        && !trip.no_drop_off.contains(&(alight as u32))
                        && trip.departures[board] == left
                        && trip.arrivals[alight] == arrival
                        && trip.nodes[board..=alight]
                            .iter()
                            .copied()
                            .map(Some)
                            .eq(calls.iter().copied())
                })
        });
        check(served, "no trip serves a ride")?;
    }
    Ok(())
}

/// The only bus to the island takes a minute and comes after the timetable
/// that a plan starts with; line A is on its way when the search for a later
/// departure starts.
#[tokio::test]
async fn a_short_ride_after_a_long_wait() {
    let case = plan_with(&[
        ("A1", &[(0, 5300), (3, 6200), (13, 7500)]),
        ("B1", &[(12, 5000), (3, 6000), (16, 6060)]),
    ])
    .await;
    assert!(case.plan.warnings.is_empty(), "{:?}", case.plan.warnings);
    report(&[case]);
}
