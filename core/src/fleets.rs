//! The shared vehicles as the planner takes them.
//!
//! [`run_worker`] links every sharing system to the streets when its data
//! changes and leaves the result in [`Fleets`], which a request takes once. It
//! has nothing to do with the planner generations.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Duration, FixedOffset, Utc};
use chrono_tz::Tz;
use rayon::prelude::*;
use tm_contract::plan::{Leg, Place};
use tm_contract::{Bbox, Mode, ServiceTime};

use crate::access::Profile;
use crate::geo::{contains, grown, haversine_m, union};
use crate::plan::{street_leg, DirectWalk, MIN_GAIN_PER_CHANGE_S};
use crate::raptor::Journey;
use crate::rental::{Fleet, Limits, Returns, Spots, Trip};
use crate::ride::{Motion, Paces, Part, Places, VertexSet};
use crate::sharing::{Modes, RentalMode, ReturnRule, RideRules, Snapshot, System, Zones};
use crate::steps::walk_steps;
use crate::stops::{StopIdx, StopWalk};
use crate::street::{Snap, StreetGraph};
use crate::walk::WalkPath;
use crate::AppState;

const MINUTE_MS: u32 = 60_000;

/// A free vehicle is there now, but who knows in an hour: it is offered to
/// those who take it within this time. Later on only stations are.
const SOON: Duration = Duration::minutes(30);

/// Time a journey on a shared vehicle saves against walking, or it is not worth
/// unlocking one.
const MIN_GAIN_S: u32 = 300;
const MIN_GAIN_MS: u32 = MIN_GAIN_S * 1000;

/// Longest way between a stop and one end of the journey, everything included.
const MAX_FEEDER_MS: u32 = 15 * MINUTE_MS;

/// Speed that tells about when a journey by public transport ends, or starts.
const JOURNEY_MPS: f64 = 6.0;

/// A vehicle is taken only if it can go this many times the length of the ride.
const RANGE_RESERVE: f64 = 1.2;

/// Vehicles closer to each other than about this, in degrees, count as one.
const SAME_PLACE_DEG: f64 = 1e-4;

/// How a kind of vehicle is used.
///
/// Taking a bicycle or a kick scooter is quick, so a short ride is enough. A
/// moped has a helmet to put on. A car has to be parked, which in town takes
/// longer than a short ride: below 8 minutes, some 4 km, a bicycle is as fast.
/// At the other end nobody rides a shared bicycle for much longer than 10 km,
/// or stands on a scooter that is paid by the minute for more than half an
/// hour.
struct Usage {
    profile: Profile,
    pick_up_ms: u32,
    return_ms: u32,
    /// Shortest ride of a direct trip.
    min_ride_ms: u32,
    /// Longest direct trip, everything included.
    max_trip_ms: u32,
    /// Longest walk to the vehicle, and from the station.
    max_walk_ms: u32,
}

fn usage(mode: RentalMode) -> Usage {
    let (profile, pick_up_s, return_s, min_ride, max_trip, max_walk) = match mode {
        RentalMode::Bicycle => (Profile::Bicycle, 60, 30, 4, 45, 10),
        RentalMode::Scooter => (Profile::Scooter, 60, 30, 4, 30, 10),
        RentalMode::Moped => (Profile::Moped, 90, 60, 5, 45, 10),
        RentalMode::Car => (Profile::Car, 120, 240, 8, 60, 15),
    };
    Usage {
        profile,
        pick_up_ms: pick_up_s * 1000,
        return_ms: return_s * 1000,
        min_ride_ms: min_ride * MINUTE_MS,
        max_trip_ms: max_trip * MINUTE_MS,
        max_walk_ms: max_walk * MINUTE_MS,
    }
}

/// The time asked for, and the one at which the vehicles are as they are known.
#[derive(Debug, Clone, Copy)]
pub struct When {
    pub now: DateTime<Utc>,
    pub requested: DateTime<FixedOffset>,
    /// The journey ends at `requested`, else it starts then.
    pub arrive_by: bool,
}

impl When {
    /// When a journey of `ms` from door to door starts.
    pub fn start(&self, ms: u32) -> DateTime<FixedOffset> {
        match self.arrive_by {
            true => self.requested - seconds(ms),
            false => self.requested,
        }
    }

    /// Whether a vehicle that is there now is still there at `time`.
    pub fn is_soon(&self, time: DateTime<FixedOffset>) -> bool {
        (time.to_utc() - self.now).abs() <= SOON
    }

    /// Seconds from the requested time until it is not soon any more.
    pub fn soon_s(&self) -> ServiceTime {
        match self.is_soon(self.requested) {
            true => (self.now + SOON - self.requested.to_utc()).num_seconds() as ServiceTime + 1,
            false => 0,
        }
    }

    /// Whether a journey over `crow_m` probably takes its vehicle at each end
    /// soon.
    pub fn guess_soon(&self, crow_m: f64) -> [bool; 2] {
        let travel = Duration::seconds((crow_m / JOURNEY_MPS) as i64);
        let taken = match self.arrive_by {
            true => [self.requested - travel, self.requested],
            false => [self.requested, self.requested + travel],
        };
        taken.map(|time| self.is_soon(time))
    }

    /// Whether any journey can take a vehicle soon, or later.
    fn can_be(&self, soon: bool) -> bool {
        match (soon, self.arrive_by) {
            (true, false) => self.is_soon(self.requested),
            // It starts at most a day before.
            (true, true) => self.requested.to_utc() - self.now <= Duration::days(1),
            (false, true) => !self.is_soon(self.requested),
            (false, false) => true,
        }
    }
}

/// The vehicles of every system, linked to the streets.
#[derive(Default)]
pub struct Fleets(Vec<Arc<SystemFleets>>);

/// Keeps [`AppState::fleets`] in step with the shared vehicles. Only a system
/// that changed is linked again. Ends with the runtime.
pub async fn run_worker(state: AppState, street: Arc<StreetGraph>, walk_speed_mps: f64) {
    let mut changes = state.sharing().changes();
    let mut fleets: Arc<Fleets> = Arc::default();
    loop {
        let snapshot = changes.borrow_and_update().clone();
        let (street, before) = (street.clone(), fleets);
        let update = move || before.updated(&street, &snapshot, walk_speed_mps);
        let work = tokio::task::spawn_blocking(update);
        fleets = Arc::new(work.await.expect("linking vehicles does not panic"));
        state.set_fleets(fleets.clone());
        if changes.changed().await.is_err() {
            return;
        }
    }
}

impl Fleets {
    fn updated(&self, graph: &StreetGraph, snapshot: &Snapshot, walk_speed_mps: f64) -> Fleets {
        let update = |system: &Arc<System>| {
            let before = self.0.iter().find(|s| s.system.id == system.id);
            match before {
                Some(same) if Arc::ptr_eq(&same.system, system) => same.clone(),
                _ => {
                    let started = Instant::now();
                    let before = before.map(|b| &**b);
                    let fleets = SystemFleets::new(graph, system, before, walk_speed_mps);
                    tracing::debug!(
                        system = system.id,
                        groups = fleets.groups.len(),
                        us = started.elapsed().as_micros(),
                        "vehicles linked to the streets"
                    );
                    Arc::new(fleets)
                }
            }
        };
        Fleets(snapshot.systems.iter().map(update).collect())
    }

    /// The fastest trip from door to door with each of `modes`, if there is one
    /// worth taking. `walk_ms` is the time of the whole way on foot, if it can
    /// be walked.
    pub fn direct(
        &self,
        graph: &StreetGraph,
        [from, to]: [&Snap; 2],
        modes: Modes,
        when: &When,
        walk_ms: Option<u32>,
    ) -> Vec<Rental> {
        let is_soon = |ms| when.is_soon(when.start(ms));
        let best = |mode| {
            let usage = usage(mode);
            let mut max_ms = usage.max_trip_ms;
            if let Some(walk_ms) = walk_ms {
                max_ms = max_ms.min(walk_ms.saturating_sub(MIN_GAIN_MS));
            }
            let mut best = None;
            for (system, group) in self.groups(mode) {
                // Whether it starts soon can depend on how long it takes.
                if ![0, max_ms].map(is_soon).contains(&group.soon) {
                    continue;
                }
                let trip = group.trip(graph, from, to, &usage, max_ms);
                let suits = |t: &Trip| is_soon(t.ms) == group.soon && is_worth_it(t, &usage);
                if let Some(trip) = trip.filter(suits) {
                    max_ms = trip.ms;
                    best = Some(system.rental(group, trip));
                }
            }
            best
        };
        let modes: Vec<RentalMode> = modes.iter().collect();
        modes.into_par_iter().filter_map(best).collect()
    }

    fn groups(&self, mode: RentalMode) -> impl Iterator<Item = (&SystemFleets, &Group)> {
        let groups = self.0.iter().flat_map(|s| s.groups.iter().map(move |g| (&**s, g)));
        groups.filter(move |(_, g)| g.mode == mode)
    }

    /// The stops that a vehicle of `modes` brings much closer to the origin, and
    /// those from where one brings much closer to the destination, for `when`
    /// the journey can take it. `walks` are the stops that can be walked to.
    pub fn feeders(
        &self,
        graph: &StreetGraph,
        stops: &Places,
        ends: [&Snap; 2],
        walks: [&[StopWalk]; 2],
        walk_mps: f64,
        modes: Modes,
        when: &When,
    ) -> [Feeders; 2] {
        let groups = self.0.iter().enumerate().flat_map(|(s, system)| {
            let groups = system.groups.iter().enumerate();
            groups.map(move |(g, group)| ([s, g], group))
        });
        let groups: Vec<_> =
            groups.filter(|(_, g)| modes.contains(g.mode) && when.can_be(g.soon)).collect();
        let of = |end: usize| {
            let find = |&(at, group): &([usize; 2], &Group)| {
                (at, group.soon, group.feed(graph, ends[end], stops, end == 1))
            };
            let found: Vec<_> = groups.par_iter().map(find).collect();

            let walks: HashMap<StopIdx, u32> =
                walks[end].iter().map(|w| (w.stop, w.duration_s)).collect();
            let mut feeders = Feeders::default();
            for (group, soon, found) in found {
                let feeders = feeders.of_mut(soon);
                for (stop, ms) in found {
                    let feeder = Feeder { ms, group };
                    let max_s = match walks.get(&stop) {
                        Some(walk_s) => walk_s.saturating_sub(MIN_GAIN_S),
                        // Too far to be walked, but not to save nothing.
                        None => {
                            let place = stops.snap(stop).expect("found by a search").query;
                            (haversine_m(ends[end].query, place) / walk_mps) as u32
                        }
                    };
                    let is_best = feeders.get(&stop).is_none_or(|f| ms < f.ms);
                    if is_best && feeder.duration_s() <= max_s {
                        feeders.insert(stop, feeder);
                    }
                }
            }
            feeders
        };
        let (access, egress) = rayon::join(|| of(0), || of(1));
        [access, egress]
    }

    /// The way of `feeder` between a stop and an end of the journey. A short
    /// ride is fine here: the search chose it for the time it saves, and has
    /// nothing to put in its place.
    pub fn feeder_trip(
        &self,
        graph: &StreetGraph,
        feeder: Feeder,
        from: &Snap,
        to: &Snap,
    ) -> Option<Rental> {
        let [system, group] = feeder.group;
        let system = &self.0[system];
        let group = &system.groups[group];
        let trip = group.fleet.trip(graph, from, to, &group.feeder_limits())?;
        debug_assert_eq!(trip.ms, feeder.ms);
        Some(system.rental(group, trip))
    }
}

/// The way between a stop and one end of the journey.
#[derive(Debug, Clone, Copy)]
pub struct Feeder {
    ms: u32,
    /// Indices of the system and of the group in it.
    group: [usize; 2],
}

impl Feeder {
    fn duration_s(&self) -> u32 {
        self.ms.div_ceil(1000)
    }
}

/// The stops where a vehicle is better than walking: one that can be expected
/// there later, and one that is there now.
#[derive(Debug, Default)]
pub struct Feeders([HashMap<StopIdx, Feeder>; 2]);

impl Feeders {
    fn of(&self, soon: bool) -> &HashMap<StopIdx, Feeder> {
        &self.0[soon as usize]
    }

    fn of_mut(&mut self, soon: bool) -> &mut HashMap<StopIdx, Feeder> {
        &mut self.0[soon as usize]
    }

    pub fn is_empty(&self, soon: bool) -> bool {
        self.of(soon).is_empty()
    }

    /// The stops, some of them twice.
    pub fn stops(&self) -> impl Iterator<Item = StopIdx> + '_ {
        self.0.iter().flat_map(|feeders| feeders.keys().copied())
    }

    /// As the search takes them. Nothing of the way counts as walked.
    pub fn walks(&self, soon: bool) -> Vec<StopWalk> {
        let walk = |(&stop, feeder): (&StopIdx, &Feeder)| StopWalk {
            stop,
            distance_m: 0.0,
            duration_s: feeder.duration_s(),
        };
        let mut stops: Vec<StopWalk> = self.of(soon).iter().map(walk).collect();
        stops.sort_unstable_by_key(|w| w.stop);
        stops
    }

    /// The one that takes `duration_s` to `stop`: a walk takes much longer.
    pub fn get(&self, soon: bool, stop: StopIdx, duration_s: u32) -> Option<Feeder> {
        let feeder = self.of(soon).get(&stop).copied();
        feeder.filter(|f| f.duration_s() == duration_s)
    }
}

/// A journey by public transport that takes a vehicle to the first stop, from
/// the last one, or both.
pub struct Fed {
    pub journey: Journey,
    pub ends: [Option<Rental>; 2],
}

/// Whether `journey` with a vehicle saves enough time next to those that walk
/// instead and to the whole way on foot.
pub fn saves_time(journey: &Journey, walked: &[Journey], walk: Option<DirectWalk>) -> bool {
    let gain_s = MIN_GAIN_S as ServiceTime;
    let beats = |other: &Journey| {
        let changes = journey.rides().saturating_sub(other.rides()) as ServiceTime;
        let saved = (journey.departure - other.departure).max(0)
            + (other.arrival - journey.arrival).max(0);
        saved >= gain_s + changes * MIN_GAIN_PER_CHANGE_S
    };
    let takes_s = journey.arrival - journey.departure;
    walked.iter().all(beats) && walk.is_none_or(|w| takes_s + gain_s <= w.duration_s as ServiceTime)
}

/// Whether `journey` with `ridden_s` on a vehicle spares enough next to the way from
/// door to door on it, given as its duration and the time on the vehicle: a minute
/// less on the vehicle counts as much as a minute less of travel.
pub fn spares_effort(journey: &Journey, ridden_s: u32, door_to_door: [u32; 2]) -> bool {
    let effort_s = (journey.arrival - journey.departure) as u32 + ridden_s;
    effort_s + 2 * MIN_GAIN_S <= door_to_door.iter().sum()
}

impl Fed {
    /// [`spares_effort`] next to those of `direct` with the same kind of vehicle.
    pub fn spares_effort(&self, direct: &[Rental]) -> bool {
        let rentals = || self.ends.iter().flatten();
        let ridden_s: u32 = rentals().map(Rental::ridden_s).sum();
        direct
            .iter()
            .filter(|d| rentals().any(|r| r.mode == d.mode))
            .all(|d| spares_effort(&self.journey, ridden_s, [d.duration_s(), d.ridden_s()]))
    }
}

/// The stretches of `trip` on the vehicle.
fn ridden(trip: &Trip) -> impl Iterator<Item = &Part> {
    trip.parts.iter().filter(|p| p.motion == Motion::Ride)
}

/// Whether enough of `trip`, from door to door, is on the vehicle.
fn is_worth_it(trip: &Trip, usage: &Usage) -> bool {
    let ridden_m: f64 = ridden(trip).map(|p| p.distance_m).sum();
    let all_m: f64 = trip.parts.iter().map(|p| p.distance_m).sum();
    ridden(trip).map(|p| p.ms).sum::<u32>() >= usage.min_ride_ms && 2.0 * ridden_m >= all_m
}

/// The fleets of one state of a system.
struct SystemFleets {
    system: Arc<System>,
    /// `None` outside the street network.
    rules: Option<Arc<StreetRules>>,
    groups: Vec<Group>,
}

/// Vehicles of one mode that are given back in the same way.
struct Group {
    mode: RentalMode,
    /// What can be taken now, else what can be expected later.
    soon: bool,
    fleet: Fleet,
    /// By index in `fleet.pick_ups`.
    pick_ups: Vec<PickUp>,
    /// By index in the stations of `fleet.returns`.
    stations: Vec<usize>,
    /// Boxes around the places from which a vehicle can be reached on foot, and
    /// around those that can be reached from where it is left.
    origins: Bbox,
    destinations: Bbox,
}

#[derive(Debug, Clone, Copy)]
enum PickUp {
    /// Index in [`System::vehicles`].
    Vehicle(usize),
    /// Indices in [`System::stations`] and [`System::types`].
    Station(usize, usize),
}

/// Something that can be rented at a place.
struct Offer {
    pick_up: PickUp,
    point: [f64; 2],
    type_idx: usize,
    return_rule: ReturnRule,
    range_m: u32,
    count: u32,
}

impl SystemFleets {
    fn new(
        graph: &StreetGraph,
        system: &Arc<System>,
        before: Option<&SystemFleets>,
        walk_speed_mps: f64,
    ) -> SystemFleets {
        let known = before.and_then(|b| b.rules.clone());
        let Some(area) = served_area(system).filter(|&area| overlap(area, graph.bbox())) else {
            return SystemFleets { system: system.clone(), rules: known, groups: Vec::new() };
        };
        let rules = known
            .filter(|r| r.hold_for(system, area))
            .unwrap_or_else(|| Arc::new(StreetRules::new(graph, system, area)));
        let groups = [true, false]
            .into_iter()
            .flat_map(|soon| groups(graph, system, &rules, soon, walk_speed_mps))
            .collect();
        SystemFleets { system: system.clone(), rules: Some(rules), groups }
    }

    fn rental(&self, group: &Group, trip: Trip) -> Rental {
        Rental {
            system: self.system.clone(),
            mode: group.mode,
            pick_up: group.pick_ups[trip.pick_up as usize],
            station: trip.give_back.map(|s| group.stations[s as usize]),
            trip,
        }
    }
}

/// What can be rented now, or later: what a station has now says little about
/// tomorrow, but that it rents bicycles does.
fn offers(system: &System, soon: bool) -> Vec<Offer> {
    let mut offers = Vec::new();
    if soon {
        offers.extend(system.vehicles.iter().enumerate().map(|(i, v)| Offer {
            pick_up: PickUp::Vehicle(i),
            point: [v.lon, v.lat],
            type_idx: v.type_idx,
            return_rule: v.return_rule,
            range_m: v.range_m.unwrap_or(u32::MAX),
            count: 1,
        }));
    }
    for (i, station) in system.stations.iter().enumerate().filter(|(_, s)| s.is_renting) {
        let mut offer = |type_idx: usize, return_rule: ReturnRule, count: u32| {
            offers.push(Offer {
                pick_up: PickUp::Station(i, type_idx),
                point: [station.lon, station.lat],
                type_idx,
                return_rule,
                range_m: u32::MAX,
                count,
            })
        };
        for v in station.vehicles.iter().filter(|v| v.count > 0 || !soon) {
            offer(v.type_idx, v.return_rule, v.count);
        }
        if !soon {
            for (t, kind) in system.types.iter().enumerate() {
                if station.modes.contains(kind.mode) {
                    offer(t, kind.return_rule.unwrap_or(ReturnRule::AnyStation), 0);
                }
            }
        }
    }
    offers
}

/// The groups of a system that can be reached from the streets. A vehicle that
/// can be left anywhere or at a station is in two of them, because the zones may
/// close the streets around a station.
fn groups(
    graph: &StreetGraph,
    system: &System,
    rules: &StreetRules,
    soon: bool,
    walk_speed_mps: f64,
) -> Vec<Group> {
    let returning: Vec<Vec<usize>> = (0..system.types.len())
        .map(|t| {
            let stations = system.stations.iter().enumerate();
            let open = stations.filter(|(_, s)| if soon { s.takes_back(t) } else { s.is_returning });
            open.map(|(i, _)| i).collect()
        })
        .collect();
    // Mode, rules of the streets, stations where it goes back, if it has to.
    type Key<'a> = (RentalMode, usize, Option<&'a [usize]>);
    let mut by_key: Vec<(Key, Vec<Offer>)> = Vec::new();
    for offer in offers(system, soon) {
        let t = offer.type_idx;
        let (mode, class) = (system.types[t].mode, rules.of_type[t]);
        let anywhere = offer.return_rule == ReturnRule::Anywhere;
        let anywhere = (anywhere && rules.closed[class].open.is_some()).then_some(None);
        // Nobody goes anywhere with a vehicle that has to come back.
        let has_station = offer.return_rule != ReturnRule::SameStation && !returning[t].is_empty();
        let at_station = has_station.then_some(Some(&returning[t][..]));
        for stations in anywhere.into_iter().chain(at_station) {
            let key = (mode, class, stations);
            let i = by_key.iter().position(|g| g.0 == key).unwrap_or_else(|| {
                by_key.push((key, Vec::new()));
                by_key.len() - 1
            });
            by_key[i].1.push(Offer { ..offer });
        }
    }

    let link = |((mode, class, stations), offers): (Key, Vec<Offer>)| {
        let Usage { profile, max_walk_ms, .. } = usage(mode);
        let walk_m = f64::from(max_walk_ms) / 1000.0 * walk_speed_mps;
        let offers = one_per_place(offers);
        let points: Vec<[f64; 2]> = offers.iter().map(|o| o.point).collect();
        let pick_ups = Spots::new(graph, profile, &points);
        let closed = &rules.closed[class];
        let (returns, ends) = match stations {
            None => (Returns::Anywhere { except: closed.no_return.clone() }, closed.open?),
            Some(stations) => {
                let of = |&s: &usize| [system.stations[s].lon, system.stations[s].lat];
                let points: Vec<[f64; 2]> = stations.iter().map(of).collect();
                let spots = Spots::new(graph, profile, &points);
                let ends = spots.extent()?;
                (Returns::At(spots), ends)
            }
        };
        Some(Group {
            mode,
            soon,
            origins: grown(pick_ups.extent()?, walk_m),
            destinations: grown(ends, walk_m),
            fleet: Fleet {
                paces: Paces::new(profile, walk_speed_mps),
                pick_ups,
                ranges_m: offers.iter().map(|o| o.range_m).collect(),
                returns,
                no_ride: closed.no_ride.clone(),
            },
            pick_ups: offers.iter().map(|o| o.pick_up).collect(),
            stations: stations.unwrap_or_default().to_vec(),
        })
    };
    by_key.into_iter().filter_map(link).collect()
}

/// Of the vehicles at one place the one that goes furthest, or the kind that
/// most of them are.
fn one_per_place(offers: Vec<Offer>) -> Vec<Offer> {
    let mut best: Vec<Offer> = Vec::new();
    let mut at: HashMap<[i64; 2], usize> = HashMap::new();
    for offer in offers {
        let i = *at
            .entry(offer.point.map(|deg| (deg / SAME_PLACE_DEG).round() as i64))
            .or_insert(best.len());
        match best.get_mut(i) {
            None => best.push(offer),
            Some(b) if (offer.range_m, offer.count) > (b.range_m, b.count) => *b = offer,
            Some(_) => {}
        }
    }
    best
}

impl Group {
    /// The fastest trip of at most `max_ms` that the vehicle has the range for.
    fn trip(
        &self,
        graph: &StreetGraph,
        from: &Snap,
        to: &Snap,
        usage: &Usage,
        max_ms: u32,
    ) -> Option<Trip> {
        let crow_m = haversine_m(from.query, to.query);
        let top_mps = f64::from(usage.profile.top_kmh()) / 3.6;
        if crow_m > f64::from(max_ms) / 1000.0 * top_mps
            || !contains(self.origins, from.query)
            || !contains(self.destinations, to.query)
        {
            return None;
        }
        let mut limits = Limits {
            max_ms,
            max_walk_ms: usage.max_walk_ms,
            pick_up_ms: usage.pick_up_ms,
            return_ms: usage.return_ms,
            min_range_m: (crow_m * RANGE_RESERVE) as u32,
        };
        // Vehicles that turn out not to go far enough are left out next time.
        for _ in 0..3 {
            let trip = self.fleet.trip(graph, from, to, &limits)?;
            let ride_m: f64 = trip.legs()[1].iter().map(|p| p.distance_m).sum();
            limits.min_range_m = (ride_m * RANGE_RESERVE) as u32;
            if self.fleet.ranges_m[trip.pick_up as usize] >= limits.min_range_m {
                return Some(trip);
            }
        }
        None
    }

    /// The ways from `point` to `stops`, or from them.
    fn feed(
        &self,
        graph: &StreetGraph,
        point: &Snap,
        stops: &Places,
        from_stops: bool,
    ) -> Vec<(StopIdx, u32)> {
        let served = if from_stops { self.destinations } else { self.origins };
        if !contains(served, point.query) {
            return Vec::new();
        }
        let limits = self.feeder_limits();
        if from_stops {
            self.fleet.egress(graph, stops, point, &limits)
        } else {
            self.fleet.access(graph, point, stops, &limits)
        }
    }

    /// The vehicle can go as far as it gets in the time.
    fn feeder_limits(&self) -> Limits {
        let usage = usage(self.mode);
        let ridden_ms = MAX_FEEDER_MS - usage.pick_up_ms - usage.return_ms;
        let ridden_m = f64::from(ridden_ms) / 3.6e3 * f64::from(usage.profile.top_kmh());
        Limits {
            max_ms: MAX_FEEDER_MS,
            max_walk_ms: usage.max_walk_ms,
            pick_up_ms: usage.pick_up_ms,
            return_ms: usage.return_ms,
            min_range_m: (ridden_m * RANGE_RESERVE) as u32,
        }
    }
}

/// Where a system lets its vehicles ride and stand, as street vertices. It
/// takes a look at every vertex, so it is kept until the zones change.
struct StreetRules {
    zones: Option<Arc<Zones>>,
    area: Bbox,
    type_ids: Vec<String>,
    /// Index in `closed` for each of `type_ids`.
    of_type: Vec<usize>,
    closed: Vec<Closed>,
}

/// The rules of the zones for some types.
struct Closed {
    no_ride: Arc<VertexSet>,
    no_return: Arc<VertexSet>,
    /// Extent of the vertices where a vehicle can be left, if there are any.
    open: Option<Bbox>,
}

impl StreetRules {
    fn new(graph: &StreetGraph, system: &System, area: Bbox) -> StreetRules {
        let zones = system.zones.as_deref();
        // Types with the same rules in every zone share the sets.
        let mut known: Vec<(Vec<Option<RideRules>>, RideRules)> = Vec::new();
        let (mut of_type, mut closed) = (Vec::new(), Vec::new());
        for kind in &system.types {
            let zone_rules = |z: &Zones| {
                let of = |zone: &crate::sharing::Zone| Some(zone.rule(&kind.id)?.ride);
                (z.zones.iter().map(of).collect(), z.rules_elsewhere(&kind.id))
            };
            let rules = zones.map_or((Vec::new(), RideRules::UNRESTRICTED), zone_rules);
            let class = known.iter().position(|k| *k == rules).unwrap_or_else(|| {
                closed.push(Closed::new(graph, zones, &kind.id, rules.1, area));
                known.push(rules);
                known.len() - 1
            });
            of_type.push(class);
        }
        StreetRules {
            zones: system.zones.clone(),
            area,
            type_ids: system.types.iter().map(|t| t.id.clone()).collect(),
            of_type,
            closed,
        }
    }

    fn hold_for(&self, system: &System, area: Bbox) -> bool {
        let same_zones = match (&self.zones, &system.zones) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        same_zones && self.area == area && self.type_ids.iter().eq(system.types.iter().map(|t| &t.id))
    }
}

impl Closed {
    /// `area` is where the operator works as far as its vehicles tell. It
    /// counts when no zone says so: else a ride could end in the next town.
    fn new(
        graph: &StreetGraph,
        zones: Option<&Zones>,
        type_id: &str,
        elsewhere: RideRules,
        area: Bbox,
    ) -> Closed {
        let zones = zones.filter(|z| !z.zones.is_empty());
        let zoned = zones.map(|z| z.zones.iter().map(|zone| zone.bbox).reduce(union).expect("not empty"));
        let (mut no_ride, mut no_return, mut open) = (Vec::new(), Vec::new(), None);
        for v in 0..graph.node_count() as u32 {
            let point = graph.coord(v);
            let rules = match zones {
                Some(zones) if zoned.is_some_and(|b| contains(b, point)) => zones.rules_at(point, type_id),
                _ => elsewhere,
            };
            if !rules.through {
                no_ride.push(v);
            }
            if rules.end && (!elsewhere.end || contains(area, point)) {
                let [lon, lat] = point;
                open = Some(union(open.unwrap_or([lon, lat, lon, lat]), [lon, lat, lon, lat]));
            } else {
                no_return.push(v);
            }
        }
        Closed {
            no_ride: Arc::new(no_ride.into_iter().collect()),
            no_return: Arc::new(no_return.into_iter().collect()),
            open,
        }
    }
}

/// The extent of the vehicles and stations of a system and 1 km more, in steps
/// of 0.01 degrees: a new area means to compute the rules again.
fn served_area(system: &System) -> Option<Bbox> {
    let [min_lon, min_lat, max_lon, max_lat] = grown(system.bbox?, 1000.0);
    let (floor, ceil) = (|d: f64| (d * 100.0).floor() / 100.0, |d: f64| (d * 100.0).ceil() / 100.0);
    Some([floor(min_lon), floor(min_lat), ceil(max_lon), ceil(max_lat)])
}

fn overlap(a: Bbox, b: Bbox) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// A walk, a ride and a walk, with the vehicle of the ride.
pub struct Rental {
    system: Arc<System>,
    mode: RentalMode,
    pick_up: PickUp,
    /// Index in [`System::stations`] of the one it goes back to.
    station: Option<usize>,
    trip: Trip,
}

impl Rental {
    /// Everything included.
    pub fn ms(&self) -> u32 {
        self.trip.ms
    }

    pub fn duration_s(&self) -> u32 {
        self.trip.ms.div_ceil(1000)
    }

    fn ridden_s(&self) -> u32 {
        ridden(&self.trip).map(|p| p.ms).sum::<u32>() / 1000
    }

    /// The legs between two places in `zone`, without the walks of no length. The
    /// ride begins when the traveller is at the vehicle and ends when it is given
    /// back. With `street` the walks have their steps.
    pub fn legs(
        &self,
        from: Place,
        to: Place,
        departure: DateTime<FixedOffset>,
        zone: Tz,
        street: Option<&StreetGraph>,
    ) -> Vec<Leg> {
        let [before, ride, after] = self.trip.legs();
        let ms = |parts: &[Part]| parts.iter().map(|p| p.ms).sum::<u32>();
        let taken_ms = ms(before);
        let given_ms = self.trip.ms - ms(after);
        // The clocks can change on the way.
        let at = |ms: u32| (departure + seconds(ms)).with_timezone(&zone).fixed_offset();

        let rental = match self.pick_up {
            PickUp::Vehicle(v) => self.system.rental_of_vehicle(v),
            PickUp::Station(s, type_idx) => self.system.rental_at_station(s, type_idx),
        };
        let pick_up = match self.pick_up {
            PickUp::Vehicle(v) => {
                let v = &self.system.vehicles[v];
                self.on_street([v.lon, v.lat])
            }
            PickUp::Station(s, _) => self.at_station(s),
        };
        let give_back = match (self.station, after.first()) {
            (Some(s), _) => self.at_station(s),
            (None, Some(walk)) => self.on_street(walk.geometry[0]),
            (None, None) => to.clone(),
        };
        let mut legs = Vec::new();
        if !before.is_empty() {
            let (end, times) = (pick_up.clone(), [at(0), at(taken_ms)]);
            legs.push(leg(Mode::Walk, from, end, before, times, street));
        }
        let mode = self.mode.into();
        let times = [at(taken_ms), at(given_ms)];
        let mut ride = leg(mode, pick_up, give_back.clone(), ride, times, None);
        ride.rental = Some(rental);
        legs.push(ride);
        if !after.is_empty() {
            let times = [at(given_ms), at(self.trip.ms)];
            legs.push(leg(Mode::Walk, give_back, to, after, times, street));
        }
        legs
    }

    fn at_station(&self, station: usize) -> Place {
        let station = &self.system.stations[station];
        let name = if station.name.is_empty() { &self.system.name } else { &station.name };
        Place {
            name: name.clone(),
            station_id: Some(station.id.clone()),
            ..self.on_street([station.lon, station.lat])
        }
    }

    fn on_street(&self, [lon, lat]: [f64; 2]) -> Place {
        Place {
            name: String::new(),
            lat,
            lon,
            stop_id: None,
            feed_id: None,
            station_id: None,
            parking: None,
        }
    }
}

/// Rounded up, as the times of walks are.
fn seconds(ms: u32) -> Duration {
    Duration::seconds(ms.div_ceil(1000).into())
}

/// The leg along `parts`, with its steps when `street` is given.
pub fn leg(
    mode: Mode,
    from: Place,
    to: Place,
    parts: &[Part],
    [departure, arrival]: [DateTime<FixedOffset>; 2],
    street: Option<&StreetGraph>,
) -> Leg {
    let mut path = WalkPath {
        distance_m: parts.iter().map(|p| p.distance_m).sum(),
        geometry: Vec::new(),
        edges: Vec::new(),
    };
    for part in parts {
        // A part starts where the one before ends.
        let known = path.geometry.len().saturating_sub(1);
        path.geometry.truncate(known);
        path.geometry.extend(&part.geometry);
        path.edges.extend(part.edges.iter().map(|edge| edge.shifted(known as u32)));
    }
    let steps = street.map_or(Vec::new(), |street| walk_steps(street, &path));
    Leg { steps, ..street_leg(mode, from, to, path, departure, arrival) }
}
