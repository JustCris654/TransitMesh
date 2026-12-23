//! Shared vehicles read from GBFS feeds: bicycles, kick scooters, mopeds and
//! cars, with or without stations.
//!
//! [`start`] runs one poll task per system of the catalog. After every poll
//! the task builds a new immutable [`System`] and puts it in the current
//! [`Snapshot`]; the other systems are not touched. A request takes the
//! snapshot once ([`Sharing::snapshot`]) and reads only that one:
//!
//! ```no_run
//! # use tm_core::sharing::{Area, Modes, RentalMode, Sharing};
//! # let sharing = Sharing::default();
//! let snapshot = sharing.snapshot();
//! let area = Area::Circle { center: [11.0, 45.44], radius_m: 500.0 };
//! let modes = Modes::from_iter([RentalMode::Bicycle, RentalMode::Scooter]);
//! for system in &snapshot.systems {
//!     for v in system.vehicles_in(area, modes) {
//!         let vehicle = &system.vehicles[v];
//!         let kind = &system.types[vehicle.type_idx];
//!     }
//!     for s in system.stations_in(area, modes) {
//!         let station = &system.stations[s];
//!     }
//! }
//! ```
//!
//! Nothing here depends on the planner: its generations come and go without
//! touching this state.

mod gbfs;
mod poll;
mod zones;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use tm_contract::plan::RentalVehicle;
use tm_contract::{Bbox, Mode};
use tokio::sync::watch;

use crate::config::{is_graph_id, is_graph_url};
use crate::geo::{haversine_m, LocalProjection};

pub use poll::{start, Polling};
pub use zones::{RideRules, Rule, Zone, Zones};

/// One system of the catalog (`TM_SHARING_FILE`). The catalog has more fields,
/// for its readers.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SystemSpec {
    pub id: String,
    pub name: String,
    /// The GBFS discovery document (`gbfs.json`).
    pub url: String,
    /// Site of the operator.
    pub website: Option<String>,
    /// What a vehicle is when the feed does not describe its type. Default: the
    /// first type of the feed, or a bicycle when it describes none.
    pub mode: Option<RentalMode>,
    pub licence_name: String,
    pub licence_url: String,
    pub attribution: String,
}

/// `TM_SHARING_FILE` content: `{"systems": [..]}`.
pub fn parse_catalog(raw: &str) -> Result<Vec<SystemSpec>, String> {
    #[derive(Deserialize)]
    struct Catalog {
        systems: Vec<SystemSpec>,
    }
    let mut systems = serde_json::from_str::<Catalog>(raw).map_err(|e| e.to_string())?.systems;
    systems.sort_by(|a, b| a.id.cmp(&b.id));
    for (i, s) in systems.iter().enumerate() {
        if !is_graph_id(&s.id) {
            return Err(format!("system id {:?} must be a non-empty slug of [A-Za-z0-9._-]", s.id));
        }
        if !is_graph_url(&s.url) {
            return Err(format!("system {}: url {:?} must start with http://", s.id, s.url));
        }
        if i > 0 && systems[i - 1].id == s.id {
            return Err(format!("system id {:?} is listed twice", s.id));
        }
    }
    Ok(systems)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RentalMode {
    Bicycle,
    /// Kick scooter, ridden standing or seated.
    Scooter,
    Moped,
    Car,
}

impl RentalMode {
    pub const ALL: [RentalMode; 4] =
        [RentalMode::Bicycle, RentalMode::Scooter, RentalMode::Moped, RentalMode::Car];

    /// `None` for a mode that is not of a shared vehicle.
    pub fn of(mode: Mode) -> Option<RentalMode> {
        RentalMode::ALL.into_iter().find(|&m| Mode::from(m) == mode)
    }
}

impl From<RentalMode> for Mode {
    fn from(mode: RentalMode) -> Mode {
        match mode {
            RentalMode::Bicycle => Mode::Bicycle,
            RentalMode::Scooter => Mode::Scooter,
            RentalMode::Moped => Mode::Moped,
            RentalMode::Car => Mode::Car,
        }
    }
}

/// A set of [`RentalMode`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modes(u8);

impl Modes {
    pub const ALL: Modes = Modes(0b1111);

    pub fn contains(self, mode: RentalMode) -> bool {
        self.0 & (1 << mode as u8) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn intersects(self, other: Modes) -> bool {
        self.0 & other.0 != 0
    }

    pub fn iter(self) -> impl Iterator<Item = RentalMode> {
        RentalMode::ALL.into_iter().filter(move |&m| self.contains(m))
    }
}

impl FromIterator<RentalMode> for Modes {
    fn from_iter<I: IntoIterator<Item = RentalMode>>(modes: I) -> Modes {
        Modes(modes.into_iter().fold(0, |set, m| set | 1 << m as u8))
    }
}

/// The current state of every system. Clones share it.
#[derive(Clone, Default)]
pub struct Sharing(Arc<watch::Sender<Arc<Snapshot>>>);

impl Sharing {
    /// The state now. It does not change while the caller holds it.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.0.borrow().clone()
    }

    /// Tells about every new state.
    pub fn changes(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.0.subscribe()
    }

    /// Replaces one system, or adds it. The lock is held to copy one pointer
    /// per system.
    fn publish(&self, system: System) {
        self.0.send_modify(|current| {
            let mut systems = current.systems.clone();
            match systems.binary_search_by(|s| s.id.cmp(&system.id)) {
                Ok(i) => systems[i] = Arc::new(system),
                Err(i) => systems.insert(i, Arc::new(system)),
            }
            *current = Arc::new(Snapshot { systems });
        });
    }
}

/// The systems by id, all of the catalog: one that has not answered yet, or for
/// too long, has no vehicles and no stations.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub systems: Vec<Arc<System>>,
}

impl Snapshot {
    pub fn system(&self, id: &str) -> Option<&Arc<System>> {
        self.systems
            .binary_search_by(|s| s.id.as_str().cmp(id))
            .ok()
            .map(|i| &self.systems[i])
    }
}

#[derive(Debug)]
pub struct System {
    pub id: String,
    pub name: String,
    pub website: Option<String>,
    pub licence: tm_contract::graph::Licence,
    pub types: Vec<VehicleType>,
    /// The modes of `types`.
    pub modes: Modes,
    /// Vehicles outside stations that can be rented now, by id.
    pub vehicles: Vec<Vehicle>,
    /// By id.
    pub stations: Vec<Station>,
    /// Where rides may not start, end or pass. The same `Arc` until the
    /// operator changes them, so what is computed from it can be kept as long
    /// as the pointer is the same.
    pub zones: Option<Arc<Zones>>,
    /// Extent of the vehicles and the stations.
    pub bbox: Option<Bbox>,
    /// When the vehicles and the station status were last read, or updated by
    /// the operator if that is older; the older of the two documents.
    pub updated_at: Option<DateTime<Utc>>,
    vehicle_index: Index,
    station_index: Index,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleType {
    /// `vehicle_type_id`, as [`Zones::rules_at`] takes it. Empty for the type
    /// of a system that describes none.
    pub id: String,
    pub mode: RentalMode,
    pub name: Option<String>,
    /// Electric, assisted or fuel.
    pub motorized: bool,
    pub price: Option<Arc<str>>,
    /// `None`: the operator does not say. [`Vehicle`] and [`StationVehicles`]
    /// have the rule to use.
    pub return_rule: Option<ReturnRule>,
}

/// Where a rental can end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnRule {
    /// Where the zones allow it, or at a station.
    Anywhere,
    AnyStation,
    /// Only at the station where it began.
    SameStation,
}

/// It can be picked up now, where it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle {
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    /// Index in [`System::types`].
    pub type_idx: usize,
    /// Distance it can still go.
    pub range_m: Option<u32>,
    pub return_rule: ReturnRule,
    pub links: Links,
    pub price: Option<Arc<str>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// What it holds, also when it is not renting.
    pub vehicles: Vec<StationVehicles>,
    /// What it rents, also when it has none now.
    pub modes: Modes,
    /// `None`: the operator does not say. 0 when it is full.
    pub free_docks: Option<u32>,
    /// By index in [`System::types`], when not every dock takes every type.
    pub free_docks_by_type: Vec<(usize, u32)>,
    pub is_renting: bool,
    pub is_returning: bool,
    pub links: Links,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StationVehicles {
    /// Index in [`System::types`].
    pub type_idx: usize,
    pub count: u32,
    pub return_rule: ReturnRule,
}

impl Station {
    /// Whether a vehicle of this type can be left here now.
    pub fn takes_back(&self, type_idx: usize) -> bool {
        let docks = if self.free_docks_by_type.is_empty() {
            self.free_docks
        } else {
            let of_type = self.free_docks_by_type.iter().filter(|(t, _)| *t == type_idx);
            Some(of_type.map(|&(_, n)| n).fold(0, u32::saturating_add))
        };
        self.is_returning && docks != Some(0)
    }
}

/// Links that open the rental in the app or on the site of the operator.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Links {
    pub android: Option<String>,
    pub ios: Option<String>,
    pub web: Option<String>,
}

/// Where to look for vehicles and stations.
#[derive(Debug, Clone, Copy)]
pub enum Area {
    Box(Bbox),
    Circle {
        /// `[lon, lat]`
        center: [f64; 2],
        radius_m: f64,
    },
}

impl Area {
    pub const EVERYWHERE: Area = Area::Box([-180.0, -90.0, 180.0, 90.0]);

    fn bbox(self) -> Bbox {
        match self {
            Area::Box(bbox) => bbox,
            Area::Circle { center: [lon, lat], radius_m } => {
                let scale = LocalProjection::new(lat);
                // The projection is a little off: 1 % more, `contains` decides.
                let dlon = 1.01 * radius_m / scale.metres_per_deg_lon();
                let dlat = 1.01 * radius_m / scale.metres_per_deg_lat();
                [lon - dlon, lat - dlat, lon + dlon, lat + dlat]
            }
        }
    }

    /// Of a point inside [`Area::bbox`].
    fn contains(self, point: [f64; 2]) -> bool {
        match self {
            Area::Box(_) => true,
            Area::Circle { center, radius_m } => haversine_m(center, point) <= radius_m,
        }
    }
}

impl System {
    /// What the API tells about a vehicle outside a station.
    pub fn rental_of_vehicle(&self, vehicle: usize) -> RentalVehicle {
        let v = &self.vehicles[vehicle];
        let rental = self.rental(v.type_idx, &v.links);
        RentalVehicle {
            vehicle_id: Some(v.id.clone()),
            range_m: v.range_m,
            price: v.price.as_deref().map(str::to_string).or(rental.price),
            ..rental
        }
    }

    /// What the API tells about a vehicle of this type at a station.
    pub fn rental_at_station(&self, station: usize, type_idx: usize) -> RentalVehicle {
        self.rental(type_idx, &self.stations[station].links)
    }

    fn rental(&self, type_idx: usize, links: &Links) -> RentalVehicle {
        let kind = &self.types[type_idx];
        RentalVehicle {
            system_id: self.id.clone(),
            system_name: self.name.clone(),
            mode: kind.mode.into(),
            vehicle_id: None,
            type_name: kind.name.clone(),
            motorized: kind.motorized,
            range_m: None,
            android_url: links.android.clone(),
            ios_url: links.ios.clone(),
            web_url: links.web.clone(),
            price: kind.price.as_deref().map(str::to_string),
        }
    }

    /// Indices in `vehicles`, in no order.
    pub fn vehicles_in(&self, area: Area, modes: Modes) -> impl Iterator<Item = usize> + '_ {
        self.vehicle_index
            .within(area)
            .filter(move |&v| modes.contains(self.types[self.vehicles[v].type_idx].mode))
    }

    /// Indices in `stations`, in no order, of those that rent one of `modes`.
    pub fn stations_in(&self, area: Area, modes: Modes) -> impl Iterator<Item = usize> + '_ {
        self.station_index
            .within(area)
            .filter(move |&s| modes.intersects(self.stations[s].modes))
    }
}

fn bbox_of(points: impl Iterator<Item = [f64; 2]>) -> Option<Bbox> {
    points.fold(None, |bbox, [lon, lat]| {
        let [a, b, c, d] = bbox.unwrap_or([lon, lat, lon, lat]);
        Some([a.min(lon), b.min(lat), c.max(lon), d.max(lat)])
    })
}

/// Points by row of latitude, then longitude.
#[derive(Debug, Default)]
struct Index(Vec<IndexPoint>);

#[derive(Debug, Clone, Copy)]
struct IndexPoint {
    row: i32,
    lon: f64,
    lat: f64,
    item: u32,
}

/// About 550 m.
const ROW_DEG: f64 = 0.005;

fn row(lat: f64) -> i32 {
    (lat / ROW_DEG).floor() as i32
}

impl Index {
    /// `points` are `[lon, lat]`.
    fn new(points: impl Iterator<Item = [f64; 2]>) -> Index {
        let mut index: Vec<IndexPoint> = points
            .zip(0..)
            .map(|([lon, lat], item)| IndexPoint { row: row(lat), lon, lat, item })
            .collect();
        index.sort_by(|a, b| a.row.cmp(&b.row).then(a.lon.total_cmp(&b.lon)));
        Index(index)
    }

    fn within(&self, area: Area) -> impl Iterator<Item = usize> + '_ {
        let [min_lon, min_lat, max_lon, max_lat] = area.bbox();
        let rows = match (self.0.first(), self.0.last()) {
            (Some(first), Some(last)) => row(min_lat).max(first.row)..row(max_lat).min(last.row) + 1,
            _ => 0..0,
        };
        rows.flat_map(move |row| {
            let start = self.0.partition_point(|p| p.row < row || (p.row == row && p.lon < min_lon));
            self.0[start..].iter().take_while(move |p| p.row == row && p.lon <= max_lon)
        })
        .filter(move |p| (min_lat..=max_lat).contains(&p.lat) && area.contains([p.lon, p.lat]))
        .map(|p| p.item as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_finds_what_a_scan_finds() {
        // A grid of 90 x 90 points, about 55 m apart in latitude, over two hemispheres.
        let points: Vec<[f64; 2]> = (0..8100)
            .map(|i| [-0.02 + (i % 90) as f64 * 0.0007, -0.021 + (i / 90) as f64 * 0.0005])
            .collect();
        let index = Index::new(points.iter().copied());
        let areas = [
            Area::EVERYWHERE,
            Area::Box([-0.0131, -0.0077, 0.0102, 0.0051]),
            Area::Box([1.0, 1.0, 2.0, 2.0]),
            Area::Circle { center: [0.0, 0.001], radius_m: 700.0 },
            Area::Circle { center: [0.02, 0.0235], radius_m: 60.0 },
        ];
        for (area, is_empty) in areas.into_iter().zip([false, false, true, false, false]) {
            let mut found: Vec<usize> = index.within(area).collect();
            found.sort_unstable();
            let [min_lon, min_lat, max_lon, max_lat] = area.bbox();
            let scan: Vec<usize> = (0..points.len())
                .filter(|&i| {
                    let [lon, lat] = points[i];
                    (min_lon..=max_lon).contains(&lon)
                        && (min_lat..=max_lat).contains(&lat)
                        && area.contains(points[i])
                })
                .collect();
            assert_eq!(found, scan, "{area:?}");
            assert_eq!(found.is_empty(), is_empty, "{area:?}");
        }
    }
}
