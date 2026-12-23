//! Graph service endpoints behind the public `MobilityService`: trips and the
//! timetable of one stop (`docs/contracts.md` 2.8 to 2.10).

use chrono::NaiveDate;
use rkyv::Archive;
use serde::{Deserialize, Serialize};

use crate::common::{Geometry, RouteId, ServiceId, ServiceTime, TripId};
use crate::graph::{Route, Stop};
use crate::realtime::{Alert, RealtimeState};

/// Max `limit` of `GET /v1/trips`.
pub const MAX_TRIPS_PER_REQUEST: u32 = 5000;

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
    /// GTFS `trip_short_name`, such as a train number.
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
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct TripStopTime {
    pub stop: Stop,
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
/// Times are on the clock of the requested date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct StopDeparture {
    pub trip_id: TripId,
    pub route_id: RouteId,
    pub headsign: Option<String>,
    /// Best known times; those of the timetable when canceled.
    pub arrival: ServiceTime,
    pub departure: ServiceTime,
    /// Timetable; `null` for an added trip.
    pub scheduled_arrival: Option<ServiceTime>,
    pub scheduled_departure: Option<ServiceTime>,
    #[serde(default)]
    pub realtime_state: RealtimeState,
}
