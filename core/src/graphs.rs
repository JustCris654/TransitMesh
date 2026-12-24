//! The regional graphs the core plans over, and the choice of graphs for
//! one plan (`docs/internals/search.md`).
//!
//! Selection, per plan, after access and egress stops are known:
//!
//! 1. **Endpoint graphs**: graphs owning at least one access or egress
//!    stop (a stop within walking distance of the origin or destination).
//! 2. **Corridor**: a stop is in the origin-destination corridor when
//!    `d(o, s) + d(s, d) <= detour * d(o, d) + margin` (an ellipse with
//!    the two points as foci). A graph with at least
//!    [`MIN_CORRIDOR_STOPS`] linked stops in it could carry part of the
//!    journey.
//! 3. **Bridge graphs**: corridor graphs connected to an endpoint graph
//!    through the graph adjacency (two graphs are adjacent when an
//!    interchange walk links one of their stops), walking only through
//!    endpoint or corridor graphs.
//!
//! Any other graph cannot matter: none of its stops can be reached on
//! foot from the origin, the destination, or a graph that can, without
//! leaving the corridor. Those graphs are never called for the plan.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use chrono_tz::Tz;
use tm_contract::graph::{FeedInfo, Route, ServiceDay};
use tm_contract::plan::GraphRole;
use tm_contract::Bbox;

use crate::geo::{haversine_m, LocalProjection};
use crate::graph_client::GraphClient;
use crate::stops::{GraphIdx, LinkedStops};

/// A graph needs this many stops in the corridor to be a bridge.
pub const MIN_CORRIDOR_STOPS: usize = 2;

/// `GET /v1/calendar` answers per date. Shared between planner generations
/// while the graph's `(feed_id, feed_version)` is unchanged, so a rebuild
/// does not make the next plan call the calendar again.
pub type CalendarCache = Arc<Mutex<HashMap<NaiveDate, ServiceDay>>>;

/// One regional graph of a planner generation.
#[derive(Debug)]
pub struct RegionalGraph {
    pub idx: GraphIdx,
    /// Graph id = `feed_id`.
    pub id: String,
    pub client: GraphClient,
    pub feed: FeedInfo,
    /// By `route_id`.
    pub routes: BTreeMap<String, Route>,
    /// The clock of its service days and of the times it sends.
    pub tz: Tz,
    /// Where it is (`crate::zones`): its times are shown with the offset there,
    /// but for the stops that have a timezone of their own.
    pub zone: Tz,
    /// `GET /v1/calendar` answers per date (cleared if the graph reports
    /// another `feed_version`).
    pub calendar: CalendarCache,
}

impl RegionalGraph {
    pub fn valid_on(&self, date: NaiveDate) -> bool {
        (self.feed.valid_from..=self.feed.valid_to).contains(&date)
    }

    /// Whether any of its trips takes a bicycle.
    pub fn takes_bicycles(&self) -> bool {
        self.routes.values().any(|route| route.bicycles)
    }
}

/// Undirected graph adjacency from the interchange transfers.
pub fn adjacency(linked: &LinkedStops) -> Vec<BTreeSet<GraphIdx>> {
    let mut adj = vec![BTreeSet::new(); linked.graph_count()];
    for &(a, b) in linked.cross_transfer_counts().keys() {
        adj[a as usize].insert(b);
        adj[b as usize].insert(a);
    }
    adj
}

/// Per graph: whether enough of its linked stops are in the origin-destination
/// corridor. `coverage` has the box of each graph's linked stops.
pub fn graphs_in_corridor(
    linked: &LinkedStops,
    coverage: &[Option<Bbox>],
    origin: [f64; 2],
    destination: [f64; 2],
    detour: f64,
    margin_m: f64,
) -> Vec<bool> {
    let limit = detour * haversine_m(origin, destination) + margin_m;
    let is_inside = |p| haversine_m(origin, p) + haversine_m(p, destination) <= limit;
    // The corridor is not longer than `limit`, so nothing in it is farther than
    // half of that from its middle. The rest is for the curve of the Earth.
    let reach = 0.51 * limit;
    let [lon, lat] = [0, 1].map(|i| (origin[i] + destination[i]) / 2.0);
    let metres = LocalProjection::new(lat);
    let (dlon, dlat) = (
        reach / metres.metres_per_deg_lon(),
        reach / metres.metres_per_deg_lat(),
    );
    let is_near = |[west, south, east, north]: [f64; 4]| {
        west <= lon + dlon && east >= lon - dlon && south <= lat + dlat && north >= lat - dlat
    };
    (0..linked.graph_count())
        .map(|g| {
            coverage[g].is_some_and(is_near)
                && linked
                    .linked_in(g as GraphIdx)
                    .map(|s| linked.stop(s))
                    .filter(|s| is_inside([s.lon, s.lat]))
                    .take(MIN_CORRIDOR_STOPS)
                    .count()
                    == MIN_CORRIDOR_STOPS
        })
        .collect()
}

/// The role of each graph in a plan (`None`: not selected). `endpoint`
/// lists the graphs of the access and egress stops, `in_corridor` comes from
/// [`graphs_in_corridor`]; graphs with `usable[g] == false` (unavailable, out
/// of their validity) are skipped.
pub fn select_graphs(
    endpoint: impl IntoIterator<Item = GraphIdx>,
    in_corridor: &[bool],
    adjacency: &[BTreeSet<GraphIdx>],
    usable: &[bool],
) -> Vec<Option<GraphRole>> {
    let n = adjacency.len();
    let mut roles: Vec<Option<GraphRole>> = vec![None; n];
    let mut queue = VecDeque::new();
    for g in endpoint {
        let gi = g as usize;
        if usable[gi] && roles[gi].is_none() {
            roles[gi] = Some(GraphRole::Endpoint);
            queue.push_back(g);
        }
    }
    while let Some(g) = queue.pop_front() {
        for &h in &adjacency[g as usize] {
            let hi = h as usize;
            if roles[hi].is_none() && usable[hi] && in_corridor[hi] {
                roles[hi] = Some(GraphRole::Bridge);
                queue.push_back(h);
            }
        }
    }
    roles
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adj(n: usize, edges: &[(GraphIdx, GraphIdx)]) -> Vec<BTreeSet<GraphIdx>> {
        let mut a = vec![BTreeSet::new(); n];
        for &(x, y) in edges {
            a[x as usize].insert(y);
            a[y as usize].insert(x);
        }
        a
    }

    use GraphRole::{Bridge, Endpoint};

    #[test]
    fn endpoint_graphs_only_when_nothing_bridges() {
        // Lido-like trip: only graph 0 near both ends, the others have no
        // stops in the corridor.
        let roles = select_graphs(
            [0, 0],
            &[true, false, false],
            &adj(3, &[(0, 1), (0, 2)]),
            &[true; 3],
        );
        assert_eq!(roles, [Some(Endpoint), None, None]);
    }

    #[test]
    fn bridges_need_corridor_stops_and_a_link() {
        // 0 = city buses at the origin, 2 = buses at the destination,
        // 1 = rail between them, 3 = rail elsewhere (no link), 4 = in the
        // corridor but only linked through 3.
        let a = adj(5, &[(0, 1), (1, 2), (3, 4)]);
        let roles = select_graphs([0, 2], &[true; 5], &a, &[true; 5]);
        assert_eq!(
            roles,
            [Some(Endpoint), Some(Bridge), Some(Endpoint), None, None]
        );
        // A chain of bridges: 0 - 1 - 2 with only 0 an endpoint.
        let roles = select_graphs([0], &[true; 3], &adj(3, &[(0, 1), (1, 2)]), &[true; 3]);
        assert_eq!(roles, [Some(Endpoint), Some(Bridge), Some(Bridge)]);
    }

    #[test]
    fn unusable_graphs_are_skipped() {
        let a = adj(3, &[(0, 1), (1, 2)]);
        let roles = select_graphs([0, 2], &[true; 3], &a, &[true, false, true]);
        assert_eq!(roles, [Some(Endpoint), None, Some(Endpoint)]);
        let roles = select_graphs([0], &[true; 3], &a, &[false, true, true]);
        assert_eq!(roles, [None, None, None]);
    }
}
