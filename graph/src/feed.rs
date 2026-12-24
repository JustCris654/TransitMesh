//! The in-memory feed: GTFS or NeTEx tables loaded once and RAPTOR patterns built
//! from them.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::Instant,
};

use chrono_tz::Tz;
use tm_contract::{
    graph::{FeedCounts, FeedInfo, Licence, Route, Stop},
    Bbox, BicycleRule, BicycleState, Mode,
};

use crate::{
    bicycles::Rules,
    calendar::{Calendar, WeeklyRule},
    gtfs::{
        load_error, non_empty, parse_color, parse_date, parse_f64, parse_time, read_csv, LoadError,
        Source,
    },
    netex,
    query::rows_departing_by,
};

/// Seconds in a service day; the date ± 1 shift of the contract.
pub const DAY: i32 = 86_400;
/// Shifts under which two trips of one pattern may be compared: trips of
/// the previous, same and next service date all appear in one response.
const DAY_SHIFTS: [i32; 3] = [-DAY, 0, DAY];
/// A stop time earlier than the one before it is moved forward by at most
/// this many seconds; a trip that needs more has no believable times.
const MAX_TIME_REPAIR_S: i32 = 300;

/// Operator configuration that the feed itself does not carry.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedMeta {
    pub feed_id: String,
    pub name: String,
    pub licence: Licence,
    pub bicycles: Rules,
}

impl FeedMeta {
    /// Built-in metadata for the feeds of `scripts/fetch-data.sh`, chosen by
    /// `feed_id`; any other id gets the ACTV defaults with that id (the MVP
    /// behaviour). The CLI can override name and licence.
    pub fn preset(feed_id: impl Into<String>) -> FeedMeta {
        let feed_id = feed_id.into();
        match feed_id.as_str() {
            "mom-treviso" => FeedMeta {
                feed_id,
                name: "MOM Mobilità di Marca (Treviso buses)".into(),
                licence: Licence {
                    name: "CC BY 4.0".into(),
                    url: "https://creativecommons.org/licenses/by/4.0/".into(),
                    attribution: "Dati trasporto pubblico: MOM Mobilità di Marca S.p.A. (CC BY 4.0)"
                        .into(),
                },
                bicycles: Rules::default(),
            },
            "trenitalia-veneto" => FeedMeta {
                feed_id,
                name: "Trenitalia (rail, clipped to the nord-est extract)".into(),
                licence: Licence {
                    name: "CC BY 4.0".into(),
                    url: "https://creativecommons.org/licenses/by/4.0/".into(),
                    attribution: "Dati ferroviari: Trenitalia S.p.A. / CCISS MMTIS, GTFS by deryclem/trenitalia-gtfs (CC BY 4.0)"
                        .into(),
                },
                bicycles: Rules::default(),
            },
            _ => FeedMeta::actv(feed_id),
        }
    }

    /// Built-in defaults for the ACTV bus + tram feed.
    pub fn actv(feed_id: impl Into<String>) -> FeedMeta {
        FeedMeta {
            feed_id: feed_id.into(),
            name: "ACTV automobilistico (bus + tram)".into(),
            licence: Licence {
                name: "IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)".into(),
                url:
                    "https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf"
                        .into(),
                attribution: "Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia".into(),
            },
            bicycles: Rules::default(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StopRec {
    pub stop: Stop,
    pub is_boarding: bool,
    /// Only when it is not that of the feed.
    pub timezone: Option<Tz>,
}

#[derive(Debug, Clone)]
pub struct TripRec {
    pub trip_id: String,
    pub route: u32,
    pub service: u32,
    pub headsign: Option<String>,
    pub short_name: Option<String>,
    pub direction_id: Option<u8>,
    pub shape: Option<u32>,
    pub pattern: u32,
    /// Row of this trip in its pattern's time tables.
    pub row: u32,
    /// Position of `trip_id` in the sorted list of all trip ids; used as the
    /// contract's `trip_id` tie-breaker without string comparisons.
    pub id_rank: u32,
    /// `shape_dist_traveled` per stop, only when every stop has one.
    pub stop_dists: Option<Box<[f32]>>,
    /// GTFS `stop_sequence` of the first stop.
    pub first_sequence: u32,
    /// `stop_sequence` per stop, only when they do not count up by one.
    pub stop_sequences: Option<Box<[u32]>>,
    /// Whether [`PatternRec::copies`] has any for this trip.
    pub has_copies: bool,
    /// By the rule of its route, else by the feed.
    pub bicycles: BicycleState,
}

impl TripRec {
    /// Position of the stop with this GTFS `stop_sequence`; may be past the
    /// last stop.
    pub fn position_of(&self, stop_sequence: u32) -> Option<usize> {
        match &self.stop_sequences {
            Some(list) => list.binary_search(&stop_sequence).ok(),
            None => Some(stop_sequence.checked_sub(self.first_sequence)? as usize),
        }
    }

    /// GTFS `stop_sequence` of the stop at `position`.
    pub fn sequence_at(&self, position: usize) -> u32 {
        match &self.stop_sequences {
            Some(list) => list[position],
            None => self.first_sequence + position as u32,
        }
    }
}

/// A RAPTOR route. Times are stored row-major: `trips.len()` rows of
/// `stops.len()` values each, on the trip's own service-day clock.
#[derive(Debug, Clone)]
pub struct PatternRec {
    pub pattern_id: String,
    pub route: u32,
    pub direction_id: Option<u8>,
    pub stops: Vec<u32>,
    /// Positions where the trips cannot be boarded (`pickup_type` 1), ascending.
    pub no_pickup: Vec<u32>,
    /// Positions where the trips cannot be left (`drop_off_type` 1), ascending.
    pub no_drop_off: Vec<u32>,
    /// Sorted by first departure, then `trip_id`.
    pub trips: Vec<u32>,
    pub arrivals: Vec<i32>,
    pub departures: Vec<i32>,
    /// `max_last_arrival[r]` = max over rows `0..=r` of the last arrival; lets
    /// a window query skip the rows that end before it with a binary search.
    pub max_last_arrival: Vec<i32>,
}

/// Whether a trip can be boarded at stop `position`: not where it ends. Where it
/// stands at a stop for several positions in a row, only at the last one possible.
pub(crate) fn can_board(stops: &[u32], no_pickup: &[u32], position: usize) -> bool {
    let next = (position..stops.len()).find(|&i| stops[i] != stops[position]);
    let is_possible = |&i: &usize| !no_pickup.contains(&(i as u32));
    next.is_some_and(|next| (position..next).rfind(is_possible) == Some(position))
}

impl PatternRec {
    pub fn can_board(&self, position: usize) -> bool {
        can_board(&self.stops, &self.no_pickup, position)
    }

    pub fn arrivals(&self, row: usize) -> &[i32] {
        let n = self.stops.len();
        &self.arrivals[row * n..(row + 1) * n]
    }

    pub fn departures(&self, row: usize) -> &[i32] {
        let n = self.stops.len();
        &self.departures[row * n..(row + 1) * n]
    }

    pub fn first_departure(&self, row: usize) -> i32 {
        self.departures[row * self.stops.len()]
    }

    pub fn last_arrival(&self, row: usize) -> i32 {
        self.arrivals[(row + 1) * self.stops.len() - 1]
    }

    /// The other rows with the times of `row` at every stop, maybe on the clock of a
    /// service date next to its own, and how many days later they are: 28:36 is also
    /// 04:36 of the next day.
    pub fn copies(&self, row: usize) -> impl Iterator<Item = (usize, i32)> + '_ {
        DAY_SHIFTS.into_iter().flat_map(move |shift| {
            let start = self.first_departure(row) + shift;
            let first = rows_departing_by(self, 0, i64::from(start) - 1);
            let is_same = move |own: &[i32], other: &[i32]| {
                own.iter().zip(other).all(|(own, other)| own + shift == *other)
            };
            (first..self.trips.len())
                .take_while(move |&other| self.first_departure(other) == start)
                .filter(move |&other| {
                    other != row
                        && is_same(self.departures(row), self.departures(other))
                        && is_same(self.arrivals(row), self.arrivals(other))
                })
                .map(move |other| (other, shift / DAY))
        })
    }
}

/// Shapes are most of a loaded feed, so their numbers are kept small.
#[derive(Debug, Clone)]
pub struct Shape {
    /// `[lon, lat]` in 1e-7 degrees (1 cm).
    points: Box<[[i32; 2]]>,
    /// `shape_dist_traveled` per point, only when every point has one and
    /// they never decrease.
    pub dists: Option<Box<[f32]>>,
}

const UNITS_PER_DEGREE: f64 = 1e7;

fn to_units(degrees: [f64; 2]) -> [i32; 2] {
    degrees.map(|v| (v * UNITS_PER_DEGREE).round() as i32)
}

impl Shape {
    /// `points` are `[lon, lat]` in degrees.
    pub(crate) fn new(points: &[[f64; 2]], dists: Vec<f32>) -> Shape {
        Shape {
            points: points.iter().copied().map(to_units).collect(),
            dists: Some(dists.into()),
        }
    }

    /// `[lon, lat]` in degrees, in shape order.
    pub fn points(&self) -> Vec<[f64; 2]> {
        let degrees = |p: &[i32; 2]| p.map(|v| f64::from(v) / UNITS_PER_DEGREE);
        self.points.iter().map(degrees).collect()
    }
}

/// Counters for rows and trips the loader had to skip or repair.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadStats {
    pub load_ms: u64,
    /// Distinct `(route_id, stop sequence, restrictions)` groups before the
    /// overtaking split.
    pub stop_sequences: u32,
    pub skipped_rows: BTreeMap<String, u32>,
    pub dropped_trips: u32,
    pub repaired_times: u32,
}

impl LoadStats {
    pub(crate) fn skip(&mut self, reason: &str) {
        *self.skipped_rows.entry(reason.to_string()).or_default() += 1;
    }
}

pub struct Feed {
    pub info: FeedInfo,
    pub stops: Vec<StopRec>,
    pub stop_by_id: HashMap<String, u32>,
    /// Boarding stops, sorted by `stop_id`.
    pub boarding_stops: Vec<u32>,
    /// Sorted by `route_id`.
    pub routes: Vec<Route>,
    /// What the operator says of each route, `unknown` without a note where it says nothing.
    pub bicycle_rules: Vec<BicycleRule>,
    /// As in `Agency`.
    agency_names: HashMap<String, String>,
    pub services: Vec<String>,
    pub calendar: Calendar,
    pub trips_per_service: Vec<u32>,
    /// Sorted by `trip_id`.
    pub trips: Vec<TripRec>,
    /// Trips of each route, by start time, then `trip_id`.
    pub route_trips: Vec<Vec<u32>>,
    pub trip_by_id: HashMap<String, u32>,
    pub patterns: Vec<PatternRec>,
    pub pattern_by_id: HashMap<String, u32>,
    /// Patterns serving each stop, ascending, each once.
    pub stop_patterns: Vec<Vec<u32>>,
    /// Those that can also be boarded there: not only at their last stop or
    /// where pickup is forbidden.
    pub boarding_patterns: Vec<Vec<u32>>,
    /// Those that can be left there: not only at their first stop or where
    /// drop-off is forbidden.
    pub alighting_patterns: Vec<Vec<u32>>,
    pub shapes: Vec<Shape>,
    pub stats: LoadStats,
}

impl Feed {
    pub fn load(path: &Path, meta: FeedMeta) -> Result<Feed, LoadError> {
        let started = Instant::now();
        let (tables, shapes, feed_version) = match netex::Dataset::open(path)? {
            Some(dataset) => dataset.read()?,
            None => read_gtfs(path)?,
        };
        let mut feed = build_feed(tables, shapes, meta, feed_version)?;
        feed.stats.load_ms = started.elapsed().as_millis() as u64;
        Ok(feed)
    }

    pub fn stop_id(&self, stop: u32) -> &str {
        &self.stops[stop as usize].stop.stop_id
    }

    pub fn tz(&self) -> Tz {
        self.info.timezone.parse().unwrap_or(Tz::UTC)
    }

    /// The number of `trip` that passengers know: only of trains. On other
    /// vehicles, metro included, `trip_short_name` is a code of the operator.
    /// Trenord writes the line before it: `RE_80 - 25528`.
    pub fn train_number<'a>(&self, trip: &'a TripRec) -> Option<&'a str> {
        let route = &self.routes[trip.route as usize];
        let is_train = matches!(route.route_type, 2 | 100..=199);
        let name = trip.short_name.as_deref().filter(|_| is_train)?;
        Some(name.rsplit_once(" - ").map_or(name, |(_, number)| number))
    }

    /// Whether a ride takes a bicycle. One that real time added has no `trip`: only the
    /// rule of its route tells.
    pub fn bicycle_state(&self, route: u32, trip: Option<&TripRec>) -> BicycleState {
        trip.map_or(self.bicycle_rules[route as usize].state, |t| t.bicycles)
    }

    pub fn agency_name(&self, agency_id: &str) -> Option<&str> {
        agency_name(&self.agency_names, Some(agency_id)).map(String::as_str)
    }
}

/// An unknown or empty `agency_id` means the only agency of the feed.
fn agency_name<'a>(
    names: &'a HashMap<String, String>,
    agency_id: Option<&str>,
) -> Option<&'a String> {
    let only = names.values().next().filter(|_| names.len() == 1);
    agency_id.and_then(|id| names.get(id)).or(only)
}

pub(crate) struct Agency {
    pub name: String,
    /// `agency_id` -> `agency_name` for every row (`""` for a row without id).
    pub names: HashMap<String, String>,
    pub url: Option<String>,
    pub timezone: String,
    pub lang: Option<String>,
}

/// The first `feed_info.txt` row.
pub(crate) struct Publisher {
    pub name: String,
    pub url: Option<String>,
    pub lang: Option<String>,
    pub start_date: Option<chrono::NaiveDate>,
}

/// A `shapes.txt` row: sequence, `[lon, lat]` as in [`Shape`],
/// `shape_dist_traveled` (NaN: none).
type ShapePoint = (u32, [i32; 2], f32);

pub(crate) struct RawTrip {
    pub trip_id: String,
    pub route: u32,
    pub service: u32,
    /// The `stop_headsign` of the trip, empty when it changes along the way.
    pub stop_headsign: Option<String>,
    pub headsign: Option<String>,
    pub short_name: Option<String>,
    pub direction_id: Option<u8>,
    pub shape_id: Option<String>,
    pub bicycles: BicycleState,
    pub stop_times: Vec<RawStopTime>,
}

#[derive(Clone)]
pub(crate) struct RawStopTime {
    pub sequence: u32,
    pub stop: u32,
    pub arrival: Option<i32>,
    pub departure: Option<i32>,
    pub dist: Option<f32>,
    pub no_pickup: bool,
    pub no_drop_off: bool,
}

pub(crate) struct Tables {
    pub agency: Agency,
    pub publisher: Option<Publisher>,
    pub stops: Vec<StopRec>,
    pub stop_by_id: HashMap<String, u32>,
    pub routes: Vec<Route>,
    pub services: Vec<String>,
    pub calendar: Calendar,
    pub trips: Vec<RawTrip>,
    pub stats: LoadStats,
}

/// Resolved stop times of one trip.
struct TripTimes {
    first_sequence: u32,
    sequences: Option<Box<[u32]>>,
    stops: Vec<u32>,
    arrivals: Vec<i32>,
    departures: Vec<i32>,
    dists: Option<Box<[f32]>>,
    no_pickup: Vec<u32>,
    no_drop_off: Vec<u32>,
}

/// Tables, shapes by id and `feed_version` of a feed.
pub(crate) type FeedData = (Tables, BTreeMap<String, Shape>, String);

fn read_gtfs(path: &Path) -> Result<FeedData, LoadError> {
    let source = Source::open(path)?;
    let feed_version = source.version()?;
    std::thread::scope(|scope| {
        let shapes = scope.spawn(|| read_shapes(&source));
        let tables = read_tables(&source)?;
        let shapes = shapes
            .join()
            .unwrap_or_else(|_| Err(load_error("shape loader panicked")))?;
        Ok((tables, shapes, feed_version))
    })
}

fn read_tables(source: &Source) -> Result<Tables, LoadError> {
    let mut stats = LoadStats::default();
    let agency = read_agency(source)?;
    let publisher = read_feed_info(source)?;
    let (stops, stop_by_id) = read_stops(source, &agency.timezone)?;
    let mut routes = read_routes(source)?;
    for route in &mut routes {
        route.agency_name = agency_name(&agency.names, route.agency_id.as_deref()).cloned();
    }
    let route_by_id: HashMap<String, u32> = routes
        .iter()
        .enumerate()
        .map(|(i, r)| (r.route_id.clone(), i as u32))
        .collect();
    let (services, calendar) = read_calendar(source)?;
    let service_by_id: HashMap<&str, u32> = services
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i as u32))
        .collect();

    let mut trips = Vec::new();
    let mut trip_by_id: HashMap<String, u32> = HashMap::new();
    let has_trips = read_csv(
        source,
        "trips.txt",
        [
            ("route_id", true),
            ("service_id", true),
            ("trip_id", true),
            ("trip_headsign", false),
            ("trip_short_name", false),
            ("direction_id", false),
            ("shape_id", false),
            ("bikes_allowed", false),
        ],
        |_, [route_id, service_id, trip_id, headsign, short_name, direction_id, shape_id, bikes]| {
            let (Some(&route), Some(&service)) =
                (route_by_id.get(route_id), service_by_id.get(service_id))
            else {
                stats.skip("trips.txt: unknown route_id or service_id");
                return Ok(());
            };
            if trip_by_id.contains_key(trip_id) {
                stats.skip("trips.txt: duplicate trip_id");
                return Ok(());
            }
            trip_by_id.insert(trip_id.to_string(), trips.len() as u32);
            trips.push(RawTrip {
                trip_id: trip_id.to_string(),
                route,
                service,
                stop_headsign: None,
                headsign: non_empty(headsign),
                short_name: non_empty(short_name),
                direction_id: direction_id.parse().ok().filter(|d| *d <= 1),
                shape_id: non_empty(shape_id),
                bicycles: match bikes {
                    "1" => BicycleState::Allowed,
                    "2" => BicycleState::NotAllowed,
                    _ => BicycleState::Unknown,
                },
                stop_times: Vec::new(),
            });
            Ok(())
        },
    )?;
    if !has_trips {
        return Err(load_error("trips.txt is missing"));
    }

    let has_stop_times = read_csv(
        source,
        "stop_times.txt",
        [
            ("trip_id", true),
            ("arrival_time", false),
            ("departure_time", false),
            ("stop_id", true),
            ("stop_sequence", true),
            ("shape_dist_traveled", false),
            ("pickup_type", false),
            ("drop_off_type", false),
            ("stop_headsign", false),
        ],
        |_, [trip_id, arrival, departure, stop_id, sequence, dist, pickup, drop_off, headsign]| {
            let (Some(&trip), Some(&stop)) = (trip_by_id.get(trip_id), stop_by_id.get(stop_id))
            else {
                stats.skip("stop_times.txt: unknown trip_id or stop_id");
                return Ok(());
            };
            let (Ok(sequence), Ok(arrival), Ok(departure)) =
                (sequence.parse(), parse_time(arrival), parse_time(departure))
            else {
                stats.skip("stop_times.txt: invalid stop_sequence or time");
                return Ok(());
            };
            let trip = &mut trips[trip as usize];
            if trip.headsign.is_none() && !headsign.is_empty() {
                match &mut trip.stop_headsign {
                    None => trip.stop_headsign = Some(headsign.to_string()),
                    Some(seen) if seen != headsign => seen.clear(),
                    Some(_) => {}
                }
            }
            trip.stop_times.push(RawStopTime {
                sequence,
                stop,
                arrival,
                departure,
                dist: dist.parse().ok().filter(|d: &f32| d.is_finite()),
                no_pickup: pickup == "1",
                no_drop_off: drop_off == "1",
            });
            Ok(())
        },
    )?;
    if !has_stop_times {
        return Err(load_error("stop_times.txt is missing"));
    }

    Ok(Tables {
        agency,
        publisher,
        stops,
        stop_by_id,
        routes,
        services,
        calendar,
        trips,
        stats,
    })
}

fn read_agency(source: &Source) -> Result<Agency, LoadError> {
    let mut agency: Option<Agency> = None;
    let mut names = HashMap::new();
    let has_agency = read_csv(
        source,
        "agency.txt",
        [
            ("agency_id", false),
            ("agency_name", true),
            ("agency_url", false),
            ("agency_timezone", true),
            ("agency_lang", false),
        ],
        |_, [id, name, url, timezone, lang]| {
            names.insert(id.to_string(), name.to_string());
            if agency.is_none() {
                agency = Some(Agency {
                    name: name.to_string(),
                    names: HashMap::new(),
                    url: non_empty(url),
                    timezone: timezone.to_string(),
                    lang: non_empty(lang),
                });
            }
            Ok(())
        },
    )?;
    let mut agency = agency
        .filter(|_| has_agency)
        .filter(|a| !a.timezone.is_empty())
        .ok_or_else(|| load_error("agency.txt is missing or has no agency_timezone"))?;
    agency.names = names;
    Ok(agency)
}

fn read_feed_info(source: &Source) -> Result<Option<Publisher>, LoadError> {
    let mut info = None;
    read_csv(
        source,
        "feed_info.txt",
        [
            ("feed_publisher_name", false),
            ("feed_publisher_url", false),
            ("feed_lang", false),
            ("feed_start_date", false),
        ],
        |_, [name, url, lang, start_date]| {
            if info.is_none() && !name.is_empty() {
                info = Some(Publisher {
                    name: name.to_string(),
                    url: non_empty(url),
                    lang: non_empty(lang),
                    start_date: parse_date(start_date).ok(),
                });
            }
            Ok(())
        },
    )?;
    Ok(info)
}

fn read_stops(
    source: &Source,
    feed_timezone: &str,
) -> Result<(Vec<StopRec>, HashMap<String, u32>), LoadError> {
    let mut stops: Vec<StopRec> = Vec::new();
    let mut stop_by_id = HashMap::new();
    let has_stops = read_csv(
        source,
        "stops.txt",
        [
            ("stop_id", true),
            ("stop_name", false),
            ("stop_lat", false),
            ("stop_lon", false),
            ("stop_code", false),
            ("location_type", false),
            ("parent_station", false),
            ("stop_timezone", false),
        ],
        |_, [stop_id, name, lat, lon, code, location_type, parent, timezone]| {
            let is_boarding = matches!(location_type, "" | "0");
            // Generic nodes and boarding areas may lack coordinates; boarding stops may not.
            let (lat, lon) = match (parse_f64(lat, "stop_lat"), parse_f64(lon, "stop_lon")) {
                (Ok(lat), Ok(lon)) => (lat, lon),
                (Err(e), _) | (_, Err(e)) if is_boarding => return Err(e),
                _ => (f64::NAN, f64::NAN),
            };
            if stop_by_id.contains_key(stop_id) {
                return Err(load_error(format!("duplicate stop_id {stop_id:?}")));
            }
            stop_by_id.insert(stop_id.to_string(), stops.len() as u32);
            stops.push(StopRec {
                stop: Stop {
                    stop_id: stop_id.to_string(),
                    name: name.to_string(),
                    lat,
                    lon,
                    code: non_empty(code),
                    parent_station: non_empty(parent),
                },
                is_boarding,
                timezone: timezone.parse().ok(),
            });
            Ok(())
        },
    )?;
    if !has_stops {
        return Err(load_error("stops.txt is missing"));
    }
    let own: Vec<Option<Tz>> = stops.iter().map(|s| s.timezone).collect();
    for s in &mut stops {
        let station = s.stop.parent_station.as_ref().and_then(|id| stop_by_id.get(id));
        let timezone = s.timezone.or_else(|| own[*station? as usize]);
        s.timezone = timezone.filter(|tz| tz.name() != feed_timezone);
    }
    Ok((stops, stop_by_id))
}

fn read_routes(source: &Source) -> Result<Vec<Route>, LoadError> {
    let mut routes = Vec::new();
    let has_routes = read_csv(
        source,
        "routes.txt",
        [
            ("route_id", true),
            ("agency_id", false),
            ("route_short_name", false),
            ("route_long_name", false),
            ("route_type", true),
            ("route_color", false),
            ("route_text_color", false),
        ],
        |_, [route_id, agency_id, short_name, long_name, route_type, color, text_color]| {
            let route_type: i32 = route_type
                .parse()
                .map_err(|_| load_error(format!("invalid route_type {route_type:?}")))?;
            routes.push(Route {
                route_id: route_id.to_string(),
                agency_id: non_empty(agency_id),
                agency_name: None,
                short_name: non_empty(short_name),
                long_name: non_empty(long_name),
                route_type,
                mode: Mode::from_gtfs_route_type(route_type),
                color: parse_color(color),
                text_color: parse_color(text_color),
                bicycles: BicycleState::Unknown,
            });
            Ok(())
        },
    )?;
    if !has_routes {
        return Err(load_error("routes.txt is missing"));
    }
    routes.sort_by(|a, b| a.route_id.cmp(&b.route_id));
    if let Some(pair) = routes.windows(2).find(|w| w[0].route_id == w[1].route_id) {
        return Err(load_error(format!(
            "routes.txt: duplicate route_id {:?}",
            pair[0].route_id
        )));
    }
    Ok(routes)
}

fn read_calendar(source: &Source) -> Result<(Vec<String>, Calendar), LoadError> {
    let mut service_by_id: BTreeMap<String, ()> = BTreeMap::new();
    let mut weekly = Vec::new();
    let has_calendar = read_csv(
        source,
        "calendar.txt",
        [
            ("service_id", true),
            ("monday", true),
            ("tuesday", true),
            ("wednesday", true),
            ("thursday", true),
            ("friday", true),
            ("saturday", true),
            ("sunday", true),
            ("start_date", true),
            ("end_date", true),
        ],
        |_, [service_id, mon, tue, wed, thu, fri, sat, sun, start, end]| {
            let weekdays = [mon, tue, wed, thu, fri, sat, sun].map(|d| d == "1");
            let rule = WeeklyRule {
                weekdays,
                start: parse_date(start)?,
                end: parse_date(end)?,
            };
            service_by_id.insert(service_id.to_string(), ());
            weekly.push((service_id.to_string(), rule));
            Ok(())
        },
    )?;
    let mut exceptions = Vec::new();
    let has_dates = read_csv(
        source,
        "calendar_dates.txt",
        [
            ("service_id", true),
            ("date", true),
            ("exception_type", true),
        ],
        |_, [service_id, date, exception_type]| {
            let is_added = match exception_type {
                "1" => true,
                "2" => false,
                other => return Err(load_error(format!("invalid exception_type {other:?}"))),
            };
            service_by_id.insert(service_id.to_string(), ());
            exceptions.push((service_id.to_string(), parse_date(date)?, is_added));
            Ok(())
        },
    )?;
    if !has_calendar && !has_dates {
        return Err(load_error(
            "neither calendar.txt nor calendar_dates.txt exists",
        ));
    }
    let services: Vec<String> = service_by_id.into_keys().collect();
    let index = |id: &str| services.binary_search_by(|s| s.as_str().cmp(id)).unwrap() as u32;
    let mut calendar = Calendar::new(services.len());
    for (service_id, rule) in weekly {
        calendar.set_weekly(index(&service_id), rule);
    }
    for (service_id, date, is_added) in exceptions {
        calendar.add_exception(index(&service_id), date, is_added);
    }
    Ok((services, calendar))
}

fn read_shapes(source: &Source) -> Result<BTreeMap<String, Shape>, LoadError> {
    let mut points: HashMap<String, Vec<ShapePoint>> = HashMap::new();
    read_csv(
        source,
        "shapes.txt",
        [
            ("shape_id", true),
            ("shape_pt_lat", true),
            ("shape_pt_lon", true),
            ("shape_pt_sequence", true),
            ("shape_dist_traveled", false),
        ],
        |_, [shape_id, lat, lon, sequence, dist]| {
            let lat = parse_f64(lat, "shape_pt_lat")?;
            let lon = parse_f64(lon, "shape_pt_lon")?;
            let sequence = sequence
                .parse()
                .map_err(|_| load_error(format!("invalid shape_pt_sequence {sequence:?}")))?;
            let point = to_units([lon, lat]);
            let point = (sequence, point, dist.parse().unwrap_or(f32::NAN));
            if let Some(list) = points.get_mut(shape_id) {
                list.push(point);
            } else {
                points.insert(shape_id.to_string(), vec![point]);
            }
            Ok(())
        },
    )?;
    Ok(points
        .into_iter()
        .map(|(id, mut list)| {
            list.sort_by_key(|p| p.0);
            let has_dists = list.iter().all(|p| p.2.is_finite())
                && list.windows(2).all(|w| w[0].2 <= w[1].2);
            let shape = Shape {
                points: list.iter().map(|p| p.1).collect(),
                dists: has_dists.then(|| list.iter().map(|p| p.2).collect()),
            };
            (id, shape)
        })
        .collect())
}

/// Sorts a trip's stop times, fills missing times by interpolation and
/// repairs small steps back in time. `Err` when the trip is unusable.
fn resolve_trip_times(
    raw: &mut [RawStopTime],
    stats: &mut LoadStats,
) -> Result<TripTimes, &'static str> {
    if raw.len() < 2 {
        return Err("fewer than two stop times");
    }
    raw.sort_by_key(|st| st.sequence);
    if raw.windows(2).any(|w| w[0].sequence == w[1].sequence) {
        return Err("duplicate stop_sequence");
    }
    let mut arrivals: Vec<Option<i32>> = raw.iter().map(|st| st.arrival.or(st.departure)).collect();
    let mut departures: Vec<Option<i32>> =
        raw.iter().map(|st| st.departure.or(st.arrival)).collect();
    let last = raw.len() - 1;
    if departures[0].is_none() || arrivals[last].is_none() {
        return Err("first or last stop has no time");
    }
    let dists: Option<Box<[f32]>> = raw.iter().map(|st| st.dist).collect();
    let position = |i: usize| dists.as_ref().map_or(i as f64, |d| f64::from(d[i]));
    let mut previous = 0;
    for i in 1..=last {
        if departures[i].is_none() {
            continue;
        }
        if i > previous + 1 {
            let (t0, t1) = (departures[previous].unwrap_or(0), arrivals[i].unwrap_or(0));
            let (p0, p1) = (position(previous), position(i));
            for j in previous + 1..i {
                let share = if p1 > p0 {
                    (position(j) - p0) / (p1 - p0)
                } else {
                    (j - previous) as f64 / (i - previous) as f64
                };
                let time = t0 + ((t1 - t0) as f64 * share.clamp(0.0, 1.0)).round() as i32;
                arrivals[j] = Some(time);
                departures[j] = Some(time);
            }
        }
        previous = i;
    }
    let mut arrivals: Vec<i32> = arrivals.into_iter().map(|t| t.unwrap_or(0)).collect();
    let mut departures: Vec<i32> = departures.into_iter().map(|t| t.unwrap_or(0)).collect();
    let mut largest_repair = 0;
    for i in 0..=last {
        if i > 0 && arrivals[i] < departures[i - 1] {
            largest_repair = largest_repair.max(departures[i - 1] - arrivals[i]);
            arrivals[i] = departures[i - 1];
        }
        if departures[i] < arrivals[i] {
            largest_repair = largest_repair.max(arrivals[i] - departures[i]);
            departures[i] = arrivals[i];
        }
    }
    if largest_repair > MAX_TIME_REPAIR_S {
        return Err("times go back by more than 5 minutes");
    }
    if largest_repair > 0 {
        stats.repaired_times += 1;
    }
    // Nobody boards at the last stop or gets off at the first one: a
    // restriction there says nothing and must not split patterns.
    let positions = |range: std::ops::Range<usize>, is_restricted: fn(&RawStopTime) -> bool| {
        range
            .filter(|&i| is_restricted(&raw[i]))
            .map(|i| i as u32)
            .collect()
    };
    let counts_up = raw
        .windows(2)
        .all(|w| w[0].sequence.checked_add(1) == Some(w[1].sequence));
    Ok(TripTimes {
        first_sequence: raw[0].sequence,
        sequences: (!counts_up).then(|| raw.iter().map(|st| st.sequence).collect()),
        stops: raw.iter().map(|st| st.stop).collect(),
        arrivals,
        departures,
        dists,
        no_pickup: positions(0..last, |st| st.no_pickup),
        no_drop_off: positions(1..last + 1, |st| st.no_drop_off),
    })
}

/// `a` (shifted by `shift_a`) is not overtaken by `b` (shifted by
/// `shift_b`): every arrival and departure of `a` is at or before `b`'s.
fn precedes(a: &TripTimes, shift_a: i32, b: &TripTimes, shift_b: i32) -> bool {
    let shift = shift_b - shift_a;
    a.departures
        .iter()
        .zip(&b.departures)
        .chain(a.arrivals.iter().zip(&b.arrivals))
        .all(|(ta, tb)| *ta <= *tb + shift)
}

/// Splits trips with one stop sequence (sorted by first departure, then
/// `trip_id`) into the fewest greedy lanes in which no trip overtakes
/// another, also across the date ± 1 shift.
fn split_overtaking(group: &[u32], times: &[TripTimes], id_rank: &[u32]) -> Vec<Vec<u32>> {
    struct Lane {
        /// `(first departure + shift, id rank, shift, trip)`, sorted.
        keys: Vec<(i32, u32, i32, u32)>,
        trips: Vec<u32>,
    }
    let key_position = |lane: &Lane, trip: u32, shift: i32| {
        let key = (
            times[trip as usize].departures[0] + shift,
            id_rank[trip as usize],
        );
        lane.keys.partition_point(|k| (k.0, k.1) < key)
    };
    let fits = |lane: &Lane, trip: u32| {
        let t = &times[trip as usize];
        DAY_SHIFTS.iter().all(|&shift| {
            let pos = key_position(lane, trip, shift);
            let is_after_previous = pos == 0 || {
                let (_, _, s, other) = lane.keys[pos - 1];
                precedes(&times[other as usize], s, t, shift)
            };
            let is_before_next = pos == lane.keys.len() || {
                let (_, _, s, other) = lane.keys[pos];
                precedes(t, shift, &times[other as usize], s)
            };
            is_after_previous && is_before_next
        })
    };
    let mut lanes: Vec<Lane> = Vec::new();
    for &trip in group {
        let index = match lanes.iter().position(|lane| fits(lane, trip)) {
            Some(index) => index,
            None => {
                lanes.push(Lane {
                    keys: Vec::new(),
                    trips: Vec::new(),
                });
                lanes.len() - 1
            }
        };
        let lane = &mut lanes[index];
        for shift in DAY_SHIFTS {
            let pos = key_position(lane, trip, shift);
            let first_departure = times[trip as usize].departures[0] + shift;
            lane.keys
                .insert(pos, (first_departure, id_rank[trip as usize], shift, trip));
        }
        lane.trips.push(trip);
    }
    lanes.into_iter().map(|lane| lane.trips).collect()
}

fn build_feed(
    tables: Tables,
    shapes_by_id: BTreeMap<String, Shape>,
    meta: FeedMeta,
    feed_version: String,
) -> Result<Feed, LoadError> {
    let Tables {
        agency,
        publisher,
        stops,
        stop_by_id,
        mut routes,
        services,
        calendar,
        trips: mut raw_trips,
        mut stats,
    } = tables;

    let shape_index: HashMap<&str, u32> = shapes_by_id
        .keys()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as u32))
        .collect();

    // Resolve stop times; keep usable trips only.
    let mut kept: Vec<(RawTrip, TripTimes)> = Vec::with_capacity(raw_trips.len());
    for mut trip in raw_trips.drain(..) {
        match resolve_trip_times(&mut trip.stop_times, &mut stats) {
            Ok(times) => {
                trip.stop_times = Vec::new();
                let stop_headsign = trip.stop_headsign.take().filter(|h| !h.is_empty());
                let last_stop = || {
                    let &last = times.stops.last()?;
                    Some(stops[last as usize].stop.name.clone())
                };
                trip.headsign = trip.headsign.or(stop_headsign).or_else(last_stop);
                kept.push((trip, times));
            }
            Err(reason) => {
                stats.dropped_trips += 1;
                stats.skip(&format!("dropped trip ({reason})"));
            }
        }
    }
    kept.sort_by(|a, b| a.0.trip_id.cmp(&b.0.trip_id));
    let (trip_meta, times): (Vec<RawTrip>, Vec<TripTimes>) = kept.into_iter().unzip();
    let id_rank: Vec<u32> = (0..trip_meta.len() as u32).collect();

    // Group by (route, exact stop sequence, restrictions).
    let mut groups: HashMap<(u32, [&[u32]; 3]), Vec<u32>> = HashMap::new();
    for (i, (trip, t)) in trip_meta.iter().zip(&times).enumerate() {
        groups
            .entry((trip.route, [&t.stops, &t.no_pickup, &t.no_drop_off]))
            .or_default()
            .push(i as u32);
    }
    let mut groups: Vec<(u32, Vec<u32>)> = groups
        .into_iter()
        .map(|((route, _), mut members)| {
            members.sort_by_key(|&t| (times[t as usize].departures[0], id_rank[t as usize]));
            (route, members)
        })
        .collect();
    let direction_of = |members: &[u32]| {
        let first = trip_meta[members[0] as usize].direction_id;
        members
            .iter()
            .all(|&t| trip_meta[t as usize].direction_id == first)
            .then_some(first)
            .flatten()
    };
    groups.sort_by_key(|(route, members)| {
        let first = members[0] as usize;
        (
            *route,
            direction_of(members).map_or(2, u8::from),
            times[first].departures[0],
            id_rank[first],
        )
    });

    stats.stop_sequences = groups.len() as u32;
    let mut patterns: Vec<PatternRec> = Vec::new();
    let mut trip_slot = vec![(0u32, 0u32); trip_meta.len()];
    let mut per_route_count = vec![0u32; routes.len()];
    for (route, members) in &groups {
        let direction_id = direction_of(members);
        for lane in split_overtaking(members, &times, &id_rank) {
            let pattern = patterns.len() as u32;
            let number = &mut per_route_count[*route as usize];
            let pattern_id = format!("{}:{number}", routes[*route as usize].route_id);
            *number += 1;
            let mut arrivals = Vec::with_capacity(lane.len() * times[lane[0] as usize].stops.len());
            let mut departures = Vec::with_capacity(arrivals.capacity());
            let mut max_last_arrival = Vec::with_capacity(lane.len());
            for (row, &trip) in lane.iter().enumerate() {
                let t = &times[trip as usize];
                arrivals.extend_from_slice(&t.arrivals);
                departures.extend_from_slice(&t.departures);
                let last = *t.arrivals.last().unwrap_or(&0);
                let previous = max_last_arrival.last().copied().unwrap_or(i32::MIN);
                max_last_arrival.push(previous.max(last));
                trip_slot[trip as usize] = (pattern, row as u32);
            }
            patterns.push(PatternRec {
                pattern_id,
                route: *route,
                direction_id,
                stops: times[lane[0] as usize].stops.clone(),
                no_pickup: times[lane[0] as usize].no_pickup.clone(),
                no_drop_off: times[lane[0] as usize].no_drop_off.clone(),
                trips: lane,
                arrivals,
                departures,
                max_last_arrival,
            });
        }
    }

    let bicycle_rules: Vec<_> = routes.iter().map(|route| meta.bicycles.of(route)).collect();
    let mut trips_per_service = vec![0u32; services.len()];
    let trips: Vec<TripRec> = trip_meta
        .into_iter()
        .zip(times)
        .enumerate()
        .map(|(i, (trip, t))| {
            trips_per_service[trip.service as usize] += 1;
            let shape = trip
                .shape_id
                .as_deref()
                .and_then(|id| shape_index.get(id).copied());
            let (pattern, row) = trip_slot[i];
            let rule = bicycle_rules[trip.route as usize].as_ref();
            TripRec {
                trip_id: trip.trip_id,
                route: trip.route,
                service: trip.service,
                headsign: trip.headsign,
                short_name: trip.short_name,
                direction_id: trip.direction_id,
                shape,
                pattern,
                row,
                id_rank: id_rank[i],
                stop_dists: t.dists,
                first_sequence: t.first_sequence,
                stop_sequences: t.sequences,
                has_copies: patterns[pattern as usize].copies(row as usize).next().is_some(),
                bicycles: rule.map_or(trip.bicycles, |rule| rule.state),
            }
        })
        .collect();
    let mut route_trips: Vec<Vec<u32>> = vec![Vec::new(); routes.len()];
    for (i, trip) in trips.iter().enumerate() {
        route_trips[trip.route as usize].push(i as u32);
    }
    for ((route, rule), list) in routes.iter_mut().zip(&bicycle_rules).zip(&mut route_trips) {
        // The rule also for a route without trips: of a feed that takes no bicycle at all
        // such a route would say that nobody knows.
        let of_trips = || BicycleState::best(list.iter().map(|&t| trips[t as usize].bicycles));
        route.bicycles = rule.as_ref().map_or_else(of_trips, |rule| rule.state);
        list.sort_by_key(|&t| {
            let trip = &trips[t as usize];
            let start = patterns[trip.pattern as usize].first_departure(trip.row as usize);
            (start, trip.id_rank)
        });
    }
    let trip_by_id = trips
        .iter()
        .enumerate()
        .map(|(i, t)| (t.trip_id.clone(), i as u32))
        .collect();
    let pattern_by_id = patterns
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pattern_id.clone(), i as u32))
        .collect();

    let mut stop_patterns: Vec<Vec<u32>> = vec![Vec::new(); stops.len()];
    let mut boarding_patterns = stop_patterns.clone();
    let mut alighting_patterns = stop_patterns.clone();
    for (i, pattern) in patterns.iter().enumerate() {
        let add = |list: &mut Vec<u32>| {
            if list.last() != Some(&(i as u32)) {
                list.push(i as u32);
            }
        };
        for (position, &stop) in pattern.stops.iter().enumerate() {
            add(&mut stop_patterns[stop as usize]);
            if pattern.can_board(position) {
                add(&mut boarding_patterns[stop as usize]);
            }
            if position > 0 && !pattern.no_drop_off.contains(&(position as u32)) {
                add(&mut alighting_patterns[stop as usize]);
            }
        }
    }

    let served_bbox = stop_patterns
        .iter()
        .zip(&stops)
        .filter(|(list, stop)| !list.is_empty() && stop.stop.lat.is_finite())
        .fold(None, |bbox: Option<Bbox>, (_, s)| {
            let (lon, lat) = (s.stop.lon, s.stop.lat);
            Some(bbox.map_or([lon, lat, lon, lat], |b| {
                [b[0].min(lon), b[1].min(lat), b[2].max(lon), b[3].max(lat)]
            }))
        })
        .ok_or_else(|| load_error("no stop is served by any trip"))?;

    let start_date = publisher.as_ref().and_then(|p| p.start_date);
    let (valid_from, valid_to) = validity(&calendar, &trips_per_service, start_date)?;

    let mut boarding_stops: Vec<u32> = (0..stops.len() as u32)
        .filter(|&s| stops[s as usize].is_boarding)
        .collect();
    boarding_stops.sort_by(|a, b| {
        stops[*a as usize]
            .stop
            .stop_id
            .cmp(&stops[*b as usize].stop.stop_id)
    });

    let publisher = publisher.unwrap_or_else(|| Publisher {
        name: agency.name.clone(),
        url: None,
        lang: None,
        start_date: None,
    });
    let info = FeedInfo {
        feed_id: meta.feed_id,
        name: meta.name,
        publisher_name: publisher.name,
        publisher_url: publisher.url.or(agency.url),
        timezone: agency.timezone,
        lang: publisher.lang.or(agency.lang).map(|l| l.to_lowercase()),
        bbox: served_bbox,
        valid_from,
        valid_to,
        feed_version,
        licence: meta.licence,
        counts: FeedCounts {
            stops: boarding_stops.len() as u32,
            routes: routes.len() as u32,
            trips: trips.len() as u32,
            patterns: patterns.len() as u32,
        },
    };

    Ok(Feed {
        info,
        stops,
        stop_by_id,
        boarding_stops,
        routes,
        bicycle_rules: bicycle_rules.into_iter().map(Option::unwrap_or_default).collect(),
        agency_names: agency.names,
        services,
        calendar,
        trips_per_service,
        trips,
        route_trips,
        trip_by_id,
        patterns,
        pattern_by_id,
        stop_patterns,
        boarding_patterns,
        alighting_patterns,
        shapes: shapes_by_id.into_values().collect(),
        stats,
    })
}

/// First and last date on which a service with at least one trip runs. Dates
/// before `feed_start_date` do not count: feeds park unused services in 1970.
fn validity(
    calendar: &Calendar,
    trips_per_service: &[u32],
    feed_start_date: Option<chrono::NaiveDate>,
) -> Result<(chrono::NaiveDate, chrono::NaiveDate), LoadError> {
    let no_service = || load_error("no service with trips is active on any date");
    let (first, last) = calendar.date_span().ok_or_else(no_service)?;
    let is_active = |date| {
        calendar
            .active_services(date)
            .iter()
            .zip(trips_per_service)
            .any(|(is_active, &count)| *is_active && count > 0)
    };
    let valid_to = (0..)
        .map_while(|n| last.checked_sub_days(chrono::Days::new(n)))
        .take_while(|d| *d >= first)
        .find(|d| is_active(*d))
        .ok_or_else(no_service)?;
    let valid_from = feed_start_date
        .filter(|d| (first..=valid_to).contains(d))
        .unwrap_or(first)
        .iter_days()
        .take_while(|d| *d <= valid_to)
        .find(|d| is_active(*d))
        .ok_or_else(no_service)?;
    Ok((valid_from, valid_to))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trip(departures: &[i32]) -> TripTimes {
        TripTimes {
            first_sequence: 1,
            sequences: None,
            stops: (0..departures.len() as u32).collect(),
            arrivals: departures.to_vec(),
            departures: departures.to_vec(),
            dists: None,
            no_pickup: vec![],
            no_drop_off: vec![],
        }
    }

    #[test]
    fn splits_overtaking_trips_into_lanes() {
        let times = vec![
            trip(&[100, 200, 300]),
            trip(&[150, 220, 260]), // overtakes trip 0 at the last stop
            trip(&[400, 500, 600]),
        ];
        let lanes = split_overtaking(&[0, 1, 2], &times, &[0, 1, 2]);
        assert_eq!(lanes, vec![vec![0, 2], vec![1]]);
    }

    #[test]
    fn splits_trips_that_overtake_across_midnight() {
        // The 24:00 slow trip of the previous service date is overtaken by the 00:05 fast one.
        let times = vec![trip(&[300, 600, 900]), trip(&[86_400, 87_600, 88_800])];
        let lanes = split_overtaking(&[0, 1], &times, &[0, 1]);
        assert_eq!(lanes, vec![vec![0], vec![1]]);
    }

    #[test]
    fn interpolates_missing_times() {
        let mut raw: Vec<RawStopTime> = [(3, None), (1, Some(100)), (2, None), (4, Some(400))]
            .into_iter()
            .map(|(sequence, time)| RawStopTime {
                sequence,
                stop: sequence,
                arrival: time,
                departure: time,
                dist: None,
                no_pickup: false,
                no_drop_off: false,
            })
            .collect();
        let mut stats = LoadStats::default();
        let times = resolve_trip_times(&mut raw, &mut stats).unwrap();
        assert_eq!(times.stops, [1, 2, 3, 4]);
        assert_eq!(times.departures, [100, 200, 300, 400]);
    }
}
