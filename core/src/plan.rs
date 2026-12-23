//! Pure building blocks of `POST /plan`: departure parsing, request
//! validation and itinerary assembly (`docs/contracts.md` 3.3).

use std::collections::HashSet;

use chrono::{
    DateTime, Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc,
};
use chrono_tz::Tz;
use tm_contract::graph::{FeedInfo, Route, Stop};
use tm_contract::plan::{Itinerary, Leg, LegRoute, Place, StopCall};
use tm_contract::{ErrorCode, Geometry, LatLon, Mode, ServiceTime};

use crate::error::ApiError;
use crate::geo::line_length_m;
use crate::raptor::{Journey, PatternStore, StoredPattern};
use crate::walk::{walk_duration_s, WalkPath};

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
/// validity of at least one feed (graphs out of their validity are left out
/// of the plan with a warning).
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

pub fn origin_place(p: LatLon) -> Place {
    Place {
        name: "Origin".into(),
        lat: p.lat,
        lon: p.lon,
        stop_id: None,
        feed_id: None,
    }
}

pub fn destination_place(p: LatLon) -> Place {
    Place {
        name: "Destination".into(),
        lat: p.lat,
        lon: p.lon,
        stop_id: None,
        feed_id: None,
    }
}

pub fn stop_place(stop: &Stop, feed_id: &str) -> Place {
    Place {
        name: stop.name.clone(),
        lat: stop.lat,
        lon: stop.lon,
        stop_id: Some(stop.stop_id.clone()),
        feed_id: Some(feed_id.to_string()),
    }
}

/// The graph's service-day clock of one reference date: seconds since
/// "noon minus 12 h" local time (`docs/contracts.md` 1, graph times).
#[derive(Debug, Clone, Copy)]
pub struct ServiceClock {
    pub date: NaiveDate,
    base: DateTime<Tz>,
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
            base: noon - Duration::hours(12),
        }
    }

    /// The clock of `at`'s local date, and `at` on it.
    pub fn of(at: &DateTime<Tz>) -> (ServiceClock, ServiceTime) {
        let clock = ServiceClock::new(at.date_naive(), at.timezone());
        (clock, clock.service_time(at))
    }

    pub fn service_time(&self, at: &DateTime<Tz>) -> ServiceTime {
        (*at - self.base).num_seconds() as ServiceTime
    }

    pub fn at(&self, t: ServiceTime) -> DateTime<FixedOffset> {
        (self.base + Duration::seconds(t.into())).fixed_offset()
    }
}

/// A walk leg departing at `departure`, timed at `walk_speed_mps`.
pub fn walk_leg(
    from: Place,
    to: Place,
    path: WalkPath,
    departure: DateTime<FixedOffset>,
    walk_speed_mps: f64,
) -> Leg {
    let duration_s = walk_duration_s(path.distance_m, walk_speed_mps);
    timed_walk_leg(from, to, path, departure, duration_s)
}

/// A walk leg with a given duration (the one the transit search used, so
/// the legs stay contiguous).
pub fn timed_walk_leg(
    from: Place,
    to: Place,
    path: WalkPath,
    departure: DateTime<FixedOffset>,
    duration_s: u32,
) -> Leg {
    Leg {
        mode: Mode::Walk,
        feed_id: None,
        from,
        to,
        departure,
        arrival: departure + Duration::seconds(duration_s.into()),
        duration_s,
        distance_m: path.distance_m.round() as u32,
        route: None,
        trip_id: None,
        headsign: None,
        intermediate_stops: Vec::new(),
        geometry: Geometry::LineString {
            coordinates: path.geometry,
        },
    }
}

/// A transit leg of graph `feed_id` riding `trip` of `pattern` from stop
/// position `board` to `alight`. `stops` resolves every position of the
/// pattern (`None`: unknown stop, left out of `intermediate_stops`).
#[allow(clippy::too_many_arguments)]
pub fn transit_leg(
    feed_id: &str,
    clock: &ServiceClock,
    route: Option<Route>,
    pattern: StoredPattern,
    trip: usize,
    stops: &[Option<&Stop>],
    board: usize,
    alight: usize,
    geometry: Option<Geometry>,
) -> Option<Leg> {
    let (from, to) = (stops.get(board).copied()??, stops.get(alight).copied()??);
    let departure = clock.at(pattern.departure(trip, board));
    let arrival = clock.at(pattern.arrival(trip, alight));
    let intermediate_stops = (board + 1..alight)
        .filter_map(|i| {
            let stop = stops[i]?;
            Some(StopCall {
                stop_id: stop.stop_id.clone(),
                name: stop.name.clone(),
                lat: stop.lat,
                lon: stop.lon,
                arrival: clock.at(pattern.arrival(trip, i)),
                departure: clock.at(pattern.departure(trip, i)),
            })
        })
        .collect();
    let geometry = geometry.unwrap_or_else(|| Geometry::LineString {
        coordinates: stops[board..=alight]
            .iter()
            .flatten()
            .map(|s| [s.lon, s.lat])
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
        route: Some(LegRoute {
            route_id: pattern.route_id().to_string(),
            agency_name: route.as_ref().and_then(|r| r.agency_name.clone()),
            short_name: route.as_ref().and_then(|r| r.short_name.clone()),
            long_name: route.as_ref().and_then(|r| r.long_name.clone()),
            color: route.as_ref().and_then(|r| r.color.clone()),
            text_color: route.and_then(|r| r.text_color),
        }),
        trip_id: Some(pattern.trip_id(trip).to_string()),
        headsign: pattern.headsign(trip).map(str::to_string),
        intermediate_stops,
        geometry,
    })
}

/// The direct walk, for choosing itineraries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectWalk {
    pub distance_m: f64,
    pub arrival: ServiceTime,
}

/// What `/plan` returns, before assembly.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub journeys: Vec<Journey>,
    pub include_walk: bool,
}

/// Picks at most `cap` itineraries (`docs/contracts.md` 3.3): the Pareto
/// set of the search from the requested departure (fastest and fewest
/// transfers first when it does not fit), the direct walk when it is at
/// most `walk_always_m` long or arrives first, then later departures.
///
/// Transit journeys that walk at least as far as the direct walk are
/// dropped: walking all the way is never worse for them.
pub fn select_journeys(
    store: &PatternStore,
    pareto: &[Journey],
    later: &[Journey],
    walk: Option<DirectWalk>,
    walk_always_m: f64,
    cap: usize,
) -> Selection {
    let useful = |j: &&Journey| walk.is_none_or(|w| j.walk_distance_m() < w.distance_m);
    let mut first: Vec<&Journey> = pareto.iter().filter(useful).collect();
    first.sort_by_key(|j| (j.arrival, j.rides()));
    let mut ordered: Vec<&Journey> = Vec::new();
    if let Some(&fastest) = first.first() {
        ordered.push(fastest);
    }
    if let Some(&fewest) = first.iter().min_by_key(|j| (j.rides(), j.arrival)) {
        ordered.push(fewest);
    }
    ordered.extend(first.iter().copied());
    let earliest_transit = ordered.first().map(|j| j.arrival);
    ordered.extend(later.iter().filter(useful));

    let include_walk = walk.is_some_and(|w| {
        w.distance_m <= walk_always_m || earliest_transit.is_none_or(|t| w.arrival <= t)
    });
    let slots = cap.saturating_sub(include_walk as usize);
    let mut seen = HashSet::new();
    let journeys = ordered
        .into_iter()
        .filter(|j| seen.insert(j.key(store)))
        .take(slots)
        .cloned()
        .collect();
    Selection {
        journeys,
        include_walk,
    }
}

/// Derives the itinerary summary fields from its (non-empty, contiguous) legs.
pub fn itinerary(legs: Vec<Leg>) -> Option<Itinerary> {
    let (first, last) = (legs.first()?, legs.last()?);
    let (departure, arrival) = (first.departure, last.arrival);
    let transit_legs = legs.iter().filter(|l| l.mode != Mode::Walk).count() as u32;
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
        legs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(clock.at(t).to_rfc3339(), "2026-11-30T06:15:00+01:00");
        assert_eq!(clock.at(-1800).to_rfc3339(), "2026-11-29T23:30:00+01:00");
        assert_eq!(clock.at(88_200).to_rfc3339(), "2026-12-01T00:30:00+01:00");
        // Spring forward: noon - 12 h is 23:00 CET the evening before, so
        // service time 0 is not local midnight, but noon still is 12 h.
        let clock = ServiceClock::new("2027-03-28".parse().unwrap(), tz);
        assert_eq!(
            clock.at(12 * 3600).to_rfc3339(),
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
}
