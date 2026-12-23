//! Other departures for the rides of a journey: any line between the same two
//! stops, or their stations, among the trips that the search of the plan holds.
//! They are at their real-time times, and canceled trips are not among them.

use std::cmp::Reverse;

use tm_contract::ServiceTime;

use crate::raptor::{Journey, JourneyLeg, PatternStore, Ride};
use crate::stops::{LinkedStops, StopIdx, StopWalk};

/// Alternatives of a ride that keep the connections, at most.
const MAX_FITTING: usize = 3;

/// What the alternatives of one plan depend on.
pub struct Alternatives<'a> {
    pub linked: &'a LinkedStops,
    pub store: &'a PatternStore,
    /// Time to change vehicles, on top of the walk.
    pub change_s: ServiceTime,
    /// As [`crate::raptor::Search::walk_mps`].
    pub walk_mps: Option<f64>,
    /// Walks from the origin and to the destination.
    pub access: &'a [StopWalk],
    pub egress: &'a [StopWalk],
    /// Earliest departure from the origin and latest arrival at the
    /// destination.
    pub bounds: [ServiceTime; 2],
}

impl Alternatives<'_> {
    /// Those of the ride that is the `i`-th leg of `journey`, by departure, and
    /// whether they fit between the legs around it: the ones that do and leave
    /// nearest to the ride, and the best one after it in any case.
    pub fn of(&self, journey: &Journey, i: usize) -> Vec<(Ride, bool)> {
        let Some(shown) = self.store.ride(&journey.legs[i]) else {
            return Vec::new();
        };
        let following = self.first_ride(journey.legs[i + 1..].iter());
        let limit = following.map_or(self.bounds[1], |next| next.departure);
        let rides = self.rides(journey, i, &shown);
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
            .rfind(|(r, _)| r.departure > shown.departure)
            .copied();

        // Who catches the same vehicle afterwards does not mind a slower ride.
        let mut fitting = if following.is_some() { rides } else { best };
        fitting.retain(|&(_, there)| there <= limit);
        fitting.sort_by_key(|(r, _)| (r.departure - shown.departure).abs());
        let mut out = vec![(shown, true)];
        let is_new = |out: &[(Ride, bool)], ride: &Ride| {
            out.iter()
                .all(|(known, _)| !self.is_same_vehicle(known, ride))
        };
        for (ride, _) in fitting {
            if out.len() <= MAX_FITTING && is_new(&out, &ride) {
                out.push((ride, true));
            }
        }
        out.extend(
            next.filter(|(ride, _)| is_new(&out, ride))
                .map(|(ride, there)| (ride, there <= limit)),
        );
        out.remove(0);
        out.sort_by_key(|(r, _)| r.departure);
        out
    }

    /// The rides that can take the place of `shown`, the `i`-th leg of
    /// `journey`, and itself: last departure first, each with the time when the
    /// traveller is ready for what comes after it.
    fn rides(&self, journey: &Journey, i: usize, shown: &Ride) -> Vec<(Ride, ServiceTime)> {
        let (before, after) = (&journey.legs[..i], &journey.legs[i + 1..]);
        let (last, next) = (
            self.first_ride(before.iter().rev()),
            self.first_ride(after.iter()),
        );
        let ready = |stop: StopIdx| match last {
            Some(last) => {
                let walk_s = self.transfer_s(self.stop(&last, last.alight_pos), stop)?;
                Some(last.arrival + walk_s + self.change_s)
            }
            None => Some(self.bounds[0] + self.end_s(before.first()?, self.access, stop)?),
        };
        let onward_s = |stop: StopIdx| match next {
            Some(next) => {
                let walk_s = self.transfer_s(stop, self.stop(&next, next.board_pos))?;
                Some(walk_s + self.change_s)
            }
            None => self.end_s(after.last()?, self.egress, stop),
        };
        let [from, to] = [shown.board_pos, shown.alight_pos].map(|pos| self.stop(shown, pos));
        let to = self.station(to);
        let mut rides: Vec<(Ride, ServiceTime)> = Vec::new();
        for from in self.station(from) {
            if let Some(ready) = ready(from) {
                rides.extend(self.store.rides(from, &to, ready).filter_map(|ride| {
                    let there = ride.arrival + onward_s(self.stop(&ride, ride.alight_pos))?;
                    Some((ride, there))
                }));
            }
        }
        rides.sort_by_key(|(r, there)| (Reverse(r.departure), *there));
        rides
    }

    /// The same trip.
    fn is_same_vehicle(&self, a: &Ride, b: &Ride) -> bool {
        let (p, q) = (self.store.pattern(a.pattern), self.store.pattern(b.pattern));
        let (i, j) = (a.trip as usize, b.trip as usize);
        p.trip_id(i) == q.trip_id(j) && p.service_date(i) == q.service_date(j)
    }

    fn first_ride<'l>(&self, mut legs: impl Iterator<Item = &'l JourneyLeg>) -> Option<Ride> {
        legs.find_map(|leg| self.store.ride(leg))
    }

    fn stop(&self, ride: &Ride, pos: u32) -> StopIdx {
        self.store.pattern(ride.pattern).stops[pos as usize]
    }

    /// `stop` and the others of its station that can be walked to.
    fn station(&self, stop: StopIdx) -> Vec<StopIdx> {
        let station = |s| self.linked.stop(s).parent_station.as_ref();
        let is_same = |s| {
            self.linked.graph(s) == self.linked.graph(stop)
                && station(s).is_some()
                && station(s) == station(stop)
        };
        let near = self.linked.transfers[stop as usize].iter().map(|w| w.stop);
        std::iter::once(stop)
            .chain(near.filter(|&s| is_same(s)))
            .collect()
    }

    fn transfer_s(&self, from: StopIdx, to: StopIdx) -> Option<ServiceTime> {
        if from == to {
            return Some(0);
        }
        let walks = &self.linked.transfers[from as usize];
        let walk = walks.iter().find(|w| w.stop == to)?.at_speed(self.walk_mps);
        Some(walk.duration_s as ServiceTime)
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
