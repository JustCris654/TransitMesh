//! Geofencing zones of a system: where rides may not start, end or pass.

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer};
use tm_contract::Bbox;

use super::gbfs::Time;
use crate::geo::extent;

/// What a ride may do at a place. `start` and `end` are about vehicles outside
/// stations: a ride can always start and end at a station.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RideRules {
    pub start: bool,
    pub end: bool,
    pub through: bool,
}

impl RideRules {
    pub const UNRESTRICTED: RideRules = RideRules { start: true, end: true, through: true };
}

/// The zones that apply when they are read.
#[derive(Debug, PartialEq)]
pub struct Zones {
    /// In the order of the document: where they overlap the first one that has
    /// a rule for the type wins.
    pub zones: Vec<Zone>,
    /// `global_rules` of GBFS 3.0.
    elsewhere: Vec<Rule>,
}

#[derive(Debug, PartialEq)]
pub struct Zone {
    pub bbox: Bbox,
    /// GeoJSON MultiPolygon.
    pub polygons: Vec<Polygon>,
    pub rules: Vec<Rule>,
}

/// Rings of `[lon, lat]`: the outline, then the holes.
type Polygon = Vec<Vec<[f64; 2]>>;

#[derive(Debug, PartialEq)]
pub struct Rule {
    /// [`super::VehicleType::id`]. Empty: all types.
    pub type_ids: Vec<String>,
    pub ride: RideRules,
    /// Forbids nothing, or only to leave the vehicle outside a station.
    is_service_area: bool,
}

/// The first rule for the type wins.
fn rule_for<'a>(rules: &'a [Rule], type_id: &str) -> Option<&'a Rule> {
    rules
        .iter()
        .find(|r| r.type_ids.is_empty() || r.type_ids.iter().any(|id| id == type_id))
}

impl Zones {
    /// The rules at `[lon, lat]` for a vehicle of this type
    /// ([`super::VehicleType::id`]).
    ///
    /// It tests every zone whose box holds the point against its outline, and
    /// an outline can have thousands of points: compute it once per place and
    /// zones, not once per step of a search.
    pub fn rules_at(&self, point: [f64; 2], type_id: &str) -> RideRules {
        // Of overlapping zones the first in the document wins.
        self.zones
            .iter()
            .filter(|z| z.contains(point))
            .find_map(|z| z.rule(type_id))
            .map_or_else(|| self.rules_elsewhere(type_id), |r| r.ride)
    }

    /// The rules outside every zone: the global ones, but a ride cannot end
    /// there when some zone allows every ride. Such a zone forbids nothing, so
    /// operators draw it only to show the area they serve, also when their
    /// global rules allow everything.
    pub fn rules_elsewhere(&self, type_id: &str) -> RideRules {
        let mut ride = rule_for(&self.elsewhere, type_id).map_or(RideRules::UNRESTRICTED, |r| r.ride);
        let mut in_zones = self.zones.iter().filter_map(|z| z.rule(type_id));
        if in_zones.any(|r| r.is_service_area) {
            ride.end = false;
        }
        ride
    }
}

impl Zone {
    /// The first rule for a vehicle of this type.
    pub fn rule(&self, type_id: &str) -> Option<&Rule> {
        rule_for(&self.rules, type_id)
    }

    pub fn contains(&self, [lon, lat]: [f64; 2]) -> bool {
        let [min_lon, min_lat, max_lon, max_lat] = self.bbox;
        (min_lon..=max_lon).contains(&lon)
            && (min_lat..=max_lat).contains(&lat)
            // A point in a hole is inside two rings.
            && self.polygons.iter().any(|rings| {
                rings.iter().filter(|ring| ring_contains(ring, [lon, lat])).count() % 2 == 1
            })
    }
}

fn ring_contains(ring: &[[f64; 2]], [lon, lat]: [f64; 2]) -> bool {
    let crossings = ring.windows(2).filter(|w| {
        let ([ax, ay], [bx, by]) = (w[0], w[1]);
        (ay > lat) != (by > lat) && lon < ax + (lat - ay) / (by - ay) * (bx - ax)
    });
    crossings.count() % 2 == 1
}

/// `data` of `geofencing_zones.json`.
#[derive(Deserialize)]
pub struct Data {
    geofencing_zones: Features,
    #[serde(default)]
    global_rules: Vec<RuleData>,
}

/// All of them, or the document is not used: without one zone the others could
/// allow what it forbids.
#[derive(Deserialize)]
struct Features {
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    geometry: Shape,
    properties: Properties,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
enum Shape {
    Polygon(Vec<Vec<Position>>),
    MultiPolygon(Vec<Vec<Vec<Position>>>),
}

/// `[lon, lat]`, and maybe an altitude, also in one point of many.
struct Position([f64; 2]);

impl<'de> Deserialize<'de> for Position {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Position, D::Error> {
        match Vec::<f64>::deserialize(d)?[..] {
            [lon, lat, ..] => Ok(Position([lon, lat])),
            _ => Err(serde::de::Error::custom("a position needs two numbers")),
        }
    }
}

#[derive(Deserialize)]
struct Properties {
    start: Option<Time>,
    end: Option<Time>,
    #[serde(default)]
    rules: Vec<RuleData>,
}

#[derive(Deserialize)]
struct RuleData {
    /// GBFS 2.x.
    vehicle_type_id: Option<Vec<String>>,
    /// GBFS 3.0.
    vehicle_type_ids: Option<Vec<String>>,
    /// GBFS 2.x, start and end.
    ride_allowed: Option<bool>,
    /// GBFS 3.0.
    ride_start_allowed: Option<bool>,
    ride_end_allowed: Option<bool>,
    ride_through_allowed: Option<bool>,
    /// Vehicles can be left only at stations.
    station_parking: Option<bool>,
    maximum_speed_kph: Option<f64>,
}

impl From<RuleData> for Rule {
    fn from(r: RuleData) -> Rule {
        let both = r.ride_allowed.unwrap_or(true);
        let mut ride = RideRules {
            start: r.ride_start_allowed.unwrap_or(both),
            end: r.ride_end_allowed.unwrap_or(both),
            through: r.ride_through_allowed.unwrap_or(true),
        };
        // A zone with a speed limit restricts, it does not say where to stay.
        let is_service_area = ride == RideRules::UNRESTRICTED && r.maximum_speed_kph.is_none();
        ride.end &= r.station_parking != Some(true);
        Rule {
            type_ids: r.vehicle_type_ids.or(r.vehicle_type_id).unwrap_or_default(),
            ride,
            is_service_area,
        }
    }
}

impl Data {
    /// Time until the next zone starts or ends.
    pub fn next_change(&self, now: DateTime<Utc>) -> Option<Duration> {
        let zones = self.geofencing_zones.features.iter().map(|f| &f.properties);
        let times = zones.flat_map(|p| [&p.start, &p.end]).flatten();
        times.filter_map(|t| (t.0 - now).to_std().ok()).min()
    }

    pub fn into_zones(self, now: DateTime<Utc>) -> Zones {
        let zones = self.geofencing_zones.features.into_iter().filter_map(|f| {
            let is_active = f.properties.start.is_none_or(|t| t.0 <= now)
                && f.properties.end.is_none_or(|t| now < t.0);
            let polygons = match f.geometry {
                Shape::Polygon(p) => vec![p],
                Shape::MultiPolygon(p) => p,
            };
            let ring = |r: Vec<Position>| r.into_iter().map(|p| p.0).collect();
            let polygon = |p: Vec<Vec<Position>>| p.into_iter().map(ring).collect();
            let polygons: Vec<Polygon> = polygons.into_iter().map(polygon).collect();
            let bbox = extent(polygons.iter().flatten().flatten().copied())?;
            let rules = f.properties.rules.into_iter().map(Rule::from).collect();
            is_active.then_some(Zone { bbox, polygons, rules })
        });
        Zones {
            zones: zones.collect(),
            elsewhere: self.global_rules.into_iter().map(Rule::from).collect(),
        }
    }
}
