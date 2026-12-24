//! Journeys with a bicycle, a kick scooter or a car of the traveller's own
//! (`docs/contracts.md` 3.3 and 5): the whole way on it, or to a parking place near a
//! stop (`crate::parking`) and on by public transport. When it waits somewhere, the
//! other way round: to a stop near it, and from there on it. A bicycle can also go on
//! board of the rides that take one (`crate::bicycles`).
//!
//! Where the vehicle is tells where somebody lives, so it never goes to the log.

use std::collections::HashMap;

use chrono::{DateTime, FixedOffset};
use tm_contract::plan::{Leg, OwnRide, OwnVehicle, OwnVehicleUses, Place, VehicleUse};
use tm_contract::{LatLon, Mode, ServiceTime};

use crate::access::Profile;
use crate::bicycles::PLATFORM_S;
use crate::fleets::{leg, saves_time, spares_effort};
use crate::geo::haversine_m;
use crate::parking::{Spots, RIDE_SNAP_RADIUS_M};
use crate::plan::{DirectWalk, ServiceClock};
use crate::planner::{Prepared, WayLegs};
use crate::raptor::{Journey, JourneyLeg, PatternStore};
use crate::rental::NOWHERE;
use crate::ride::{Anchor, Motion, Paces, Part, Router, Travel};
use crate::stops::{StopIdx, StopWalk};
use crate::street::Snap;
use crate::walk::{shortest_path, walk_duration_s};
use crate::Planner;

/// Longest whole way on a bicycle and on a kick scooter.
const MAX_BICYCLE_S: u32 = 90 * 60;
const MAX_SCOOTER_S: u32 = 45 * 60;

/// Time that the whole way saves next to the walk, or nobody takes the vehicle out.
const MIN_WHOLE_WAY_GAIN_S: u32 = 120;

/// A car is not left nearer to the destination than this part of the distance between
/// the two ends, and no farther from the origin than the destination. Without traffic it
/// is so much faster than the rest that all journeys into a town would drive to its
/// middle, or past it, and take the metro for one stop.
const MIN_WAY_WITHOUT_CAR: f64 = 1.0 / 3.0;

struct Vehicle {
    mode: Mode,
    profile: Profile,
    paces: Paces,
}

impl Vehicle {
    fn new(planner: &Planner, mode: Mode) -> Vehicle {
        let profile = match mode {
            Mode::Bicycle => Profile::Bicycle,
            Mode::Scooter => Profile::Scooter,
            Mode::Car => Profile::Car,
            _ => unreachable!("nobody has a vehicle of mode {mode:?}"),
        };
        Vehicle { mode, profile, paces: Paces::new(profile, planner.params.walk_speed_mps) }
    }

    fn router<'a>(&'a self, planner: &'a Planner, travel: Travel) -> Router<'a> {
        Router {
            graph: &planner.street,
            paces: &self.paces,
            travel,
            no_ride: &NOWHERE,
            no_return: &NOWHERE,
        }
    }

    /// Whether the traveller may have it there, at least in hand.
    fn is_allowed_at(&self, planner: &Planner, point: [f64; 2]) -> bool {
        self.mode == Mode::Car || !planner.street.no_bicycles.contains(point)
    }

    fn snap(&self, planner: &Planner, point: [f64; 2]) -> Option<Snap> {
        self.is_allowed_at(planner, point).then_some(())?;
        planner.street.snap_ride(point, self.profile, RIDE_SNAP_RADIUS_M)
    }

    /// Time to set off with it.
    fn take_s(&self, is_parked: bool) -> u32 {
        match (self.mode, is_parked) {
            (Mode::Car, false) => 60,
            (Mode::Car, true) => 120,
            (_, false) => 0,
            (_, true) => 60,
        }
    }

    fn max_whole_way_s(&self) -> Option<u32> {
        match self.mode {
            Mode::Bicycle => Some(MAX_BICYCLE_S),
            Mode::Scooter => Some(MAX_SCOOTER_S),
            _ => None,
        }
    }

    /// The fastest way in `max_s` on the vehicle.
    fn way(
        &self,
        planner: &Planner,
        travel: Travel,
        [start, end]: [Snap; 2],
        [take_s, leave_s]: [u32; 2],
        max_s: u32,
    ) -> Option<Way> {
        let [start, end] = [start, end].map(|snap| [Anchor { snap, ms: 0 }]);
        let path = self.router(planner, travel).path(&start, &end, max_s * 1000)?;
        let moving_s = path.ms.div_ceil(1000);
        Some(Way { mode: self.mode, take_s, leave_s, moving_s, parts: path.parts })
    }

    /// The same to the end of the journey. A bicycle is pushed where nobody rides; a
    /// car stays on its streets.
    fn way_to(
        &self,
        planner: &Planner,
        destination: &Snap,
        start: Snap,
        is_parked: bool,
        max_s: u32,
    ) -> Option<Way> {
        self.is_allowed_at(planner, destination.query).then_some(())?;
        let (travel, end) = match self.mode {
            Mode::Car => (Travel::Ride, self.snap(planner, destination.query)?),
            _ => (Travel::RideThenWalk, *destination),
        };
        self.way(planner, travel, [start, end], [self.take_s(is_parked), 0], max_s)
    }
}

/// A way on the vehicle.
struct Way {
    mode: Mode,
    /// Before the vehicle moves, and after it has stopped.
    take_s: u32,
    leave_s: u32,
    moving_s: u32,
    parts: Vec<Part>,
}

impl Way {
    fn duration_s(&self) -> u32 {
        self.take_s + self.moving_s + self.leave_s
    }

    fn leg(
        &self,
        planner: &Planner,
        [from, to]: [Place; 2],
        times: [DateTime<FixedOffset>; 2],
        lists_steps: bool,
    ) -> Leg {
        let mut pushed: Vec<[u32; 2]> = Vec::new();
        let mut first = 0;
        for part in &self.parts {
            // A part starts at the last point of the one before.
            let last = first + part.geometry.len() as u32 - 1;
            match pushed.last_mut() {
                _ if part.motion == Motion::Ride => {}
                Some(before) if before[1] == first => before[1] = last,
                _ => pushed.push([first, last]),
            }
            first = last;
        }
        let own_vehicle = OwnRide { take_s: self.take_s, leave_s: self.leave_s, pushed };
        let street = (lists_steps && self.mode != Mode::Car).then_some(&*planner.street);
        Leg {
            own_vehicle: Some(own_vehicle),
            ..leg(self.mode, from, to, &self.parts, times, street)
        }
    }
}

/// Where the vehicle waits.
struct Parked {
    place: Place,
    foot: Snap,
    /// On foot from the origin, if that is not too far.
    walk_s: Option<u32>,
}

/// The way from the origin to a stop with a parking place near it.
struct Feeder {
    /// Index in [`Spots`].
    spot: u32,
    moving_s: u32,
    /// Until the vehicle is locked, and from there on foot.
    parked_s: u32,
    walk_s: u32,
}

/// What the traveller can do with their vehicle between the two ends of a plan.
pub struct Own {
    vehicle: Vehicle,
    /// Where it is, on its streets.
    start: Snap,
    /// `None` when the traveller has it with them at the origin.
    parked: Option<Parked>,
    destination: Snap,
    pub max_ride_s: u32,
    /// On it to the destination.
    way: Option<Way>,
    feeders: HashMap<StopIdx, Feeder>,
    uses: Vec<VehicleUse>,
    /// The stops where a journey by public transport starts and ends when the vehicle
    /// is left near one of them, if that was asked for.
    pub park: Option<[Vec<StopWalk>; 2]>,
    /// The same when it goes on board.
    pub on_board: Option<[Vec<StopWalk>; 2]>,
}

impl Own {
    /// `None` when the vehicle cannot be used here.
    pub(crate) fn new(
        planner: &Planner,
        asked: &OwnVehicle,
        p: &Prepared,
        max_access_m: f64,
        walk_mps: f64,
    ) -> Option<Own> {
        let (vehicle, origin) = (Vehicle::new(planner, asked.mode), p.origin.as_ref()?);
        let max_ride_s = asked.max_ride().ok()?;
        let parked = match asked.parked_at {
            None => None,
            Some(at) => {
                let (place, foot) = parked_place(planner, asked, at)?;
                let walk = shortest_path(&planner.street, origin, &foot, max_access_m);
                let walk_s = walk.map(|walk| walk_duration_s(walk.distance_m, walk_mps));
                Some(Parked { place, foot, walk_s })
            }
        };
        let start = vehicle.snap(planner, parked.as_ref().map_or(origin, |p| &p.foot).query)?;
        let is_parked = parked.is_some();
        let max_s = vehicle.max_whole_way_s().max(is_parked.then_some(max_ride_s));
        let is_for = |vehicle_use| asked.uses.contains(&vehicle_use);
        // Within a place there is no public transport, except to fetch the vehicle.
        let is_within = !is_parked && !p.places[0].is_empty() && p.places[0] == p.places[1];
        let [is_for_park, is_for_on_board] =
            [VehicleUse::Park, VehicleUse::OnBoard].map(|asked| is_for(asked) && !is_within);
        let is_for_on_board = is_for_on_board && vehicle.is_allowed_at(planner, p.destination.query);
        let has_feeders = !is_parked && is_for_park;
        let (way, (feeders, on_board)) = rayon::join(
            || vehicle.way_to(planner, &p.destination, start, is_parked, max_s?),
            || {
                rayon::join(
                    || match has_feeders {
                        true => {
                            let to = &p.destination;
                            feeders(planner, &vehicle, start, to, max_ride_s, max_access_m, walk_mps)
                        }
                        false => HashMap::new(),
                    },
                    || {
                        is_for_on_board
                            .then(|| stops_with_it(planner, &vehicle, start, p, max_ride_s))
                    },
                )
            },
        );
        let mut own = Own {
            vehicle,
            start,
            parked,
            destination: p.destination,
            max_ride_s,
            way,
            feeders,
            uses: asked.uses.clone(),
            park: None,
            on_board,
        };
        if is_for_park {
            own.park = own.stops(planner, p, max_access_m, walk_mps);
        }
        Some(own)
    }

    /// The first and the last stops of the journeys that leave the vehicle or take it.
    fn stops(
        &self,
        planner: &Planner,
        p: &Prepared,
        max_access_m: f64,
        walk_mps: f64,
    ) -> Option<[Vec<StopWalk>; 2]> {
        // As those who walk: nobody goes to a stop of the place where they want to be
        // to take a vehicle, or gets off at one of that where they start.
        let Some(parked) = &self.parked else {
            let fed = self.feeders.iter().filter(|(stop, _)| !p.places[1].contains(stop));
            let mut access: Vec<StopWalk> = fed
                .map(|(&stop, f)| StopWalk {
                    stop,
                    distance_m: 0.0,
                    duration_s: f.parked_s + f.walk_s,
                })
                .collect();
            access.sort_unstable_by_key(|walk| walk.stop);
            return Some([access, p.egress.clone()]);
        };
        let way = self.way.as_ref().filter(|way| way.moving_s <= self.max_ride_s)?;
        // The way to the vehicle can be longer than the direct walk, which limits the
        // stops of the plan.
        let access = planner.stops_near(p.origin.as_ref()?, &p.places[0], max_access_m, walk_mps);
        let street = &planner.street;
        let mut egress = planner.stops.walks_from(street, &parked.foot, max_access_m, walk_mps);
        egress.retain(|walk| !p.places[0].contains(&walk.stop));
        egress.iter_mut().for_each(|walk| walk.duration_s += way.duration_s());
        Some([access, egress])
    }

    /// The seconds of the way without public transport, on foot to a vehicle that waits,
    /// and those on the vehicle.
    fn door_to_door(&self) -> Option<[u32; 2]> {
        let walk_s = self.parked.as_ref().map_or(Some(0), |parked| parked.walk_s)?;
        let way = self.way.as_ref()?;
        Some([walk_s + way.duration_s(), way.moving_s])
    }

    /// The same if it is not longer than a whole way may be.
    fn whole_way(&self) -> Option<[u32; 2]> {
        let max_s = self.vehicle.max_whole_way_s()?;
        self.door_to_door().filter(|&[_, moving_s]| moving_s <= max_s)
    }

    /// The use and the seconds of the way without public transport, if it was asked for and
    /// is worth it next to the `walk`.
    pub fn without_transit(&self, walk: Option<DirectWalk>) -> Option<(VehicleUse, u32)> {
        let [duration_s, moving_s] = self.door_to_door()?;
        // Who comes back for it does not leave it there to be home earlier.
        let is_back = self.is_parked();
        let is_worth_it =
            is_back || walk.is_none_or(|w| duration_s + MIN_WHOLE_WAY_GAIN_S <= w.duration_s);
        let is_for = |asked| self.uses.contains(&asked);
        if is_for(VehicleUse::WholeWay) && is_worth_it && self.whole_way().is_some() {
            Some((VehicleUse::WholeWay, duration_s))
        } else if is_for(VehicleUse::Park) && is_back && moving_s <= self.max_ride_s {
            // The rest of a journey that left it there, for a car too.
            Some((VehicleUse::Park, duration_s))
        } else {
            None
        }
    }

    /// Whether it waits somewhere.
    pub fn is_parked(&self) -> bool {
        self.parked.is_some()
    }

    /// Whether `journey` with the vehicle in this use is worth it next to those that are
    /// `walked`, to the `walk` and to the whole way on the vehicle.
    pub fn is_worth_it(
        &self,
        vehicle_use: VehicleUse,
        journey: &Journey,
        walked: &[Journey],
        walk: Option<DirectWalk>,
    ) -> bool {
        let is_worth_it = |moving_s| {
            self.whole_way().is_none_or(|whole| spares_effort(journey, moving_s, whole))
        };
        if vehicle_use == VehicleUse::OnBoard {
            // Who walks instead arrives without the bicycle.
            return is_worth_it(journey.legs.iter().filter_map(ridden_s).sum());
        }
        let fed = match journey.legs.first() {
            Some(JourneyLeg::Access { to, .. }) => self.feeders.get(to).map(|f| f.moving_s),
            _ => None,
        };
        let moving_s = fed.or(self.way.as_ref().map(|way| way.moving_s)).unwrap_or(0);
        let is_faster = match self.parked {
            // Nobody takes a bus to a vehicle that they reach as fast on foot.
            Some(_) => self.door_to_door().is_none_or(|[on_foot_s, _]| {
                journey.arrival - journey.departure < on_foot_s as ServiceTime
            }),
            None => saves_time(journey, walked, walk),
        };
        is_faster && is_worth_it(moving_s)
    }

    /// The legs from a place, on foot to the vehicle when that waits, to the destination in
    /// `duration_s`. `at` has the time so many seconds after the start.
    pub fn legs_from(
        &self,
        planner: &Planner,
        (snap, mut from): (&Snap, Place),
        duration_s: u32,
        destination: Place,
        at: impl Fn(u32) -> DateTime<FixedOffset>,
        lists_steps: bool,
    ) -> Option<Vec<Leg>> {
        let way = self.way.as_ref()?;
        let walk_s = duration_s - way.duration_s();
        let mut legs = Vec::new();
        if let Some(Parked { place, foot, .. }) = &self.parked {
            let path = planner.walk_path(snap, foot, &from, place);
            let times = [at(0), at(walk_s)];
            legs.push(planner.walk_leg(lists_steps, from, place.clone(), path, times));
            from = place.clone();
        }
        let times = [at(walk_s), at(duration_s)];
        legs.push(way.leg(planner, [from, destination], times, lists_steps));
        Some(legs)
    }

    /// The legs that `journey` has in place of the walk to its first stop, or from its
    /// last one, with the vehicle.
    pub fn end_legs(
        &self,
        planner: &Planner,
        journey: &Journey,
        [origin, destination]: [&Place; 2],
        clock: &ServiceClock,
        lists_steps: bool,
    ) -> Option<WayLegs> {
        // With the offset at the stop, as every way to one.
        let from = |start: ServiceTime, stop: StopIdx| {
            let zone = planner.zone(stop);
            move |after_s: u32| clock.at(start + after_s as ServiceTime, zone)
        };
        let snap = |stop: StopIdx| planner.stops.snaps[stop as usize].as_ref();
        match (&self.parked, journey.legs.first()?, journey.legs.last()?) {
            (None, &JourneyLeg::Access { to: stop, .. }, _) => {
                let feeder = self.feeders.get(&stop)?;
                let Spots { spots, riding } = planner.parkings.of(self.vehicle.mode);
                let spot = &spots[feeder.spot as usize];
                let ends = [self.start, *riding.snap(feeder.spot)?];
                let around_s = [self.vehicle.take_s(false), spot.leave_ms / 1000];
                let way =
                    self.vehicle.way(planner, Travel::Ride, ends, around_s, self.max_ride_s)?;
                let place = spot.place(|stop| planner.stop_place(stop));
                let foot =
                    planner.street.snap([place.lon, place.lat], planner.params.snap_radius_m)?;
                let to = planner.stop_place(stop);
                let path = planner.walk_path(&foot, snap(stop)?, &place, &to);
                let at = from(journey.departure, stop);
                let [left, there] = [feeder.parked_s, feeder.parked_s + feeder.walk_s].map(&at);
                let ends = [origin.clone(), place.clone()];
                let ridden = way.leg(planner, ends, [at(0), left], lists_steps);
                let walked = planner.walk_leg(lists_steps, place, to, path, [left, there]);
                Some([(0, vec![ridden, walked])].into())
            }
            (Some(_), _, &JourneyLeg::Egress { from: stop, duration_s, .. }) => {
                let start = (snap(stop)?, planner.stop_place(stop));
                let at = from(journey.arrival - duration_s as ServiceTime, stop);
                let to = destination.clone();
                let legs = self.legs_from(planner, start, duration_s, to, at, lists_steps)?;
                Some([(journey.legs.len() - 1, legs)].into())
            }
            _ => None,
        }
    }

    /// The legs on the bicycle of a `journey` that takes it on board of its rides, which
    /// are in `store`.
    pub fn ridden_legs(
        &self,
        planner: &Planner,
        store: &PatternStore,
        journey: &Journey,
        [origin, destination]: [&Place; 2],
        clock: &ServiceClock,
        lists_steps: bool,
    ) -> Option<WayLegs> {
        let snap = |stop| planner.bicycles.riding.snap(stop).copied();
        let place = |stop| planner.stop_place(stop);
        let mut time = journey.departure;
        let mut legs = WayLegs::new();
        for (i, leg) in journey.legs.iter().enumerate() {
            if let Some(ride) = store.ride(leg) {
                time = ride.arrival;
            }
            let Some(around_s) = around_s(leg) else { continue };
            let (travel, ends, places, stops) = match *leg {
                JourneyLeg::Access { to, .. } => {
                    (Travel::Ride, [self.start, snap(to)?], [origin.clone(), place(to)], [to, to])
                }
                JourneyLeg::Transfer { from, to, .. } => {
                    (Travel::Ride, [snap(from)?, snap(to)?], [place(from), place(to)], [from, to])
                }
                JourneyLeg::Egress { from, .. } => {
                    let places = [place(from), destination.clone()];
                    (Travel::RideThenWalk, [snap(from)?, self.destination], places, [from, from])
                }
                JourneyLeg::Ride { .. } => continue,
            };
            let way = self.vehicle.way(planner, travel, ends, around_s, self.max_ride_s)?;
            let times = [time, time + way.duration_s() as ServiceTime];
            let [left, there] = [0, 1].map(|end| clock.at(times[end], planner.zone(stops[end])));
            legs.insert(i, vec![way.leg(planner, places, [left, there], lists_steps)]);
        }
        Some(legs)
    }
}

/// In a journey that takes a bicycle on board: the seconds of `leg` before the bicycle
/// moves and after it has stopped. `None` when nobody rides it there.
fn around_s(leg: &JourneyLeg) -> Option<[u32; 2]> {
    // On the bicycle nothing is walked.
    leg.way().filter(|&(duration_s, walked_m)| duration_s > 0 && walked_m == 0.0)?;
    Some(match leg {
        JourneyLeg::Access { .. } => [0, PLATFORM_S],
        JourneyLeg::Egress { .. } => [PLATFORM_S, 0],
        _ => [PLATFORM_S, PLATFORM_S],
    })
}

/// The seconds on the bicycle in the same `leg`.
fn ridden_s(leg: &JourneyLeg) -> Option<u32> {
    let [take_s, leave_s] = around_s(leg)?;
    Some(leg.way()?.0 - take_s - leave_s)
}

/// The first and the last stops of the journeys that take the bicycle along: the
/// fastest way at each end, on it or walking with it in hand.
fn stops_with_it(
    planner: &Planner,
    bicycle: &Vehicle,
    start: Snap,
    p: &Prepared,
    max_ride_s: u32,
) -> [Vec<StopWalk>; 2] {
    let riding = &planner.bicycles.riding;
    let [start, end] = [start, p.destination].map(|snap| [Anchor { snap, ms: 0 }]);
    let router = |travel| bicycle.router(planner, travel);
    let (there, back) = rayon::join(
        || router(Travel::Ride).reach(&start, riding, max_ride_s * 1000),
        || router(Travel::RideThenWalk).reach_back(&end, riding, max_ride_s * 1000),
    );
    let fastest = |walks: &[StopWalk], ridden: Vec<(StopIdx, u32)>, other_end: &[StopIdx]| {
        let is_open = |walk: &&StopWalk| {
            let stop = planner.stops.stop(walk.stop);
            bicycle.is_allowed_at(planner, [stop.lon, stop.lat])
        };
        let walks = walks.iter().filter(is_open);
        let walks = walks.map(|walk| walk.at_speed(Some(planner.params.walk_speed_mps)));
        let mut ways: HashMap<StopIdx, StopWalk> = walks.map(|walk| (walk.stop, walk)).collect();
        for (stop, ms) in ridden.into_iter().filter(|(stop, _)| !other_end.contains(stop)) {
            let duration_s = ms.div_ceil(1000) + PLATFORM_S;
            if ways.get(&stop).is_none_or(|walk| duration_s < walk.duration_s) {
                ways.insert(stop, StopWalk { stop, distance_m: 0.0, duration_s });
            }
        }
        let mut ways: Vec<StopWalk> = ways.into_values().collect();
        ways.sort_unstable_by_key(|way| way.stop);
        ways
    };
    [fastest(&p.access, there, &p.places[1]), fastest(&p.egress, back, &p.places[0])]
}

/// The fastest way to each stop near a parking place that the vehicle reaches in
/// `max_ride_s`, and where it may be left on the way to `destination`.
fn feeders(
    planner: &Planner,
    vehicle: &Vehicle,
    start: Snap,
    destination: &Snap,
    max_ride_s: u32,
    max_access_m: f64,
    walk_mps: f64,
) -> HashMap<StopIdx, Feeder> {
    let Spots { spots, riding } = planner.parkings.of(vehicle.mode);
    let whole_m = haversine_m(start.query, destination.query);
    let is_on_the_way = |point| {
        vehicle.mode != Mode::Car
            || haversine_m(start.query, point) <= whole_m
                && haversine_m(point, destination.query) >= whole_m * MIN_WAY_WITHOUT_CAR
    };
    let start = Anchor { snap: start, ms: 0 };
    let router = vehicle.router(planner, Travel::Ride);
    let mut feeders: HashMap<StopIdx, Feeder> = HashMap::new();
    for (spot, ms) in router.reach(&[start], riding, max_ride_s * 1000) {
        if !is_on_the_way(riding.snap(spot).expect("found by a search").query) {
            continue;
        }
        let moving_s = ms.div_ceil(1000);
        let near = &spots[spot as usize];
        let parked_s = vehicle.take_s(false) + moving_s + near.leave_ms / 1000;
        for walk in near.stops.iter().filter(|walk| walk.distance_m <= max_access_m) {
            let walk_s = walk.at_speed(Some(walk_mps)).duration_s;
            let known = feeders.get(&walk.stop);
            if known.is_none_or(|f| (parked_s + walk_s, spot) < (f.parked_s + f.walk_s, f.spot)) {
                feeders.insert(walk.stop, Feeder { spot, moving_s, parked_s, walk_s });
            }
        }
    }
    feeders
}

/// The place where the vehicle waits, with what is known of it.
fn parked_place(planner: &Planner, asked: &OwnVehicle, at: LatLon) -> Option<(Place, Snap)> {
    let LatLon { lat, lon } = at;
    let foot = planner.street.snap([lon, lat], planner.params.snap_radius_m)?;
    let known = asked.parking_id.as_ref().and_then(|id| planner.parking_places.find(id));
    let (name, parking) = known.map(|known| known.place()).map_or_else(
        Default::default,
        |place| (place.name, place.parking),
    );
    let place =
        Place { name, lat, lon, stop_id: None, feed_id: None, station_id: None, parking };
    Some((place, foot))
}

/// Where the vehicle waits, and the seconds on it from there to `destination`. `None`
/// when the traveller has left it behind, or that is too far.
pub fn way_from_parking(
    planner: &Planner,
    asked: &OwnVehicle,
    destination: &Snap,
) -> Option<(Snap, u32)> {
    let (_, foot) = parked_place(planner, asked, asked.parked_at?)?;
    let vehicle = Vehicle::new(planner, asked.mode);
    let (start, max_ride_s) = (vehicle.snap(planner, foot.query)?, asked.max_ride().ok()?);
    let way = vehicle.way_to(planner, destination, start, true, max_ride_s)?;
    Some((foot, way.duration_s()))
}

/// The seconds from `stop` to `destination` on a bicycle that was on board.
pub fn ride_from_stop_s(
    planner: &Planner,
    stop: StopIdx,
    destination: &Snap,
    max_ride_s: u32,
) -> Option<u32> {
    let ends = [*planner.bicycles.riding.snap(stop)?, *destination];
    let bicycle = Vehicle::new(planner, Mode::Bicycle);
    let around_s = [PLATFORM_S, 0];
    let way = bicycle.way(planner, Travel::RideThenWalk, ends, around_s, max_ride_s)?;
    Some(way.duration_s())
}

/// What a plan can ask for.
pub fn known_uses(planner: &Planner) -> Vec<OwnVehicleUses> {
    let uses = |mode| {
        let mut uses = Vec::new();
        if mode != Mode::Car {
            uses.push(VehicleUse::WholeWay);
        }
        if !planner.parkings.of(mode).spots.is_empty() {
            uses.push(VehicleUse::Park);
        }
        if mode == Mode::Bicycle && planner.graphs.iter().any(|g| g.takes_bicycles()) {
            uses.push(VehicleUse::OnBoard);
        }
        OwnVehicleUses { mode, uses }
    };
    let known = [Mode::Bicycle, Mode::Scooter, Mode::Car].map(uses).into_iter();
    known.filter(|known| !known.uses.is_empty()).collect()
}
