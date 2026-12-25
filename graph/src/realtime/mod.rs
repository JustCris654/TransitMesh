//! Real-time state of a feed, whatever the format it is published in.
//!
//! A source (GTFS Realtime, SIRI) turns what it reads into a [`Snapshot`]. The
//! rest of the graph sees only these types. Ids are those of the static feed.

pub mod alerts;
pub mod fetch;
pub mod gtfs_rt;
pub mod overlay;
pub mod poll;
pub mod siri;

use std::time::Duration;

use chrono::NaiveDate;
pub use tm_contract::realtime::Effect;
use tm_contract::ServiceTime;

/// What a source said is dropped when it is older than this. Its runs keep their times
/// longer while another source of the feed answers, and those that it added or canceled
/// stay until it answers.
pub const MAX_AGE: Duration = Duration::from_secs(300);

/// Everything a source says at one moment. A source that receives only changes
/// keeps the full state itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    /// Unix time of the answer; 0 without one.
    pub at: i64,
    /// Unix time when the source last renewed it, as far as it says so.
    pub renewed_at: i64,
    pub trips: Vec<TripUpdate>,
    pub vehicles: Vec<Vehicle>,
    pub alerts: Vec<Alert>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TripUpdate {
    pub trip: TripRef,
    pub change: TripChange,
    /// In stop order. Stops that are not listed follow the last listed one
    /// before them.
    pub calls: Vec<CallUpdate>,
}

/// Names one run of a trip: by `trip_id`, or by route, direction and start when
/// the feed does not have that id.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TripRef {
    pub trip_id: Option<String>,
    pub route_id: Option<String>,
    pub direction_id: Option<u8>,
    /// Service day. Not set: the one whose run is nearest to now.
    pub start_date: Option<NaiveDate>,
    /// `start_date` is surely the service day. Otherwise one that does not fit
    /// the current time can be a mistake of the source.
    pub is_date_exact: bool,
    /// Departure from the first stop.
    pub start_time: Option<ServiceTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TripChange {
    Updated,
    Canceled,
    /// Not in the timetable: `calls` holds every stop with its times.
    Added,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallUpdate {
    /// The `stop_sequence` or the stop, or both. Neither, for a source that has
    /// one delay for the whole trip: the stop where the vehicle is, or without a
    /// position the first one whose time has not gone by. Both, when the stop is
    /// another platform of the planned station: the run stops there instead.
    pub stop_sequence: Option<u32>,
    pub stop_id: Option<String>,
    /// The source explicitly assigns this platform at `stop_sequence`.
    pub is_assigned: bool,
    /// Without any prediction, and not skipped: the timetable holds again from
    /// here on.
    pub arrival: Option<Prediction>,
    pub departure: Option<Prediction>,
    pub skipped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prediction {
    /// Unix time in seconds.
    At(i64),
    /// Seconds after the timetable, negative when early.
    Delay(i32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    pub vehicle_id: String,
    pub label: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub bearing: Option<f32>,
    pub trip: Option<TripRef>,
    /// The next stop, the one where the vehicle stands, or the last one until it is
    /// at the next: its id, its `stop_sequence` or both.
    pub stop_id: Option<String>,
    pub stop_sequence: Option<u32>,
    /// Unix time in seconds.
    pub measured_at: i64,
}

/// Whether a vehicle can be there: 0, 0 is a receiver without a signal.
fn is_position(lat: f64, lon: f64) -> bool {
    lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0)
}

/// The first link in a text: where one belongs some sources write a whole
/// sentence, with one or more of them inside.
fn link(text: &str) -> Option<String> {
    let is_web = |scheme: &str| ["http", "https"].iter().any(|s| s.eq_ignore_ascii_case(scheme));
    let is_link = |word: &&str| word.split_once("://").is_some_and(|(scheme, _)| is_web(scheme));
    text.split_whitespace().find(is_link).map(str::to_string)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub alert_id: String,
    pub header: String,
    pub description: String,
    pub url: Option<String>,
    pub effect: Effect,
    /// Unix times in seconds. Empty: in force as long as it is published.
    pub active: Vec<(Option<i64>, Option<i64>)>,
    /// Any of these. Empty: the whole feed.
    pub targets: Vec<AlertTarget>,
}

/// Everything that is set must match: a route and a stop mean that route at
/// that stop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlertTarget {
    pub agency_id: Option<String>,
    /// GTFS `route_type`: every route of that type.
    pub route_type: Option<i32>,
    pub route_id: Option<String>,
    pub trip_id: Option<String>,
    /// Service day of the run. It counts when the alert has no `active`.
    pub start_date: Option<NaiveDate>,
    pub stop_id: Option<String>,
}
