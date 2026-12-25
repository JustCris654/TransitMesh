//! Reads an OSM PBF extract into the usable ways and the points they join.

use std::collections::HashMap;
use std::path::Path;

use osmpbf::{Blob, BlobDecode, BlobReader, Element, PrimitiveBlock};
use rayon::prelude::*;
use tm_contract::Bbox;

use crate::access::{Access, Cycling, Oneway, Road};
use crate::geo::round_e7;
use crate::no_bicycles::NoBicycles;
use crate::way::{Kind, NameIndex, Names, Way};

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
    /// What each way is, with its name in `names`.
    pub way_info: Vec<Way>,
    pub names: Names,
    /// Points that are a crossing with traffic lights
    /// ([`Kind::SignalCrossing`]) or a lift ([`Kind::Elevator`]).
    pub marks: Vec<(u32, Kind)>,
    /// Header bbox of the extract (the clip bbox), when present.
    pub bbox: Option<Bbox>,
    /// Where the streets have no bicycles, apart from what their tags say.
    pub no_bicycles: NoBicycles,
}

/// Barrier node, index of its link, and access with only motor barriers applied.
type Gate = (u32, usize, Access);

impl RawOsm {
    pub fn push_way(&mut self, access: Access, way: Way, refs: impl IntoIterator<Item = u32>) {
        self.refs.extend(refs);
        let end = u32::try_from(self.refs.len()).expect("more than 2^32 way references");
        self.way_ends.push(end);
        self.way_access.push(access);
        self.way_info.push(way);
    }

    /// Split each barrier into two points joined only for those who may pass.
    fn push_barred_way(
        &mut self,
        access: Access,
        way: Way,
        mut refs: &[u32],
        barriers: &[(usize, Access)],
        gates: &mut Vec<Gate>,
    ) {
        let mut first = None;
        let mut passed = 0;
        for &(at, link) in barriers {
            let (before, after) = refs.split_at(at - passed);
            let beyond = self.points.len() as u32;
            self.points.push(self.points[after[0] as usize]);
            let (near, far) = if after.len() > 1 {
                (after[0], beyond)
            } else {
                // The barrier is where this way meets the next one.
                (beyond, after[0])
            };
            if !(first.is_none() && before.is_empty()) {
                let part = first.into_iter().chain(before.iter().copied()).chain([near]);
                self.push_way(access, way, part);
            }
            let open = if link.is_road() {
                access
            } else {
                access.without_road()
            };
            if link != open {
                gates.push((after[0], self.way_access.len(), open));
            }
            self.push_way(link, way, [near, far]);
            first = Some(far);
            refs = &after[1..];
            passed = at + 1;
        }
        if !refs.is_empty() {
            self.push_way(access, way, first.into_iter().chain(refs.iter().copied()));
        }
    }

    /// A closed gate must not strand people inside an area. Join the parts
    /// reachable without gates, then keep just enough links to get out.
    fn keep_exits(&mut self, gates: &[Gate], usable: impl Fn(Access) -> bool) {
        let shut = |&&(_, way, open): &&Gate| usable(open) && !usable(self.way_access[way]);
        let closed: Vec<_> = gates.iter().filter(shut).collect();
        if closed.is_empty() {
            return;
        }
        let mut parent: Vec<u32> = (0..self.points.len() as u32).collect();
        fn root(parent: &mut [u32], mut i: u32) -> u32 {
            while parent[i as usize] != i {
                let next = parent[i as usize];
                parent[i as usize] = parent[next as usize];
                i = parent[i as usize];
            }
            i
        }
        let mut join = |a, b| {
            let (a, b) = (root(&mut parent, a), root(&mut parent, b));
            parent[a as usize] = b;
            a != b
        };
        let mut start = 0;
        for (&end, &access) in self.way_ends.iter().zip(&self.way_access) {
            if usable(access) {
                for pair in self.refs[start..end as usize].windows(2) {
                    if !pair.contains(&MISSING) {
                        join(pair[0], pair[1]);
                    }
                }
            }
            start = end as usize;
        }
        for &(_, way, open) in closed {
            let end = self.way_ends[way] as usize;
            if join(self.refs[end - 2], self.refs[end - 1]) {
                self.way_access[way] = open;
            }
        }
    }
}

/// What one PBF blob holds, with OSM node ids.
#[derive(Default)]
struct Block {
    ids: Vec<i64>,
    points: Vec<PointE7>,
    /// Positions in `points` of barriers, with who may pass.
    barriers: Vec<(u32, Access)>,
    /// As [`RawOsm::marks`].
    marks: Vec<(u32, Kind)>,
    /// With the names in `names`.
    ways: Vec<(Access, Way, Vec<i64>)>,
    names: NameIndex,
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
        Some(
            "no" | "private" | "use_sidepath" | "discouraged" | "permit" | "forestry"
            | "agricultural" | "delivery",
        ) => false,
        Some("yes" | "designated" | "permissive" | "official" | "destination" | "customers") => {
            true
        }
        _ => !is_motorroad && !matches!(access, Some("no" | "private")),
    }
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
    let [forward, backward] = t.directional.map(|tags| t.motor_access(tags));
    let access = match (forward, backward) {
        (Some(MotorAccess::Closed), other) | (other, Some(MotorAccess::Closed)) => other,
        (Some(MotorAccess::Local), Some(MotorAccess::Local)) => Some(MotorAccess::Local),
        // One way it is for local traffic: that counts where nobody drives the other way.
        _ => match t.oneway {
            "yes" | "true" | "1" => forward,
            "-1" | "reverse" => backward,
            _ => None,
        },
    };
    let (mut road, limit) = t.road(class, car_only, access.unwrap_or(MotorAccess::Open));
    let mut cycling = t.cycling(class, car_only, limit);
    if cycling <= Cycling::Push {
        // Pushing a bicycle is walking, but nobody does it along a trunk road, and on
        // stairs only where the map says that one may.
        let is_way_to_push = class != "trunk" && (class != "steps" || t.bicycle == "dismount");
        cycling = if foot && is_way_to_push && !t.bars_pushing {
            Cycling::Push
        } else {
            Cycling::No
        };
    }
    let oneway = match (road, t.oneway_bicycle) {
        (Road::CLOSED, Some(own)) => own,
        _ => t.oneway,
    };
    let mut is_oneway = match oneway {
        "yes" | "true" | "1" => Oneway::Along,
        "-1" | "reverse" => Oneway::Against,
        "" if t.is_roundabout || t.highway == "motorway" => Oneway::Along,
        _ => Oneway::No,
    };
    let mut cycles_both_ways = t.cycles_against || t.oneway_bicycle == Some("no");
    if road != Road::CLOSED {
        let closed = [forward, backward].map(|a| a == Some(MotorAccess::Closed));
        match (is_oneway, closed) {
            (Oneway::Along, [true, _]) | (Oneway::Against, [_, true]) => road = Road::CLOSED,
            (Oneway::No, [true, false] | [false, true]) => {
                let [_, _, vehicle, access] = t.directional[usize::from(closed[1])];
                // A motor restriction alone leaves bicycles free to go both ways.
                cycles_both_ways |=
                    is_open_to_bicycles(t.bicycle_directional[usize::from(closed[1])])
                        || !t.bicycle.is_empty()
                        || vehicle.is_empty() && (!t.vehicle.is_empty() || access.is_empty());
                is_oneway = if closed[0] {
                    Oneway::Against
                } else {
                    Oneway::Along
                };
            }
            _ => {}
        }
    }
    Access::new(foot, cycling, road, is_oneway, cycles_both_ways)
}

/// What a way with these tags is, and its name. The name of a sidewalk can be
/// that of its street.
pub fn way_info<'a>(tags: impl IntoIterator<Item = (&'a str, &'a str)>) -> (Way, &'a str) {
    let (mut highway, mut name, mut street_name, mut layer) = ("", "", "", "");
    let (mut is_area, mut is_roundabout, mut is_bridge, mut is_tunnel) = Default::default();
    let (mut is_crossing, mut has_signals) = (false, false);
    for (key, value) in tags {
        match key {
            "highway" => highway = value,
            "name" => name = value.trim(),
            "is_sidepath:of:name" => street_name = value.trim(),
            "layer" => layer = value,
            "area" => is_area = value == "yes",
            "junction" => is_roundabout = matches!(value, "roundabout" | "circular"),
            "bridge" => is_bridge = value != "no",
            // Not `building_passage`: that is at street level.
            "tunnel" => is_tunnel = matches!(value, "yes" | "passage" | "underpass"),
            "footway" | "path" | "cycleway" if value == "crossing" => is_crossing = true,
            _ => has_signals |= is_signal(key, value),
        }
    }
    let kind = match highway.strip_suffix("_link").unwrap_or(highway) {
        "motorway" | "" => return Default::default(),
        "trunk" | "primary" | "secondary" | "tertiary" | "unclassified" | "residential"
        | "living_street" | "road" | "busway" => {
            if is_roundabout {
                Kind::Roundabout
            } else {
                Kind::Street
            }
        }
        "service" => Kind::Service,
        "track" => Kind::Track,
        "steps" => Kind::Steps,
        "elevator" => Kind::Elevator,
        _ if is_crossing && has_signals => Kind::SignalCrossing,
        _ if is_crossing => Kind::Crossing,
        "pedestrian" if is_area => Kind::Square,
        "pedestrian" => Kind::Pedestrian,
        "path" | "bridleway" => Kind::Path,
        "cycleway" => Kind::Cycleway,
        _ => Kind::Footway,
    };
    // One with a name at street level is a shopping arcade.
    let is_underpass = is_tunnel && (layer.starts_with('-') || name.is_empty());
    let way = Way::new(kind, is_bridge, is_underpass);
    if name.is_empty() && !street_name.is_empty() {
        (way.named_alongside(0), street_name)
    } else {
        (way, name)
    }
}

/// Whether a tag of a crossing says that it has traffic lights.
fn is_signal(key: &str, value: &str) -> bool {
    key == "crossing" && value.contains("traffic_signals")
        || key == "crossing:signals" && value == "yes"
}

/// What a node with these tags is, if it is one of [`RawOsm::marks`].
fn mark<'a>(tags: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<Kind> {
    let (mut highway, mut has_signals) = ("", false);
    for (key, value) in tags {
        match key {
            "highway" => highway = value,
            _ => has_signals |= is_signal(key, value),
        }
    }
    match highway {
        "crossing" | "traffic_signals" if has_signals => Some(Kind::SignalCrossing),
        "elevator" => Some(Kind::Elevator),
        _ => None,
    }
}

/// Whether a node with these tags stops cars and mopeds: a bollard and the
/// like, or a gate, unless an access tag says otherwise.
fn stops_motors<'a>(tags: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
    let mut barrier = "";
    let mut t = VehicleTags::default();
    for (key, value) in tags {
        match key {
            "barrier" => barrier = value,
            _ => t.read(key, value),
        }
    }
    let is_narrow = matches!(
        barrier,
        "bollard"
            | "block"
            | "cycle_barrier"
            | "motorcycle_barrier"
            | "jersey_barrier"
            | "log"
            | "debris"
            | "chain"
            | "kissing_gate"
            | "turnstile"
            | "full-height_turnstile"
            | "stile"
    );
    !barrier.is_empty()
        && t.motor_access([""; 4])
            .map_or(is_narrow, |a| a == MotorAccess::Closed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MotorAccess {
    Open,
    /// Local traffic only.
    Local,
    Closed,
}

/// The tags that matter to vehicles; empty when missing.
#[derive(Default)]
struct VehicleTags<'a> {
    highway: &'a str,
    access: &'a str,
    vehicle: &'a str,
    motor_vehicle: &'a str,
    motorcar: &'a str,
    /// Forward and backward overrides, in the order of motor_access.
    directional: [[&'a str; 4]; 2],
    bicycle: &'a str,
    /// Forward and backward.
    bicycle_directional: [&'a str; 2],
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
    /// A bicycle is not even pushed.
    bars_pushing: bool,
    /// Lit or with a sidewalk: a road in a town.
    looks_urban: bool,
    has_cycle_lane: bool,
    /// Bicycles have a way against the oneway.
    cycles_against: bool,
}

fn is_open_to_bicycles(value: &str) -> bool {
    matches!(
        value,
        "yes" | "designated" | "permissive" | "official" | "destination" | "customers"
    )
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
            "motorcar:forward" => self.directional[0][0] = value,
            "motor_vehicle:forward" => self.directional[0][1] = value,
            "vehicle:forward" => self.directional[0][2] = value,
            "access:forward" => self.directional[0][3] = value,
            "motorcar:backward" => self.directional[1][0] = value,
            "motor_vehicle:backward" => self.directional[1][1] = value,
            "vehicle:backward" => self.directional[1][2] = value,
            "access:backward" => self.directional[1][3] = value,
            "bicycle" => self.bicycle = value,
            "bicycle:forward" => self.bicycle_directional[0] = value,
            "bicycle:backward" => self.bicycle_directional[1] = value,
            "bicycle:pushing" => self.bars_pushing = value == "no",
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

    /// Kind of road for motor traffic, with its speed limit, assumed where it is
    /// not tagged. Without motor traffic it is only known from the tag.
    fn road(&self, class: &str, car_only: bool, access: MotorAccess) -> (Road, Option<u8>) {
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
        if access == MotorAccess::Closed {
            return (Road::CLOSED, limit);
        }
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
        let kmh = if access == MotorAccess::Local {
            10
        } else {
            mean_kmh.min(top_kmh)
        };
        (Road::new(kmh, car_only || self.bars_mopeds), limit.or(Some(default_limit)))
    }

    /// What the most specific access tag says to cars, if there is any.
    fn motor_access(&self, directional: [&str; 4]) -> Option<MotorAccess> {
        let tags = [
            self.motorcar,
            self.motor_vehicle,
            self.vehicle,
            self.access,
        ];
        // A list of lane values cannot close a whole direction.
        let mut values = directional
            .into_iter()
            .map(|v| if v.contains('|') { "" } else { v })
            .zip(tags)
            .flat_map(|(one, both)| [one, both]);
        Some(match values.find(|v| !v.is_empty())? {
            "yes" | "designated" | "permissive" | "official" | "unknown" => MotorAccess::Open,
            "destination" | "customers" => MotorAccess::Local,
            _ => MotorAccess::Closed,
        })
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
        let is_invited = is_open_to_bicycles(self.bicycle);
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
    let mut barriers = Vec::new();
    let mut gates: Vec<Gate> = Vec::new();
    let mut arms = HashMap::<u32, usize>::new();
    let mut names = NameIndex::default();
    loop {
        let batch = blobs
            .by_ref()
            .take(BLOBS_PER_BATCH)
            .collect::<Result<Vec<Blob>, _>>()
            .map_err(error)?;
        if batch.is_empty() {
            raw.names = names.finish();
            drop(ids);
            // At a junction the gate can belong to a driveway beside the public way.
            // Two ways that meet end to end are one way, split at its gate.
            for &(node, way, open) in &gates {
                if arms[&node] > 2 {
                    raw.way_access[way] = open;
                }
            }
            raw.keep_exits(&gates, Access::is_walkable);
            raw.keep_exits(&gates, Access::allows_bicycle);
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
            let nodes_before = ids.len() as u32;
            barriers.extend(block.barriers.iter().map(|&(i, a)| (nodes_before + i, a)));
            raw.marks.extend(block.marks.iter().map(|&(i, kind)| (nodes_before + i, kind)));
            // The names of all blocks are in one table from here on.
            let found = std::mem::take(&mut block.names).finish();
            let index: Vec<u32> = (0..=found.len() as u32)
                .map(|name| found.get(name).map_or(0, |name| names.index_of(name)))
                .collect();
            for (_, way, _) in &mut block.ways {
                *way = way.named(index[way.name() as usize]);
            }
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
        // Per way its attributes, its points and which of them are barriers.
        type Resolved = (Access, Way, Vec<u32>, Vec<(usize, Access)>);
        let ways: Vec<Vec<Resolved>> = blocks
            .into_par_iter()
            .map(|block| {
                let ways = block.ways.iter();
                ways.map(|(access, way, nodes)| {
                    let refs = node_indices(&ids, nodes);
                    let at_barrier = |(at, node): (usize, &u32)| {
                        let i = barriers.binary_search_by_key(node, |b| b.0).ok()?;
                        Some((at, access.through(barriers[i].1)))
                    };
                    let barred = refs.iter().enumerate().filter_map(at_barrier).collect();
                    (*access, *way, refs, barred)
                })
                .collect()
            })
            .collect();
        for (access, way, refs, mut barred) in ways.into_iter().flatten() {
            barred.retain(|&(at, link)| {
                let is_end = at == 0 || at + 1 == refs.len();
                *arms.entry(refs[at]).or_default() += if is_end { 1 } else { 2 };
                link != access
            });
            if !access.is_open() {
                continue;
            }
            if barred.is_empty() {
                raw.push_way(access, way, refs);
            } else {
                raw.push_barred_way(access, way, &refs, &barred, &mut gates);
            }
        }
    }
}

fn read_block(block: &PrimitiveBlock) -> Block {
    let mut out = Block::default();
    block.for_each_element(|element| match element {
        Element::DenseNode(n) => {
            out.push_node(n.id(), [n.decimicro_lon(), n.decimicro_lat()], n.tags());
        }
        Element::Node(n) => {
            out.push_node(n.id(), [n.decimicro_lon(), n.decimicro_lat()], n.tags());
        }
        Element::Way(w) if w.raw_refs().len() >= 2 => {
            let access = way_access(w.tags());
            // Private ways also make a junction at a gate.
            if access.is_open() || w.tags().any(|(key, _)| key == "highway") {
                let (way, name) = way_info(w.tags());
                let way = way.named(out.names.index_of(name));
                out.ways.push((access, way, w.refs().collect()));
            }
        }
        _ => {}
    });
    out
}

impl Block {
    fn push_node<'a>(
        &mut self,
        id: i64,
        point: PointE7,
        tags: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    ) {
        let i = self.ids.len() as u32;
        self.marks.extend(mark(tags.clone()).map(|kind| (i, kind)));
        if tags.clone().any(|(key, _)| key == "barrier") {
            // A permit gate can be the normal way in and out for residents.
            // Only a pedestrian prohibition closes a gate on foot.
            let modes = tags.clone().filter(|&(k, v)| {
                matches!(
                    (k, v),
                    ("foot", "no" | "private") | ("bicycle" | "bicycle:pushing", _)
                )
            });
            let access = way_access(modes.chain([("highway", "residential")]));
            let access = if stops_motors(tags) {
                access.without_road()
            } else {
                access
            };
            self.barriers.push((i, access));
        }
        self.ids.push(id);
        self.points.push(point);
    }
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
        for restriction in ["permit", "forestry", "agricultural", "delivery"] {
            assert!(is_walkable([("highway", "track"), ("access", restriction)]));
            assert!(!is_walkable([("highway", "track"), ("foot", restriction)]));
        }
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

    #[test]
    fn what_a_way_is() {
        let info = |tags: &[(&'static str, &'static str)]| way_info(tags.iter().copied());
        let arcade = [("highway", "pedestrian"), ("tunnel", "yes"), ("name", "Galleria Matteotti")];
        assert_eq!(info(&arcade), (Way::new(Kind::Pedestrian, false, false), "Galleria Matteotti"));
        let underpass =
            [("highway", "cycleway"), ("tunnel", "yes"), ("layer", "-1"), ("name", "Sottopasso")];
        assert_eq!(info(&underpass), (Way::new(Kind::Cycleway, false, true), "Sottopasso"));
        let crossing =
            [("highway", "footway"), ("footway", "crossing"), ("crossing:signals", "yes")];
        assert_eq!(info(&crossing), (Way::new(Kind::SignalCrossing, false, false), ""));
        let sidewalk = [("highway", "footway"), ("is_sidepath:of:name", "Via Roma")];
        let (way, name) = info(&sidewalk);
        assert!(way.is_named_alongside() && name == "Via Roma");
        let motorway = [("highway", "motorway"), ("name", "Autostrada A4")];
        assert_eq!(info(&motorway), (Way::default(), ""));
    }

    #[test]
    fn a_barrier_cuts_the_road_where_it_stands() {
        let road = way_access([("highway", "residential")]);
        let link = road.without_road();
        // Ways after cutting 0-1-2-3 at `barriers`; 4 and 5 are the new points.
        let cut = |barriers: &[usize]| {
            let mut raw = RawOsm {
                points: vec![[0, 0], [10, 0], [20, 0], [30, 0]],
                ..RawOsm::default()
            };
            let barriers: Vec<_> = barriers.iter().map(|&at| (at, link)).collect();
            raw.push_barred_way(
                road,
                Way::default(),
                &[0, 1, 2, 3],
                &barriers,
                &mut Vec::new(),
            );
            let mut start = 0;
            let ends = raw.way_ends.iter().map(|&end| end as usize);
            let ways: Vec<(Access, Vec<u32>)> = ends
                .zip(&raw.way_access)
                .map(|(end, &access)| (access, raw.refs[std::mem::replace(&mut start, end)..end].to_vec()))
                .collect();
            ways
        };
        let way = |access, refs: &[u32]| (access, refs.to_vec());
        assert_eq!(cut(&[1]), [way(road, &[0, 1]), way(link, &[1, 4]), way(road, &[4, 2, 3])]);
        assert_eq!(cut(&[0]), [way(link, &[0, 4]), way(road, &[4, 1, 2, 3])]);
        assert_eq!(cut(&[3]), [way(road, &[0, 1, 2, 4]), way(link, &[4, 3])]);
        assert_eq!(
            cut(&[1, 2]),
            [
                way(road, &[0, 1]),
                way(link, &[1, 4]),
                way(road, &[4, 2]),
                way(link, &[2, 5]),
                way(road, &[5, 3]),
            ]
        );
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
            ("highway=steps bicycle=dismount", [PUSH, PUSH, SHUT, SHUT]),
            ("highway=pedestrian bicycle=no", [PUSH, PUSH, SHUT, SHUT]),
            ("highway=pedestrian bicycle=no bicycle:pushing=no", [SHUT; 4]),
            ("highway=residential bicycle=dismount", [PUSH, PUSH, both(24), both(24)]),
            // Fast and rough roads.
            ("highway=secondary maxspeed=50", [CYCLE, CYCLE, both(35), both(35)]),
            ("highway=secondary", [SLOW, PUSH, both(40), both(58)]),
            ("highway=secondary lit=yes", [CYCLE, CYCLE, both(35), both(35)]),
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
            (
                "highway=residential access:backward=no access:forward=yes bicycle=yes oneway:bicycle=no",
                [CYCLE, [Ride(15), Push], along(24), along(24)],
            ),
            (
                "highway=residential access:backward=no bicycle:backward=yes",
                [CYCLE, [Ride(15), Push], along(24), along(24)],
            ),
            ("highway=tertiary motor_vehicle:backward=destination", [CYCLE, CYCLE, both(35), both(35)]),
            (
                "highway=tertiary oneway=yes motor_vehicle:backward=destination",
                [[Ride(15), Push], [Ride(15), Push], along(35), along(35)],
            ),
            (
                "highway=tertiary oneway=yes motor_vehicle:forward=destination",
                [[Ride(15), Push], [Ride(15), Push], along(10), along(10)],
            ),
            (
                "highway=residential oneway=yes motor_vehicle:forward=private",
                [[Ride(15), Push], [Ride(15), Push], SHUT, SHUT],
            ),
            ("highway=residential vehicle=no motorcar=yes", [PUSH, PUSH, both(24), both(24)]),
            ("highway=residential motor_vehicle=destination", [CYCLE, CYCLE, both(10), both(10)]),
            ("highway=construction", [SHUT; 4]),
        ];
        for (tags, is_barrier) in [
            ("barrier=bollard", true),
            ("barrier=bollard bicycle=yes motor_vehicle=yes", false),
            ("barrier=gate", false),
            ("barrier=gate access=private foot=yes", true),
            ("highway=crossing", false),
        ] {
            let tags_of = tags.split(' ').map(|tag| tag.split_once('=').unwrap());
            assert_eq!(stops_motors(tags_of), is_barrier, "{tags}");
        }
        for (tags, expected) in rules {
            let access = way_access(tags.split(' ').map(|tag| tag.split_once('=').unwrap()));
            let found = Profile::ALL.map(|p| [p.on(access), p.on(access.reversed())]);
            assert_eq!(found, *expected, "{tags}");
        }
    }
}
