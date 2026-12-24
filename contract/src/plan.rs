//! Core HTTP API (`core/`), consumed by the frontend.

use std::fmt::Display;
use std::ops::RangeInclusive;

use chrono::{DateTime, FixedOffset, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::common::{
    Bbox, BicycleRule, BicycleState, Geometry, LatLon, Mode, RouteId, StopId, TripId,
};
use crate::graph::Licence;
use crate::realtime::{Alert, RealtimeState};

pub const MIN_ITINERARIES: u8 = 3;
pub const MAX_ITINERARIES: u8 = 5;
pub const DEFAULT_ITINERARIES: u8 = 3;
/// `search_window_s` bounds and default: 30 min to 12 h, default 3 h.
pub const MIN_SEARCH_WINDOW_S: u32 = 1800;
pub const MAX_SEARCH_WINDOW_S: u32 = 43_200;
pub const DEFAULT_SEARCH_WINDOW_S: u32 = 10_800;
/// `max_access_m` bounds and default.
pub const MIN_ACCESS_M: u32 = 100;
pub const MAX_ACCESS_M: u32 = 5000;
pub const DEFAULT_ACCESS_M: u32 = 1000;
/// `walk_speed_mps` bounds and default: 1.8 to 7.2 km/h, default 4.7.
pub const MIN_WALK_SPEED_MPS: f64 = 0.5;
pub const MAX_WALK_SPEED_MPS: f64 = 2.0;
pub const DEFAULT_WALK_SPEED_MPS: f64 = 1.3;
/// `OwnVehicle::max_ride_s` bounds. The default depends on the vehicle.
pub const MIN_RIDE_S: u32 = 300;
pub const MAX_RIDE_S: u32 = 3600;

/// `POST /plan`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanRequest {
    /// Required without `on_board`, not used with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<LatLon>,
    pub to: LatLon,
    /// `from` is this place: the journey can start at any of its stops, without
    /// a walk. Not used with `on_board`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_place: Option<StopRef>,
    /// The same for `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_place: Option<StopRef>,
    /// The traveller is on this vehicle at `departure`. Not with `arrive_by`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_board: Option<OnBoard>,
    /// RFC 3339 (`2026-11-30T08:15:00+01:00`) or local wall-clock time in the
    /// feed timezone without offset (`2026-11-30T08:15:00`). Omitted = now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub departure: Option<String>,
    /// `departure` is the latest arrival at `to` instead of the earliest
    /// departure from `from`, and must be set. The search window goes back
    /// from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arrive_by: bool,
    /// 3..=5, default 3. Upper bound; fewer may be returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_itineraries: Option<u8>,
    /// 1800..=43200, default 10800. Itineraries leave in
    /// `[departure, departure + search_window_s]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_window_s: Option<u32>,
    /// 100..=5000, default 1000. Longest street walk from the origin to the
    /// first stop and from the last stop to the destination (each).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_access_m: Option<u32>,
    /// Shared vehicles the journey may use: `bicycle`, `scooter`, `moped`,
    /// `car`. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sharing_modes: Vec<Mode>,
    /// The traveller's own vehicle. Not with `on_board`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_vehicle: Option<OwnVehicle>,
    /// Most changes of vehicle, 0 for direct journeys only. The limit of the
    /// core (default 5) holds next to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_transfers: Option<u32>,
    /// Public transport not to use: `bus`, `tram`, `rail`, `ferry`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid_modes: Vec<Mode>,
    /// 0.5..=2.0, default 1.3. Walks take longer or shorter, how far they may
    /// go stays the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub walk_speed_mps: Option<f64>,
    /// Also list the `alternatives` of every transit leg.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leg_alternatives: bool,
    /// Also list the `steps` of every walk leg.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub walk_steps: bool,
}

/// A vehicle of the traveller and what may be done with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnVehicle {
    /// `bicycle`, `scooter` (kick scooter) or `car`.
    pub mode: Mode,
    /// At least one. Each gives itineraries of its own, next to those without
    /// the vehicle.
    pub uses: Vec<VehicleUse>,
    /// Where the vehicle stands. Absent: the traveller has it with them at the
    /// origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_at: Option<LatLon>,
    /// `Parking::parking_id` of that place, for what is known of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parking_id: Option<String>,
    /// 300..=3600. Longest way on the vehicle to a stop, from one or between two,
    /// in seconds. Default: `bicycle` 1200, `scooter` 900, `car` 1800.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_ride_s: Option<u32>,
    /// `on_board` may also take the rides of which it is not known whether they
    /// take a bicycle.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_unknown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleUse {
    /// From door to door without public transport. Not for a `car`.
    WholeWay,
    /// Between one end of the journey and public transport: it is left at a
    /// parking place near a stop, or taken there with `parked_at`.
    Park,
    /// Taken on board of public transport, and used at both ends and between two
    /// rides. Only a `bicycle`.
    OnBoard,
}

/// A stop, which names the place that it belongs to: a station, or the stops
/// that a traveller sees as one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopRef {
    pub feed_id: String,
    pub stop_id: StopId,
}

/// A vehicle under way, as the start of a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OnBoard {
    pub feed_id: String,
    pub trip_id: TripId,
    pub service_date: NaiveDate,
    /// 0-based position of the next stop in the stops of the trip, at least 1.
    pub next_index: u32,
}

impl PlanRequest {
    /// The effective itinerary cap, or an error message for a 400.
    pub fn itinerary_cap(&self) -> Result<u8, String> {
        match self.max_itineraries {
            None => Ok(DEFAULT_ITINERARIES),
            Some(n) if (MIN_ITINERARIES..=MAX_ITINERARIES).contains(&n) => Ok(n),
            Some(n) => Err(format!(
                "max_itineraries must be between {MIN_ITINERARIES} and {MAX_ITINERARIES}, got {n}"
            )),
        }
    }

    /// The effective search window in seconds, or an error message for a 400.
    pub fn search_window(&self) -> Result<u32, String> {
        bounded(
            "search_window_s",
            self.search_window_s,
            MIN_SEARCH_WINDOW_S..=MAX_SEARCH_WINDOW_S,
            DEFAULT_SEARCH_WINDOW_S,
        )
    }

    /// The effective access/egress walk limit in metres, or an error message
    /// for a 400.
    pub fn access_limit(&self) -> Result<u32, String> {
        bounded(
            "max_access_m",
            self.max_access_m,
            MIN_ACCESS_M..=MAX_ACCESS_M,
            DEFAULT_ACCESS_M,
        )
    }

    /// The effective walking speed, or an error message for a 400.
    pub fn walk_speed(&self) -> Result<f64, String> {
        walk_speed(self.walk_speed_mps)
    }
}

impl OwnVehicle {
    /// The error message for a 400 when it asks for what cannot be, except for
    /// the coordinates.
    pub fn check(&self) -> Result<(), String> {
        self.max_ride()?;
        let mode = self.mode;
        if self.uses.is_empty() {
            return Err("own_vehicle.uses must not be empty".into());
        }
        if self.uses.contains(&VehicleUse::WholeWay) && mode == Mode::Car {
            return Err("own_vehicle: a car cannot be used for the whole way".into());
        }
        if self.uses.contains(&VehicleUse::OnBoard) {
            if mode != Mode::Bicycle {
                return Err("own_vehicle: only a bicycle can be taken on board".into());
            }
            if self.parked_at.is_some() {
                return Err("own_vehicle: on_board cannot be used with parked_at".into());
            }
        }
        if self.parking_id.is_some() && self.parked_at.is_none() {
            return Err("own_vehicle.parking_id needs parked_at".into());
        }
        Ok(())
    }

    /// The effective `max_ride_s`, or an error message for a 400.
    pub fn max_ride(&self) -> Result<u32, String> {
        let default = match self.mode {
            Mode::Bicycle => 1200,
            Mode::Scooter => 900,
            Mode::Car => 1800,
            mode => {
                let message = "own_vehicle.mode must be bicycle, scooter or car, got";
                return Err(format!("{message} {mode:?}"));
            }
        };
        bounded(
            "own_vehicle.max_ride_s",
            self.max_ride_s,
            MIN_RIDE_S..=MAX_RIDE_S,
            default,
        )
    }
}

/// The effective value of a `walk_speed_mps`, or an error message for a 400.
pub fn walk_speed(mps: Option<f64>) -> Result<f64, String> {
    bounded(
        "walk_speed_mps",
        mps,
        MIN_WALK_SPEED_MPS..=MAX_WALK_SPEED_MPS,
        DEFAULT_WALK_SPEED_MPS,
    )
}

/// `value` if inside `range`, `default` if absent, else the 400 message.
fn bounded<T: PartialOrd + Display>(
    field: &str,
    value: Option<T>,
    range: RangeInclusive<T>,
    default: T,
) -> Result<T, String> {
    match value {
        None => Ok(default),
        Some(n) if range.contains(&n) => Ok(n),
        Some(n) => Err(format!(
            "{field} must be between {} and {}, got {n}",
            range.start(),
            range.end()
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanResponse {
    /// Sorted by arrival, then transfers. May be empty.
    pub itineraries: Vec<Itinerary>,
    pub timing: Timing,
    /// Non-fatal problems, e.g. a regional graph that did not answer and
    /// was left out of this plan. Empty when everything went fine.
    #[serde(default)]
    pub warnings: Vec<PlanWarning>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanWarning {
    pub code: WarningCode,
    /// The graph (= `feed_id`) concerned, if any.
    pub graph_id: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    /// A graph call failed or timed out; the plan was made without it (or,
    /// for `trip-segments`, with straight-line leg geometry).
    GraphUnavailable,
    /// The departure date is outside this graph's timetable validity.
    GraphOutOfRange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Itinerary {
    pub departure: DateTime<FixedOffset>,
    pub arrival: DateTime<FixedOffset>,
    pub duration_s: u32,
    /// Transit legs minus one, never negative.
    pub transfers: u32,
    /// Of the walk legs. The ways with an own vehicle do not count, also where
    /// it is pushed.
    pub walk_distance_m: u32,
    /// How the itinerary uses the own vehicle of the request; absent when it does
    /// not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vehicle_use: Option<VehicleUse>,
    /// Contiguous: each leg's `to` and `arrival` equal the next leg's
    /// `from` and (at most) `departure`.
    pub legs: Vec<Leg>,
}

/// One leg. For `mode == walk`, for a shared vehicle and for an own one, `route`,
/// `trip_id` and `headsign` are `null` and `intermediate_stops` is empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub mode: Mode,
    /// Graph (= GTFS feed) of a transit leg; `null` for the others.
    #[serde(default)]
    pub feed_id: Option<String>,
    pub from: Place,
    pub to: Place,
    pub departure: DateTime<FixedOffset>,
    pub arrival: DateTime<FixedOffset>,
    pub duration_s: u32,
    pub distance_m: u32,
    pub route: Option<LegRoute>,
    pub trip_id: Option<TripId>,
    /// Service date of `trip_id`: after midnight it can be the day before
    /// `departure`.
    #[serde(default)]
    pub service_date: Option<NaiveDate>,
    pub headsign: Option<String>,
    /// Number of the train.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trip_short_name: Option<String>,
    /// Transit legs: 0-based positions of `from` and `to` in the stops of the
    /// trip. A trip can call at the same stop twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_index: Option<u32>,
    /// Stops strictly between `from` and `to`.
    pub intermediate_stops: Vec<StopCall>,
    pub geometry: Geometry,
    /// Transit legs: `geometry` is the real line, not straight from stop to stop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub geometry_follows_line: bool,
    /// Whether `departure` and `arrival` are predicted.
    #[serde(default)]
    pub realtime_state: RealtimeState,
    /// Times of the timetable, only when `realtime_state` is `updated`.
    #[serde(default)]
    pub scheduled_departure: Option<DateTime<FixedOffset>>,
    #[serde(default)]
    pub scheduled_arrival: Option<DateTime<FixedOffset>>,
    /// In force during the ride; ids are those of `feed_id`.
    #[serde(default)]
    pub alerts: Vec<Alert>,
    /// Set for a ride on a shared vehicle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rental: Option<RentalVehicle>,
    /// Set for a way on the traveller's own vehicle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_vehicle: Option<OwnRide>,
    /// Transit legs, when the request has the use `on_board`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bicycles: Option<BicycleRule>,
    /// With `leg_alternatives`: other departures of any line between the two
    /// stops, or others of the same places, by departure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<LegAlternative>,
    /// A transit leg after a change with little time to spare, where the next
    /// departure arrives more than 30 minutes later.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tight_change: bool,
    /// With `walk_steps`: what to do along a walk leg, or a way on an own bicycle
    /// or kick scooter, from `depart` to `arrive`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<WalkStep>,
}

/// A way on the traveller's own vehicle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnRide {
    /// Seconds of the leg before it moves: to unlock it, or to get off a platform
    /// with it.
    pub take_s: u32,
    /// Seconds of the leg after it has stopped: to park and lock it, or to get to
    /// a platform with it.
    pub leave_s: u32,
    /// The stretches where it is pushed, each as the indices of the first and the
    /// last point in the leg's `geometry`.
    pub pushed: Vec<[u32; 2]>,
}

/// One instruction of a walk, as data: the client writes the sentence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WalkStep {
    pub maneuver: Maneuver,
    /// The change of direction where the step starts. For `arrive` the side
    /// where the place is, `straight` when it is ahead or right there. `null`
    /// for `depart`: the first heading is that of the line.
    pub direction: Option<Direction>,
    /// Index in the leg's `geometry` of the point where the step starts.
    pub start_index: u32,
    /// Up to the next step. The steps of a leg add up to its `distance_m`.
    pub distance_m: u32,
    /// The way that the step takes; `null` for `arrive`, which leaves the
    /// streets, and for a `depart` that only leads to where the next step starts.
    pub way: Option<WayKind>,
    /// Name of that way, `null` when it is not known.
    pub name: Option<String>,
    /// Set with `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_source: Option<NameSource>,
    /// For `cross`: the street crossed, `null` when it has no name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossed_street: Option<String>,
    /// For `cross`: there are traffic lights.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub traffic_lights: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Maneuver {
    /// Always the first step.
    Depart,
    Turn,
    /// Nothing to do: a street with a name starts here. A `direction` is shown,
    /// without an alert.
    Continue,
    /// Crosses `crossed_street`. The step goes on along what comes after it.
    Cross,
    /// Goes over a roundabout and into the street of the step.
    Roundabout,
    Stairs,
    Elevator,
    /// Takes a bridge for pedestrians, with the stairs at its ends. When a street
    /// with a name follows, the next step is where it ends, as for stairs and
    /// underpasses.
    Bridge,
    /// Takes an underpass, with the stairs at its ends.
    Underpass,
    /// Always the last step: from the street to the place itself.
    Arrive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Straight,
    SlightLeft,
    Left,
    SharpLeft,
    SlightRight,
    Right,
    SharpRight,
}

/// Where the name of a step comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameSource {
    /// It is the name of the way itself.
    Way,
    /// The way has no name: this is the street it runs along, as for most
    /// sidewalks.
    StreetAlongside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WayKind {
    /// Open to traffic; the walk may be on its sidewalk.
    Street,
    PedestrianStreet,
    Square,
    /// Sidewalks and crossings included.
    Footway,
    Cycleway,
    /// Unpaved or narrow, in a park or in the country.
    Path,
    Steps,
}

/// Another vehicle for a transit leg.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegAlternative {
    pub mode: Mode,
    pub feed_id: String,
    /// Can be another stop of the place than in the leg, as `to`.
    pub from: Place,
    pub to: Place,
    pub departure: DateTime<FixedOffset>,
    pub arrival: DateTime<FixedOffset>,
    pub route: LegRoute,
    pub trip_id: TripId,
    pub service_date: Option<NaiveDate>,
    pub headsign: Option<String>,
    /// As in [`Leg`], like all up to the two positions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trip_short_name: Option<String>,
    #[serde(default)]
    pub realtime_state: RealtimeState,
    #[serde(default)]
    pub scheduled_departure: Option<DateTime<FixedOffset>>,
    #[serde(default)]
    pub scheduled_arrival: Option<DateTime<FixedOffset>>,
    pub from_index: u32,
    pub to_index: u32,
    /// Seconds from the end of the ride before, or from the origin, to `from`,
    /// without the time to change vehicles.
    pub walk_before_s: u32,
    /// Seconds from `arrival` to the next ride, without the time to change
    /// vehicles, or to the destination.
    pub walk_after_s: u32,
    /// It fits between the legs before and after this one. False for the next
    /// departure when it comes too late for the rest of the itinerary.
    pub keeps_connections: bool,
    /// As in [`Leg`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bicycles: Option<BicycleRule>,
}

/// A vehicle, or a kind of vehicle at a station, that can be rented.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RentalVehicle {
    pub system_id: String,
    pub system_name: String,
    pub mode: Mode,
    /// `null` for a vehicle taken at a station. Operators change it after
    /// every ride.
    pub vehicle_id: Option<String>,
    pub type_name: Option<String>,
    /// Has a motor: electric, assisted or fuel.
    pub motorized: bool,
    /// Distance it can still go.
    pub range_m: Option<u32>,
    /// Links that open the rental in the app or on the site of the operator.
    pub android_url: Option<String>,
    pub ios_url: Option<String>,
    pub web_url: Option<String>,
    /// As the operator describes it.
    pub price: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegRoute {
    pub route_id: RouteId,
    /// Operator, from the feed's `agency.txt`; `null` when unknown.
    #[serde(default)]
    pub agency_name: Option<String>,
    pub short_name: Option<String>,
    pub long_name: Option<String>,
    /// `"#RRGGBB"` or `null`.
    pub color: Option<String>,
    pub text_color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    /// Name of the stop, sharing station or parking place, `"Origin"` /
    /// `"Destination"` for the request points, empty where a shared vehicle is taken
    /// or left in the street and for a parking place without a name.
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// Set when the place is a transit stop.
    pub stop_id: Option<StopId>,
    /// Graph (= feed) of `stop_id`: stop ids are only unique per feed.
    /// `null` for the request points.
    #[serde(default)]
    pub feed_id: Option<String>,
    /// Set when the place is a station of the sharing system of the ride.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station_id: Option<String>,
    /// Set where the own vehicle is parked or was parked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parking: Option<Parking>,
}

/// What is known of a place to park, `null` where nothing is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parking {
    /// Opaque, for `OwnVehicle::parking_id`. `null` for `none_known`.
    pub parking_id: Option<String>,
    pub kind: ParkingKind,
    pub covered: Option<bool>,
    /// Somebody watches over it.
    pub supervised: Option<bool>,
    /// It has to be paid.
    pub fee: Option<bool>,
    /// Places for this kind of vehicle in all, not those that are free.
    pub capacity: Option<u32>,
    /// In the syntax of the `opening_hours` tag of OpenStreetMap.
    pub opening_hours: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParkingKind {
    BicycleParking,
    ParkAndRide,
    /// A public car park beside a station that is not marked as a park and ride.
    CarPark,
    /// No place for bicycles is known at this station: the traveller has to find
    /// something to lock it to. The position is that of the stop.
    NoneKnown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopCall {
    pub stop_id: StopId,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub arrival: DateTime<FixedOffset>,
    pub departure: DateTime<FixedOffset>,
    /// `canceled`: the vehicle does not stop here.
    #[serde(default)]
    pub realtime_state: RealtimeState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    /// Wall time from request received to response serialised.
    pub total_ms: u64,
    /// Sum of wall time spent waiting on graph HTTP calls for this request.
    pub graph_ms: u64,
    /// Number of graph HTTP calls made for this request.
    pub graph_calls: u32,
    /// Wall time spent waiting on graphs; less than `graph_ms` when calls
    /// to several graphs ran in parallel.
    #[serde(default)]
    pub graph_wall_ms: u64,
    /// RAPTOR rounds scanned (0 when no transit search ran).
    #[serde(default)]
    pub rounds: u32,
    /// The graphs selected for this plan, in configuration order. Graphs
    /// not listed were not called.
    #[serde(default)]
    pub graphs: Vec<GraphTiming>,
}

/// Per-graph share of a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphTiming {
    pub graph_id: String,
    pub role: GraphRole,
    pub status: GraphPlanStatus,
    pub calls: u32,
    /// Summed wall time of this graph's calls.
    pub ms: u64,
}

/// Why a graph was selected for a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphRole {
    /// Has a stop within walking distance of the origin or destination.
    Endpoint,
    /// Has stops in the origin-destination corridor and connects to an
    /// endpoint graph through interchange transfers.
    Bridge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphPlanStatus {
    /// Searched.
    Used,
    /// No trip runs in the search window.
    NoService,
    /// Departure date outside the graph's validity.
    OutOfRange,
    /// A call failed; left out of the plan (see `warnings`).
    Failed,
}

/// `GET /stops`: transit stops of the loaded graphs inside a bbox, for the map.
/// Distinct from itinerary `StopCall`s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StopsResponse {
    /// Sorted by `feed_id`, then `stop_id`.
    pub stops: Vec<MapStop>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapStop {
    pub stop_id: StopId,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// Graph id, as in `/info` `feeds[].feed_id`.
    pub feed_id: String,
}

/// `GET /info`: what the frontend needs to set up the map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InfoResponse {
    /// Area where `/plan` can succeed (street network extent).
    pub bbox: Bbox,
    pub timezone: String,
    /// One per regional graph that answered at startup (graph id = `feed_id`).
    pub feeds: Vec<FeedSummary>,
    /// Lines the map must display, e.g. OSM and feed attribution.
    pub attributions: Vec<String>,
    /// What `own_vehicle` can ask for on this server.
    #[serde(default)]
    pub own_vehicles: Vec<OwnVehicleUses>,
    /// Configured graphs that did not answer before the startup deadline
    /// (optional graphs only); they are not used until the core restarts.
    #[serde(default)]
    pub unavailable_graphs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedSummary {
    pub feed_id: String,
    pub name: String,
    pub valid_from: chrono::NaiveDate,
    pub valid_to: chrono::NaiveDate,
    pub licence: Licence,
    /// Coverage: bbox of the graph's stops linked to the street network
    /// (`null` if none is).
    #[serde(default)]
    pub bbox: Option<Bbox>,
    /// Stops of the graph linked to the street network.
    #[serde(default)]
    pub stop_count: u32,
    /// Modes of the graph's routes, sorted.
    #[serde(default)]
    pub modes: Vec<Mode>,
    /// Graphs reachable from this one by an interchange walk.
    #[serde(default)]
    pub connected_feeds: Vec<String>,
    /// The best of its trips ([`BicycleState::best`]).
    #[serde(default)]
    pub bicycles: BicycleState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OwnVehicleUses {
    pub mode: Mode,
    pub uses: Vec<VehicleUse>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(max: Option<u8>) -> PlanRequest {
        PlanRequest {
            from: Some(LatLon {
                lat: 45.48,
                lon: 12.23,
            }),
            to: LatLon {
                lat: 45.44,
                lon: 12.32,
            },
            from_place: None,
            to_place: None,
            on_board: None,
            departure: None,
            arrive_by: false,
            max_itineraries: max,
            search_window_s: None,
            max_access_m: None,
            sharing_modes: Vec::new(),
            own_vehicle: None,
            max_transfers: None,
            avoid_modes: Vec::new(),
            walk_speed_mps: None,
            leg_alternatives: false,
            walk_steps: false,
        }
    }

    #[test]
    fn itinerary_cap_bounds() {
        assert_eq!(request(None).itinerary_cap(), Ok(3));
        assert_eq!(request(Some(5)).itinerary_cap(), Ok(5));
        assert!(request(Some(2)).itinerary_cap().is_err());
        assert!(request(Some(6)).itinerary_cap().is_err());
    }

    #[test]
    fn search_window_bounds() {
        let window = |s| PlanRequest {
            search_window_s: s,
            ..request(None)
        };
        assert_eq!(window(None).search_window(), Ok(DEFAULT_SEARCH_WINDOW_S));
        assert_eq!(window(None).search_window(), Ok(10_800));
        assert_eq!(window(Some(1800)).search_window(), Ok(1800));
        assert_eq!(window(Some(43_200)).search_window(), Ok(43_200));
        assert_eq!(
            window(Some(1799)).search_window(),
            Err("search_window_s must be between 1800 and 43200, got 1799".into())
        );
        assert!(window(Some(43_201)).search_window().is_err());
    }

    #[test]
    fn access_limit_bounds() {
        let access = |m| PlanRequest {
            max_access_m: m,
            ..request(None)
        };
        assert_eq!(access(None).access_limit(), Ok(DEFAULT_ACCESS_M));
        assert_eq!(access(None).access_limit(), Ok(1000));
        assert_eq!(access(Some(100)).access_limit(), Ok(100));
        assert_eq!(access(Some(5000)).access_limit(), Ok(5000));
        assert_eq!(
            access(Some(99)).access_limit(),
            Err("max_access_m must be between 100 and 5000, got 99".into())
        );
        assert!(access(Some(5001)).access_limit().is_err());
    }

    #[test]
    fn walk_speed_bounds() {
        let speed = |mps| PlanRequest {
            walk_speed_mps: mps,
            ..request(None)
        };
        assert_eq!(speed(None).walk_speed(), Ok(1.3));
        assert_eq!(speed(Some(0.5)).walk_speed(), Ok(0.5));
        assert_eq!(speed(Some(2.0)).walk_speed(), Ok(2.0));
        assert_eq!(
            speed(Some(2.1)).walk_speed(),
            Err("walk_speed_mps must be between 0.5 and 2, got 2.1".into())
        );
        assert!(speed(Some(f64::NAN)).walk_speed().is_err());
    }
    #[test]
    fn own_vehicle_uses() {
        use VehicleUse::*;
        let own = |mode, uses: &[VehicleUse]| OwnVehicle {
            mode,
            uses: uses.to_vec(),
            parked_at: None,
            parking_id: None,
            max_ride_s: None,
            include_unknown: false,
        };
        for (mode, uses) in [
            (Mode::Bicycle, &[WholeWay, Park, OnBoard][..]),
            (Mode::Scooter, &[WholeWay, Park]),
            (Mode::Car, &[Park]),
        ] {
            assert_eq!(own(mode, uses).check(), Ok(()));
            assert!(own(mode, &[]).check().is_err());
        }
        for (mode, uses) in [
            (Mode::Car, WholeWay),
            (Mode::Car, OnBoard),
            (Mode::Scooter, OnBoard),
            (Mode::Moped, Park),
            (Mode::Walk, WholeWay),
        ] {
            assert!(own(mode, &[uses]).check().is_err(), "{mode:?} {uses:?}");
        }
        let parked = |uses: &[VehicleUse]| OwnVehicle {
            parked_at: Some(LatLon {
                lat: 45.4821,
                lon: 12.2317,
            }),
            parking_id: Some("way/1".into()),
            ..own(Mode::Bicycle, uses)
        };
        assert_eq!(parked(&[WholeWay, Park]).check(), Ok(()));
        assert!(parked(&[OnBoard]).check().is_err());
        assert!(OwnVehicle {
            parked_at: None,
            ..parked(&[Park])
        }
        .check()
        .is_err());
        assert_eq!(own(Mode::Car, &[Park]).max_ride(), Ok(1800));
        let long = |s| OwnVehicle {
            max_ride_s: Some(s),
            ..own(Mode::Car, &[Park])
        };
        assert_eq!(long(3600).max_ride(), Ok(3600));
        assert!(long(3601).check().is_err());
    }
}
