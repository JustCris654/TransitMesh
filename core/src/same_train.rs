//! One train is one departure for a traveller, also when two feeds have it, or
//! one feed has several versions of it.
//!
//! Two departures are the same train when they have the same number, leave the
//! same station at the same time and go the same way. Hiding a train is worse
//! than showing it twice, so all of it has to agree, and what has no number is
//! never compared: buses, coaches in place of a train, added trips.

use crate::geo::haversine_m;

/// Feeds round times in their own way, and versions of a train differ a little.
const SAME_TIME_S: i64 = 120;
/// Between the points that two feeds give a station: up to 550 m in those of
/// Italy. No train calls at two stations so close within [`SAME_TIME_S`].
const SAME_STATION_M: f64 = 1000.0;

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
