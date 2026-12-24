//! Graph service endpoints behind the public `MobilityService`: trips, the
//! timetable of one stop and the next departures of several
//! (`docs/contracts.md` 2.8 to 2.10, 2.14).

use chrono::NaiveDate;
use rkyv::Archive;
use serde::{Deserialize, Serialize};

use crate::common::{Geometry, RouteId, ServiceId, ServiceTime, StopId, TripId};
use crate::graph::{Route, Stop};
use crate::realtime::{Alert, RealtimeState};
use crate::wire::DateAsDays;

/// Max `limit` of `GET /v1/trips`.
pub const MAX_TRIPS_PER_REQUEST: u32 = 5000;
/// Max `stop_ids` of `POST /v1/departures`.
pub const MAX_STOPS_PER_DEPARTURES: usize = 200;

/// `GET /v1/trips?limit=..[&date=..][&route_id=..][&direction_id=..][&after=..]`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TripsQuery {
    /// 1 to [`MAX_TRIPS_PER_REQUEST`].
    pub limit: u32,
    /// Only the trips whose service is active on this date.
    pub date: Option<NaiveDate>,
    pub route_id: Option<RouteId>,
    pub direction_id: Option<u8>,
    /// Only the trips after this one, in the order of the response.
    pub after: Option<TripId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripsResponse {
    pub trips: Vec<Trip>,
}

/// A GTFS trip. Times are on its own service-day clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Trip {
    pub trip_id: TripId,
    pub route_id: RouteId,
    pub headsign: Option<String>,
    /// Number of the train, as [`StopDeparture::trip_short_name`].
    pub short_name: Option<String>,
    pub direction_id: Option<u8>,
    /// Empty for a trip that only the real-time data has.
    pub service_id: ServiceId,
    /// Departure from the first stop.
    pub start_time: ServiceTime,
    /// Arrival at the last stop.
    pub end_time: ServiceTime,
}

/// `GET /v1/trips/{trip_id}[?date=YYYY-MM-DD]`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TripDetailQuery {
    pub date: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripDetail {
    pub trip: Trip,
    pub route: Route,
    pub stop_times: Vec<TripStopTime>,
    /// From the first to the last stop.
    pub geometry: Geometry,
    /// State of the run on the requested date.
    #[serde(default)]
    pub realtime_state: RealtimeState,
    /// About the trip, its route, its agency or the whole feed: in force during
    /// the run on the requested date, or now without a date.
    #[serde(default)]
    pub alerts: Vec<Alert>,
    /// As in `graph::TripSegment`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bicycles: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripStopTime {
    pub stop: Stop,
    /// The stop of the timetable, when the trip calls at another platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_stop_id: Option<StopId>,
    /// Timetable, or the prediction for a trip that has none.
    pub arrival: ServiceTime,
    pub departure: ServiceTime,
    /// Best known times, when `realtime_state` is `updated` or `added`.
    pub realtime_arrival: Option<ServiceTime>,
    pub realtime_departure: Option<ServiceTime>,
    /// Of this stop on the requested date.
    #[serde(default)]
    pub realtime_state: RealtimeState,
}

/// `GET /v1/stops/{stop_id}?date=YYYY-MM-DD`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopDetailQuery {
    pub date: NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct StopDetail {
    pub stop: Stop,
    /// Routes with at least one trip at the stop, sorted by `route_id`.
    pub routes: Vec<Route>,
    /// Sorted by `departure`, then `trip_id`.
    pub departures: Vec<StopDeparture>,
    /// About the stop, its station, an agency of `routes` or the whole feed, in
    /// force at some moment of the requested date.
    #[serde(default)]
    pub alerts: Vec<Alert>,
}

/// A trip that takes passengers at the stop, or would without a cancellation.
/// Times are on the clock of its service date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct StopDeparture {
    pub trip_id: TripId,
    pub route_id: RouteId,
    pub headsign: Option<String>,
    /// Number of the train; `null` for any other vehicle and for an added trip.
    #[serde(default)]
    pub trip_short_name: Option<String>,
    /// Best known times; those of the timetable when canceled.
    pub arrival: ServiceTime,
    pub departure: ServiceTime,
    /// Timetable; `null` for an added trip.
    pub scheduled_arrival: Option<ServiceTime>,
    pub scheduled_departure: Option<ServiceTime>,
    #[serde(default)]
    pub realtime_state: RealtimeState,
}

/// `POST /v1/departures`: the next departures of several stops, whatever their
/// service date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct DeparturesRequest {
    /// 1 to [`MAX_STOPS_PER_DEPARTURES`].
    pub stop_ids: Vec<StopId>,
    /// Unix times in seconds: the departures from `from` to just before `to`,
    /// at most [`crate::graph::MAX_WINDOW_SECONDS`] later.
    pub from: i64,
    pub to: i64,
    /// Only the first ones for each stop, route and headsign, and the canceled
    /// ones before the last of these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct DeparturesResponse {
    /// One list for each of `stop_ids`, in their order, empty for an unknown
    /// one. Sorted by the moment of departure, then `trip_id`.
    pub departures: Vec<Vec<DatedDeparture>>,
    /// Every route referenced by `departures`, each once, sorted by `route_id`.
    pub routes: Vec<Route>,
    /// About one of the stops, their stations, one of `routes`, its agency or
    /// the whole feed, in force at some moment of the window.
    pub alerts: Vec<Alert>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct DatedDeparture {
    #[rkyv(with = DateAsDays)]
    pub service_date: NaiveDate,
    #[serde(flatten)]
    pub departure: StopDeparture,
    /// A train, with a `trip_short_name`: its stops after this one, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub onward_stop_ids: Vec<StopId>,
}
