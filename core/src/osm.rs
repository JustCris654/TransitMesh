//! Reads an OSM PBF extract into the usable ways and the points they join.

use std::path::Path;

use osmpbf::{Blob, BlobDecode, BlobReader, Element, PrimitiveBlock};
use rayon::prelude::*;
use tm_contract::Bbox;

use crate::access::{Access, Cycling, Oneway, Road};
use crate::geo::round_e7;

/// Blobs decoded at a time: enough to keep every core busy, few enough that
/// the file is never in memory as a whole.
const BLOBS_PER_BATCH: usize = 256;

/// `[lon, lat]` in 1e-7 degrees, the PBF precision.
pub type PointE7 = [i32; 2];

/// A way reference to a node that is not in the extract.
pub const MISSING: u32 = u32::MAX;

/// The ways of an OSM extract that somebody may walk, ride or drive on, before
/// graph construction.
#[derive(Debug, Clone, Default)]
pub struct RawOsm {
    /// Every node in the file (ways may reference only some).
    pub points: Vec<PointE7>,
    /// Points of the ways, one way after the other, as indices into `points` or
    /// [`MISSING`].
    pub refs: Vec<u32>,
    /// End of each way in `refs`.
    pub way_ends: Vec<u32>,
    /// Attributes of each way, seen along its points.
    pub way_access: Vec<Access>,
    /// Header bbox of the extract (the clip bbox), when present.
    pub bbox: Option<Bbox>,
}

impl RawOsm {
    pub fn push_way(&mut self, access: Access, refs: impl IntoIterator<Item = u32>) {
        self.refs.extend(refs);
        let end = u32::try_from(self.refs.len()).expect("more than 2^32 way references");
        self.way_ends.push(end);
        self.way_access.push(access);
    }
}

/// What one PBF blob holds, with OSM node ids.
#[derive(Default)]
struct Block {
    ids: Vec<i64>,
    points: Vec<PointE7>,
    ways: Vec<(Access, Vec<i64>)>,
    bbox: Option<Bbox>,
}

const NON_WALKABLE_HIGHWAYS: &[&str] = &[
    "motorway",
    "motorway_link",
    "construction",
    "proposed",
    "planned",
    "abandoned",
    "disused",
    "razed",
    "raceway",
    "bus_guideway",
    "escape",
    "via_ferrata",
    "no",
];

/// Whether a way with these tags can be walked on (in both directions).
///
/// `highway` must be present and not motorway-like; `foot` wins over `access`
/// and over `motorroad=yes`, which bans pedestrians from any class of road.
pub fn is_walkable<'a>(tags: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
    let (mut highway, mut foot, mut access, mut is_motorroad) = (None, None, None, false);
    for (key, value) in tags {
        match key {
            "highway" => highway = Some(value),
            "foot" => foot = Some(value),
            "access" => access = Some(value),
            "motorroad" => is_motorroad = value == "yes",
            _ => {}
        }
    }
    let Some(highway) = highway else { return false };
    if NON_WALKABLE_HIGHWAYS.contains(&highway) {
        return false;
    }
    match foot {
        Some("no" | "private" | "use_sidepath" | "discouraged") => return false,
        Some("yes" | "designated" | "permissive" | "destination" | "customers") => return true,
        _ => {}
    }
    !is_motorroad && !matches!(access, Some("no" | "private"))
}

/// The attributes of a way with these tags.
///
/// A mode's own tag wins over the general ones (`motorcar`, `motor_vehicle`,
/// `vehicle`, `access`; `bicycle`, `vehicle`, `access`). Private streets are
/// closed; those for local traffic only are slow for cars, so that through
/// traffic keeps off them.
pub fn way_access<'a>(tags: impl IntoIterator<Item = (&'a str, &'a str)> + Clone) -> Access {
    let foot = is_walkable(tags.clone());
    let mut t = VehicleTags::default();
    for (key, value) in tags {
        t.read(key, value);
    }
    let class = t.highway.strip_suffix("_link").unwrap_or(t.highway);
    // Elsewhere the sign is rare, and it says nothing against a car stopping.
    t.bars_mopeds &= class == "trunk";
    let car_only = class == "motorway" || t.is_motorroad;
    let (road, limit) = t.road(class, car_only);
    let mut cycling = t.cycling(class, car_only, limit);
    if cycling <= Cycling::Push {
        // Pushing a bicycle is walking, but nobody does it along a trunk road.
        cycling = if foot && class != "steps" && class != "trunk" {
            Cycling::Push
        } else {
            Cycling::No
        };
    }
    let oneway = match (road, t.oneway_bicycle) {
        (Road::CLOSED, Some(own)) => own,
        _ => t.oneway,
    };
    let is_oneway = match oneway {
        "yes" | "true" | "1" => Oneway::Along,
        "-1" | "reverse" => Oneway::Against,
        "" if t.is_roundabout || t.highway == "motorway" => Oneway::Along,
        _ => Oneway::No,
    };
    let cycles_both_ways = t.cycles_against || t.oneway_bicycle == Some("no");
    Access::new(foot, cycling, road, is_oneway, cycles_both_ways)
}

/// The tags that matter to vehicles; empty when missing.
#[derive(Default)]
struct VehicleTags<'a> {
    highway: &'a str,
    access: &'a str,
    vehicle: &'a str,
    motor_vehicle: &'a str,
    motorcar: &'a str,
    bicycle: &'a str,
    oneway: &'a str,
    oneway_bicycle: Option<&'a str>,
    surface: &'a str,
    tracktype: &'a str,
    maxspeed: &'a str,
    /// Where the limit comes from, such as `IT:urban`.
    limit_type: &'a str,
    is_motorroad: bool,
    is_roundabout: bool,
    is_hiking_trail: bool,
    bars_mopeds: bool,
    /// Lit or with a sidewalk: a road in a town.
    looks_urban: bool,
    has_cycle_lane: bool,
    /// Bicycles have a way against the oneway.
    cycles_against: bool,
}

const ROUGH_SURFACES: &[&str] = &[
    "unpaved",
    "ground",
    "dirt",
    "earth",
    "grass",
    "gravel",
    "pebblestone",
    "stone",
    "rock",
    "sand",
    "mud",
    "unhewn_cobblestone",
];

impl<'a> VehicleTags<'a> {
    fn read(&mut self, key: &str, value: &'a str) {
        match key {
            "highway" => self.highway = value,
            "access" => self.access = value,
            "vehicle" => self.vehicle = value,
            "motor_vehicle" => self.motor_vehicle = value,
            "motorcar" => self.motorcar = value,
            "bicycle" => self.bicycle = value,
            "oneway" => self.oneway = value,
            "oneway:bicycle" => self.oneway_bicycle = Some(value),
            "surface" => self.surface = value,
            "tracktype" => self.tracktype = value,
            "maxspeed" => self.maxspeed = value,
            "maxspeed:type" | "source:maxspeed" | "zone:traffic" if value.starts_with("IT:") => {
                self.limit_type = value
            }
            "motorroad" => self.is_motorroad = value == "yes",
            "junction" => self.is_roundabout = matches!(value, "roundabout" | "circular"),
            "sac_scale" => self.is_hiking_trail = true,
            "moped" => self.bars_mopeds = value == "no",
            "lit" => self.looks_urban |= value == "yes",
            "sidewalk" => self.looks_urban |= matches!(value, "both" | "left" | "right"),
            "cycleway" | "cycleway:both" | "cycleway:left" | "cycleway:right" => {
                self.cycles_against |= value.starts_with("opposite");
                self.has_cycle_lane |= matches!(value, "lane" | "track" | "opposite_track");
            }
            "cycleway:left:oneway" | "cycleway:right:oneway" => {
                self.cycles_against |= matches!(value, "no" | "-1")
            }
            _ => {}
        }
    }

    /// Kind of road for motor traffic, with the speed limit when it is known.
    fn road(&self, class: &str, car_only: bool) -> (Road, Option<u8>) {
        let limit = self.limit();
        // Speed limit where it is not tagged, and what the road itself allows.
        let (default_limit, top_kmh) = match class {
            "motorway" if self.highway == "motorway" => (130, 130),
            "trunk" | "motorway" if self.highway.ends_with("_link") => (60, 130),
            "trunk" if car_only => (110, 130),
            "trunk" => (90, 130),
            "primary" | "secondary" if self.looks_urban => (50, 75),
            "primary" | "secondary" => (70, 75),
            "tertiary" => (50, 58),
            "unclassified" | "road" => (50, 48),
            "residential" => (50, 24),
            "service" => (50, 15),
            "living_street" => (10, 10),
            _ => return (Road::CLOSED, limit),
        };
        let keys = [
            self.motorcar,
            self.motor_vehicle,
            self.vehicle,
            self.access,
            "yes",
        ];
        let local = match keys.into_iter().find(|v| !v.is_empty()) {
            Some("yes" | "designated" | "permissive" | "official" | "unknown") => false,
            Some("destination" | "customers") => true,
            _ => return (Road::CLOSED, limit),
        };
        let mean_kmh = match limit.unwrap_or(default_limit) {
            0..=10 => 10,
            11..=20 => 15,
            21..=30 => 24,
            31..=40 => 30,
            41..=50 => 35,
            51..=60 => 48,
            61..=70 => 58,
            71..=80 => 66,
            81..=90 => 75,
            91..=100 => 88,
            101..=110 => 100,
            _ => 115,
        };
        let kmh = if local { 10 } else { mean_kmh.min(top_kmh) };
        (Road::new(kmh, car_only || self.bars_mopeds), limit)
    }

    /// Speed limit in km/h from the tags.
    fn limit(&self) -> Option<u8> {
        let named = |value: &str| match value.strip_prefix("IT:")? {
            "urban" => Some(50),
            "rural" => Some(90),
            "motorway" => Some(130),
            "zone30" | "zone:30" => Some(30),
            _ => None,
        };
        self.maxspeed
            .parse()
            .ok()
            .or_else(|| named(self.maxspeed))
            .or_else(|| named(self.limit_type))
    }

    /// Riding a bicycle, not above [`Cycling::Push`] where it is not allowed.
    fn cycling(&self, class: &str, car_only: bool, limit: Option<u8>) -> Cycling {
        let is_invited = matches!(
            self.bicycle,
            "yes" | "designated" | "permissive" | "official" | "destination" | "customers"
        );
        let general = if self.vehicle.is_empty() {
            self.access
        } else {
            self.vehicle
        };
        let is_barred = if self.bicycle.is_empty() {
            !matches!(
                general,
                "" | "yes"
                    | "designated"
                    | "permissive"
                    | "official"
                    | "unknown"
                    | "destination"
                    | "customers"
            )
        } else {
            !is_invited && self.bicycle != "unknown"
        };
        let is_rough = ROUGH_SURFACES.contains(&self.surface);
        let is_ridden = match class {
            "cycleway" | "primary" | "secondary" | "tertiary" | "unclassified" | "road"
            | "residential" | "living_street" | "service" => !car_only || is_invited,
            "track" => true,
            "path" => !self.is_hiking_trail || is_invited,
            "motorway" | "trunk" | "footway" | "pedestrian" | "bridleway" | "corridor"
            | "platform" => is_invited,
            _ => false,
        };
        if is_barred || !is_ridden {
            return Cycling::Push;
        }
        let is_paved = !is_rough && !self.surface.is_empty();
        let is_slow = match class {
            "track" => !is_paved && self.tracktype != "grade1",
            "path" => !is_paved && self.bicycle != "designated",
            "pedestrian" => true,
            "cycleway" | "footway" => is_rough,
            _ => is_rough || (limit.is_some_and(|l| l >= 70) && !self.has_cycle_lane),
        };
        if is_slow {
            Cycling::Slow
        } else {
            Cycling::Free
        }
    }
}

/// Reads `path`, decoding blobs in parallel. Keeps all nodes and the usable
/// ways. The file must be sorted by type and id, as extracts are.
pub fn read_pbf(path: &Path) -> Result<RawOsm, String> {
    let error = |e: osmpbf::Error| format!("{}: {e}", path.display());
    let mut blobs = BlobReader::from_path(path).map_err(error)?;
    let mut raw = RawOsm::default();
    let mut ids: Vec<i64> = Vec::new();
    loop {
        let batch = blobs
            .by_ref()
            .take(BLOBS_PER_BATCH)
            .collect::<Result<Vec<Blob>, _>>()
            .map_err(error)?;
        if batch.is_empty() {
            return Ok(raw);
        }
        let mut blocks = batch
            .into_par_iter()
            .map(|blob| match blob.decode()? {
                BlobDecode::OsmHeader(header) => Ok(Block {
                    bbox: header
                        .bbox()
                        .map(|b| [b.left, b.bottom, b.right, b.top].map(round_e7)),
                    ..Block::default()
                }),
                BlobDecode::OsmData(block) => Ok(read_block(&block)),
                BlobDecode::Unknown(_) => Ok(Block::default()),
            })
            .collect::<Result<Vec<Block>, _>>()
            .map_err(error)?;
        for block in &mut blocks {
            let first = ids.len().saturating_sub(1);
            ids.append(&mut block.ids);
            if !ids[first..].is_sorted() || (ids.len() > first + 1 && !raw.way_ends.is_empty()) {
                return Err(format!(
                    "{}: not sorted by type and id (see `osmium sort`)",
                    path.display()
                ));
            }
            raw.points.append(&mut block.points);
            raw.bbox = raw.bbox.or(block.bbox);
        }
        let ways: Vec<Vec<(Access, Vec<u32>)>> = blocks
            .into_par_iter()
            .map(|block| {
                let ways = block.ways.iter();
                ways.map(|(access, way)| (*access, node_indices(&ids, way)))
                    .collect()
            })
            .collect();
        for (access, way) in ways.into_iter().flatten() {
            raw.push_way(access, way);
        }
    }
}

fn read_block(block: &PrimitiveBlock) -> Block {
    let mut out = Block::default();
    block.for_each_element(|element| match element {
        Element::DenseNode(n) => {
            out.ids.push(n.id());
            out.points.push([n.decimicro_lon(), n.decimicro_lat()]);
        }
        Element::Node(n) => {
            out.ids.push(n.id());
            out.points.push([n.decimicro_lon(), n.decimicro_lat()]);
        }
        Element::Way(w) if w.raw_refs().len() >= 2 => {
            let access = way_access(w.tags());
            if access.is_open() {
                out.ways.push((access, w.refs().collect()));
            }
        }
        _ => {}
    });
    out
}

/// Positions of the nodes of `way` in the sorted `ids`.
fn node_indices(ids: &[i64], way: &[i64]) -> Vec<u32> {
    let mut next = 0;
    way.iter()
        .map(|id| {
            // Nodes drawn together have consecutive ids.
            if ids.get(next) != Some(id) {
                match ids.binary_search(id) {
                    Ok(i) => next = i,
                    Err(_) => return MISSING,
                }
            }
            next += 1;
            next as u32 - 1
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walkability_rules() {
        assert!(is_walkable([("highway", "residential")]));
        assert!(is_walkable([
            ("highway", "footway"),
            ("access", "no"),
            ("foot", "yes")
        ]));
        assert!(is_walkable([("highway", "trunk")]));
        assert!(!is_walkable([("name", "Via Piave")]));
        assert!(!is_walkable([("highway", "motorway")]));
        assert!(!is_walkable([("highway", "primary"), ("foot", "no")]));
        assert!(!is_walkable([
            ("highway", "service"),
            ("access", "private")
        ]));
        assert!(!is_walkable([("highway", "primary"), ("motorroad", "yes")]));
        assert!(is_walkable([
            ("highway", "trunk"),
            ("motorroad", "yes"),
            ("foot", "yes")
        ]));
    }

    /// Use of a way by every profile, along it and against it.
    #[test]
    fn vehicle_rules() {
        use crate::access::{Profile, Use, Use::*};
        // Tags, then bicycle, scooter, moped and car.
        type Rule<'a> = (&'a str, [[Use; 2]; 4]);
        const SHUT: [Use; 2] = [No; 2];
        const PUSH: [Use; 2] = [Push; 2];
        const CYCLE: [Use; 2] = [Ride(15); 2];
        const SLOW: [Use; 2] = [Ride(10); 2];
        let both = |kmh| [Ride(kmh); 2];
        let along = |kmh| [Ride(kmh), No];
        let rules: &[Rule] = &[
            ("highway=residential", [CYCLE, CYCLE, both(24), both(24)]),
            ("highway=residential maxspeed=20", [CYCLE, CYCLE, both(15), both(15)]),
            // Oneways: with a bicycle in hand against them, or on a lane.
            (
                "highway=residential oneway=yes",
                [[Ride(15), Push], [Ride(15), Push], along(24), along(24)],
            ),
            (
                "highway=residential oneway=-1 foot=no",
                [[No, Ride(15)], [No, Ride(15)], [No, Ride(24)], [No, Ride(24)]],
            ),
            (
                "highway=residential oneway=yes oneway:bicycle=no",
                [CYCLE, [Ride(15), Push], along(24), along(24)],
            ),
            (
                "highway=tertiary oneway=yes cycleway=opposite_lane",
                [CYCLE, [Ride(15), Push], along(35), along(35)],
            ),
            (
                "highway=tertiary junction=roundabout",
                [[Ride(15), Push], [Ride(15), Push], along(35), along(35)],
            ),
            ("highway=cycleway foot=no", [CYCLE, CYCLE, SHUT, SHUT]),
            (
                "highway=cycleway oneway=yes",
                [[Ride(15), Push], [Ride(15), Push], SHUT, SHUT],
            ),
            // Pedestrians.
            ("highway=pedestrian", [PUSH, PUSH, SHUT, SHUT]),
            ("highway=pedestrian motor_vehicle=destination", [PUSH, PUSH, SHUT, SHUT]),
            ("highway=pedestrian bicycle=yes", [SLOW, PUSH, SHUT, SHUT]),
            ("highway=footway bicycle=designated", [CYCLE, CYCLE, SHUT, SHUT]),
            ("highway=steps bicycle=yes", [SHUT; 4]),
            ("highway=residential bicycle=dismount", [PUSH, PUSH, both(24), both(24)]),
            // Fast and rough roads.
            ("highway=secondary maxspeed=50", [CYCLE, CYCLE, both(35), both(35)]),
            ("highway=secondary maxspeed=70", [SLOW, PUSH, both(40), both(58)]),
            ("highway=secondary maxspeed=70 cycleway:right=lane", [CYCLE, PUSH, both(40), both(58)]),
            ("highway=primary source:maxspeed=IT:rural", [SLOW, PUSH, both(40), both(75)]),
            ("highway=track surface=ground", [SLOW, PUSH, SHUT, SHUT]),
            ("highway=trunk", [SHUT, SHUT, both(40), both(75)]),
            ("highway=trunk motorroad=yes", [SHUT, SHUT, SHUT, both(100)]),
            ("highway=motorway", [SHUT, SHUT, SHUT, along(115)]),
            ("highway=motorway_link oneway=yes maxspeed=40", [SHUT, SHUT, SHUT, along(30)]),
            ("highway=motorway_link oneway=yes maxspeed=60", [SHUT, SHUT, SHUT, along(48)]),
            ("highway=trunk moped=no", [SHUT, SHUT, SHUT, both(75)]),
            ("highway=trunk mofa=no moped=yes", [SHUT, SHUT, both(40), both(75)]),
            ("highway=residential maxspeed=30 moped=no", [CYCLE, CYCLE, both(24), both(24)]),
            // Access: the tag of the mode wins.
            ("highway=service access=private", [SHUT; 4]),
            ("highway=residential access=no bicycle=yes", [[Ride(15); 2], [Ride(15); 2], SHUT, SHUT]),
            ("highway=residential motor_vehicle=permit", [CYCLE, CYCLE, SHUT, SHUT]),
            ("highway=residential vehicle=no motorcar=yes", [PUSH, PUSH, both(24), both(24)]),
            ("highway=residential motor_vehicle=destination", [CYCLE, CYCLE, both(10), both(10)]),
            ("highway=construction", [SHUT; 4]),
        ];
        for (tags, expected) in rules {
            let access = way_access(tags.split(' ').map(|tag| tag.split_once('=').unwrap()));
            let found = Profile::ALL.map(|p| [p.on(access), p.on(access.reversed())]);
            assert_eq!(found, *expected, "{tags}");
        }
    }
}
