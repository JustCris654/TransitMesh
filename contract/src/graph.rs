//! Graph service HTTP API (`graph/`), consumed only by the core.

use chrono::NaiveDate;
use rkyv::with::Map;
use rkyv::Archive;
use serde::{Deserialize, Serialize};

use crate::common::{
    Bbox, Geometry, Mode, PatternId, RouteId, ServiceId, ServiceTime,
    StopId, TripId,
};
use crate::realtime::{Alert, RealtimeState};
use crate::wire::DateAsDays;

/// Max `stop_ids` per `POST /v1/patterns-by-stops`.
pub const MAX_STOP_IDS_PER_REQUEST: usize = 10_000;
/// Max `segments` per `POST /v1/trip-segments`.
pub const MAX_SEGMENTS_PER_REQUEST: usize = 200;
/// Max days spanned by `GET /v1/calendar`.
pub const MAX_CALENDAR_DAYS: i64 = 31;
/// Max `to_time - from_time` in `POST /v1/patterns-by-stops` (36 h).
pub const MAX_WINDOW_SECONDS: ServiceTime = 36 * 3600;

/// `GET /v1/feed`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct FeedInfo {
    /// Short slug chosen by the graph operator, e.g. `"actv-aut"`.
    pub feed_id: String,
    pub name: String,
    pub publisher_name: String,
    pub publisher_url: Option<String>,
    /// IANA timezone of the feed (first agency), e.g. `"Europe/Rome"`.
    pub timezone: String,
    pub lang: Option<String>,
    /// Bbox of all stops served by at least one trip.
    pub bbox: Bbox,
    /// First and last date with any active service (inclusive).
    #[rkyv(with = DateAsDays)]
    pub valid_from: NaiveDate,
    #[rkyv(with = DateAsDays)]
    pub valid_to: NaiveDate,
    /// Changes whenever the loaded GTFS changes; pattern ids are only stable
    /// within one `feed_version`.
    pub feed_version: String,
    pub licence: Licence,
    pub counts: FeedCounts,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Licence {
    pub name: String,
    pub url: String,
    /// Text the frontend must show, e.g. `"Dati: ACTV S.p.A. / Comune di Venezia"`.
    pub attribution: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct FeedCounts {
    pub stops: u32,
    pub routes: u32,
    pub trips: u32,
    pub patterns: u32,
}

/// `GET /v1/stops?bbox=min_lon,min_lat,max_lon,max_lat` (bbox optional).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StopsQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct StopsResponse {
    pub stops: Vec<Stop>,
    /// For each of `stops`, the routes with at least one trip there, as
    /// ascending positions in `GET /v1/routes`. Older graphs may omit it.
    #[serde(default)]
    pub stop_routes: Vec<Vec<u32>>,
    /// Only the stops in another timezone than that of the feed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_timezones: Vec<StopsInTimezone>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct StopsInTimezone {
    /// IANA name.
    pub timezone: String,
    /// Ascending positions in `stops` of the same answer.
    pub stops: Vec<u32>,
}

/// A boarding location (GTFS `location_type` 0 or empty). Stations,
/// entrances and other location types are never returned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Stop {
    pub stop_id: StopId,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub code: Option<String>,
    pub parent_station: Option<StopId>,
}

/// `GET /v1/routes`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct RoutesResponse {
    pub routes: Vec<Route>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Route {
    pub route_id: RouteId,
    pub agency_id: Option<String>,
    /// `agency_name` of the route's agency (the feed's only agency when
    /// `agency_id` is empty). Added for multi-graph plans; older graphs
    /// may omit it.
    #[serde(default)]
    pub agency_name: Option<String>,
    pub short_name: Option<String>,
    pub long_name: Option<String>,
    /// Raw GTFS `route_type`.
    pub route_type: i32,
    /// `Mode::from_gtfs_route_type(route_type)`; never `walk`.
    pub mode: Mode,
    /// `"#RRGGBB"` (upper-case hex), `null` when the feed has none.
    pub color: Option<String>,
    pub text_color: Option<String>,
    /// Whether one of its trips takes a bicycle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bicycles: bool,
}

/// `GET /v1/calendar?from=YYYY-MM-DD&to=YYYY-MM-DD` (`to` optional, defaults to `from`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarQuery {
    pub from: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct CalendarResponse {
    pub days: Vec<ServiceDay>,
}

/// Service-day resolution of `calendar.txt` + `calendar_dates.txt` for one date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct ServiceDay {
    #[rkyv(with = DateAsDays)]
    pub date: NaiveDate,
    /// `valid_from <= date <= valid_to`.
    pub in_feed_range: bool,
    /// Active service ids, sorted.
    pub service_ids: Vec<ServiceId>,
    /// Number of trips whose service is active on this date.
    pub trip_count: u32,
}

/// `POST /v1/patterns-by-stops`: everything one RAPTOR round needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct PatternsByStopsRequest {
    pub stop_ids: Vec<StopId>,
    /// Reference service date; all times in the request and response are
    /// relative to it.
    #[rkyv(with = DateAsDays)]
    pub date: NaiveDate,
    /// Inclusive window `[from_time, to_time]` on the reference date.
    pub from_time: ServiceTime,
    pub to_time: ServiceTime,
    /// Patterns the caller already holds; they are left out of the response.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_pattern_ids: Vec<PatternId>,
    /// For a search back in time: the patterns that can be left at a stop
    /// instead of those that can be boarded there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alighting: bool,
    /// `realtime_version` of an earlier answer, to go on with the same
    /// real-time state. The graph keeps the last two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realtime_version: Option<u32>,
    /// Only the trips that take a bicycle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bicycles: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct PatternsByStopsResponse {
    #[rkyv(with = DateAsDays)]
    pub date: NaiveDate,
    pub feed_version: String,
    pub patterns: Vec<Pattern>,
    /// Every route referenced by `patterns`, each once.
    pub routes: Vec<Route>,
    /// Requested ids the graph does not know.
    pub unknown_stop_ids: Vec<StopId>,
    /// Names the real-time state of this answer; `null` when the graph has
    /// none and answers from the timetable.
    #[serde(default)]
    pub realtime_version: Option<u32>,
}

/// A RAPTOR route: trips sharing one exact stop sequence and the same
/// boarding and alighting restrictions, with no trip overtaking another
/// (departures are non-decreasing at every stop index).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Pattern {
    pub pattern_id: PatternId,
    pub route_id: RouteId,
    pub direction_id: Option<u8>,
    pub stop_ids: Vec<StopId>,
    /// Positions in `stop_ids` where no trip of the pattern can be boarded
    /// (GTFS `pickup_type` 1), ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_pickup: Vec<u32>,
    /// Positions where no trip can be left (GTFS `drop_off_type` 1), ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_drop_off: Vec<u32>,
    /// Sorted by `departures[0]`, then `trip_id`.
    pub trips: Vec<PatternTrip>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct PatternTrip {
    /// An id of the timetable, or of a trip that only the real-time data has.
    pub trip_id: TripId,
    /// The trip's own GTFS service date (may be the reference date ± 1).
    #[rkyv(with = DateAsDays)]
    pub service_date: NaiveDate,
    pub headsign: Option<String>,
    /// Number of the train; `None` for any other vehicle and for an added trip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trip_short_name: Option<String>,
    /// Best known times, relative to the reference date. Same length as the
    /// pattern's `stop_ids`.
    pub arrivals: Vec<ServiceTime>,
    pub departures: Vec<ServiceTime>,
}

/// `POST /v1/trip-segments`: geometry and real-time state for the transit legs
/// of final itineraries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripSegmentsRequest {
    pub segments: Vec<TripSegmentRef>,
    /// As in [`PatternsByStopsRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realtime_version: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripSegmentRef {
    pub trip_id: TripId,
    /// Service date of the run (`PatternTrip::service_date`). Without it the
    /// answer has no real-time state and no alerts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[rkyv(with = Map<DateAsDays>)]
    pub service_date: Option<NaiveDate>,
    /// 0-based indices into the trip's stop sequence (= its pattern's
    /// `stop_ids`), `from_index < to_index`.
    pub from_index: u32,
    pub to_index: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripSegmentsResponse {
    /// Same order and length as the request.
    pub segments: Vec<TripSegment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripSegment {
    pub trip_id: TripId,
    pub from_index: u32,
    pub to_index: u32,
    /// Stops from `from_index` to `to_index`, both inclusive.
    pub stop_ids: Vec<StopId>,
    /// Starts at the `from_index` stop and ends at the `to_index` stop.
    pub geometry: Geometry,
    /// `false` when the trip has no usable shape and `geometry` is straight
    /// lines between stops.
    pub from_shape: bool,
    #[serde(default)]
    pub realtime_state: RealtimeState,
    /// Times of the timetable on the clock of `service_date`, only when
    /// `realtime_state` is `updated`.
    #[serde(default)]
    pub scheduled_departure: Option<ServiceTime>,
    #[serde(default)]
    pub scheduled_arrival: Option<ServiceTime>,
    /// One per entry of `stop_ids`; `canceled` where the run does not stop.
    #[serde(default)]
    pub stop_states: Vec<RealtimeState>,
    /// In force during the ride: about the trip, its route, its agency, one of
    /// the two stops or the whole feed.
    #[serde(default)]
    pub alerts: Vec<Alert>,
    /// Whether the feed says that the trip takes a bicycle that is not folded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bicycles: bool,
}
