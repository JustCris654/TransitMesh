//! Pure building blocks of `POST /plan`: departure parsing, request
//! validation and itinerary assembly (`docs/contracts.md` 3.3).

use chrono::{
    DateTime, Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc,
};
use chrono_tz::Tz;
use tm_contract::graph::{FeedInfo, Route, Stop, TripSegment};
use tm_contract::plan::{Itinerary, Leg, LegRoute, OwnVehicle, Place, StopCall};
use tm_contract::realtime::RealtimeState;
use tm_contract::{ErrorCode, Geometry, LatLon, Mode, ServiceTime};

use crate::error::ApiError;
use crate::geo::line_length_m;
use crate::raptor::{Journey, StoredPattern};
use crate::walk::WalkPath;

const LOCAL_FORMATS: &[&str] = &["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"];

/// Resolves the request `departure` in the feed timezone: RFC 3339 with an
/// offset, a local wall-clock time without one, or `now` when absent.
/// Sub-second precision is dropped.
pub fn resolve_departure(
    raw: Option<&str>,
    tz: Tz,
    now: DateTime<Utc>,
) -> Result<DateTime<Tz>, ApiError> {
    let resolved = match raw {
        None => now.with_timezone(&tz),
        Some(raw) => parse_departure(raw.trim(), tz).ok_or_else(|| {
            ApiError::invalid_request(format!(
                "departure must be RFC 3339 or a local time like 2026-11-30T06:15:00, got {raw:?}"
            ))
        })?,
    };
    Ok(resolved.with_nanosecond(0).unwrap_or(resolved))
}

fn parse_departure(raw: &str, tz: Tz) -> Option<DateTime<Tz>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Some(dt.with_timezone(&tz));
    }
    let naive = LOCAL_FORMATS
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(raw, f).ok())?;
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt),
        LocalResult::Ambiguous(earliest, _) => Some(earliest),
        // Inside a spring-forward gap: the wall clock skips an hour.
        LocalResult::None => tz
            .from_local_datetime(&(naive + Duration::hours(1)))
            .earliest(),
    }
}

/// 422 `date_out_of_range` unless the local departure date is in the
/// validity of at least one of `feeds`: all of them before a search, those at one
/// end of the journey when nothing was found.
pub fn check_feed_date<'a>(
    departure: &DateTime<Tz>,
    feeds: impl IntoIterator<Item = &'a FeedInfo>,
) -> Result<(), ApiError> {
    let date = departure.date_naive();
    let feeds: Vec<&FeedInfo> = feeds.into_iter().collect();
    if feeds
        .iter()
        .any(|f| (f.valid_from..=f.valid_to).contains(&date))
    {
        return Ok(());
    }
    let ranges = feeds
        .iter()
        .map(|f| format!("{}..{}", f.valid_from, f.valid_to))
        .collect::<Vec<_>>()
        .join(", ");
    Err(ApiError::new(
        ErrorCode::DateOutOfRange,
        format!("departure date {date} is outside the timetable validity {ranges}"),
    ))
}

/// 400 unless `p` is a finite WGS84 coordinate.
pub fn check_point(p: LatLon, which: &str) -> Result<[f64; 2], ApiError> {
    let is_valid = p.lat.is_finite()
        && p.lon.is_finite()
        && (-90.0..=90.0).contains(&p.lat)
        && (-180.0..=180.0).contains(&p.lon);
    if !is_valid {
        return Err(ApiError::invalid_request(format!(
            "{which} must have lat in -90..90 and lon in -180..180"
        )));
    }
    Ok([p.lon, p.lat])
}

/// 400 unless the vehicle can be used as it asks for.
pub fn check_own_vehicle(own: &OwnVehicle) -> Result<(), ApiError> {
    own.check().map_err(ApiError::invalid_request)?;
    own.parked_at.map(|p| check_point(p, "own_vehicle.parked_at")).transpose()?;
    Ok(())
}

pub fn origin_place(p: LatLon) -> Place {
    Place {
        name: "Origin".into(),
        lat: p.lat,
        lon: p.lon,
        stop_id: None,
        feed_id: None,
        station_id: None,
        parking: None,
    }
}

pub fn destination_place(p: LatLon) -> Place {
    Place {
        name: "Destination".into(),
        lat: p.lat,
        lon: p.lon,
        stop_id: None,
        feed_id: None,
        station_id: None,
        parking: None,
    }
}

pub fn stop_place(stop: &Stop, feed_id: &str) -> Place {
    Place {
        name: stop.name.clone(),
        lat: stop.lat,
        lon: stop.lon,
        stop_id: Some(stop.stop_id.clone()),
        feed_id: Some(feed_id.to_string()),
        station_id: None,
        parking: None,
    }
}

/// The graph's service-day clock of one reference date: seconds since
/// "noon minus 12 h" local time (`docs/contracts.md` 1, graph times).
#[derive(Debug, Clone, Copy)]
pub struct ServiceClock {
    pub date: NaiveDate,
    base: DateTime<Utc>,
}

impl ServiceClock {
    /// Seconds to add to times on `other`'s clock to put them on this one
    /// (0 when both clocks are of the same date and timezone).
    pub fn offset_of(&self, other: &ServiceClock) -> ServiceTime {
        (other.base - self.base).num_seconds() as ServiceTime
    }
}

impl ServiceClock {
    pub fn new(date: NaiveDate, tz: Tz) -> ServiceClock {
        let noon = date.and_hms_opt(12, 0, 0).expect("noon exists");
        let noon = tz
            .from_local_datetime(&noon)
            .earliest()
            .unwrap_or_else(|| tz.from_utc_datetime(&noon));
        ServiceClock {
            date,
            base: noon.to_utc() - Duration::hours(12),
        }
    }

    /// The clock of `at`'s local date, and `at` on it.
    pub fn of(at: &DateTime<Tz>) -> (ServiceClock, ServiceTime) {
        let clock = ServiceClock::new(at.date_naive(), at.timezone());
        (clock, clock.service_time(at))
    }

    pub fn service_time(&self, at: &DateTime<Tz>) -> ServiceTime {
        (at.to_utc() - self.base).num_seconds() as ServiceTime
    }

    /// `t` with the offset in `zone`: the place where it happens, whose timezone
    /// is not always that of the clock.
    pub fn at(&self, t: ServiceTime, zone: Tz) -> DateTime<FixedOffset> {
        (self.base + Duration::seconds(t.into())).with_timezone(&zone).fixed_offset()
    }
}

/// A leg over the streets, on foot or on a shared vehicle.
pub fn street_leg(
    mode: Mode,
    from: Place,
    to: Place,
    path: WalkPath,
    departure: DateTime<FixedOffset>,
    arrival: DateTime<FixedOffset>,
) -> Leg {
    Leg {
        mode,
        feed_id: None,
        from,
        to,
        departure,
        arrival,
        duration_s: (arrival - departure).num_seconds() as u32,
        distance_m: path.distance_m.round() as u32,
        route: None,
        trip_id: None,
        service_date: None,
        headsign: None,
        trip_short_name: None,
        from_index: None,
        to_index: None,
        intermediate_stops: Vec::new(),
        geometry: Geometry::LineString {
            coordinates: path.geometry,
        },
        geometry_follows_line: false,
        realtime_state: RealtimeState::Scheduled,
        scheduled_departure: None,
        scheduled_arrival: None,
        alerts: Vec::new(),
        rental: None,
        own_vehicle: None,
        bicycles: false,
        alternatives: Vec::new(),
        tight_change: false,
        steps: Vec::new(),
    }
}

/// A transit leg of graph `feed_id` riding `trip` of `pattern` from stop
/// position `board` to `alight`. `stops` resolves every position of the
/// pattern, with the timezone of the place (`None`: unknown stop, left out of
/// `intermediate_stops`). `segment` is what the graph, whose clock is in `tz`,
/// says about the ride.
#[allow(clippy::too_many_arguments)]
pub fn transit_leg(
    feed_id: &str,
    clock: &ServiceClock,
    route: Option<Route>,
    pattern: StoredPattern,
    trip: usize,
    stops: &[Option<(&Stop, Tz)>],
    board: usize,
    alight: usize,
    segment: Option<TripSegment>,
    tz: Tz,
) -> Option<Leg> {
    let (from, from_zone) = stops.get(board).copied()??;
    let (to, to_zone) = stops.get(alight).copied()??;
    let departure = clock.at(pattern.departure(trip, board), from_zone);
    let arrival = clock.at(pattern.arrival(trip, alight), to_zone);
    let states = segment.as_ref().map_or(&[][..], |s| &s.stop_states);
    let intermediate_stops = (board + 1..alight)
        .filter_map(|i| {
            let (stop, zone) = stops[i]?;
            Some(StopCall {
                stop_id: stop.stop_id.clone(),
                name: stop.name.clone(),
                lat: stop.lat,
                lon: stop.lon,
                arrival: clock.at(pattern.arrival(trip, i), zone),
                departure: clock.at(pattern.departure(trip, i), zone),
                realtime_state: states.get(i - board).copied().unwrap_or_default(),
            })
        })
        .collect();
    let service_date = pattern.service_date(trip);
    let own_clock = service_date.map(|d| ServiceClock::new(d, tz));
    let (realtime_state, [scheduled_departure, scheduled_arrival]) =
        realtime_of(segment.as_ref(), own_clock, [from_zone, to_zone]);
    let geometry_follows_line = segment.as_ref().is_some_and(|s| s.from_shape);
    let bicycles = segment.as_ref().is_some_and(|s| s.bicycles);
    let (geometry, alerts) = segment.map(|s| (s.geometry, s.alerts)).unzip();
    let geometry = geometry.unwrap_or_else(|| Geometry::LineString {
        coordinates: stops[board..=alight]
            .iter()
            .flatten()
            .map(|(s, _)| [s.lon, s.lat])
            .collect(),
    });
    let Geometry::LineString { coordinates } = &geometry;
    Some(Leg {
        mode: route.as_ref().map_or(Mode::Bus, |r| r.mode),
        feed_id: Some(feed_id.to_string()),
        from: stop_place(from, feed_id),
        to: stop_place(to, feed_id),
        departure,
        arrival,
        duration_s: (arrival - departure).num_seconds().max(0) as u32,
        distance_m: line_length_m(coordinates).round() as u32,
        route: Some(leg_route(&pattern, route)),
        trip_id: Some(pattern.trip_id(trip).to_string()),
        service_date,
        headsign: pattern.headsign(trip).map(str::to_string),
        trip_short_name: pattern.trip_short_name(trip).map(str::to_string),
        from_index: Some(board as u32),
        to_index: Some(alight as u32),
        intermediate_stops,
        geometry,
        geometry_follows_line,
        realtime_state,
        scheduled_departure,
        scheduled_arrival,
        alerts: alerts.unwrap_or_default(),
        rental: None,
        own_vehicle: None,
        bicycles,
        alternatives: Vec::new(),
        tight_change: false,
        steps: Vec::new(),
    })
}

/// Whether the times of a ride are predicted, and its departure and arrival by the
/// timetable, from what the graph says of it. `clock` is that of its service date
/// in the graph, `zones` are those of its two stops.
pub fn realtime_of(
    segment: Option<&TripSegment>,
    clock: Option<ServiceClock>,
    zones: [Tz; 2],
) -> (RealtimeState, [Option<DateTime<FixedOffset>>; 2]) {
    let Some(segment) = segment else {
        return Default::default();
    };
    let at = |t: Option<ServiceTime>, zone| Some(clock.as_ref()?.at(t?, zone));
    let [departure, arrival] = [segment.scheduled_departure, segment.scheduled_arrival];
    (segment.realtime_state, [at(departure, zones[0]), at(arrival, zones[1])])
}

/// `route` is what the graph says of the route of `pattern`.
pub fn leg_route(pattern: &StoredPattern, route: Option<Route>) -> LegRoute {
    let (agency_name, short_name, long_name, color, text_color) = route.map_or_else(
        Default::default,
        |r| (r.agency_name, r.short_name, r.long_name, r.color, r.text_color),
    );
    LegRoute {
        route_id: pattern.route_id().to_string(),
        agency_name,
        short_name,
        long_name,
        color,
        text_color,
    }
}

/// The direct walk, for choosing itineraries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectWalk {
    pub distance_m: f64,
    pub duration_s: u32,
}

/// What `/plan` returns, before assembly.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Selection {
    pub journeys: Vec<Journey>,
    pub include_walk: bool,
}

/// Time that an option must save for every change of vehicle it has more than
/// another one: changes are a nuisance and a risk.
pub const MIN_GAIN_PER_CHANGE_S: ServiceTime = 120;

/// Most effort, in seconds, that an option may ask for more than another one for every
/// second that it saves.
const MAX_EFFORT_PER_GAIN: ServiceTime = 2;

/// What `journey` saves next to `other`, by a later departure and an earlier arrival.
fn time_saved(journey: &Journey, other: &Journey) -> ServiceTime {
    (journey.departure - other.departure).max(0) + (other.arrival - journey.arrival).max(0)
}

/// Whether `journey` is worth offering next to `others` and the direct walk
/// (`docs/contracts.md` 3.3). Next to an option with no more changes it has to
/// save time, and enough of it to pay for the changes it has more. A journey
/// that walks at least as far as the direct walk is never worth it.
pub fn is_worth_offering<'a>(
    journey: &Journey,
    others: impl IntoIterator<Item = &'a Journey>,
    walk: Option<DirectWalk>,
) -> bool {
    walk.is_none_or(|w| journey.walk_distance_m() < w.distance_m)
        && others.into_iter().all(|other| {
            let Some(changes) = journey.rides().checked_sub(other.rides()) else {
                return true;
            };
            let saved = time_saved(journey, other);
            saved > 0 && saved >= changes as ServiceTime * MIN_GAIN_PER_CHANGE_S
        })
}

/// What a journey asks of the traveller, in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Effort {
    pub duration_s: ServiceTime,
    /// In vehicles of public transport.
    pub ride_s: ServiceTime,
    pub walk_s: ServiceTime,
}

/// Whether the time that `journey` saves next to `other` is worth its effort. The effort is
/// the time that it takes more, with walking counted twice. A longer ride is none: a slow
/// train can be the cheaper one. Next to an option with more changes it is always worth it.
pub fn is_worth_its_effort(
    journey: &Journey,
    other: &Journey,
    effort: impl Fn(&Journey) -> Effort,
) -> bool {
    if other.rides() > journey.rides() {
        return true;
    }
    let [a, b] = [journey, other].map(effort);
    let longer_ride = (a.ride_s - b.ride_s).max(0);
    let more = a.duration_s - b.duration_s - longer_ride + a.walk_s - b.walk_s;
    more <= MAX_EFFORT_PER_GAIN * time_saved(journey, other)
}

/// Derives the itinerary summary fields from its (non-empty, contiguous) legs.
pub fn itinerary(legs: Vec<Leg>) -> Option<Itinerary> {
    let (first, last) = (legs.first()?, legs.last()?);
    let (departure, arrival) = (first.departure, last.arrival);
    let transit_legs = legs.iter().filter(|l| l.feed_id.is_some()).count() as u32;
    Some(Itinerary {
        departure,
        arrival,
        duration_s: (arrival - departure).num_seconds().max(0) as u32,
        transfers: transit_legs.saturating_sub(1),
        walk_distance_m: legs
            .iter()
            .filter(|l| l.mode == Mode::Walk)
            .map(|l| l.distance_m)
            .sum(),
        vehicle_use: None,
        legs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raptor::JourneyLeg;

    fn now() -> DateTime<Utc> {
        "2026-11-30T05:15:00.250Z".parse().unwrap()
    }

    fn rome(raw: Option<&str>) -> Result<String, ApiError> {
        resolve_departure(raw, chrono_tz::Europe::Rome, now())
            .map(|d| d.fixed_offset().to_rfc3339())
    }

    #[test]
    fn departure_forms() {
        assert_eq!(rome(None).unwrap(), "2026-11-30T06:15:00+01:00");
        assert_eq!(
            rome(Some("2026-11-30T06:15:00+01:00")).unwrap(),
            "2026-11-30T06:15:00+01:00"
        );
        assert_eq!(
            rome(Some("2026-11-30T05:15:00Z")).unwrap(),
            "2026-11-30T06:15:00+01:00"
        );
        assert_eq!(
            rome(Some("2026-11-30T06:15:00")).unwrap(),
            "2026-11-30T06:15:00+01:00"
        );
        assert_eq!(
            rome(Some("2026-07-01T06:15")).unwrap(),
            "2026-07-01T06:15:00+02:00"
        );
        // 2027-03-28 02:30 does not exist in Rome (clocks jump 02:00 -> 03:00).
        assert_eq!(
            rome(Some("2027-03-28T02:30:00")).unwrap(),
            "2027-03-28T03:30:00+02:00"
        );
        let err = rome(Some("tomorrow")).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidRequest);
    }

    #[test]
    fn service_clock_round_trips() {
        let tz = chrono_tz::Europe::Rome;
        let dep = resolve_departure(Some("2026-11-30T06:15:00"), tz, now()).unwrap();
        let (clock, t) = ServiceClock::of(&dep);
        assert_eq!(t, 6 * 3600 + 15 * 60);
        assert_eq!(clock.at(t, tz).to_rfc3339(), "2026-11-30T06:15:00+01:00");
        assert_eq!(clock.at(-1800, tz).to_rfc3339(), "2026-11-29T23:30:00+01:00");
        assert_eq!(clock.at(88_200, tz).to_rfc3339(), "2026-12-01T00:30:00+01:00");
        // Spring forward: noon - 12 h is 23:00 CET the evening before, so
        // service time 0 is not local midnight, but noon still is 12 h.
        let clock = ServiceClock::new("2027-03-28".parse().unwrap(), tz);
        assert_eq!(
            clock.at(12 * 3600, tz).to_rfc3339(),
            "2027-03-28T12:00:00+02:00"
        );
    }

    #[test]
    fn clock_offset_between_timezones() {
        let date = "2026-11-30".parse().unwrap();
        let rome = ServiceClock::new(date, chrono_tz::Europe::Rome);
        let london = ServiceClock::new(date, chrono_tz::Europe::London);
        assert_eq!(rome.offset_of(&rome), 0);
        // 08:00 London is 09:00 Rome.
        assert_eq!(rome.offset_of(&london), 3600);
    }

    #[test]
    fn rejects_bad_points() {
        assert!(check_point(
            LatLon {
                lat: 45.0,
                lon: 12.0
            },
            "from"
        )
        .is_ok());
        assert!(check_point(
            LatLon {
                lat: 91.0,
                lon: 12.0
            },
            "from"
        )
        .is_err());
        assert!(check_point(
            LatLon {
                lat: f64::NAN,
                lon: 12.0
            },
            "from"
        )
        .is_err());
    }

    /// A bus for one minute and 39 minutes on foot, next to the direct bus that leaves 43
    /// minutes later and arrives 20 minutes later.
    #[test]
    fn an_earlier_arrival_has_to_be_worth_its_effort() {
        let journey = |departure: ServiceTime, arrival: ServiceTime, rides| Journey {
            departure: departure * 60,
            arrival: arrival * 60,
            legs: vec![JourneyLeg::Ride { pattern: 0, trip: 0, board_pos: 0, alight_pos: 1 }; rides],
        };
        let is_worth_it = |a: &Journey, a_ride_min, b: &Journey, b_ride_min| {
            is_worth_its_effort(a, b, |j| {
                let duration_s = j.arrival - j.departure;
                let ride_s = 60 * if j == a { a_ride_min } else { b_ride_min };
                Effort { duration_s, ride_s, walk_s: duration_s - ride_s }
            })
        };
        let (short, direct) = (journey(575, 622, 1), journey(618, 642, 1));
        assert!(!is_worth_it(&short, 1, &direct, 10));
        assert!(is_worth_it(&direct, 10, &short, 1));
        // Nobody has to change for the easier way.
        assert!(is_worth_it(&short, 1, &journey(618, 642, 2), 10));
        // A slow train that leaves two hours before the fast one.
        assert!(is_worth_it(&journey(530, 770, 1), 230, &journey(650, 780, 1), 120));
    }
}
