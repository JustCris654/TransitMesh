//! Bicycles that travellers take along on public transport: the stops where one goes on
//! board, and the ways on it from one ride to the next (`docs/contracts.md` 3.3 and 5).

use std::collections::HashMap;
use std::time::Instant;

use rayon::prelude::*;

use crate::access::Profile;
use crate::parking::RIDE_SNAP_RADIUS_M;
use crate::rental::NOWHERE;
use crate::ride::{Anchor, Paces, Places, Router, Travel};
use crate::stops::{LinkedStops, StopIdx, StopWalk};
use crate::street::StreetGraph;

/// Between a platform and the street, for who comes on a bicycle or rides on.
pub const PLATFORM_S: u32 = 60;

/// Longest way on a bicycle from one ride to the next.
const MAX_BETWEEN_RIDES_S: u32 = 15 * 60;

/// The stops of one planner generation where a bicycle goes on board.
#[derive(Debug)]
pub struct BicycleStops {
    /// On the streets of a bicycle, by [`StopIdx`]; the other stops are not there.
    pub riding: Places,
    /// For each stop the ways from it to the others, and those to it from the others,
    /// fastest first: only the ones that are faster than the walk. They have no
    /// distance, which is what is walked.
    ways: [Vec<Vec<StopWalk>>; 2],
}

impl BicycleStops {
    /// Finds the ways, in parallel. `takes_bicycle` tells for each stop whether a trip
    /// that takes a bicycle calls there.
    pub fn link(
        street: &StreetGraph,
        stops: &LinkedStops,
        takes_bicycle: &[bool],
        walk_mps: f64,
    ) -> BicycleStops {
        let started = Instant::now();
        let snap = |(stop, &is_open): (_, &bool)| {
            let point = [stops.stop(stop).lon, stops.stop(stop).lat];
            is_open.then(|| street.snap_ride(point, Profile::Bicycle, RIDE_SNAP_RADIUS_M))?
        };
        let riding = Places::new(street, (0..).zip(takes_bicycle).map(snap).collect());
        let paces = Paces::new(Profile::Bicycle, walk_mps);
        let router = Router {
            graph: street,
            paces: &paces,
            travel: Travel::Ride,
            no_ride: &NOWHERE,
            no_return: &NOWHERE,
        };
        let sorted = |mut ways: Vec<StopWalk>| {
            ways.sort_unstable_by_key(|way| (way.duration_s, way.stop));
            ways
        };
        let ways_from = |from: StopIdx| -> Vec<StopWalk> {
            let Some(&snap) = riding.snap(from) else { return Vec::new() };
            let walks = stops.transfers[from as usize].iter();
            let walks: HashMap<StopIdx, u32> = walks.map(|w| (w.stop, w.duration_s)).collect();
            let found =
                router.reach(&[Anchor { snap, ms: 0 }], &riding, MAX_BETWEEN_RIDES_S * 1000);
            let ways = found.into_iter().filter(|&(stop, _)| stop != from).map(|(stop, ms)| {
                let duration_s = ms.div_ceil(1000) + 2 * PLATFORM_S;
                StopWalk { stop, distance_m: 0.0, duration_s }
            });
            let is_faster =
                |way: &StopWalk| walks.get(&way.stop).is_none_or(|&walk_s| way.duration_s < walk_s);
            sorted(ways.filter(is_faster).collect())
        };
        let all = 0..takes_bicycle.len() as StopIdx;
        let from: Vec<Vec<StopWalk>> = all.clone().into_par_iter().map(ways_from).collect();
        let mut to = vec![Vec::new(); from.len()];
        for (stop, ways) in all.zip(&from) {
            for way in ways {
                to[way.stop as usize].push(StopWalk { stop, ..*way });
            }
        }
        let to: Vec<Vec<StopWalk>> = to.into_par_iter().map(sorted).collect();
        tracing::info!(
            stops = riding.snaps().count(),
            ways = from.iter().map(Vec::len).sum::<usize>(),
            ms = started.elapsed().as_millis(),
            "stops for bicycles linked"
        );
        BicycleStops { riding, ways: [from, to] }
    }

    /// The ways from `stop` to others, or with `backward` those to it, with at most
    /// `max_ride_s` on the bicycle.
    pub fn ways(&self, stop: StopIdx, backward: bool, max_ride_s: u32) -> &[StopWalk] {
        let ways = self.ways[backward as usize].get(stop as usize).map_or(&[][..], Vec::as_slice);
        let max_s = max_ride_s + 2 * PLATFORM_S;
        &ways[..ways.partition_point(|way| way.duration_s <= max_s)]
    }
}
