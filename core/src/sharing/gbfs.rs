//! The GBFS documents of a system (1.1, 2.x and 3.0) and the [`System`] they
//! describe. The versions differ mostly in names, so one type reads them all.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{
    zones, Index, Links, Modes, RentalMode, ReturnRule, Station, StationVehicles, System,
    SystemSpec, Vehicle, VehicleType, Zones,
};
use crate::geo::extent;

/// The documents that are read, in the order in which they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Discovery,
    VehicleTypes,
    PricingPlans,
    Zones,
    StationInformation,
    StationStatus,
    Vehicles,
}

impl Kind {
    pub const ALL: [Kind; 7] = [
        Kind::Discovery,
        Kind::VehicleTypes,
        Kind::PricingPlans,
        Kind::Zones,
        Kind::StationInformation,
        Kind::StationStatus,
        Kind::Vehicles,
    ];

    fn from_name(name: &str) -> Option<Kind> {
        Some(match name {
            "vehicle_types" => Kind::VehicleTypes,
            "system_pricing_plans" => Kind::PricingPlans,
            "geofencing_zones" => Kind::Zones,
            "station_information" => Kind::StationInformation,
            "station_status" => Kind::StationStatus,
            "free_bike_status" | "vehicle_status" => Kind::Vehicles,
            _ => return None,
        })
    }

    /// Whether it says what can be rented now. The others change rarely.
    pub fn is_live(self) -> bool {
        matches!(self, Kind::StationStatus | Kind::Vehicles)
    }

    /// Whether the system can be shown without it.
    pub fn is_optional(self) -> bool {
        matches!(self, Kind::PricingPlans | Kind::Zones)
    }
}

/// What every document has around its data.
#[derive(Deserialize)]
struct Envelope<T> {
    #[serde(default)]
    last_updated: Lenient<Time>,
    #[serde(default)]
    ttl: Lenient<u32>,
    data: T,
}

/// An entry that cannot be read is left out, without losing the others.
pub struct Lenient<T>(pub Option<T>);

impl<T> Default for Lenient<T> {
    fn default() -> Lenient<T> {
        Lenient(None)
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for Lenient<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Lenient<T>, D::Error> {
        Ok(Lenient(serde_json::from_value(Value::deserialize(d)?).ok()))
    }
}

/// POSIX seconds, or RFC 3339 since GBFS 3.0.
pub struct Time(pub DateTime<Utc>);

impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Time, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Seconds(i64),
            Text(DateTime<Utc>),
        }
        let time = match Either::deserialize(d)? {
            Either::Seconds(s) => DateTime::from_timestamp(s, 0),
            Either::Text(t) => Some(t),
        };
        time.map(Time).ok_or_else(|| serde::de::Error::custom("time out of range"))
    }
}

/// A string, or one per language since GBFS 3.0.
#[derive(Deserialize)]
#[serde(untagged)]
enum Text {
    Plain(String),
    Localised(Vec<Localised>),
}

#[derive(Deserialize)]
struct Localised {
    text: String,
    language: String,
}

/// The first language that is there, else any.
const LANGUAGES: [&str; 2] = ["it", "en"];

/// Texts of a type or a price plan are repeated for every vehicle of an answer.
const MAX_TEXT_CHARS: usize = 500;

impl Text {
    /// `None` when empty.
    fn to_text(&self) -> Option<String> {
        let text = match self {
            Text::Plain(text) => text,
            Text::Localised(texts) => {
                let is_in = |t: &&Localised, l| t.language.split('-').next() == Some(l);
                let best = LANGUAGES.iter().find_map(|&l| texts.iter().find(|t| is_in(t, l)));
                &best.or(texts.first())?.text
            }
        };
        let text: String = text.trim().chars().take(MAX_TEXT_CHARS).collect();
        Some(text).filter(|t| !t.is_empty())
    }
}

/// A boolean, 0 or 1 in GBFS 1.x.
fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Bool(bool),
        Number(u8),
    }
    Ok(Option::<Flag>::deserialize(d)?.map(|f| match f {
        Flag::Bool(b) => b,
        Flag::Number(n) => n != 0,
    }))
}

#[derive(Deserialize)]
struct TypesData {
    vehicle_types: Vec<Lenient<TypeData>>,
}

#[derive(Deserialize)]
struct TypeData {
    vehicle_type_id: String,
    form_factor: String,
    propulsion_type: String,
    name: Option<Text>,
    default_pricing_plan_id: Option<String>,
    return_constraint: Option<String>,
}

#[derive(Deserialize)]
struct PlansData {
    plans: Vec<Lenient<PlanData>>,
}

#[derive(Deserialize)]
struct PlanData {
    plan_id: String,
    name: Option<Text>,
    description: Option<Text>,
}

#[derive(Deserialize)]
struct VehiclesData {
    /// GBFS 1.x and 2.x.
    bikes: Option<Vec<Lenient<VehicleData>>>,
    /// GBFS 3.0.
    vehicles: Option<Vec<Lenient<VehicleData>>>,
}

#[derive(Deserialize)]
struct VehicleData {
    /// GBFS 1.x and 2.x.
    bike_id: Option<String>,
    /// GBFS 3.0.
    vehicle_id: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default, deserialize_with = "flag")]
    is_reserved: Option<bool>,
    #[serde(default, deserialize_with = "flag")]
    is_disabled: Option<bool>,
    vehicle_type_id: Option<String>,
    current_range_meters: Option<f64>,
    station_id: Option<String>,
    pricing_plan_id: Option<String>,
    rental_uris: Option<Links>,
}

#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct StationsData<T> {
    stations: Vec<Lenient<T>>,
}

#[derive(Deserialize)]
struct StationData {
    station_id: String,
    name: Text,
    lat: f64,
    lon: f64,
    capacity: Option<u32>,
    #[serde(default, deserialize_with = "flag")]
    is_virtual_station: Option<bool>,
    rental_uris: Option<Links>,
}

#[derive(Deserialize)]
struct StatusData {
    station_id: String,
    /// GBFS 1.x and 2.x.
    num_bikes_available: Option<u32>,
    /// GBFS 3.0.
    num_vehicles_available: Option<u32>,
    num_docks_available: Option<u32>,
    vehicle_types_available: Option<Vec<TypeCount>>,
    vehicle_docks_available: Option<Vec<DockCount>>,
    #[serde(default, deserialize_with = "flag")]
    is_installed: Option<bool>,
    #[serde(default, deserialize_with = "flag")]
    is_renting: Option<bool>,
    #[serde(default, deserialize_with = "flag")]
    is_returning: Option<bool>,
}

#[derive(Deserialize)]
struct TypeCount {
    vehicle_type_id: String,
    count: u32,
}

#[derive(Deserialize)]
struct DockCount {
    vehicle_type_ids: Vec<String>,
    count: u32,
}

/// What a live document held.
struct Read<T> {
    /// When it was read, or its `last_updated` if that is older: an operator
    /// can go on serving old data.
    at: DateTime<Utc>,
    keep_until: DateTime<Utc>,
    items: Vec<T>,
}

/// The last documents of a system that could be read.
#[derive(Default)]
pub struct Documents {
    types: Option<Vec<TypeData>>,
    plans: Vec<PlanData>,
    zones: Option<Arc<Zones>>,
    station_information: Vec<StationData>,
    station_status: Option<Read<StatusData>>,
    vehicles: Option<Read<VehicleData>>,
}

/// The items that can be read; an error when there are some but none can.
fn readable<T>(items: Vec<Lenient<T>>) -> Result<Vec<T>, String> {
    let listed = items.len();
    let items: Vec<T> = items.into_iter().filter_map(|i| i.0).collect();
    if items.is_empty() && listed > 0 {
        return Err(format!("none of its {listed} entries can be read"));
    }
    Ok(items)
}

fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<(T, Duration), String> {
    let (data, ttl, _) = parse_live(body, Utc::now())?;
    Ok((data, ttl))
}

/// Also [`Read::at`] of a document read at `now`.
fn parse_live<T: DeserializeOwned>(
    body: &[u8],
    now: DateTime<Utc>,
) -> Result<(T, Duration, DateTime<Utc>), String> {
    let document: Envelope<T> = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let ttl = Duration::from_secs(document.ttl.0.unwrap_or(0).into());
    let at = document.last_updated.0.map_or(now, |t| t.0.min(now));
    Ok((document.data, ttl, at))
}

/// The URL of every document of the discovery document that is read, and its `ttl`.
pub fn parse_discovery(body: &[u8]) -> Result<(BTreeMap<Kind, String>, Duration), String> {
    #[derive(Deserialize)]
    struct Feeds {
        feeds: Vec<Feed>,
    }
    #[derive(Deserialize)]
    struct Feed {
        name: String,
        url: String,
    }
    let (data, ttl) = parse::<Value>(body)?;
    // One list per language before GBFS 3.0.
    let feeds = LANGUAGES
        .iter()
        .find_map(|l| data.get(l))
        .or_else(|| data.get("feeds").map(|_| &data))
        .or_else(|| data.as_object()?.values().next())
        .ok_or("it lists no documents")?;
    let feeds = Feeds::deserialize(feeds).map_err(|e| e.to_string())?.feeds;
    let urls = feeds.into_iter().filter_map(|f| Some((Kind::from_name(&f.name)?, f.url)));
    Ok((urls.collect(), ttl))
}

impl Documents {
    /// Replaces a document (not the discovery document) with one read at `now`.
    /// `lifetime` tells from its `ttl` how long it can be used if it is not
    /// read again. Returns when to read it again: after its `ttl`, or when one
    /// of its zones starts or ends. After an error the old one is still there.
    pub fn update(
        &mut self,
        kind: Kind,
        body: &[u8],
        now: DateTime<Utc>,
        lifetime: impl Fn(Duration) -> Duration,
    ) -> Result<Duration, String> {
        let ttl;
        match kind {
            Kind::Discovery => unreachable!("read by parse_discovery"),
            Kind::VehicleTypes => {
                let data: TypesData;
                (data, ttl) = parse(body)?;
                self.types = Some(readable(data.vehicle_types)?);
            }
            Kind::PricingPlans => {
                let data: PlansData;
                (data, ttl) = parse(body)?;
                self.plans = readable(data.plans)?;
            }
            Kind::Zones => {
                let (data, max_ttl) = parse::<zones::Data>(body)?;
                ttl = data.next_change(now).map_or(max_ttl, |change| change.min(max_ttl));
                let zones = data.into_zones(now);
                if self.zones.as_deref() != Some(&zones) {
                    self.zones = Some(Arc::new(zones));
                }
            }
            Kind::StationInformation => {
                let data: StationsData<StationData>;
                (data, ttl) = parse(body)?;
                self.station_information = readable(data.stations)?;
            }
            Kind::StationStatus => {
                let (data, at): (StationsData<StatusData>, _);
                (data, ttl, at) = parse_live(body, now)?;
                let items = readable(data.stations)?;
                self.station_status = Some(Read { at, keep_until: now + lifetime(ttl), items });
            }
            Kind::Vehicles => {
                let (data, at): (VehiclesData, _);
                (data, ttl, at) = parse_live(body, now)?;
                let items = data.vehicles.or(data.bikes).ok_or("it has no vehicles")?;
                let items = readable(items)?;
                self.vehicles = Some(Read { at, keep_until: now + lifetime(ttl), items });
            }
        }
        Ok(ttl)
    }

    /// Forgets a document the system no longer lists.
    pub fn remove(&mut self, kind: Kind) {
        match kind {
            Kind::Discovery => {}
            Kind::VehicleTypes => self.types = None,
            Kind::PricingPlans => self.plans.clear(),
            Kind::Zones => self.zones = None,
            Kind::StationInformation => self.station_information.clear(),
            Kind::StationStatus => self.station_status = None,
            Kind::Vehicles => self.vehicles = None,
        }
    }

    /// The system as the documents describe it. `lists_types`: it has a
    /// document of vehicle types, so nothing is shown until that is read.
    pub fn system(&self, spec: &SystemSpec, lists_types: bool, now: DateTime<Utc>) -> System {
        let is_ready = self.types.is_some() || !lists_types;
        let types = Types::new(self.types.as_deref().unwrap_or(&[]), &self.plans, spec, is_ready);

        let status = self.station_status.as_ref().filter(|s| is_ready && now < s.keep_until);
        let status: HashMap<&str, &StatusData> = status
            .map(|read| read.items.iter().map(|s| (s.station_id.as_str(), s)).collect())
            .unwrap_or_default();
        let mut stations: Vec<Station> = self
            .station_information
            .iter()
            .filter_map(|s| station(s, status.get(s.station_id.as_str())?, &types))
            .collect();
        stations.sort_by(|a, b| a.id.cmp(&b.id));
        stations.dedup_by(|a, b| a.id == b.id);

        let vehicles = self.vehicles.as_ref().filter(|v| is_ready && now < v.keep_until);
        let mut vehicles: Vec<Vehicle> = vehicles
            .map_or(&[][..], |read| &read.items)
            .iter()
            // Its station counts it, when the station is known.
            .filter(|v| v.station_id.is_none())
            .filter_map(|v| vehicle(v, &types, self.zones.as_deref()))
            .collect();
        vehicles.sort_by(|a, b| a.id.cmp(&b.id));
        vehicles.dedup_by(|a, b| a.id == b.id);

        let vehicle_points = vehicles.iter().map(|v| [v.lon, v.lat]);
        let station_points = stations.iter().map(|s| [s.lon, s.lat]);
        let updated_at = [
            self.vehicles.as_ref().map(|r| r.at),
            self.station_status.as_ref().map(|r| r.at),
        ];
        System {
            id: spec.id.clone(),
            name: spec.name.clone(),
            website: spec.website.clone(),
            licence: tm_contract::graph::Licence {
                name: spec.licence_name.clone(),
                url: spec.licence_url.clone(),
                attribution: spec.attribution.clone(),
            },
            modes: types.list.iter().map(|t| t.mode).collect(),
            bbox: extent(vehicle_points.clone().chain(station_points.clone())),
            updated_at: updated_at.into_iter().flatten().min(),
            vehicle_index: Index::new(vehicle_points),
            station_index: Index::new(station_points),
            types: types.list,
            vehicles,
            stations,
            zones: self.zones.clone(),
        }
    }
}

struct Types {
    list: Vec<VehicleType>,
    /// Index in `list` by id; `None` for a vehicle of no [`RentalMode`].
    by_id: HashMap<String, Option<usize>>,
    /// The type of what has none, or one that is not described.
    default: Option<usize>,
    prices: HashMap<String, Arc<str>>,
}

impl Types {
    fn new(types: &[TypeData], plans: &[PlanData], spec: &SystemSpec, is_ready: bool) -> Types {
        let price = |p: &PlanData| {
            let text = |t: &Option<Text>| t.as_ref().and_then(Text::to_text);
            let text = text(&p.description).or_else(|| text(&p.name))?;
            Some((p.plan_id.clone(), Arc::from(text)))
        };
        let prices: HashMap<String, Arc<str>> = plans.iter().filter_map(price).collect();
        let (mut list, mut by_id) = (Vec::new(), HashMap::new());
        for t in types {
            let mode = mode(&t.form_factor);
            by_id.insert(t.vehicle_type_id.clone(), mode.map(|_| list.len()));
            list.extend(mode.map(|mode| VehicleType {
                id: t.vehicle_type_id.clone(),
                mode,
                name: t.name.as_ref().and_then(Text::to_text),
                motorized: t.propulsion_type != "human",
                price: t.default_pricing_plan_id.as_ref().and_then(|p| prices.get(p)).cloned(),
                return_rule: t.return_constraint.as_deref().and_then(return_rule),
            }));
        }
        if types.is_empty() && is_ready {
            let mode = spec.mode.unwrap_or(RentalMode::Bicycle);
            list.push(VehicleType {
                id: String::new(),
                mode,
                name: None,
                motorized: mode != RentalMode::Bicycle,
                price: None,
                return_rule: None,
            });
        }
        let default = spec.mode.and_then(|mode| list.iter().position(|t| t.mode == mode));
        let default = default.or((!list.is_empty()).then_some(0));
        Types { list, by_id, default, prices }
    }

    /// Vehicles at a station; a system that does not say where they can be
    /// returned is taken to want them at a station.
    fn at_station(&self, type_idx: usize, count: u32) -> StationVehicles {
        let return_rule = self.list[type_idx].return_rule.unwrap_or(ReturnRule::AnyStation);
        StationVehicles { type_idx, count, return_rule }
    }

    fn get(&self, id: Option<&str>) -> Option<usize> {
        id.and_then(|id| self.by_id.get(id).copied()).unwrap_or(self.default)
    }
}

fn mode(form_factor: &str) -> Option<RentalMode> {
    Some(match form_factor {
        "bicycle" | "cargo_bicycle" => RentalMode::Bicycle,
        "scooter" | "scooter_standing" | "scooter_seated" => RentalMode::Scooter,
        "moped" => RentalMode::Moped,
        "car" => RentalMode::Car,
        _ => return None,
    })
}

fn return_rule(constraint: &str) -> Option<ReturnRule> {
    Some(match constraint {
        "free_floating" | "hybrid" => ReturnRule::Anywhere,
        "any_station" => ReturnRule::AnyStation,
        "roundtrip_station" => ReturnRule::SameStation,
        _ => return None,
    })
}

/// `None` when it cannot be rented now, or is nowhere.
fn vehicle(v: &VehicleData, types: &Types, zones: Option<&Zones>) -> Option<Vehicle> {
    if v.is_reserved == Some(true) || v.is_disabled == Some(true) {
        return None;
    }
    let (lat, lon) = (v.lat?, v.lon?);
    let type_idx = types.get(v.vehicle_type_id.as_deref())?;
    let kind = &types.list[type_idx];
    if zones.is_some_and(|z| !z.rules_at([lon, lat], &kind.id).start) {
        return None;
    }
    Some(Vehicle {
        id: v.vehicle_id.as_ref().or(v.bike_id.as_ref())?.clone(),
        lat,
        lon,
        type_idx,
        // It stands on the street, so it can be left there.
        return_rule: kind.return_rule.unwrap_or(ReturnRule::Anywhere),
        range_m: v.current_range_meters.map(|m| m as u32),
        links: v.rental_uris.clone().unwrap_or_default(),
        price: v.pricing_plan_id.as_ref().and_then(|p| types.prices.get(p)).cloned(),
    })
}

fn station(s: &StationData, status: &StatusData, types: &Types) -> Option<Station> {
    let is_installed = status.is_installed != Some(false);
    let listed: Vec<StationVehicles> = status
        .vehicle_types_available
        .iter()
        .flatten()
        .filter_map(|c| Some(types.at_station(types.get(Some(&c.vehicle_type_id))?, c.count)))
        .collect();
    let all_modes = || types.list.iter().map(|t| t.mode).collect::<Modes>();
    let count = status.num_vehicles_available.or(status.num_bikes_available).unwrap_or(0);
    let (vehicles, modes) = if !listed.is_empty() {
        let modes = listed.iter().map(|v| types.list[v.type_idx].mode).collect();
        (listed, modes)
    } else if count == 0 || status.vehicle_types_available.iter().flatten().next().is_some() {
        // None, or only of kinds that are not read.
        (Vec::new(), all_modes())
    } else {
        // Which types they are is not known.
        (vec![types.at_station(types.get(None)?, count)], all_modes())
    };

    let docks = status.vehicle_docks_available.iter().flatten();
    let free_docks_by_type: Vec<(usize, u32)> = docks
        .clone()
        .flat_map(|d| d.vehicle_type_ids.iter().map(move |id| (id, d.count)))
        .filter_map(|(id, count)| Some((types.get(Some(id))?, count)))
        .collect();
    let by_type = (!free_docks_by_type.is_empty()).then(|| docks.map(|d| d.count).fold(0, u32::saturating_add));
    // Some feeds report 0 for a station that has no docks at all, or a number out
    // of the air for a virtual one.
    let has_docks = by_type.is_some() || s.capacity.is_some_and(|c| c > 0);
    let is_virtual = s.is_virtual_station == Some(true);
    let free_docks =
        status.num_docks_available.or(by_type).filter(|&n| has_docks || n > 0 && !is_virtual);
    Some(Station {
        id: s.station_id.clone(),
        name: s.name.to_text().unwrap_or_default(),
        lat: s.lat,
        lon: s.lon,
        vehicles,
        modes,
        free_docks,
        free_docks_by_type,
        is_renting: is_installed && status.is_renting != Some(false),
        is_returning: is_installed && status.is_returning != Some(false),
        links: s.rental_uris.clone().unwrap_or_default(),
    })
}
