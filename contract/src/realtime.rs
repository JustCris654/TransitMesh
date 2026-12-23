//! Real-time part of the graph API (`docs/contracts.md` 2.11 to 2.13).

use chrono::NaiveDate;
use rkyv::with::Map;
use rkyv::Archive;
use serde::{Deserialize, Serialize};

use crate::common::{RouteId, StopId, TripId};
use crate::wire::DateAsDays;

/// How the times of a trip, or of one of its stops, relate to the timetable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RealtimeState {
    /// The times are those of the timetable.
    #[default]
    Scheduled,
    /// The times are predicted or measured.
    Updated,
    /// The trip does not run, or skips this stop.
    Canceled,
    /// Not in the timetable.
    Added,
}

/// `GET /v1/alerts`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct AlertsResponse {
    /// Sorted by `alert_id`.
    pub alerts: Vec<Alert>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Alert {
    pub alert_id: String,
    pub header: String,
    pub description: String,
    pub url: Option<String>,
    pub effect: Effect,
    /// Unix time in seconds; `null`: no known limit.
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
    /// What the alert is about: any of these. Empty: the whole feed.
    pub targets: Vec<AlertTarget>,
}

/// Everything that is set must match: a route and a stop mean that route at
/// that stop.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct AlertTarget {
    /// `Route::agency_name`.
    pub agency_name: Option<String>,
    pub route_id: Option<RouteId>,
    pub trip_id: Option<TripId>,
    pub stop_id: Option<StopId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    NoService,
    ReducedService,
    SignificantDelays,
    Detour,
    AdditionalService,
    ModifiedService,
    StopMoved,
    Other,
}

/// `GET /v1/vehicles`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct VehiclesResponse {
    /// Sorted by `vehicle_id`.
    pub vehicles: Vec<Vehicle>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Vehicle {
    pub vehicle_id: String,
    pub label: Option<String>,
    pub lat: f64,
    pub lon: f64,
    /// Degrees clockwise from north.
    pub bearing: Option<f32>,
    pub route_id: Option<RouteId>,
    pub trip_id: Option<TripId>,
    /// Service date of `trip_id`, when it is known.
    #[rkyv(with = Map<DateAsDays>)]
    pub service_date: Option<NaiveDate>,
    /// The next stop, or the one where the vehicle stands.
    pub stop_id: Option<StopId>,
    /// Unix time in seconds.
    pub measured_at: i64,
}
