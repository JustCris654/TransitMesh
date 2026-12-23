//! Times the street network in process: load, stop linking and transfers, snaps,
//! access searches, direct walks and their steps, journeys on shared vehicles,
//! with the heap they use.
//!
//! ```text
//! cargo run --release -p tm-core --example street_bench -- data/osm/region-walk.osm.pbf stops.json...
//! ```
//!
//! Every `stops.json` is the answer of a graph's `GET /v1/stops`. The query
//! points are taken around the stops, always the same ones.

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tm_contract::graph::StopsResponse;
use tm_core::access::Profile;
use tm_core::geo::haversine_m;
use tm_core::planner::load_street_graph;
use tm_core::rental::{Fleet, Limits, Returns, Spots};
use tm_core::ride::{Paces, Places};
use tm_core::steps::walk_steps;
use tm_core::stops::{LinkParams, LinkedStops};
use tm_core::street::{Snap, StreetGraph};
use tm_core::walk::shortest_path;

/// The system allocator, counting the bytes in use and their peak. Blocks
/// under 256 bytes are left out: counting the millions that the PBF decoder
/// makes on every core would slow the load down.
struct Counting;
static USED: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn counted(layout: Layout) -> Layout {
    if layout.size() >= 256 {
        let used = USED.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(used, Relaxed);
    }
    layout
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        System.alloc(counted(layout))
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        System.alloc_zeroed(counted(layout))
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if layout.size() >= 256 {
            USED.fetch_sub(layout.size(), Relaxed);
        }
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn memory(step: &str, took: Duration) {
    let rss = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8(o.stdout)
                .ok()?
                .trim()
                .parse::<usize>()
                .ok()
        })
        .unwrap_or(0);
    println!(
        "{step}: {} ms, heap {} MB (peak {} MB), rss {} MB",
        took.as_millis(),
        USED.load(Relaxed) / 1_000_000,
        PEAK.load(Relaxed) / 1_000_000,
        rss / 1000,
    );
}

/// Median, 95th percentile and maximum of `f` over `items`.
fn time<T, R>(what: &str, items: &[T], f: impl Fn(&T) -> R) {
    let mut took: Vec<f64> = items
        .iter()
        .map(|item| {
            let started = Instant::now();
            std::hint::black_box(f(item));
            started.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    took.sort_by(f64::total_cmp);
    println!(
        "{what}: p50 {:.0} us, p95 {:.0} us, max {:.0} us ({} runs)",
        took[took.len() / 2],
        took[took.len() * 95 / 100],
        took[took.len() - 1],
        took.len()
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let osm = args.next().expect("path of the OSM extract");
    let stops: Vec<_> = args
        .map(|path| {
            let body = std::fs::read(&path).expect("stops file reads");
            let stops: StopsResponse = serde_json::from_slice(&body).expect("stops file parses");
            stops.stops
        })
        .collect();

    let started = Instant::now();
    let graph = load_street_graph(Path::new(&osm)).expect("extract loads");
    memory("load", started.elapsed());
    println!("{:?}", graph.stats());
    if stops.is_empty() {
        return;
    }

    let started = Instant::now();
    let linked = LinkedStops::link_graphs(
        &graph,
        stops,
        LinkParams {
            stop_snap_radius_m: 500.0,
            max_transfer_m: 1000.0,
            max_cross_transfer_m: 1000.0,
            walk_speed_mps: 1.3,
        },
    );
    memory("link", started.elapsed());
    println!(
        "{} stops, {} linked, {} transfers",
        linked.stops.len(),
        linked.linked_count(),
        linked.transfer_count()
    );

    // Points up to about 300 m from a stop, spread over all feeds.
    let step = (linked.stops.len() / 1000).max(1);
    let points: Vec<[f64; 2]> = linked
        .stops
        .iter()
        .step_by(step)
        .enumerate()
        .map(|(i, s)| {
            let angle = i as f64;
            [s.lon + 0.003 * angle.cos(), s.lat + 0.002 * angle.sin()]
        })
        .collect();
    time("snap", &points, |p| graph.snap(*p, 500.0));
    let snaps: Vec<_> = points
        .iter()
        .filter_map(|p| graph.snap(*p, 500.0))
        .collect();
    for radius in [1000.0, 5000.0] {
        time(&format!("access {radius} m"), &snaps, |s| {
            linked.walks_from(&graph, s, radius, 1.3)
        });
    }
    for (what, near, far) in [
        ("near", 300.0, 2_000.0),
        ("medium", 5_000.0, 10_000.0),
        ("long", 15_000.0, 19_000.0),
        ("hopeless", 100_000.0, 200_000.0),
    ] {
        let pairs: Vec<_> = (0..snaps.len())
            .flat_map(|i| (i + 1..snaps.len()).map(move |j| (i, j)))
            .map(|(i, j)| (&snaps[i], &snaps[j]))
            .filter(|(a, b)| (near..far).contains(&haversine_m(a.query, b.query)))
            .collect();
        let step = (pairs.len() / 300).max(1);
        let pairs: Vec<_> = pairs.into_iter().step_by(step).collect();
        time(&format!("direct walk, {what}"), &pairs, |(a, b)| {
            shortest_path(&graph, a, b, 20_000.0)
        });
        let walk = |&(a, b): &(&Snap, &Snap)| shortest_path(&graph, a, b, 20_000.0);
        let walks: Vec<_> = pairs.iter().filter_map(walk).collect();
        if !walks.is_empty() {
            time(&format!("its steps, {what}"), &walks, |walk| walk_steps(&graph, walk));
        }
    }
    memory("end", started.elapsed());
    rentals(&graph, &linked);
}

/// Centres of towns with shared vehicles.
const TOWNS: [(&str, [f64; 2]); 4] = [
    ("Bologna", [11.3426, 44.4938]),
    ("Padova", [11.8768, 45.4080]),
    ("Verona", [10.9916, 45.4386]),
    ("Mestre", [12.2400, 45.4930]),
];

/// `count` points spread evenly over the 4 km around `center`.
fn spread(center: [f64; 2], count: usize) -> Vec<[f64; 2]> {
    let spiral = |i: usize| {
        let (angle, radius) = (i as f64 * 2.399_963, (i as f64 / count as f64).sqrt());
        [
            center[0] + 0.0509 * radius * angle.cos(),
            center[1] + 0.036 * radius * angle.sin(),
        ]
    };
    (0..count).map(spiral).collect()
}

/// Journeys with every kind of vehicle in four towns: 1000 vehicles left
/// anywhere, or 100 stations.
fn rentals(graph: &StreetGraph, linked: &LinkedStops) {
    let started = Instant::now();
    let stops = Places::new(graph, linked.snaps.clone());
    memory("places of the stops", started.elapsed());
    let limits = Limits {
        max_ms: 15 * 60_000,
        max_walk_ms: 15 * 60_000,
        pick_up_ms: 60_000,
        return_ms: 30_000,
        min_range_m: 0,
    };
    for profile in Profile::ALL {
        for has_stations in [false, true] {
            let returns = if has_stations {
                "stations"
            } else {
                "free floating"
            };
            let mut points = Vec::new();
            let mut pairs = Vec::new();
            let mut fleets = Vec::new();
            let started = Instant::now();
            for (town, (_, center)) in TOWNS.iter().enumerate() {
                let spots = |count| Spots::new(graph, profile, &spread(*center, count));
                fleets.push(Fleet {
                    paces: Paces::new(profile, 1.3),
                    pick_ups: spots(if has_stations { 100 } else { 1000 }),
                    ranges_m: vec![u32::MAX; 1000],
                    returns: if has_stations {
                        Returns::At(spots(100))
                    } else {
                        Returns::Anywhere {
                            except: Arc::default(),
                        }
                    },
                    no_ride: Arc::default(),
                });
                let snaps: Vec<_> = spread(*center, 77)
                    .into_iter()
                    .filter_map(|p| Some((town, graph.snap(p, 500.0)?)))
                    .collect();
                for (i, a) in snaps.iter().enumerate() {
                    for b in &snaps[i + 1..] {
                        if (4_500.0..5_500.0).contains(&haversine_m(a.1.query, b.1.query)) {
                            pairs.push((town, a.1, b.1));
                        }
                    }
                }
                points.extend(snaps);
            }
            let name = format!("{profile:?}, {returns}");
            println!("{name}: 4 fleets linked in {} ms", started.elapsed().as_millis());
            let step = (pairs.len() / 300).max(1);
            let pairs: Vec<_> = pairs.into_iter().step_by(step).collect();
            let whole_day = Limits {
                max_ms: 60 * 60_000,
                ..limits
            };
            time(&format!("{name}, 5 km"), &pairs, |(town, a, b)| {
                fleets[*town].trip(graph, a, b, &whole_day)
            });
            time(&format!("{name}, access 15 min"), &points, |(town, p)| {
                fleets[*town].access(graph, p, &stops, &limits)
            });
            time(&format!("{name}, egress 15 min"), &points, |(town, p)| {
                fleets[*town].egress(graph, &stops, p, &limits)
            });
        }
    }
}
