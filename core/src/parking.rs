//! The places where a traveller can leave a bicycle, a kick scooter or a car of
//! their own, and the stops near each on foot (`docs/contracts.md` 3.3 and 5).
//!
//! The places are those of OpenStreetMap, in a file that `scripts/fetch-data.sh`
//! cuts out of the extract of the streets. They are read once; [`Parkings`] links
//! them to the stops of one planner generation.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use osmpbf::{Element, ElementReader, RelMemberType};
use rayon::prelude::*;
use tm_contract::plan::{Parking, ParkingKind, Place};
use tm_contract::{Bbox, Mode};

use crate::access::Profile;
use crate::geo::{round_e7, union};
use crate::plan::place_at;
use crate::ride::Places;
use crate::stops::{LinkedStops, StopIdx, StopWalk};
use crate::street::StreetGraph;

/// Longest walk between a stop and a place for bicycles, a park and ride, and any
/// place beside a station: another car park, or one for bicycles, because the point
/// of a large station is far from its doors.
const MAX_BICYCLE_WALK_M: f64 = 200.0;
const MAX_PARK_AND_RIDE_WALK_M: f64 = 500.0;
const MAX_STATION_WALK_M: f64 = 300.0;
/// The same to the other stops of a station that has a place for bicycles: every
/// feed has a point of its own for a station.
const MAX_SAME_STATION_WALK_M: f64 = 500.0;

/// A bicycle can be left at stops of these also where no place for it is known.
const STATIONS: [Mode; 2] = [Mode::Rail, Mode::Ferry];

/// Time to park a vehicle and to lock it, longer where something has to be found
/// to lock it to.
const LEAVE_BICYCLE_MS: u32 = 60_000;
const LEAVE_ANYWHERE_MS: u32 = 120_000;
const LEAVE_CAR_MS: u32 = 180_000;

/// A place further than this from the streets of a vehicle is never reached
/// with it.
pub const RIDE_SNAP_RADIUS_M: f64 = 200.0;

/// A place that everybody can use for a day. `None` is what the map does not say.
#[derive(Debug, Clone, PartialEq)]
pub struct ParkingPlace {
    /// The object of OpenStreetMap, such as `way/88291078`.
    pub id: String,
    /// Never [`ParkingKind::NoneKnown`].
    pub kind: ParkingKind,
    pub name: Option<String>,
    /// `[lon, lat]`, the middle of an area.
    pub point: [f64; 2],
    pub covered: Option<bool>,
    pub supervised: Option<bool>,
    pub fee: Option<bool>,
    pub capacity: Option<u32>,
    pub opening_hours: Option<String>,
}

impl ParkingPlace {
    /// The object `id` with this box and these tags, if a vehicle can be left there.
    fn new<'a>(
        id: String,
        area: Bbox,
        tags: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Option<ParkingPlace> {
        let tags: HashMap<&str, &str> = tags.collect();
        let get = |key: &str| tags.get(key).copied();
        let is_park_and_ride = get("park_ride").is_some_and(|value| value != "no");
        let kind = match get("amenity")? {
            "bicycle_parking" => ParkingKind::BicycleParking,
            "parking" if is_park_and_ride => ParkingKind::ParkAndRide,
            "parking" => ParkingKind::CarPark,
            _ => return None,
        };
        let mode = match kind {
            ParkingKind::BicycleParking => get("bicycle"),
            _ => get("motorcar").or_else(|| get("motor_vehicle")),
        };
        let access = mode.or_else(|| get("vehicle")).or_else(|| get("access"));
        let is_open = access.is_none_or(|access| match access {
            "yes" | "public" | "permissive" | "designated" | "destination" | "unknown" => true,
            // Those of a park and ride are the passengers.
            "customers" => is_park_and_ride,
            _ => false,
        });
        let is_in_street = matches!(
            get("parking"),
            Some("street_side" | "lane" | "on_kerb" | "half_on_kerb" | "shoulder")
        );
        // A whole day can also be given as 24 hours or 1440 minutes.
        let is_for_a_day = get("maxstay").is_none_or(|limit| {
            if matches!(limit, "no" | "none" | "unlimited") {
                return true;
            }
            let Some((count, unit)) = limit.split_once(' ') else {
                return false;
            };
            let minimum = match unit {
                "second" | "seconds" => 86_400,
                "minute" | "minutes" => 1440,
                "hour" | "hours" => 24,
                "day" | "days" | "week" | "weeks" | "month" | "months" | "year" | "years" => 1,
                _ => return false,
            };
            count.parse::<u32>().is_ok_and(|n| n >= minimum)
        });
        if !is_open || is_in_street || !is_for_a_day {
            return None;
        }
        let yes_no = |key| match get(key)? {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        };
        let is_inside = matches!(get("bicycle_parking"), Some("building" | "shed" | "lockers"));
        Some(ParkingPlace {
            id,
            kind,
            name: get("name").map(str::to_string),
            point: middle(area),
            covered: yes_no("covered").or(is_inside.then_some(true)),
            supervised: yes_no("supervised"),
            fee: yes_no("fee"),
            capacity: get("capacity").and_then(|n| n.parse().ok()),
            opening_hours: get("opening_hours").map(str::to_string),
        })
    }

    /// As the answers have it.
    pub fn place(&self) -> Place {
        Place {
            parking: Some(Parking {
                parking_id: Some(self.id.clone()),
                kind: self.kind,
                covered: self.covered,
                supervised: self.supervised,
                fee: self.fee,
                capacity: self.capacity,
                opening_hours: self.opening_hours.clone(),
            }),
            ..place_at(self.name.clone().unwrap_or_default(), self.point)
        }
    }
}

/// The places of the file, read once and shared by every planner generation.
/// Without a file there are none.
#[derive(Debug, Default)]
pub struct ParkingPlaces(
    /// By `id`. A box, because a `Vec` would keep the memory of what it is made of.
    Box<[Arc<ParkingPlace>]>,
);

impl ParkingPlaces {
    /// Reads the file, or none: the core works without, so what goes wrong is only
    /// logged.
    pub fn load(path: Option<&Path>) -> ParkingPlaces {
        let Some(path) = path else {
            tracing::info!("TM_PARKING_PATH is not set: no parking place is known");
            return ParkingPlaces::default();
        };
        let started = Instant::now();
        match ParkingPlaces::read(path) {
            Ok(places) => {
                let count = |kind| places.0.iter().filter(|p| p.kind == kind).count();
                tracing::info!(
                    path = %path.display(),
                    bicycle_parkings = count(ParkingKind::BicycleParking),
                    park_and_rides = count(ParkingKind::ParkAndRide),
                    car_parks = count(ParkingKind::CarPark),
                    ms = started.elapsed().as_millis(),
                    "parking places read"
                );
                places
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "no parking place is known");
                ParkingPlaces::default()
            }
        }
    }

    fn read(path: &Path) -> Result<ParkingPlaces, osmpbf::Error> {
        /// The areas of the ways, the places, and those made of ways.
        type Read = (Vec<(i64, Bbox)>, Vec<ParkingPlace>, Vec<(ParkingPlace, Vec<i64>)>);
        let (areas, mut places, relations): Read = ElementReader::from_path(path)?
            .par_map_reduce(
                |element| {
                    let mut read = Read::default();
                    let point = |lon, lat| [lon, lat, lon, lat];
                    match element {
                        Element::Node(n) => {
                            let id = format!("node/{}", n.id());
                            read.1.extend(ParkingPlace::new(id, point(n.lon(), n.lat()), n.tags()));
                        }
                        Element::DenseNode(n) => {
                            let id = format!("node/{}", n.id());
                            read.1.extend(ParkingPlace::new(id, point(n.lon(), n.lat()), n.tags()));
                        }
                        Element::Way(way) => {
                            let points = way.node_locations().map(|p| point(p.lon(), p.lat()));
                            if let Some(area) = points.reduce(union) {
                                let id = format!("way/{}", way.id());
                                read.0.push((way.id(), area));
                                read.1.extend(ParkingPlace::new(id, area, way.tags()));
                            }
                        }
                        Element::Relation(relation) => {
                            // Only its ways know where it is, and they may be read later.
                            let id = format!("relation/{}", relation.id());
                            let place = ParkingPlace::new(id, [0.0; 4], relation.tags());
                            let members = relation.members();
                            let ways = members.filter(|m| m.member_type == RelMemberType::Way);
                            read.2.extend(place.map(|p| (p, ways.map(|m| m.member_id).collect())));
                        }
                    }
                    read
                },
                Default::default,
                |mut all, mut more| {
                    all.0.append(&mut more.0);
                    all.1.append(&mut more.1);
                    all.2.append(&mut more.2);
                    all
                },
            )?;
        let areas: HashMap<i64, Bbox> = areas.into_iter().collect();
        places.extend(relations.into_iter().filter_map(|(place, ways)| {
            let area = ways.iter().filter_map(|way| areas.get(way).copied()).reduce(union)?;
            Some(ParkingPlace { point: middle(area), ..place })
        }));
        places.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(ParkingPlaces(places.into_iter().map(Arc::new).collect()))
    }

    /// The place with this id, near a stop or not.
    pub fn find(&self, id: &str) -> Option<&ParkingPlace> {
        let at = self.0.binary_search_by(|place| place.id.as_str().cmp(id)).ok()?;
        Some(&self.0[at])
    }
}

fn middle([min_lon, min_lat, max_lon, max_lat]: Bbox) -> [f64; 2] {
    [(min_lon + max_lon) / 2.0, (min_lat + max_lat) / 2.0].map(round_e7)
}

/// Where a journey can change between a vehicle and public transport.
#[derive(Debug, Clone)]
pub struct Spot {
    at: At,
    /// Time to park the vehicle and to lock it.
    pub leave_ms: u32,
    /// The stops to go on from, or to come from, with the walk. Nearest first.
    pub stops: Vec<StopWalk>,
}

#[derive(Debug, Clone)]
enum At {
    Place(Arc<ParkingPlace>),
    /// A station near which no place is known.
    Station(StopIdx),
}

impl Spot {
    /// The place with its `parking`. Where none is known it is the stop, as
    /// `stop_place` has it.
    pub fn place(&self, stop_place: impl Fn(StopIdx) -> Place) -> Place {
        match &self.at {
            At::Place(place) => place.place(),
            At::Station(stop) => Place {
                parking: Some(Parking {
                    parking_id: None,
                    kind: ParkingKind::NoneKnown,
                    covered: None,
                    supervised: None,
                    fee: None,
                    capacity: None,
                    opening_hours: None,
                }),
                ..stop_place(*stop)
            },
        }
    }
}

/// The spots of one vehicle.
#[derive(Debug)]
pub struct Spots {
    pub spots: Arc<[Spot]>,
    /// The same, with the same indices, on the streets of the vehicle.
    pub riding: Places,
}

/// The parking places of one planner generation: those with a stop near them.
#[derive(Debug)]
pub struct Parkings {
    bicycle: Spots,
    scooter: Spots,
    car: Spots,
}

impl Parkings {
    /// Links the places to the stops, in parallel. `modes` has the mode of every
    /// route of each stop.
    pub fn link(
        street: &StreetGraph,
        stops: &LinkedStops,
        modes: &[Vec<(Mode, u32)>],
        station_of: impl Fn(StopIdx) -> Option<StopIdx> + Sync,
        places: &ParkingPlaces,
        walk_mps: f64,
    ) -> Parkings {
        let started = Instant::now();
        let has = |stop: StopIdx, any: &[Mode]| {
            modes[stop as usize].iter().any(|(mode, _)| any.contains(mode))
        };
        let spot = |place: &Arc<ParkingPlace>| {
            let (max_m, leave_ms) = match place.kind {
                ParkingKind::ParkAndRide => (MAX_PARK_AND_RIDE_WALK_M, LEAVE_CAR_MS),
                ParkingKind::CarPark => (MAX_STATION_WALK_M, LEAVE_CAR_MS),
                _ => (MAX_SAME_STATION_WALK_M, LEAVE_BICYCLE_MS),
            };
            let snap = street.snap(place.point, max_m)?;
            let mut near = stops.walks_from(street, &snap, max_m, walk_mps);
            if place.kind == ParkingKind::CarPark {
                near.retain(|walk| has(walk.stop, &[Mode::Rail]));
            }
            if place.kind == ParkingKind::BicycleParking {
                let is_station = |walk: &StopWalk| {
                    has(walk.stop, &STATIONS) && walk.distance_m() <= MAX_STATION_WALK_M
                };
                let stations = near.iter().filter(|walk| is_station(walk));
                let stations: Vec<_> = stations.filter_map(|w| station_of(w.stop)).collect();
                near.retain(|walk| {
                    walk.distance_m() <= MAX_BICYCLE_WALK_M
                        || is_station(walk)
                        || station_of(walk.stop).is_some_and(|s| stations.contains(&s))
                });
            }
            let at = At::Place(place.clone());
            (!near.is_empty()).then_some(Spot { at, leave_ms, stops: near })
        };
        let spots = |for_cars: bool| -> Vec<Spot> {
            let places = places.0.par_iter();
            let own = places.filter(|p| (p.kind != ParkingKind::BicycleParking) == for_cars);
            own.filter_map(spot).collect()
        };
        let (cars, mut bicycles) = (spots(true), spots(false));

        let known: HashSet<StopIdx> =
            bicycles.iter().flat_map(|spot| &spot.stops).map(|walk| walk.stop).collect();
        let station = |stop: StopIdx| {
            let snap = stops.snaps[stop as usize].as_ref()?;
            let near = stops.walks_from(street, snap, MAX_BICYCLE_WALK_M, walk_mps);
            Some(Spot { at: At::Station(stop), leave_ms: LEAVE_ANYWHERE_MS, stops: near })
        };
        let stations = (0..stops.stops.len() as StopIdx)
            .into_par_iter()
            .filter(|stop| !known.contains(stop) && has(*stop, &STATIONS));
        let stations: Vec<Spot> = stations.filter_map(station).collect();
        let without_place = stations.len();
        bicycles.extend(stations);

        let on_the_streets_of = |profile: Profile, spots: &Arc<[Spot]>| {
            let snap = |spot: &Spot| {
                let point = match &spot.at {
                    At::Place(place) => place.point,
                    At::Station(stop) => stops.point(*stop),
                };
                street.snap_ride(point, profile, RIDE_SNAP_RADIUS_M)
            };
            let riding = Places::new(street, spots.par_iter().map(snap).collect());
            Spots { spots: spots.clone(), riding }
        };
        let (bicycles, cars): (Arc<[Spot]>, Arc<[Spot]>) = (bicycles.into(), cars.into());
        let parkings = Parkings {
            bicycle: on_the_streets_of(Profile::Bicycle, &bicycles),
            scooter: on_the_streets_of(Profile::Scooter, &bicycles),
            car: on_the_streets_of(Profile::Car, &cars),
        };
        tracing::info!(
            bicycle_parkings = bicycles.len() - without_place,
            stations_without = without_place,
            car_parks = cars.len(),
            ms = started.elapsed().as_millis(),
            "parking places linked"
        );
        parkings
    }

    /// The spots of an own bicycle, kick scooter or car.
    pub fn of(&self, mode: Mode) -> &Spots {
        match mode {
            Mode::Bicycle => &self.bicycle,
            Mode::Scooter => &self.scooter,
            Mode::Car => &self.car,
            _ => unreachable!("nobody parks a vehicle of mode {mode:?}"),
        }
    }
}
