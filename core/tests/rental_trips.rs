//! Rides on shared vehicles over a hand-made town: oneways, a cycleway, steps,
//! a pedestrian square, a motorway; compared with an exhaustive search too.

use std::collections::HashMap;
use std::sync::Arc;

use tm_core::access::Profile;
use tm_core::geo::{haversine_m, line_length_m};
use tm_core::osm::{way_access, RawOsm};
use tm_core::rental::{Fleet, Limits, Returns, Spots};
use tm_core::ride::{Motion, Paces, Places, VertexSet};
use tm_core::street::{Snap, StreetGraph};
use tm_core::way::Way;

const WALK_MPS: f64 = 1.3;
/// Metres per unit of the points below: 1e-5 degrees, a bit more north than east.
const EAST_M: f64 = 0.7794;
const NORTH_M: f64 = 1.112;

/// Point in 1e-5 degrees east and north of (12.24, 45.49).
fn at(east: i32, north: i32) -> [f64; 2] {
    [
        f64::from(1_224_000 + east) / 1e5,
        f64::from(4_549_000 + north) / 1e5,
    ]
}

/// Ways as `tags: east,north east,north ...`; ways meet where they share a point.
fn town(ways: &[&str]) -> StreetGraph {
    let mut raw = RawOsm::default();
    let mut index: HashMap<[i32; 2], u32> = HashMap::new();
    for way in ways {
        let (tags, points) = way.split_once(": ").unwrap();
        let access = way_access(tags.split(' ').map(|t| t.split_once('=').unwrap()));
        let refs: Vec<u32> = points
            .split(' ')
            .map(|p| {
                let (east, north) = p.split_once(',').unwrap();
                let point = [east.parse().unwrap(), north.parse().unwrap()];
                *index.entry(point).or_insert_with(|| {
                    let [east, north] = point;
                    raw.points
                        .push([122_400_000 + east * 100, 454_900_000 + north * 100]);
                    raw.points.len() as u32 - 1
                })
            })
            .collect();
        raw.push_way(access, Way::default(), refs);
    }
    StreetGraph::build(raw)
}

fn limits(max_min: u32) -> Limits {
    Limits {
        max_ms: max_min * 60_000,
        max_walk_ms: max_min * 60_000,
        pick_up_ms: 60_000,
        return_ms: 30_000,
        min_range_m: 0,
    }
}

fn fleet(graph: &StreetGraph, profile: Profile, vehicles: &[[f64; 2]], returns: Returns) -> Fleet {
    Fleet {
        paces: Paces::new(profile, WALK_MPS),
        pick_ups: Spots::new(graph, profile, vehicles),
        ranges_m: vec![u32::MAX; vehicles.len()],
        returns,
        no_ride: Arc::default(),
    }
}

fn anywhere() -> Returns {
    Returns::Anywhere {
        except: Arc::default(),
    }
}

/// A straight main road, with a way round over side streets.
///
/// ```text
///   0,200 ------ cycleway ------ 800,200
///     |                             |
///   0,0 -> oneway -> 400,0 -> -> 800,0 == steps == 900,0 -- pedestrian -- 1000,0
///     |                             |
///   0,-300 ------ road 50 ------ 800,-300
/// ```
fn small_town() -> StreetGraph {
    town(&[
        "highway=residential oneway=yes: 0,0 400,0 800,0",
        "highway=cycleway foot=no: 0,200 800,200",
        "highway=residential: 0,-300 0,0 0,200",
        "highway=residential: 800,-300 800,0 800,200",
        "highway=tertiary maxspeed=50: 0,-300 800,-300",
        "highway=steps: 800,0 900,0",
        "highway=pedestrian: 900,0 1000,0",
        "highway=motorway: 0,-300 800,200",
    ])
}

/// Motions and rounded metres of the best trip.
fn describe(
    graph: &StreetGraph,
    fleet: &Fleet,
    from: [f64; 2],
    to: [f64; 2],
) -> Vec<(Motion, i32)> {
    let [from, to] = [from, to].map(|p| graph.snap(p, 100.0).unwrap());
    let trip = fleet
        .trip(graph, &from, &to, &limits(30))
        .expect("there is a way");
    let ms: u32 = trip.parts.iter().map(|p| p.ms).sum();
    assert_eq!(trip.ms, ms + 90_000, "the parts make up the trip");
    for pair in trip.parts.windows(2) {
        assert_eq!(pair[0].geometry.last(), pair[1].geometry.first());
    }
    for part in &trip.parts {
        assert!((part.distance_m - line_length_m(&part.geometry)).abs() < 1e-6);
    }
    trip.parts
        .iter()
        .map(|p| (p.motion, p.distance_m.round() as i32))
        .collect()
}

#[test]
fn every_profile_takes_its_streets() {
    use Motion::*;
    let g = small_town();
    let (west, east) = (at(0, 0), at(800, 0));
    let far = at(1000, 0);
    let m = |east: f64, north: f64| (east * EAST_M + north * NORTH_M).round() as i32;
    let go = |profile, from, to| describe(&g, &fleet(&g, profile, &[from], anywhere()), from, to);

    // With the oneway everybody goes straight.
    for profile in Profile::ALL {
        let parts = go(profile, west, east);
        assert_eq!(parts, [(Ride, m(800.0, 0.0))], "{profile:?}");
    }
    // Against it bicycles go round over the cycleway, motors over the road, and
    // nobody over the motorway.
    for profile in [Profile::Bicycle, Profile::Scooter] {
        assert_eq!(
            go(profile, east, west),
            [(Ride, m(800.0, 400.0))]
        );
    }
    for profile in [Profile::Moped, Profile::Car] {
        assert_eq!(
            go(profile, east, west),
            [(Ride, m(800.0, 600.0))]
        );
    }
    // Up the steps on foot, whatever was ridden.
    for profile in Profile::ALL {
        assert_eq!(
            go(profile, west, far),
            [(Ride, m(800.0, 0.0)), (Walk, m(200.0, 0.0))],
            "{profile:?}"
        );
    }
    // From the square no ride can begin beyond the steps.
    let bicycle = fleet(&g, Profile::Bicycle, &[far], anywhere());
    let [from, to] = [far, west].map(|p| g.snap(p, 100.0).unwrap());
    let trip = bicycle.trip(&g, &from, &to, &limits(30)).unwrap();
    assert!(trip.legs()[1].iter().all(|p| p.motion == Push), "{trip:?}");
}

#[test]
fn a_car_at_a_junction_can_take_either_oneway() {
    let g = town(&[
        "highway=residential oneway=yes: 0,0 200,0",
        "highway=residential oneway=yes: 0,0 0,200",
    ]);
    let start = at(0, 0);
    for end in [at(200, 0), at(0, 200)] {
        let stations = Spots::new(&g, Profile::Car, &[end]);
        let cars = fleet(&g, Profile::Car, &[start], Returns::At(stations));
        let parts = describe(&g, &cars, start, end);
        assert_eq!(
            parts,
            [(Motion::Ride, haversine_m(start, end).round() as i32)]
        );
    }
}

#[test]
fn zones_and_stations_say_where_a_ride_ends() {
    use Motion::*;
    let g = small_town();
    let (west, east) = (at(0, 0), at(800, 0));
    let m = |east: f64| (east * EAST_M).round() as i32;
    let vertices = |inside: &dyn Fn([f64; 2]) -> bool| -> VertexSet {
        (0..g.node_count() as u32)
            .filter(|&v| inside(g.coord(v)))
            .collect()
    };
    // No return east of 500: leave it at the junction before, here the start.
    let mut bicycle = fleet(
        &g,
        Profile::Bicycle,
        &[west],
        Returns::Anywhere {
            except: Arc::new(vertices(&|p| p[0] > at(500, 0)[0])),
        },
    );
    let parts = describe(&g, &bicycle, west, at(1000, 0));
    assert_eq!(parts[parts.len() - 1].0, Walk);
    assert!(parts[parts.len() - 1].1 >= m(1000.0), "{parts:?}");
    // No ride through the east end of the cycleway: over the main road. A zone
    // is known at the junctions, so the last street can still be ridden.
    bicycle = fleet(&g, Profile::Bicycle, &[at(0, 200)], anywhere());
    assert_eq!(
        describe(&g, &bicycle, at(0, 200), at(800, 200)),
        [(Ride, m(800.0))]
    );
    bicycle.no_ride = Arc::new(vertices(&|p| p == at(800, 200)));
    assert_eq!(
        describe(&g, &bicycle, at(0, 200), at(800, 200)),
        [(Ride, (800.0 * EAST_M + 400.0 * NORTH_M).round() as i32)]
    );
    // On a street with both ends in the zone nobody rides at all.
    bicycle.no_ride = Arc::new(vertices(&|p| p[1] == at(0, 0)[1]));
    bicycle.pick_ups = Spots::new(&g, Profile::Bicycle, &[at(200, 0)]);
    let [from, to] = [at(200, 0), at(600, 0)].map(|p| g.snap(p, 100.0).unwrap());
    assert_eq!(bicycle.trip(&g, &from, &to, &limits(30)), None);
    // Stations: ride to the one from which the walk is short.
    let stations = Spots::new(&g, Profile::Bicycle, &[at(400, 0), at(800, 100), at(0, 0)]);
    let bicycle = fleet(&g, Profile::Bicycle, &[west], Returns::At(stations));
    let [from, to] = [west, east].map(|p| g.snap(p, 100.0).unwrap());
    let trip = bicycle.trip(&g, &from, &to, &limits(30)).unwrap();
    assert_eq!((trip.pick_up, trip.give_back), (0, Some(1)));
    assert_eq!(trip.parts.last().unwrap().motion, Walk);
}

/// A platform that no street leads to, closer to a station than the station is
/// to its street.
#[test]
fn a_station_beside_a_platform_is_a_straight_walk_away() {
    use Motion::*;
    let g = town(&["highway=residential: 0,0 800,0", "highway=platform: 300,60 500,60"]);
    let stands = [at(0, 0), at(400, 25)];
    let returns = Returns::At(Spots::new(&g, Profile::Bicycle, &stands));
    let fleet = fleet(&g, Profile::Bicycle, &stands, returns);
    let ends = [at(0, 0), at(400, 40)];
    let snaps = ends.map(|p| g.snap(p, 100.0).unwrap());
    let places = Places::new(&g, snaps.map(Some).to_vec());
    for (from, to) in [(0, 1), (1, 0)] {
        let trip = fleet.trip(&g, &snaps[from], &snaps[to], &limits(30)).unwrap();
        let walk = trip.parts.iter().find(|p| p.motion == Walk).unwrap();
        let line = [stands[1], ends[1]];
        assert_eq!(walk.geometry, if to == 1 { line } else { [line[1], line[0]] });
        assert_eq!(trip.ms, 90_000 + trip.parts.iter().map(|p| p.ms).sum::<u32>());
        let access = fleet.access(&g, &snaps[from], &places, &limits(30));
        assert!(access.contains(&(to as u32, trip.ms)), "{access:?}");
        let egress = fleet.egress(&g, &places, &snaps[to], &limits(30));
        assert!(egress.contains(&(from as u32, trip.ms)), "{egress:?}");
    }
}

/// Two towns of 12 by 12 corners and a dead end, joined by oneways only: from
/// the dead end into the west town, from there into the east town.
#[test]
fn a_oneway_leads_out_of_a_network() {
    let mut ways = vec![
        "highway=tertiary oneway=yes foot=no: -300,0 0,0".to_string(),
        "highway=tertiary oneway=yes foot=no: 1100,0 2000,0".to_string(),
        "highway=footway: -300,0 -300,50".to_string(),
    ];
    for west in [0, 2000] {
        for i in 0..12 {
            let line = |at: &dyn Fn(i32) -> String| (0..12).map(at).collect::<Vec<_>>().join(" ");
            let east_west = line(&|j| format!("{},{}", west + j * 100, i * 100));
            let north_south = line(&|j| format!("{},{}", west + i * 100, j * 100));
            ways.push(format!("highway=residential: {east_west}"));
            ways.push(format!("highway=residential: {north_south}"));
        }
    }
    let g = town(&ways.iter().map(String::as_str).collect::<Vec<_>>());
    let corners = [at(-300, 50), at(550, 500), at(2550, 500)];
    let snaps = corners.map(|p| g.snap(p, 100.0));
    let places = Places::new(&g, snaps.to_vec());
    for profile in Profile::ALL {
        let networks = [at(550, 500), at(2550, 500)]
            .map(|p| g.vehicle_network(g.edge(g.snap(p, 100.0).unwrap().edge).a, profile));
        assert!(!networks.contains(&0) && networks[0] != networks[1], "{networks:?}");
        for returns in [Returns::At(Spots::new(&g, profile, &corners)), anywhere()] {
            let fleet = fleet(&g, profile, &[at(-250, 0), corners[1], corners[2]], returns);
            for (from, to, is_possible) in [(0, 1, true), (0, 2, true), (1, 2, true), (2, 1, false)] {
                let [a, b] = [from, to].map(|i: usize| snaps[i].unwrap());
                let time_of = |found: Vec<(u32, u32)>, place: usize| {
                    found.iter().find(|f| f.0 as usize == place).map(|f| f.1)
                };
                let trip = fleet.trip(&g, &a, &b, &limits(30)).map(|t| t.ms);
                let context = format!("{profile:?} from {from} to {to}");
                assert_eq!(trip.is_some(), is_possible, "{context}");
                let access = fleet.access(&g, &a, &places, &limits(30));
                assert_eq!(time_of(access, to), trip, "{context}: access");
                let egress = fleet.egress(&g, &places, &b, &limits(30));
                assert_eq!(time_of(egress, from), trip, "{context}: egress");
            }
        }
    }
}

/// Deterministic pseudo-random numbers below `n`.
struct Random(u64);

impl Random {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as u32 % n
    }
}

/// A grid of streets of all kinds with some links missing.
fn random_town(random: &mut Random) -> StreetGraph {
    const KINDS: [&str; 10] = [
        "highway=residential",
        "highway=residential oneway=yes",
        "highway=residential oneway=-1 oneway:bicycle=no",
        "highway=tertiary maxspeed=50",
        "highway=primary maxspeed=70 foot=no",
        "highway=cycleway foot=no oneway=yes",
        "highway=footway",
        "highway=steps",
        "highway=track",
        "highway=motorway",
    ];
    const N: u32 = 9;
    // Crooked, so that lengths differ.
    let bend: Vec<(u32, u32)> = (0..N * N)
        .map(|_| (random.below(60), random.below(60)))
        .collect();
    let point = |x: u32, y: u32| {
        let (east, north) = bend[(y * N + x) as usize];
        format!("{},{}", x * 200 + east, y * 200 + north)
    };
    let mut ways = Vec::new();
    for y in 0..N {
        for x in 0..N {
            for (dx, dy) in [(1, 0), (0, 1)] {
                if x + dx < N && y + dy < N && random.below(10) > 0 {
                    let kind = KINDS[random.below(KINDS.len() as u32) as usize];
                    ways.push(format!("{kind}: {} {}", point(x, y), point(x + dx, y + dy)));
                }
            }
        }
    }
    town(&ways.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Fastest rental between two points by plain Bellman-Ford over
/// (vertex, before / riding / after), seconds as `f64`.
struct Exhaustive<'a> {
    graph: &'a StreetGraph,
    profile: Profile,
    fleet: &'a Fleet,
    vehicles: &'a [Snap],
    /// Return stations, snapped for the ride and for the walk.
    stations: Option<&'a [(Snap, Snap)]>,
    /// Vertices where the vehicle may not be left without stations.
    no_return: &'a VertexSet,
    /// Longest walk to a vehicle or a station, and from a station.
    max_walk_s: f64,
}

impl Exhaustive<'_> {
    fn seconds(&self, access: tm_core::access::Access, mm: u32, riding: bool) -> f64 {
        use tm_core::access::Use;
        let walk = f64::from(mm) / 1000.0 / WALK_MPS;
        match self.profile.on(access) {
            _ if !riding && access.is_walkable() => walk,
            Use::Push if riding => walk,
            Use::Ride(kmh) if riding => f64::from(mm) / 1000.0 / (f64::from(kmh) / 3.6),
            _ => f64::INFINITY,
        }
    }

    /// From `a` and `b` of the edge to the point (`arriving`) or back.
    fn ends(&self, snap: &Snap, riding: bool, arriving: bool) -> [(u32, f64); 2] {
        let edge = self.graph.edge(snap.edge);
        let (mut at_a, mut at_b) = (edge.street.access(), edge.street.access().reversed());
        if !arriving {
            std::mem::swap(&mut at_a, &mut at_b);
        }
        let off = snap.distance_m / WALK_MPS;
        let rest = edge.street.length_mm() - snap.along_mm;
        let until = |access, mm| {
            if mm == 0 {
                off
            } else {
                off + self.seconds(access, mm, riding)
            }
        };
        [
            (edge.a, until(at_a, snap.along_mm)),
            (edge.b, until(at_b, rest)),
        ]
    }

    fn along(&self, from: &Snap, to: &Snap, riding: bool) -> f64 {
        let straight_m = haversine_m(from.query, to.query);
        if !riding && straight_m <= from.distance_m.max(to.distance_m) {
            return straight_m / WALK_MPS;
        }
        if from.edge != to.edge {
            return f64::INFINITY;
        }
        let access = self.graph.edge(from.edge).street.access();
        let access = if from.along_mm <= to.along_mm {
            access
        } else {
            access.reversed()
        };
        let edge = self.graph.edge(from.edge);
        if riding && [edge.a, edge.b].iter().all(|&v| self.fleet.no_ride.contains(v)) {
            return f64::INFINITY;
        }
        (from.distance_m + to.distance_m) / WALK_MPS
            + self.seconds(access, from.along_mm.abs_diff(to.along_mm), riding)
    }

    /// Times from the points `starts` (with the time spent) to every vertex.
    fn flood(&self, starts: &[(Snap, f64)], riding: bool) -> Vec<f64> {
        let mut best = vec![f64::INFINITY; self.graph.node_count()];
        for (snap, s) in starts {
            for (v, more) in self.ends(snap, riding, false) {
                if !riding || !self.fleet.no_ride.contains(v) {
                    best[v as usize] = best[v as usize].min(s + more);
                }
            }
        }
        self.settle(&mut best, riding);
        best
    }

    fn settle(&self, best: &mut [f64], riding: bool) {
        let mut changed = true;
        while changed {
            changed = false;
            for v in 0..best.len() {
                for &(to, street) in self.graph.neighbours(v as u32) {
                    let s = best[v] + self.seconds(street.access(), street.length_mm(), riding);
                    let barred = riding && self.fleet.no_ride.contains(to);
                    if !barred && s < best[to as usize] - 1e-9 {
                        best[to as usize] = s;
                        changed = true;
                    }
                }
            }
        }
    }

    /// Time from flooded vertices, and along a shared edge, to a point.
    fn arrive(&self, best: &[f64], starts: &[(Snap, f64)], to: &Snap, riding: bool) -> f64 {
        let over_vertices = self
            .ends(to, riding, true)
            .map(|(v, s)| best[v as usize] + s);
        let along = starts.iter().map(|(from, s)| s + self.along(from, to, riding));
        over_vertices.into_iter().chain(along).fold(f64::INFINITY, f64::min)
    }

    fn trip(&self, from: &Snap, to: &Snap) -> f64 {
        let origin = [(*from, 0.0)];
        let before = self.flood(&origin, false);
        let taken: Vec<(Snap, f64)> = self
            .vehicles
            .iter()
            .map(|v| {
                // The walking snap of the vehicle is at the same point.
                let walk = self.graph.snap([v.query[0], v.query[1]], 100.0).unwrap();
                (*v, self.arrive(&before, &origin, &walk, false) + 60.0)
            })
            .filter(|(_, s)| *s <= self.max_walk_s + 60.0)
            .collect();
        let ridden = self.flood(&taken, true);
        let end = match self.stations {
            Some(stations) => {
                // The walk from every station by itself.
                let given = stations.iter().map(|(ride, walk)| {
                    let start = [(*walk, 0.0)];
                    let walk = self.arrive(&self.flood(&start, false), &start, to, false);
                    let is_near = walk <= self.max_walk_s;
                    let walk = if is_near { walk } else { f64::INFINITY };
                    self.arrive(&ridden, &taken, ride, true) + walk
                });
                given.fold(f64::INFINITY, f64::min)
            }
            None => {
                // Where the vehicle can be left; on an edge, if it can at one end.
                let mut left = ridden;
                for (v, s) in (0..).zip(&mut left) {
                    if self.no_return.contains(v) {
                        *s = f64::INFINITY;
                    }
                }
                let edge = self.graph.edge(to.edge);
                let may_leave = [edge.a, edge.b].iter().any(|&v| !self.no_return.contains(v));
                let along = if may_leave { &taken[..] } else { &[] };
                let ride = self.arrive(&left, along, to, true);
                self.settle(&mut left, false);
                ride.min(self.arrive(&left, &[], to, false))
            }
        };
        end + 30.0
    }
}

/// `trip`, `access` and `egress` against the exhaustive search.
#[test]
fn searches_find_the_fastest_trip_in_random_towns() {
    let mut random = Random(7);
    let (mut found, mut none) = (0, 0);
    for round in 0..60 {
        let g = random_town(&mut random);
        let profile = Profile::ALL[round % 4];
        let mut point = || at(random.below(1700) as i32, random.below(1700) as i32);
        let (mut vehicles, mut returns): (Vec<_>, Vec<_>) =
            (0..5).map(|_| (point(), point())).unzip();
        let places: Vec<[f64; 2]> = (0..8).map(|_| point()).collect();
        // Next to a place, maybe closer than its street.
        let mut beside = |p: [f64; 2]| p.map(|deg| deg + f64::from(random.below(80)) / 1e5 - 4e-4);
        vehicles.extend([beside(places[0]), beside(places[1])]);
        returns.extend([beside(places[6]), beside(places[7])]);
        let places: Vec<Option<Snap>> = places.iter().map(|&p| g.snap(p, 100.0)).collect();
        let every_seventh = |rest| -> VertexSet {
            (0..g.node_count() as u32).filter(|v| v % 7 == rest).collect()
        };
        let no_return = every_seventh(5);
        let has_stations = round % 3 == 0;
        let mut fleet = fleet(
            &g,
            profile,
            &vehicles,
            if has_stations {
                Returns::At(Spots::new(&g, profile, &returns))
            } else {
                Returns::Anywhere {
                    except: Arc::new(no_return.clone()),
                }
            },
        );
        fleet.no_ride = Arc::new(every_seventh(3));
        let snap_both = |p: &[f64; 2]| {
            let walk = g.snap(*p, 100.0)?;
            Some((g.snap_ride(*p, profile, 100.0)?, walk))
        };
        let stands: Vec<Snap> = vehicles.iter().filter_map(|p| Some(snap_both(p)?.0)).collect();
        let stations: Vec<(Snap, Snap)> = returns.iter().filter_map(snap_both).collect();
        // In half of the towns the walks are short.
        let max_walk_ms = [40, 6][round / 4 % 2] * 60_000;
        let limits = Limits {
            max_walk_ms,
            ..limits(40)
        };
        let reference = Exhaustive {
            graph: &g,
            profile,
            fleet: &fleet,
            vehicles: &stands,
            stations: has_stations.then_some(&stations[..]),
            no_return: &no_return,
            max_walk_s: f64::from(max_walk_ms) / 1000.0,
        };
        let stops = Places::new(&g, places.clone());
        for from in places.iter().flatten().take(4) {
            let mut access = vec![None; places.len()];
            for (place, ms) in fleet.access(&g, from, &stops, &limits) {
                access[place as usize] = Some(ms);
            }
            for (i, to) in places.iter().enumerate() {
                let Some(to) = to else { continue };
                let expected = reference.trip(from, to);
                let trip = fleet.trip(&g, from, to, &limits);
                let ms = trip.as_ref().map(|t| t.ms);
                assert_eq!(ms, access[i], "round {round}, {profile:?}: access");
                if let Some(trip) = &trip {
                    let parts_ms: u32 = trip.parts.iter().map(|p| p.ms).sum();
                    assert_eq!(trip.ms, parts_ms + 90_000, "round {round}, {profile:?}: parts");
                }
                match ms {
                    Some(ms) => {
                        let s = f64::from(ms) / 1000.0;
                        assert!(
                            (s - expected).abs() < 0.1,
                            "round {round}, {profile:?}: {s} instead of {expected}"
                        );
                        found += 1;
                    }
                    None => {
                        assert!(expected > 2400.0 - 0.1, "round {round}: missed {expected}");
                        none += 1;
                    }
                }
                let egress = fleet.egress(&g, &stops, to, &limits);
                let origin = places.iter().position(|p| p.as_ref() == Some(from)).unwrap();
                let back = egress.iter().find(|e| e.0 as usize == origin).map(|e| e.1);
                assert_eq!(back, ms, "round {round}, {profile:?}: egress");
            }
        }
    }
    println!("{found} trips, {none} without");
    assert!(found > 500 && none > 50, "{found} trips, {none} without");
}
