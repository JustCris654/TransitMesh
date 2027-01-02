//! One train is one departure for a traveller, also when two feeds have it, or
//! one feed has several versions of it.
//!
//! Two departures are the same train when they have the same number, leave the
//! same station at the same time and go the same way. Hiding a train is worse
//! than showing it twice, so all of it has to agree, and what has no number is
//! never compared: buses, coaches in place of a train, added trips.

use std::borrow::Borrow;

use tm_contract::plan::{Itinerary, Leg, Place};
use tm_contract::realtime::RealtimeState;
use tm_contract::Mode;

use crate::geo::haversine_m;

/// Feeds round times in their own way, and versions of a train differ a little.
const SAME_TIME_S: i64 = 120;
/// Between the points that two feeds give a station: up to 550 m in those of
/// Italy. No train calls at two stations so close within [`SAME_TIME_S`].
const SAME_STATION_M: f64 = 1000.0;
/// Walks are compared in steps, so that a few metres seldom count.
const WALK_STEP_M: u32 = 100;

/// A train that leaves a station.
#[derive(Debug, Clone, Copy)]
pub struct TrainCall<'a> {
    pub number: &'a str,
    /// Seconds on any clock that both calls share. The timetable is best: not
    /// every feed knows of a delay.
    pub departure: i64,
    /// `[lon, lat]`.
    pub station: [f64; 2],
}

impl TrainCall<'_> {
    /// Whether both can be one train. The caller compares where they go.
    pub fn agrees_with(&self, other: &TrainCall) -> bool {
        self.number == other.number
            && (self.departure - other.departure).abs() <= SAME_TIME_S
            && is_same_station(self.station, other.station)
    }
}

pub fn is_same_station(a: [f64; 2], b: [f64; 2]) -> bool {
    haversine_m(a, b) <= SAME_STATION_M
}

/// Where a traveller on the train `a`, whose next call is `next`, is on `b` when both
/// are one train: the first call ahead that both have, by its position in each, and
/// the position in `b` where `a` ends. One of them ends where the other calls: the
/// parts of a train that splits on the way have the same number.
pub fn shared_calls(a: &[TrainCall], next: usize, b: &[TrainCall]) -> Option<([usize; 2], usize)> {
    // The nearest: two stations of a town can be that close.
    let position = |call: &TrainCall, calls: &[TrainCall]| {
        let away = calls.iter().map(|c| haversine_m(c.station, call.station)).enumerate();
        let near = away.filter(|&(_, m)| m <= SAME_STATION_M);
        // The train can call at the same station twice.
        let gap = |i: usize| calls[i].departure.abs_diff(call.departure);
        near.min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| gap(a.0).cmp(&gap(b.0))))
            .map(|(i, _)| i)
    };
    let last = b.len().checked_sub(1)?;
    let end = position(a.last()?, b).or_else(|| position(&b[last], a).map(|_| last))?;
    let is_same = a.iter().any(|a| b.iter().any(|b| a.agrees_with(b)));
    let mut ahead = (next..a.len()).filter_map(|i| Some([i, position(&a[i], b)?]));
    Some((ahead.next().filter(|_| is_same)?, end))
}

/// Which of `items` to show: of those that are the same, the first by `rank`.
pub fn first_copies<'a, T, K: Ord>(
    items: &'a [T],
    rank: impl Fn(&'a T) -> K,
    is_same: impl Fn(&T, &T) -> bool,
) -> Vec<bool> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_cached_key(|&i| rank(&items[i]));
    let mut shown: Vec<usize> = Vec::new();
    for i in order {
        // Next to what is shown, so that nothing goes without its twin.
        if !shown.iter().any(|&s| is_same(&items[s], &items[i])) {
            shown.push(i);
        }
    }
    (0..items.len()).map(|i| shown.contains(&i)).collect()
}

/// Takes out of a plan the itineraries that are another one with the same trains
/// from other feeds. The one with fewer changes stays: the others change from a
/// train to itself. Then the one with more rides in real time, with less to walk,
/// with more headsigns, and the first by the ids of its feeds and trips.
pub fn drop_copies<T: Borrow<Itinerary>>(itineraries: &mut Vec<T>) {
    let rank = |item: &T| {
        let it = item.borrow();
        let without = |has: fn(&Leg) -> bool| rides(it).filter(|l| !has(l)).count();
        let ids: Vec<_> = rides(it).map(|l| (l.feed_id.clone(), l.trip_id.clone())).collect();
        let is_live = |l: &Leg| l.realtime_state != RealtimeState::Scheduled;
        let walk = it.walk_distance_m / WALK_STEP_M;
        (ids.len(), without(is_live), walk, without(|l| l.headsign.is_some()), ids)
    };
    let is_copy = |a: &T, b: &T| are_copies(a.borrow(), b.borrow());
    let mut shown = first_copies(itineraries, rank, is_copy).into_iter();
    itineraries.retain(|_| shown.next() == Some(true));
}

/// Whether two itineraries ride different copies of the same trains.
pub(crate) fn are_copies(a: &Itinerary, b: &Itinerary) -> bool {
    let (a, b) = (trains(a), trains(b));
    a.len() == b.len()
        && a.iter().zip(&b).any(|(a, b)| run(a) != run(b))
        && a.iter().zip(&b).all(|(a, b)| run(a) == run(b) || is_same_train(a, b))
}

/// All but the walks.
fn rides(it: &Itinerary) -> impl Iterator<Item = &Leg> {
    it.legs.iter().filter(|l| l.mode != Mode::Walk)
}

/// The first and the last leg on each vehicle: a train that goes on as another copy
/// of it has more than one.
fn trains(it: &Itinerary) -> Vec<[&Leg; 2]> {
    let mut trains: Vec<[&Leg; 2]> = Vec::new();
    for leg in rides(it) {
        let goes_on = |last: &Leg| {
            last.trip_short_name.is_some()
                && last.trip_short_name == leg.trip_short_name
                && is_same_station(point(&last.to), point(&leg.from))
        };
        match trains.last_mut() {
            Some([_, last]) if goes_on(last) => *last = leg,
            _ => trains.push([leg, leg]),
        }
    }
    trains
}

/// The trips of a ride and the part of them, or the kind of shared vehicle.
fn run<'a>([first, last]: &[&'a Leg; 2]) -> impl PartialEq + 'a {
    let trip = |l: &'a Leg| (l.mode, &l.feed_id, &l.trip_id, l.service_date);
    (trip(first), first.from_index, trip(last), last.to_index)
}

fn is_same_train(a: &[&Leg; 2], b: &[&Leg; 2]) -> bool {
    let calls = [a, b].map(|[first, _]| {
        Some(TrainCall {
            number: first.trip_short_name.as_deref()?,
            departure: first.scheduled_departure.unwrap_or(first.departure).timestamp(),
            station: point(&first.from),
        })
    });
    calls[0].zip(calls[1]).is_some_and(|(a, b)| a.agrees_with(&b))
        && is_same_station(point(&a[1].to), point(&b[1].to))
}

fn point(p: &Place) -> [f64; 2] {
    [p.lon, p.lat]
}
