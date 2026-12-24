//! Other departures for the rides of a journey: any line between the places of the
//! same two stops, among the trips that the search of the plan holds.
//! They are at their real-time times, and canceled trips are not among them.

use std::collections::HashSet;

use chrono::NaiveDate;
use tm_contract::ServiceTime;

use crate::raptor::{Journey, JourneyLeg, PatternStore, Ride};
use crate::same_train::TrainCall;
use crate::stop_search::StopSearch;
use crate::stops::{LinkedStops, StopIdx, StopWalk};

/// Alternatives of a ride that keep the connections, at most.
const MAX_FITTING: usize = 3;

/// A change is tight when it leaves less time, after the walk, than this part of
/// the time on vehicles, between these limits, and when missing it costs more
/// than [`MIN_LOSS_S`].
const TIGHT_PART: ServiceTime = 15;
const TIGHT_S: [ServiceTime; 2] = [120, 300];
const MIN_LOSS_S: ServiceTime = 1800;

/// Time to spare below which a change can be tight, in a journey with
/// `on_board_s` on vehicles.
pub fn enough_to_spare_s(on_board_s: ServiceTime) -> ServiceTime {
    let [least, most] = TIGHT_S;
    (on_board_s / TIGHT_PART).clamp(least, most)
}

/// What a ride has to fit in: the way between the places of two stops, and what
/// comes before and after it.
pub struct Gap<B, O> {
    pub from: StopIdx,
    pub to: StopIdx,
    /// When the traveller can set out for a stop.
    pub start: ServiceTime,
    /// The walk to a stop from the ride before, or from the origin.
    pub before: B,
    /// Time to change vehicles after that walk, 0 when there is no ride before.
    pub wait_s: ServiceTime,
    /// The walk from a stop to the next ride, or to the destination.
    pub onward: O,
    /// Time to change vehicles after that walk, 0 when there is no next ride.
    pub change_s: ServiceTime,
    /// Departure of the next ride, `None` when there is none.
    pub next: Option<ServiceTime>,
}

/// Another departure for a ride.
pub struct Other {
    pub ride: Ride,
    pub keeps_connections: bool,
    /// [`Gap::before`] to where it starts.
    pub before_s: ServiceTime,
    /// [`Gap::onward`] from where it ends.
    pub onward_s: ServiceTime,
}

/// The trips held by a search, as other departures.
pub struct Departures<'a> {
    pub linked: &'a LinkedStops,
    pub places: &'a StopSearch,
    pub store: &'a PatternStore,
    /// As [`crate::raptor::Search::walk_mps`].
    pub walk_mps: Option<f64>,
    /// Latest arrival at the destination.
    pub latest: ServiceTime,
}

impl Departures<'_> {
    /// Other rides for `gap` than the one that leaves at `departure`, by
    /// departure, and whether they fit: the ones that do and leave nearest to it,
    /// and the best one after it in any case. `is_shown` knows that ride, also as
    /// another version of the same train.
    pub fn others<B, O>(
        &self,
        gap: &Gap<B, O>,
        departure: ServiceTime,
        is_shown: impl Fn(&Ride) -> bool,
    ) -> Vec<Other>
    where
        B: Fn(StopIdx) -> Option<ServiceTime>,
        O: Fn(StopIdx) -> Option<ServiceTime>,
    {
        let limit = gap.next.unwrap_or(self.latest);
        let rides = self.rides(gap, ServiceTime::MIN);
        // Without those that leave no later than another one and are not there
        // earlier.
        let mut earliest = ServiceTime::MAX;
        let mut best = rides.clone();
        best.retain(|&(_, there)| {
            let is_earlier = there < earliest;
            earliest = earliest.min(there);
            is_earlier
        });
        let next = best
            .iter()
            .rfind(|(r, _)| r.departure > departure && !is_shown(r))
            .copied();

        // Who catches the same vehicle afterwards does not mind a slower ride.
        let mut fitting = if gap.next.is_some() { rides } else { best };
        fitting.retain(|&(_, there)| there <= limit);
        fitting.sort_by_key(|(r, _)| (r.departure - departure).abs());
        let mut out: Vec<Other> = Vec::new();
        let is_new = |out: &[Other], ride: &Ride| {
            let is_listed = out.iter().any(|known| self.is_same(&known.ride, ride));
            !is_listed && !is_shown(ride)
        };
        let other = |(ride, there): (Ride, ServiceTime)| {
            Some(Other {
                ride,
                keeps_connections: there <= limit,
                before_s: (gap.before)(self.board_stop(&ride))?,
                onward_s: there - gap.change_s - ride.arrival,
            })
        };
        for found in fitting {
            if out.len() < MAX_FITTING && is_new(&out, &found.0) {
                out.extend(other(found));
            }
        }
        out.extend(next.filter(|(ride, _)| is_new(&out, ride)).and_then(other));
        out.sort_by_key(|o| o.ride.departure);
        out
    }

    /// Whether missing the ride that is at `gap.from` and `gap.to` at these times,
    /// which `is_shown` knows, costs much time.
    pub fn is_costly_to_miss<B, O>(
        &self,
        gap: &Gap<B, O>,
        departure: ServiceTime,
        arrival: ServiceTime,
        is_shown: impl Fn(&Ride) -> bool,
    ) -> bool
    where
        B: Fn(StopIdx) -> Option<ServiceTime>,
        O: Fn(StopIdx) -> Option<ServiceTime>,
    {
        let Some(onward_s) = (gap.onward)(gap.to) else {
            return false;
        };
        let there = arrival + onward_s + gap.change_s;
        let later = self.rides(gap, departure + 1);
        let others = later.iter().filter(|(ride, _)| !is_shown(ride));
        let next = others.map(|&(_, there)| there).min();
        // Without one, what the store does not hold leaves later still.
        let known_until = self.store.known_until().min(self.latest);
        next.unwrap_or(known_until) - there > MIN_LOSS_S
    }

    /// The rides for `gap` from `earliest` on: last departure first, each with
    /// the time when the traveller is ready for what comes after it.
    fn rides<B, O>(&self, gap: &Gap<B, O>, earliest: ServiceTime) -> Vec<(Ride, ServiceTime)>
    where
        B: Fn(StopIdx) -> Option<ServiceTime>,
        O: Fn(StopIdx) -> Option<ServiceTime>,
    {
        let to = place(self.linked, self.places, gap.to);
        let mut rides: Vec<(Ride, ServiceTime)> = Vec::new();
        // Nobody walks to another stop of the place for a vehicle that comes by.
        let mut comes_by: HashSet<(u32, u32)> = HashSet::new();
        for from in place(self.linked, self.places, gap.from) {
            let Some(before_s) = (gap.before)(from) else { continue };
            let ready = gap.start + before_s + gap.wait_s;
            let first = rides.len();
            let found = self.store.rides(from, &to, ready.max(earliest));
            let found = found.filter(|r| !comes_by.contains(&(r.pattern, r.trip)));
            rides.extend(found.filter_map(|ride| {
                let onward_s = (gap.onward)(self.alight_stop(&ride))?;
                Some((ride, ride.arrival + onward_s + gap.change_s))
            }));
            comes_by.extend(rides[first..].iter().map(|(r, _)| (r.pattern, r.trip)));
        }
        // Trains by trip too: which version of one is first must not depend on what
        // the search has met before.
        let version = |r: &Ride| Some((self.train(r)?.number, self.run(r)));
        rides.sort_by(|(a, a_there), (b, b_there)| {
            let order = (b.departure, a_there).cmp(&(a.departure, b_there));
            order.then_with(|| version(a).cmp(&version(b)))
        });
        rides
    }

    /// Whether two rides between the same two places are one departure: on one trip,
    /// on two versions of one train, or on one line at the same times.
    pub fn is_same(&self, a: &Ride, b: &Ride) -> bool {
        let trains = self.train(a).zip(self.train(b));
        let line = |r: &Ride| {
            let p = self.store.pattern(r.pattern);
            let ends = [self.board_stop(r), self.alight_stop(r)];
            (p.graph, p.route_id(), p.trip_short_name(r.trip as usize), ends, r.departure, r.arrival)
        };
        self.run(a) == self.run(b)
            || trains.is_some_and(|(a, b)| a.agrees_with(&b))
            || line(a) == line(b)
    }

    fn train(&self, ride: &Ride) -> Option<TrainCall<'_>> {
        let stop = self.linked.stop(self.board_stop(ride));
        Some(TrainCall {
            number: self.store.pattern(ride.pattern).trip_short_name(ride.trip as usize)?,
            departure: ride.departure.into(),
            station: [stop.lon, stop.lat],
        })
    }

    /// The trip and the service date of a ride.
    pub fn run(&self, ride: &Ride) -> (&str, Option<NaiveDate>) {
        let (p, trip) = (self.store.pattern(ride.pattern), ride.trip as usize);
        (p.trip_id(trip), p.service_date(trip))
    }

    fn board_stop(&self, ride: &Ride) -> StopIdx {
        self.store.pattern(ride.pattern).stops[ride.board_pos as usize]
    }

    fn alight_stop(&self, ride: &Ride) -> StopIdx {
        self.store.pattern(ride.pattern).stops[ride.alight_pos as usize]
    }

    pub fn transfer_s(&self, from: StopIdx, to: StopIdx) -> Option<ServiceTime> {
        if from == to {
            return Some(0);
        }
        let walks = &self.linked.transfers[from as usize];
        let walk = walks.iter().find(|w| w.stop == to)?.at_speed(self.walk_mps);
        Some(walk.duration_s as ServiceTime)
    }
}

/// `stop` and the others of its place that can be walked to, of the same feed: a
/// ticket for another operator is another journey.
pub fn place(linked: &LinkedStops, places: &StopSearch, stop: StopIdx) -> Vec<StopIdx> {
    let same = places.place_of(stop).map_or(&[][..], |place| &place.stops);
    let is_same = |s: &StopIdx| linked.graph(*s) == linked.graph(stop) && same.contains(s);
    let near = linked.transfers[stop as usize].iter().map(|w| w.stop);
    std::iter::once(stop).chain(near.filter(is_same)).collect()
}

/// What the alternatives of one plan depend on.
pub struct Alternatives<'a> {
    pub departures: Departures<'a>,
    /// Time to change vehicles, on top of the walk.
    pub change_s: ServiceTime,
    /// Walks from the origin and to the destination.
    pub access: &'a [StopWalk],
    pub egress: &'a [StopWalk],
    /// Earliest departure from the origin.
    pub earliest: ServiceTime,
}

impl Alternatives<'_> {
    /// Those of each leg of `journey`: none of a walk, and none of the vehicle that
    /// the traveller is on.
    pub fn of(&self, journey: &Journey) -> Vec<Vec<Other>> {
        (0..journey.legs.len()).map(|i| self.of_leg(journey, i)).collect()
    }

    fn of_leg(&self, journey: &Journey, i: usize) -> Vec<Other> {
        let trips = &self.departures;
        let shown = trips.store.ride(&journey.legs[i]);
        let Some(shown) = shown.filter(|r| trips.board_stop(r) != trips.linked.vehicle()) else {
            return Vec::new();
        };
        let is_shown = |ride: &Ride| self.departures.is_same(ride, &shown);
        let gap = self.gap(journey, i, &shown);
        self.departures.others(&gap, shown.departure, is_shown)
    }

    /// Whether the change to the ride that is the `i`-th leg of `journey` is a
    /// risk: it can fail for a small delay, and the next departure is far.
    pub fn is_tight(&self, journey: &Journey, i: usize) -> bool {
        let store = self.departures.store;
        let last = self.first_ride(journey.legs[..i].iter().rev());
        let (Some(last), Some(shown)) = (last, store.ride(&journey.legs[i])) else {
            return false;
        };
        let walk_s = match journey.legs[i - 1] {
            JourneyLeg::Transfer { duration_s, .. } => duration_s as ServiceTime,
            _ => 0,
        };
        let rides = journey.legs.iter().filter_map(|l| store.ride(l));
        let on_board_s: ServiceTime = rides.map(|r| r.arrival - r.departure).sum();
        let spare_s = shown.departure - last.arrival - walk_s;
        if spare_s >= enough_to_spare_s(on_board_s) {
            return false;
        }
        let gap = self.gap(journey, i, &shown);
        let is_shown = |ride: &Ride| self.departures.is_same(ride, &shown);
        self.departures.is_costly_to_miss(&gap, shown.departure, shown.arrival, is_shown)
    }

    /// What can take the place of `shown`, the `i`-th leg of `journey`, has to
    /// fit in this.
    fn gap<'s>(
        &'s self,
        journey: &'s Journey,
        i: usize,
        shown: &Ride,
    ) -> Gap<
        impl Fn(StopIdx) -> Option<ServiceTime> + 's,
        impl Fn(StopIdx) -> Option<ServiceTime> + 's,
    > {
        let (before, after) = (&journey.legs[..i], &journey.legs[i + 1..]);
        let last = self.first_ride(before.iter().rev());
        let next = self.first_ride(after.iter());
        let trips = &self.departures;
        let before = move |stop: StopIdx| match last {
            Some(last) => trips.transfer_s(trips.alight_stop(&last), stop),
            None => self.end_s(before.first()?, self.access, stop),
        };
        let onward = move |stop: StopIdx| match next {
            Some(next) => trips.transfer_s(stop, trips.board_stop(&next)),
            None => self.end_s(after.last()?, self.egress, stop),
        };
        Gap {
            from: trips.board_stop(shown),
            to: trips.alight_stop(shown),
            start: last.map_or(self.earliest, |last| last.arrival),
            before,
            wait_s: last.map_or(0, |_| self.change_s),
            onward,
            change_s: next.map_or(0, |_| self.change_s),
            next: next.map(|next| next.departure),
        }
    }

    fn first_ride<'l>(&self, mut legs: impl Iterator<Item = &'l JourneyLeg>) -> Option<Ride> {
        legs.find_map(|leg| self.departures.store.ride(leg))
    }

    /// Time between `stop` and an end of the journey: that of its first or last
    /// `leg`, maybe on a shared vehicle, or a walk to another stop.
    fn end_s(&self, leg: &JourneyLeg, walks: &[StopWalk], stop: StopIdx) -> Option<ServiceTime> {
        let duration_s = match *leg {
            JourneyLeg::Access {
                to: s, duration_s, ..
            }
            | JourneyLeg::Egress {
                from: s,
                duration_s,
                ..
            } if s == stop => duration_s,
            _ => walks.iter().find(|w| w.stop == stop)?.duration_s,
        };
        Some(duration_s as ServiceTime)
    }
}
