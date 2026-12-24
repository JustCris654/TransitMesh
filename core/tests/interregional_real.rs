//! End to end on REAL data (`scripts/fetch-data.sh`): three graph services
//! (ACTV, MOM Treviso, Trenitalia Veneto) run in process on loopback ports,
//! the core loads `data/osm/region-walk.osm.pbf` and talks to them over HTTP
//! exactly as in production. Ignored by default; release build advised:
//!
//! ```text
//! cargo test --release -p tm-core --test interregional_real -- --ignored --nocapture --test-threads 1
//! ```
//!
//! `interregional_plans` asserts the three reference trips; `bench_interregional`
//! prints per-plan numbers (docs/internals/performance.md).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use tm_contract::plan::{Itinerary, PlanRequest, PlanResponse};
use tm_contract::{LatLon, Mode};
use tm_core::{Config, GraphSpec, Planner};

const FEEDS: [(&str, &str); 3] = [
    ("actv-aut", "actv_aut.zip"),
    ("mom-treviso", "mom_treviso.zip"),
    ("trenitalia-veneto", "trenitalia_veneto.zip"),
];
/// Wednesday, inside every feed's validity (the date of `bench/`).
const DEPARTURE: &str = "2026-12-16T08:00:00+01:00";

const PIAZZALE_ROMA: [f64; 2] = [12.3197, 45.4381];
/// Corso Garibaldi, ~600 m from Padova station. Piazza dei Signori is
/// ~1.2 km from the station and the MOM autostazione, beyond the 1 km
/// egress walk, and there is no Padova city-bus feed (docs/feeds.md).
const PADOVA_CENTRO: [f64; 2] = [11.8790, 45.4122];
const MESTRE_CENTRO: [f64; 2] = [12.2420, 45.4930]; // Piazza Ferretto
const MESTRE_STATION: [f64; 2] = [12.2318, 45.4825];
const TREVISO_CENTRO: [f64; 2] = [12.2452, 45.6664]; // Piazza dei Signori
const LIDO_SME: [f64; 2] = [12.3695, 45.4182]; // Santa Maria Elisabetta
const LIDO_MALAMOCCO: [f64; 2] = [12.3417, 45.3712];

fn data(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../data")
        .join(rel)
}

fn have_data() -> bool {
    let missing: Vec<PathBuf> = FEEDS
        .iter()
        .map(|(_, f)| data(&format!("gtfs/{f}")))
        .chain([data("osm/region-walk.osm.pbf")])
        .filter(|p| !p.exists())
        .collect();
    if !missing.is_empty() {
        eprintln!("skipping: missing {missing:?} (run scripts/fetch-data.sh)");
    }
    missing.is_empty()
}

/// Graph routers on loopback ports, then the core over them.
async fn start() -> (Vec<tokio::task::JoinHandle<()>>, Arc<Planner>) {
    // RUST_LOG=tm_core=debug shows graph selection and search details.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_test_writer()
        .try_init();
    let started = Instant::now();
    let mut tasks = Vec::new();
    let mut specs = Vec::new();
    for (id, file) in FEEDS {
        let path = data(&format!("gtfs/{file}"));
        let feed = tokio::task::spawn_blocking(move || {
            tm_graph::Feed::load(&path, tm_graph::FeedMeta::preset(id)).expect("feed loads")
        })
        .await
        .unwrap();
        eprintln!(
            "graph {id}: {:?}, loaded in {} ms",
            feed.info.counts, feed.stats.load_ms
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = tm_graph::app(tm_graph::AppState::ready(feed));
        tasks.push(tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        }));
        specs.push(GraphSpec::required(Some(id), &url));
    }
    let mut config = Config::single(
        "127.0.0.1:0",
        "http://unused",
        data("osm/region-walk.osm.pbf"),
    );
    config.graphs = specs;
    let core_started = Instant::now();
    let planner = Planner::load(&config).await.expect("core loads");
    eprintln!(
        "core ready in {} ms ({} stops, {} linked, {} transfers; total startup {} ms)",
        core_started.elapsed().as_millis(),
        planner.stops.stops.len(),
        planner.stops.linked_count(),
        planner.stops.transfer_count(),
        started.elapsed().as_millis()
    );
    for ((a, b), n) in planner.stops.cross_transfer_counts() {
        eprintln!(
            "  cross transfers {} -> {}: {n}",
            planner.graph_id(a),
            planner.graph_id(b)
        );
    }
    (tasks, Arc::new(planner))
}

async fn plan(planner: &Arc<Planner>, from: [f64; 2], to: [f64; 2], max: u8) -> PlanResponse {
    let request = PlanRequest {
        from: Some(LatLon {
            lat: from[1],
            lon: from[0],
        }),
        from_place: None,
        to_place: None,
        on_board: None,
        to: LatLon {
            lat: to[1],
            lon: to[0],
        },
        departure: Some(DEPARTURE.into()),
        arrive_by: false,
        max_itineraries: Some(max),
        search_window_s: None,
        max_access_m: None,
        sharing_modes: Vec::new(),
        own_vehicle: None,
        max_transfers: None,
        avoid_modes: Vec::new(),
        walk_speed_mps: None,
        leg_alternatives: false,
        walk_steps: false,
    };
    planner
        .clone()
        .plan(request, chrono::Utc::now(), Default::default())
        .await
        .expect("plan answers")
}

fn feeds_of(it: &Itinerary) -> Vec<String> {
    let mut feeds: Vec<String> = Vec::new();
    for leg in &it.legs {
        if let Some(f) = &leg.feed_id {
            if !feeds.contains(f) {
                feeds.push(f.clone());
            }
        }
    }
    feeds
}

fn describe(it: &Itinerary) -> String {
    let legs: Vec<String> = it
        .legs
        .iter()
        .map(|l| match &l.route {
            None => format!("walk {} m", l.distance_m),
            Some(r) => format!(
                "{:?} {} [{}] {} {} -> {} {}",
                l.mode,
                r.short_name.as_deref().unwrap_or(&r.route_id),
                l.feed_id.as_deref().unwrap_or("?"),
                l.departure.format("%H:%M"),
                l.from.name,
                l.arrival.format("%H:%M"),
                l.to.name
            ),
        })
        .collect();
    format!(
        "{}-{} ({} min, {} transfers): {}",
        it.departure.format("%H:%M"),
        it.arrival.format("%H:%M"),
        it.duration_s / 60,
        it.transfers,
        legs.join(" | ")
    )
}

fn report(name: &str, plan: &PlanResponse) {
    let t = &plan.timing;
    eprintln!(
        "\n== {name}: total {} ms, graph {} ms (wall {} ms), {} calls, {} rounds",
        t.total_ms, t.graph_ms, t.graph_wall_ms, t.graph_calls, t.rounds
    );
    for g in &t.graphs {
        eprintln!(
            "   graph {} {:?} {:?}: {} calls, {} ms",
            g.graph_id, g.role, g.status, g.calls, g.ms
        );
    }
    for w in &plan.warnings {
        eprintln!("   warning: {w:?}");
    }
    for it in &plan.itineraries {
        eprintln!("   {}", describe(it));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the real feeds and data/osm/region-walk.osm.pbf"]
async fn interregional_plans() {
    if !have_data() {
        return;
    }
    let (_graphs, planner) = start().await;
    let info = planner.info();
    for f in &info.feeds {
        eprintln!(
            "feed {}: bbox {:?}, {} stops, modes {:?}, connected {:?}",
            f.feed_id, f.bbox, f.stop_count, f.modes, f.connected_feeds
        );
    }
    assert_eq!(info.feeds.len(), 3);
    assert!(info.feeds.iter().all(|f| !f.connected_feeds.is_empty()));

    let mut multi_graph = 0;

    // (a) Venezia Piazzale Roma -> Padova centre: rail (or MOM) needed.
    let a = plan(&planner, PIAZZALE_ROMA, PADOVA_CENTRO, 5).await;
    report("(a) Piazzale Roma -> Padova centro", &a);
    assert!(a.warnings.is_empty());
    let a_transit: Vec<&Itinerary> = a
        .itineraries
        .iter()
        .filter(|i| !feeds_of(i).is_empty())
        .collect();
    assert!(!a_transit.is_empty(), "transit to Padova");
    assert!(a_transit.iter().all(|i| {
        let f = feeds_of(i);
        f.iter()
            .any(|f| f == "trenitalia-veneto" || f == "mom-treviso")
    }));
    assert!(a_transit
        .iter()
        .any(|i| i.legs.iter().any(|l| l.mode == Mode::Rail)));
    assert!(a_transit.iter().all(|i| i.duration_s < 3 * 3600));
    multi_graph += a_transit.iter().filter(|i| feeds_of(i).len() >= 2).count();

    // (b) Mestre -> Treviso centre: rail or MOM, plus city buses or walks.
    let b = plan(&planner, MESTRE_CENTRO, TREVISO_CENTRO, 5).await;
    report("(b) Mestre (Piazza Ferretto) -> Treviso centro", &b);
    assert!(b.warnings.is_empty());
    let b_transit: Vec<&Itinerary> = b
        .itineraries
        .iter()
        .filter(|i| !feeds_of(i).is_empty())
        .collect();
    assert!(!b_transit.is_empty(), "transit to Treviso");
    multi_graph += b_transit.iter().filter(|i| feeds_of(i).len() >= 2).count();

    // (b') From the station forecourt.
    let b2 = plan(&planner, MESTRE_STATION, TREVISO_CENTRO, 5).await;
    report("(b') Mestre station -> Treviso centro", &b2);
    multi_graph += b2
        .itineraries
        .iter()
        .filter(|i| feeds_of(i).len() >= 2)
        .count();

    // (c) Lido: ACTV-only regression.
    let c = plan(&planner, LIDO_SME, LIDO_MALAMOCCO, 3).await;
    report("(c) Lido S.M. Elisabetta -> Malamocco", &c);
    let c_transit: Vec<&Itinerary> = c
        .itineraries
        .iter()
        .filter(|i| !feeds_of(i).is_empty())
        .collect();
    assert!(!c_transit.is_empty(), "ACTV bus on the Lido");
    assert!(c_transit.iter().all(|i| feeds_of(i) == ["actv-aut"]));
    assert!(c.timing.graphs.iter().any(|g| g.graph_id == "actv-aut"));

    eprintln!("\nitineraries using >= 2 graphs: {multi_graph}");
    assert!(multi_graph >= 1, "at least one itinerary changes graph");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark on the real feeds and data/osm/region-walk.osm.pbf"]
async fn bench_interregional() {
    if !have_data() {
        return;
    }
    let (_graphs, planner) = start().await;
    let pairs: [(&str, [f64; 2], [f64; 2]); 5] = [
        ("P.le Roma -> Padova", PIAZZALE_ROMA, PADOVA_CENTRO),
        ("Mestre -> Treviso", MESTRE_CENTRO, TREVISO_CENTRO),
        ("Treviso -> Padova", TREVISO_CENTRO, PADOVA_CENTRO),
        ("Mestre stn -> P.le Roma", MESTRE_STATION, PIAZZALE_ROMA),
        ("Lido SME -> Malamocco", LIDO_SME, LIDO_MALAMOCCO),
    ];
    eprintln!(
        "\n| Pair | run | total_ms | graph_ms | graph_wall_ms | calls | per graph (calls/ms) | rounds | itineraries | >=2 graphs |"
    );
    eprintln!("| --- | --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | ---: |");
    for (name, from, to) in pairs {
        let mut totals = Vec::new();
        for run in 0..6 {
            let p = plan(&planner, from, to, 5).await;
            let t = &p.timing;
            totals.push(t.total_ms);
            if run < 2 {
                let per_graph: Vec<String> = t
                    .graphs
                    .iter()
                    .map(|g| format!("{} {}/{}", g.graph_id, g.calls, g.ms))
                    .collect();
                let multi = p
                    .itineraries
                    .iter()
                    .filter(|i| feeds_of(i).len() >= 2)
                    .count();
                eprintln!(
                    "| {name} | {} | {} | {} | {} | {} | {} | {} | {} | {multi} |",
                    if run == 0 { "first" } else { "repeat" },
                    t.total_ms,
                    t.graph_ms,
                    t.graph_wall_ms,
                    t.graph_calls,
                    per_graph.join(", "),
                    t.rounds,
                    p.itineraries.len()
                );
            }
        }
        totals.sort_unstable();
        eprintln!(
            "  {name}: total_ms over 6 runs min {} median {} max {}",
            totals[0], totals[3], totals[5]
        );
    }
}
