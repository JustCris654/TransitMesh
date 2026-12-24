//! The graph registry and the planner rebuild worker
//! (`docs/internals/hot-reload.md`, `docs/contracts.md` 3.5).
//!
//! The registry knows every graph, keyed by `feed_id`: static graphs from
//! the configuration and graphs registered with `POST /admin/graphs`. Its
//! order (static graphs in configuration order, then registered graphs in
//! first-registration order) is the planner's `GraphIdx` order and the
//! order of `/info` `feeds` and `GET /admin/graphs`.
//!
//! [`Registry`] is a synchronous state machine: the admin handlers
//! (`crate::admin`) change it and wake the worker; [`run_worker`] is the only
//! task that builds planners, so rebuilds never run concurrently:
//!
//! 1. startup: load the street network once (shared by every planner
//!    generation) and the static graphs, as before registration existed;
//! 2. build when the registry differs from the serving planner, swap;
//! 3. wait for a wake-up, then [`COALESCE`] more so that a burst of
//!    registrations gives one rebuild, fetch the snapshots of the changed
//!    entries in parallel, reuse the stored snapshots of the others, build
//!    on a blocking thread, swap.
//!
//! [`watch_static_graphs`] registers the static graphs again and again, as the
//! others do by themselves.
//!
//! A snapshot that cannot be fetched marks only its entry `failed`; the
//! entry keeps the snapshot it has in the serving planner, if any, so the
//! serving planner is unchanged for it. A build error keeps the serving
//! planner and marks the entries whose new snapshot went into the build
//! `failed`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use tm_contract::admin::{
    GraphSource, RegisterRequest, RegisterStatus, RegistryEntry, RegistryResponse, RegistryState,
};

use crate::config::{Config, GraphSpec, Params};
use crate::fleets;
use crate::graph_client::{CallStats, GraphClient};
use crate::locality::Localities;
use crate::parking::ParkingPlaces;
use crate::planner::{
    fetch_graph_snapshot, fetch_static_graphs, load_streets, GraphInput, GraphSnapshot,
    Planner,
};
use crate::stops::GraphIdx;
use crate::street::StreetGraph;
use crate::AppState;

/// `error` of an `active` entry whose stops are all outside the street
/// network (the network is fixed for the life of the core).
pub const NO_LINKED_STOPS: &str = "no stop linked to the street network";

/// Extra wait after a wake-up, so that changes arriving together are applied
/// in one rebuild.
pub const COALESCE: Duration = Duration::from_millis(500);

/// A graph base URL as the registry compares and stores it: no trailing `/`.
pub fn normalize_url(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}

/// A graph snapshot and the URL it was fetched from.
#[derive(Debug, Clone)]
pub struct StoredSnapshot {
    pub url: String,
    pub snapshot: Arc<GraphSnapshot>,
}

impl StoredSnapshot {
    pub fn new(url: &str, snapshot: GraphSnapshot) -> StoredSnapshot {
        StoredSnapshot {
            url: normalize_url(url),
            snapshot: Arc::new(snapshot),
        }
    }

    fn same(&self, other: &StoredSnapshot) -> bool {
        self.url == other.url && Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }
}

#[derive(Debug)]
struct Entry {
    feed_id: String,
    url: String,
    source: GraphSource,
    state: RegistryState,
    feed_version: Option<String>,
    registered_at: Option<DateTime<Utc>>,
    last_seen: Option<DateTime<Utc>>,
    error: Option<String>,
    /// Position within its source: configuration index for static graphs,
    /// first-registration counter for registered ones.
    seq: u64,
    /// Id of the last change that needs a rebuild (unique in the registry).
    /// The worker settles an entry only if it built it from that change.
    change: u64,
    /// The next rebuild must (re)fetch the snapshot from `url`.
    needs_fetch: bool,
    /// Fetched and waiting for a build.
    fresh: Option<StoredSnapshot>,
    /// In the serving planner.
    serving: Option<StoredSnapshot>,
}

impl Entry {
    fn order(&self) -> (bool, u64) {
        (self.source == GraphSource::Registered, self.seq)
    }

    fn to_contract(&self) -> RegistryEntry {
        RegistryEntry {
            feed_id: self.feed_id.clone(),
            url: self.url.clone(),
            source: self.source,
            state: self.state,
            feed_version: self.feed_version.clone(),
            registered_at: self.registered_at,
            last_seen: self.last_seen,
            error: self.error.clone(),
        }
    }
}

/// The URL a registered `feed_id` had before, probed by the caller
/// (`GET {url}/v1/feed`): `alive` when it still answers with that `feed_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldUrlProbe {
    pub url: String,
    pub alive: bool,
}

/// What `POST /admin/graphs` answers (`docs/contracts.md` 3.5, check 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// 202 `pending`: a rebuild is needed (wake the worker).
    Queued,
    /// 200 with the entry's status: nothing changes (heartbeat).
    Unchanged(RegisterStatus),
    /// The `feed_id` is known at another URL: probe it and call
    /// [`Registry::register`] again with the result.
    ProbeOldUrl(String),
    /// 409 `conflict`: a live graph at another URL serves this `feed_id`.
    Conflict(String),
}

/// Why `DELETE /admin/graphs/{feed_id}` is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveError {
    /// 404.
    NotFound,
    /// 409: static graphs are configuration.
    Static,
}

/// A snapshot the next rebuild must fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchJob {
    pub feed_id: String,
    pub url: String,
    change: u64,
}

/// One graph of a planned build.
#[derive(Debug, Clone)]
pub struct PlannedGraph {
    pub feed_id: String,
    pub stored: StoredSnapshot,
    change: u64,
    /// A new snapshot (not in the serving planner yet).
    fresh: bool,
}

/// What a planner built from the registry now would contain.
#[derive(Debug, Clone, Default)]
pub struct BuildPlan {
    /// In planner order.
    pub graphs: Vec<PlannedGraph>,
    /// Static graphs with no snapshot (optional graphs that did not answer
    /// at startup), for `/info` `unavailable_graphs`.
    pub unavailable: Vec<String>,
}

impl BuildPlan {
    /// Same graphs, snapshots (by identity) and URLs, same unavailable list.
    pub fn same_as(&self, other: &BuildPlan) -> bool {
        self.unavailable == other.unavailable
            && self.graphs.len() == other.graphs.len()
            && self
                .graphs
                .iter()
                .zip(&other.graphs)
                .all(|(a, b)| a.feed_id == b.feed_id && a.stored.same(&b.stored))
    }
}

/// Every graph the core knows, and the version of the serving planner.
#[derive(Debug, Default)]
pub struct Registry {
    /// Sorted by [`Entry::order`].
    entries: Vec<Entry>,
    next_seq: u64,
    next_change: u64,
    graphs_version: u64,
    built_at: Option<DateTime<Utc>>,
}

impl Registry {
    /// Static entries (`pending`) for the configured graphs that have an id;
    /// an unnamed graph (`TM_GRAPH_URL`) is added when it first answers
    /// ([`Registry::static_loaded`]).
    pub fn new(statics: &[GraphSpec]) -> Registry {
        let entries = statics
            .iter()
            .enumerate()
            .filter_map(|(i, spec)| {
                Some(Entry {
                    feed_id: spec.id.clone()?,
                    url: normalize_url(&spec.url),
                    source: GraphSource::Static,
                    state: RegistryState::Pending,
                    feed_version: None,
                    registered_at: None,
                    last_seen: None,
                    error: None,
                    seq: i as u64,
                    change: 0,
                    needs_fetch: false,
                    fresh: None,
                    serving: None,
                })
            })
            .collect();
        Registry {
            entries,
            next_seq: 0,
            next_change: 1,
            graphs_version: 0,
            built_at: None,
        }
    }

    /// Version of the serving planner: 0 before the first build, +1 at each
    /// swap.
    pub fn graphs_version(&self) -> u64 {
        self.graphs_version
    }

    /// When the serving planner was built.
    pub fn built_at(&self) -> Option<DateTime<Utc>> {
        self.built_at
    }

    /// Every `feed_id`, and whether it is in the serving planner.
    pub fn in_use(&self) -> impl Iterator<Item = (&str, bool)> {
        self.entries.iter().map(|e| (e.feed_id.as_str(), e.serving.is_some()))
    }

    /// `GET /admin/graphs`.
    pub fn list(&self) -> RegistryResponse {
        RegistryResponse {
            graphs_version: self.graphs_version,
            graphs: self.entries.iter().map(Entry::to_contract).collect(),
        }
    }

    fn position(&self, feed_id: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.feed_id == feed_id)
    }

    fn entry_mut(&mut self, feed_id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.feed_id == feed_id)
    }

    fn sort(&mut self) {
        self.entries.sort_by_key(Entry::order);
    }

    fn new_change(&mut self) -> u64 {
        self.next_change += 1;
        self.next_change
    }

    /// Marks entry `i` for a refetch of `feed_version`.
    fn queue(&mut self, i: usize, feed_version: &str) {
        let change = self.new_change();
        let e = &mut self.entries[i];
        e.state = RegistryState::Pending;
        e.feed_version = Some(feed_version.to_string());
        e.error = None;
        e.needs_fetch = true;
        e.fresh = None;
        e.change = change;
    }

    /// `POST /admin/graphs` after checks 1 and 2 (the body is valid, `url`
    /// normalized, and `{url}/v1/feed` reported this `feed_id` and
    /// `feed_version`). `old_url` is the probe asked for by a previous
    /// [`Decision::ProbeOldUrl`].
    pub fn register(
        &mut self,
        req: &RegisterRequest,
        old_url: Option<&OldUrlProbe>,
        now: DateTime<Utc>,
    ) -> Decision {
        let url = normalize_url(&req.url);
        let Some(i) = self.position(&req.feed_id) else {
            let (seq, change) = (self.next_seq, self.new_change());
            self.next_seq += 1;
            self.entries.push(Entry {
                feed_id: req.feed_id.clone(),
                url,
                source: GraphSource::Registered,
                state: RegistryState::Pending,
                feed_version: Some(req.feed_version.clone()),
                registered_at: Some(now),
                last_seen: Some(now),
                error: None,
                seq,
                change,
                needs_fetch: true,
                fresh: None,
                serving: None,
            });
            self.sort();
            tracing::info!(feed_id = %req.feed_id, url = %req.url, feed_version = %req.feed_version, "graph registered");
            return Decision::Queued;
        };
        let e = &mut self.entries[i];
        if e.url == url {
            e.last_seen = Some(now);
            // A static graph still loading at startup has no version yet:
            // the startup fetch is under way, nothing to add.
            let same_version = match &e.feed_version {
                Some(v) => *v == req.feed_version,
                None => e.state == RegistryState::Pending,
            };
            match e.state {
                RegistryState::Active if same_version => {
                    return Decision::Unchanged(RegisterStatus::Active)
                }
                RegistryState::Pending if same_version => {
                    return Decision::Unchanged(RegisterStatus::Pending)
                }
                RegistryState::Active | RegistryState::Pending => {
                    tracing::info!(feed_id = %req.feed_id, old = ?e.feed_version, new = %req.feed_version, "graph feed_version changed; reloading it");
                }
                RegistryState::Failed | RegistryState::Unavailable => {
                    tracing::info!(feed_id = %req.feed_id, state = ?e.state, "graph registered again; retrying it");
                }
            }
            self.queue(i, &req.feed_version);
            return Decision::Queued;
        }
        match old_url {
            Some(probe) if probe.url == e.url => {
                if probe.alive {
                    return Decision::Conflict(format!(
                        "graph {} is already served by {}",
                        req.feed_id, e.url
                    ));
                }
                tracing::warn!(feed_id = %req.feed_id, old = %e.url, new = %url, source = ?e.source, "graph moved: the old URL does not answer; replacing it");
                e.url = url;
                e.last_seen = Some(now);
                self.queue(i, &req.feed_version);
                Decision::Queued
            }
            _ => Decision::ProbeOldUrl(e.url.clone()),
        }
    }

    /// `DELETE /admin/graphs/{feed_id}`: forgets a registered graph; the next
    /// rebuild leaves it out.
    pub fn remove(&mut self, feed_id: &str) -> Result<(), RemoveError> {
        let i = self.position(feed_id).ok_or(RemoveError::NotFound)?;
        if self.entries[i].source == GraphSource::Static {
            return Err(RemoveError::Static);
        }
        self.entries.remove(i);
        tracing::info!(feed_id, "graph removed");
        Ok(())
    }

    /// Startup: static graph number `index` of the configuration answered.
    /// An unnamed graph (`TM_GRAPH_URL`) gets its entry now; a registered
    /// entry with the same `feed_id` gives way to it (configuration wins).
    pub fn static_loaded(
        &mut self,
        index: usize,
        spec: &GraphSpec,
        snapshot: GraphSnapshot,
        now: DateTime<Utc>,
    ) {
        let url = normalize_url(&spec.url);
        let feed_id = snapshot.feed.feed_id.clone();
        if spec.id.is_none() {
            if let Some(i) = self.position(&feed_id) {
                tracing::warn!(feed_id = %feed_id, url = %self.entries[i].url, "a registered graph has the feed_id of a static graph; the static graph replaces it");
                self.entries.remove(i);
            }
            self.entries.push(Entry {
                feed_id: feed_id.clone(),
                url: url.clone(),
                source: GraphSource::Static,
                state: RegistryState::Pending,
                feed_version: None,
                registered_at: None,
                last_seen: None,
                error: None,
                seq: index as u64,
                change: 0,
                needs_fetch: false,
                fresh: None,
                serving: None,
            });
            self.sort();
        }
        let Some(e) = self.entry_mut(&feed_id) else {
            return;
        };
        // Moved by a registration meanwhile: the worker fetches the new URL.
        if e.url != url {
            return;
        }
        e.last_seen = Some(now);
        if !e.needs_fetch {
            e.feed_version = Some(snapshot.feed.feed_version.clone());
        }
        e.fresh = Some(StoredSnapshot::new(&url, snapshot));
    }

    /// Startup: optional static graph `feed_id` did not answer within `wait`.
    pub fn static_unavailable(&mut self, feed_id: &str, wait: Duration) {
        if let Some(e) = self.entry_mut(feed_id) {
            // Registered meanwhile from elsewhere: the worker fetches it.
            if e.state == RegistryState::Pending && !e.needs_fetch {
                e.state = RegistryState::Unavailable;
                e.error = Some(format!(
                    "did not answer within {} s at startup",
                    wait.as_secs_f64()
                ));
            }
        }
    }

    /// Snapshots the next rebuild must fetch.
    pub fn fetch_jobs(&self) -> Vec<FetchJob> {
        self.entries
            .iter()
            .filter(|e| e.needs_fetch)
            .map(|e| FetchJob {
                feed_id: e.feed_id.clone(),
                url: e.url.clone(),
                change: e.change,
            })
            .collect()
    }

    /// Result of a [`FetchJob`]. Ignored when the entry changed meanwhile
    /// (the next rebuild fetches again). A snapshot must report the entry's
    /// `feed_id`.
    pub fn apply_fetch(
        &mut self,
        job: &FetchJob,
        result: Result<GraphSnapshot, String>,
        now: DateTime<Utc>,
    ) {
        let Some(e) = self.entry_mut(&job.feed_id) else {
            return;
        };
        if e.change != job.change || e.url != job.url {
            return;
        }
        e.needs_fetch = false;
        let result = result.and_then(|s| {
            if s.feed.feed_id == job.feed_id {
                Ok(s)
            } else {
                Err(format!(
                    "graph at {} now reports feed_id {:?}",
                    job.url, s.feed.feed_id
                ))
            }
        });
        match result {
            Ok(s) => {
                e.feed_version = Some(s.feed.feed_version.clone());
                e.last_seen = Some(now);
                e.error = None;
                e.fresh = Some(StoredSnapshot::new(&job.url, s));
            }
            Err(error) => {
                tracing::warn!(feed_id = %job.feed_id, url = %job.url, error = %error, "graph snapshot failed; the serving planner keeps what it has of this graph");
                e.state = RegistryState::Failed;
                e.error = Some(error);
                e.fresh = None;
            }
        }
    }

    /// The graphs a planner built now would contain: each entry's new
    /// snapshot, else the one it has in the serving planner.
    pub fn build_plan(&self) -> BuildPlan {
        let mut plan = BuildPlan::default();
        for e in &self.entries {
            let (stored, fresh) = match (&e.fresh, &e.serving) {
                (Some(f), _) => (f, true),
                (None, Some(s)) => (s, false),
                (None, None) => {
                    if e.source == GraphSource::Static {
                        plan.unavailable.push(e.feed_id.clone());
                    }
                    continue;
                }
            };
            plan.graphs.push(PlannedGraph {
                feed_id: e.feed_id.clone(),
                stored: stored.clone(),
                change: e.change,
                fresh,
            });
        }
        plan
    }

    /// Outcome of building `plan`. `Ok` carries the linked stop count of each
    /// planned graph (empty for no planner at all); the planner was swapped:
    /// `graphs_version` +1, entries built from their latest change become
    /// `active`. `Err`: the serving planner stays, entries whose new snapshot
    /// went into the build become `failed`.
    pub fn finish_build(&mut self, plan: &BuildPlan, result: Result<&[usize], &str>) {
        match result {
            Ok(linked) => {
                self.graphs_version += 1;
                self.built_at = Some(Utc::now());
                for e in &mut self.entries {
                    e.serving = None;
                }
                for (p, &linked) in plan.graphs.iter().zip(linked) {
                    let Some(e) = self.entry_mut(&p.feed_id) else {
                        continue;
                    };
                    e.serving = Some(p.stored.clone());
                    if e.fresh.as_ref().is_some_and(|f| f.same(&p.stored)) {
                        e.fresh = None;
                    }
                    if e.state == RegistryState::Pending && e.change == p.change && !e.needs_fetch {
                        e.state = RegistryState::Active;
                        e.error = None;
                    }
                    if e.state == RegistryState::Active {
                        if linked == 0 {
                            tracing::warn!(feed_id = %e.feed_id, "{NO_LINKED_STOPS}: the graph cannot be used (the street network is fixed until restart)");
                            e.error = Some(NO_LINKED_STOPS.into());
                        } else if e.error.as_deref() == Some(NO_LINKED_STOPS) {
                            e.error = None;
                        }
                    }
                }
            }
            Err(error) => {
                for p in plan.graphs.iter().filter(|p| p.fresh) {
                    let Some(e) = self.entry_mut(&p.feed_id) else {
                        continue;
                    };
                    if e.change == p.change && e.fresh.as_ref().is_some_and(|f| f.same(&p.stored)) {
                        e.state = RegistryState::Failed;
                        e.error = Some(format!("planner build failed: {error}"));
                        e.fresh = None;
                    }
                }
            }
        }
    }
}

/// Builds every planner generation (see the module docs). Returns only on a
/// startup error (a static graph reporting another `feed_id`, two graphs
/// with one `feed_id`, an unreadable OSM extract).
pub async fn run_worker(state: AppState, config: Config) -> Result<(), String> {
    let started = Instant::now();
    let params = config.params;
    let osm_path = config.osm_path.clone();
    let no_bicycles = config.no_bicycles.clone();
    let street = tokio::task::spawn_blocking(move || load_streets(&osm_path, no_bicycles));
    let boundaries_path = config.boundaries_path.clone();
    let localities =
        tokio::task::spawn_blocking(move || Localities::load(boundaries_path.as_deref()));
    let parking_path = config.parking_path.clone();
    let parking = tokio::task::spawn_blocking(move || ParkingPlaces::load(parking_path.as_deref()));
    let statics = fetch_static_graphs(&config.graphs, &params).await?;
    let street = Arc::new(street.await.map_err(|e| e.to_string())??);
    let localities = Arc::new(localities.await.map_err(|e| e.to_string())?);
    let parking = Arc::new(parking.await.map_err(|e| e.to_string())?);
    if !config.sharing.is_empty() {
        let worker = fleets::run_worker(state.clone(), street.clone(), params.walk_speed_mps);
        tokio::spawn(worker);
    }
    {
        let now = Utc::now();
        let mut registry = state.registry();
        for (i, (spec, snapshot)) in config.graphs.iter().zip(statics).enumerate() {
            match snapshot {
                Some(s) => registry.static_loaded(i, spec, s, now),
                None => registry.static_unavailable(spec.display_id(), params.optional_graph_wait),
            }
        }
    }
    if config.graphs.is_empty() {
        tracing::info!("no static graph: waiting for a graph to register");
    }
    // Registrations received while loading: coalesce them like any burst.
    if !state.registry().fetch_jobs().is_empty() {
        tokio::time::sleep(COALESCE).await;
    }
    tokio::spawn(watch_static_graphs(state.clone(), params));
    let mut worker = Worker {
        state,
        street,
        localities,
        parking,
        params,
        built: None,
        started: Some(started),
    };
    loop {
        worker.rebuild().await;
        worker.state.woken().await;
        tokio::time::sleep(COALESCE).await;
    }
}

/// Registers each static graph every `params.graph_check`, as a graph with a
/// `--register-url` does by itself: one restarted on another timetable is
/// reloaded, and an optional one that missed the startup is added.
async fn watch_static_graphs(state: AppState, params: Params) {
    loop {
        tokio::time::sleep(params.graph_check).await;
        let graphs = state.registry().list().graphs;
        for graph in graphs
            .into_iter()
            .filter(|g| g.source == GraphSource::Static)
        {
            let state = state.clone();
            tokio::spawn(async move {
                let client =
                    GraphClient::new(&graph.url, params.graph_timeout).labelled(&graph.feed_id);
                // One that does not answer stays as it is.
                let Ok(feed) = client.feed(&mut CallStats::default()).await else {
                    return;
                };
                let request = RegisterRequest {
                    feed_id: graph.feed_id,
                    feed_version: feed.feed_version,
                    url: graph.url,
                };
                let decision = state.registry().register(&request, None, Utc::now());
                if decision == Decision::Queued {
                    state.wake_worker();
                }
            });
        }
    }
}

struct Worker {
    state: AppState,
    street: Arc<StreetGraph>,
    localities: Arc<Localities>,
    parking: Arc<ParkingPlaces>,
    params: Params,
    /// What the serving planner was built from (`None` before the first
    /// build).
    built: Option<BuildPlan>,
    /// Process start, until the first planner is served.
    started: Option<Instant>,
}

impl Worker {
    /// Fetches the changed snapshots, then builds and swaps if the registry
    /// differs from the serving planner.
    async fn rebuild(&mut self) {
        let jobs = self.state.registry().fetch_jobs();
        let tasks: Vec<_> = jobs
            .into_iter()
            .map(|job| {
                let client =
                    GraphClient::new(&job.url, self.params.graph_timeout).labelled(&job.feed_id);
                tokio::spawn(async move {
                    let result = fetch_graph_snapshot(&client)
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|s| s.validate().map(|()| s));
                    (job, result)
                })
            })
            .collect();
        for task in tasks {
            match task.await {
                Ok((job, result)) => self.state.registry().apply_fetch(&job, result, Utc::now()),
                Err(e) => tracing::error!(error = %e, "snapshot fetch task failed"),
            }
        }

        let plan = self.state.registry().build_plan();
        let unchanged = match &self.built {
            Some(built) => built.same_as(&plan),
            None => plan.graphs.is_empty(),
        };
        if unchanged {
            return;
        }
        if plan.graphs.is_empty() {
            let mut registry = self.state.registry();
            self.state.set_planner(None);
            registry.finish_build(&plan, Ok(&[]));
            tracing::warn!(
                graphs_version = registry.graphs_version(),
                "no graph left: core is loading again until a graph registers"
            );
            drop(registry);
            self.built = Some(plan);
            return;
        }

        let inputs: Vec<GraphInput> = {
            let current = self.state.current_planner();
            plan.graphs
                .iter()
                .map(|p| self.input(p, current.as_deref()))
                .collect()
        };
        let (street, params, unavailable) =
            (self.street.clone(), self.params, plan.unavailable.clone());
        let (localities, parking) = (self.localities.clone(), self.parking.clone());
        let build_started = Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            Planner::build(street, &localities, parking, inputs, unavailable, params)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        match result {
            Ok(planner) => {
                let linked: Vec<usize> = (0..planner.graphs.len())
                    .map(|g| planner.stops.linked_in(g as GraphIdx).count())
                    .collect();
                let mut registry = self.state.registry();
                self.state.set_planner(Some(Arc::new(planner)));
                registry.finish_build(&plan, Ok(&linked));
                tracing::info!(
                    graphs_version = registry.graphs_version(),
                    graphs = %plan.graphs.iter().map(|p| p.feed_id.as_str()).collect::<Vec<_>>().join(","),
                    build_ms = build_started.elapsed().as_millis(),
                    "planner swapped"
                );
                drop(registry);
                self.built = Some(plan);
                if let Some(started) = self.started.take() {
                    tracing::info!(startup_ms = started.elapsed().as_millis(), "core ready");
                }
            }
            Err(e) => {
                tracing::error!(error = %e, "planner build failed; the serving planner stays");
                self.state.registry().finish_build(&plan, Err(&e));
            }
        }
    }

    /// Build input of a planned graph. From the serving planner it keeps the
    /// client (and its connection pool) when the URL is unchanged, and the
    /// calendar cache when the `(feed_id, feed_version)` is unchanged.
    fn input(&self, p: &PlannedGraph, current: Option<&Planner>) -> GraphInput {
        let old = current.and_then(|c| c.graphs.iter().find(|g| g.id == p.feed_id));
        let snapshot = p.stored.snapshot.clone();
        let client = old
            .filter(|g| g.client.base_url() == p.stored.url)
            .map(|g| g.client.clone())
            .unwrap_or_else(|| {
                GraphClient::new(&p.stored.url, self.params.graph_timeout).labelled(&p.feed_id)
            });
        let calendar = old
            .filter(|g| g.feed.feed_version == snapshot.feed.feed_version)
            .map(|g| g.calendar.clone())
            .unwrap_or_default();
        GraphInput {
            client,
            snapshot,
            calendar,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_graph;

    fn t(s: u32) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + s as i64, 0).unwrap()
    }

    fn snapshot(feed_id: &str, version: &str) -> GraphSnapshot {
        let mut feed = mock_graph::data_with_stops(Vec::new())
            .with_feed_id(feed_id)
            .feed;
        feed.feed_version = version.into();
        GraphSnapshot {
            feed,
            stops: Vec::new(),
            stop_routes: Vec::new(),
            stop_timezones: Vec::new(),
            routes: Vec::new(),
        }
    }

    fn req(feed_id: &str, url: &str, version: &str) -> RegisterRequest {
        RegisterRequest {
            feed_id: feed_id.into(),
            url: url.into(),
            feed_version: version.into(),
        }
    }

    fn entry<'a>(r: &'a RegistryResponse, feed_id: &str) -> &'a RegistryEntry {
        r.graphs.iter().find(|g| g.feed_id == feed_id).unwrap()
    }

    fn state_of(reg: &Registry, feed_id: &str) -> RegistryState {
        entry(&reg.list(), feed_id).state
    }

    fn ids(reg: &Registry) -> Vec<String> {
        reg.list().graphs.into_iter().map(|g| g.feed_id).collect()
    }

    /// What the worker does in one rebuild, with snapshots served by
    /// `fetch` and a successful build (every graph with `linked` stops).
    fn rebuild(
        reg: &mut Registry,
        fetch: impl Fn(&FetchJob) -> Result<GraphSnapshot, String>,
        linked: usize,
    ) -> BuildPlan {
        for job in reg.fetch_jobs() {
            reg.apply_fetch(&job, fetch(&job), t(100));
        }
        let plan = reg.build_plan();
        let counts = vec![linked; plan.graphs.len()];
        reg.finish_build(&plan, Ok(&counts));
        plan
    }

    fn version_of(reg: &Registry, feed_id: &str) -> Option<String> {
        let plan = reg.build_plan();
        plan.graphs
            .iter()
            .find(|p| p.feed_id == feed_id)
            .map(|p| p.stored.snapshot.feed.feed_version.clone())
    }

    #[test]
    fn new_registration_then_heartbeat() {
        let mut reg = Registry::new(&[]);
        assert_eq!(reg.graphs_version(), 0);
        let d = reg.register(&req("a", "http://a:1/", "v1"), None, t(0));
        assert_eq!(d, Decision::Queued);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(a.url, "http://a:1", "trailing / dropped");
        assert_eq!(a.source, GraphSource::Registered);
        assert_eq!(a.state, RegistryState::Pending);
        assert_eq!(a.feed_version.as_deref(), Some("v1"));
        assert_eq!((a.registered_at, a.last_seen), (Some(t(0)), Some(t(0))));
        // Heartbeat while pending: 200 with the entry's status.
        let d = reg.register(&req("a", "http://a:1", "v1"), None, t(1));
        assert_eq!(d, Decision::Unchanged(RegisterStatus::Pending));
        assert_eq!(reg.fetch_jobs().len(), 1, "still one fetch");

        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 3);
        assert_eq!(reg.graphs_version(), 1);
        assert_eq!(state_of(&reg, "a"), RegistryState::Active);
        assert!(reg.fetch_jobs().is_empty());

        let d = reg.register(&req("a", "http://a:1", "v1"), None, t(30));
        assert_eq!(d, Decision::Unchanged(RegisterStatus::Active));
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!((a.registered_at, a.last_seen), (Some(t(0)), Some(t(30))));
        assert!(reg.fetch_jobs().is_empty(), "a heartbeat fetches nothing");
    }

    #[test]
    fn new_feed_version_reloads() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        let d = reg.register(&req("a", "http://a:1", "v2"), None, t(5));
        assert_eq!(d, Decision::Queued);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(a.state, RegistryState::Pending);
        assert_eq!(a.feed_version.as_deref(), Some("v2"));
        assert_eq!(reg.fetch_jobs().len(), 1);
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v2")), 1);
        assert_eq!(state_of(&reg, "a"), RegistryState::Active);
        assert_eq!(version_of(&reg, "a").as_deref(), Some("v2"));
        assert_eq!(reg.graphs_version(), 2);
    }

    #[test]
    fn failed_entry_is_retried_and_keeps_its_serving_snapshot() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        rebuild(&mut reg, |_| Err("connection refused".into()), 1);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(a.state, RegistryState::Failed);
        assert_eq!(a.error.as_deref(), Some("connection refused"));
        assert!(reg.build_plan().graphs.is_empty(), "nothing to serve");

        // A failed entry is retried by the next registration, even with the
        // same version.
        let d = reg.register(&req("a", "http://a:1", "v1"), None, t(30));
        assert_eq!(d, Decision::Queued);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(
            (a.state, a.error.as_deref()),
            (RegistryState::Pending, None)
        );
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        assert_eq!(state_of(&reg, "a"), RegistryState::Active);

        // A new version that cannot be fetched: failed, but the serving
        // planner keeps the v1 snapshot.
        reg.register(&req("a", "http://a:1", "v2"), None, t(60));
        for job in reg.fetch_jobs() {
            reg.apply_fetch(&job, Err("timed out".into()), t(61));
        }
        assert_eq!(state_of(&reg, "a"), RegistryState::Failed);
        assert_eq!(version_of(&reg, "a").as_deref(), Some("v1"));
    }

    #[test]
    fn snapshot_with_another_feed_id_fails() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        rebuild(&mut reg, |_| Ok(snapshot("b", "v1")), 1);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(a.state, RegistryState::Failed);
        assert!(a.error.as_deref().unwrap().contains("\"b\""), "{a:?}");
    }

    #[test]
    fn url_conflict_with_a_live_old_url() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        let r = req("a", "http://other:2", "v1");
        let d = reg.register(&r, None, t(5));
        assert_eq!(d, Decision::ProbeOldUrl("http://a:1".into()));
        let alive = OldUrlProbe {
            url: "http://a:1".into(),
            alive: true,
        };
        match reg.register(&r, Some(&alive), t(5)) {
            Decision::Conflict(message) => assert!(message.contains("http://a:1"), "{message}"),
            d => panic!("{d:?}"),
        }
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(
            (a.url.as_str(), a.state),
            ("http://a:1", RegistryState::Active)
        );
        // A probe of a URL the entry no longer has is asked again.
        let stale = OldUrlProbe {
            url: "http://elsewhere:3".into(),
            alive: false,
        };
        assert_eq!(
            reg.register(&r, Some(&stale), t(6)),
            Decision::ProbeOldUrl("http://a:1".into())
        );
    }

    #[test]
    fn url_takeover_when_the_old_url_is_dead() {
        let mut reg = Registry::new(&[GraphSpec::required(Some("s"), "http://s:1")]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        let dead = OldUrlProbe {
            url: "http://a:1".into(),
            alive: false,
        };
        let d = reg.register(&req("a", "http://a:9", "v1"), Some(&dead), t(5));
        assert_eq!(d, Decision::Queued);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(
            (a.url.as_str(), a.state, a.source),
            (
                "http://a:9",
                RegistryState::Pending,
                GraphSource::Registered
            )
        );
        assert_eq!(a.registered_at, Some(t(0)), "still the first registration");
        assert_eq!(reg.fetch_jobs()[0].url, "http://a:9");

        // A static graph moves the same way and stays static.
        let dead = OldUrlProbe {
            url: "http://s:1".into(),
            alive: false,
        };
        let d = reg.register(&req("s", "http://s:2", "v1"), Some(&dead), t(6));
        assert_eq!(d, Decision::Queued);
        let list = reg.list();
        let s = entry(&list, "s");
        assert_eq!(
            (s.url.as_str(), s.source, s.registered_at),
            ("http://s:2", GraphSource::Static, None)
        );
    }

    #[test]
    fn delete() {
        let mut reg = Registry::new(&[GraphSpec::required(Some("s"), "http://s:1")]);
        assert_eq!(reg.remove("s"), Err(RemoveError::Static));
        assert_eq!(reg.remove("nope"), Err(RemoveError::NotFound));
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        assert_eq!(reg.remove("a"), Ok(()));
        assert_eq!(ids(&reg), ["s"]);
        assert_eq!(reg.remove("a"), Err(RemoveError::NotFound));
    }

    #[test]
    fn delete_leaves_the_graph_out_of_the_next_build() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        reg.register(&req("b", "http://b:1", "v1"), None, t(0));
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        let before = reg.build_plan();
        reg.remove("a").unwrap();
        let plan = reg.build_plan();
        assert!(!plan.same_as(&before), "a rebuild is needed");
        let ids: Vec<&str> = plan.graphs.iter().map(|p| p.feed_id.as_str()).collect();
        assert_eq!(ids, ["b"]);
        // The last graph removed: an empty plan (no planner).
        reg.remove("b").unwrap();
        assert!(reg.build_plan().graphs.is_empty());
    }

    #[test]
    fn order_is_static_then_first_registration() {
        let statics = [
            GraphSpec::required(Some("s1"), "http://s1:1"),
            GraphSpec::required(Some("s2"), "http://s2:1"),
        ];
        let mut reg = Registry::new(&statics);
        for id in ["r2", "r1", "r3"] {
            reg.register(&req(id, &format!("http://{id}:1"), "v1"), None, t(0));
        }
        assert_eq!(ids(&reg), ["s1", "s2", "r2", "r1", "r3"]);
        // A heartbeat or a new version keeps the position.
        reg.register(&req("r2", "http://r2:1", "v2"), None, t(1));
        assert_eq!(ids(&reg), ["s1", "s2", "r2", "r1", "r3"]);
        // Removed and registered again: a new first registration.
        reg.remove("r2").unwrap();
        reg.register(&req("r2", "http://r2:1", "v2"), None, t(2));
        assert_eq!(ids(&reg), ["s1", "s2", "r1", "r3", "r2"]);
        // The planner gets the same order.
        for (i, s) in statics.iter().enumerate() {
            let id = s.id.clone().unwrap();
            reg.static_loaded(i, s, snapshot(&id, "v1"), t(3));
        }
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        let plan = reg.build_plan();
        let planned: Vec<&str> = plan.graphs.iter().map(|p| p.feed_id.as_str()).collect();
        assert_eq!(planned, ["s1", "s2", "r1", "r3", "r2"]);
    }

    #[test]
    fn unnamed_static_graph_comes_first_and_wins_its_feed_id() {
        let spec = GraphSpec::required(None, "http://g:1");
        let mut reg = Registry::new(std::slice::from_ref(&spec));
        assert!(ids(&reg).is_empty(), "unknown id until it answers");
        reg.register(&req("x", "http://x:1", "v1"), None, t(0));
        reg.register(&req("a", "http://elsewhere:1", "v1"), None, t(0));
        reg.static_loaded(0, &spec, snapshot("a", "v1"), t(1));
        assert_eq!(ids(&reg), ["a", "x"]);
        let list = reg.list();
        let a = entry(&list, "a");
        assert_eq!(
            (a.source, a.url.as_str(), a.feed_version.as_deref()),
            (GraphSource::Static, "http://g:1", Some("v1"))
        );
    }

    #[test]
    fn several_registrations_coalesce_into_one_rebuild() {
        let mut reg = Registry::new(&[]);
        for id in ["a", "b", "c"] {
            let d = reg.register(&req(id, &format!("http://{id}:1"), "v1"), None, t(0));
            assert_eq!(d, Decision::Queued);
        }
        // The worker wakes once (after the coalescing delay) and finds the
        // three changes in one batch.
        assert_eq!(reg.fetch_jobs().len(), 3);
        let plan = rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        assert_eq!(plan.graphs.len(), 3);
        assert_eq!(reg.graphs_version(), 1, "one swap");
        assert!(reg
            .list()
            .graphs
            .iter()
            .all(|g| g.state == RegistryState::Active));
        // Nothing left: the next wake-up builds nothing.
        assert!(reg.fetch_jobs().is_empty());
        assert!(reg.build_plan().same_as(&plan));
    }

    #[test]
    fn build_error_keeps_the_serving_planner() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        let serving = rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        reg.register(&req("b", "http://b:1", "v1"), None, t(1));
        reg.register(&req("a", "http://a:1", "v2"), None, t(1));
        for job in reg.fetch_jobs() {
            reg.apply_fetch(&job, Ok(snapshot(&job.feed_id, "v2")), t(2));
        }
        let plan = reg.build_plan();
        reg.finish_build(&plan, Err("boom"));
        assert_eq!(reg.graphs_version(), 1, "no swap");
        let list = reg.list();
        for id in ["a", "b"] {
            let e = entry(&list, id);
            assert_eq!(e.state, RegistryState::Failed, "{id}");
            assert!(e.error.as_deref().unwrap().contains("boom"));
        }
        // What is left to build is what is serving: no rebuild loop.
        assert!(reg.build_plan().same_as(&serving));
    }

    #[test]
    fn change_during_a_build_stays_pending() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("a", "http://a:1", "v1"), None, t(0));
        for job in reg.fetch_jobs() {
            reg.apply_fetch(&job, Ok(snapshot("a", "v1")), t(1));
        }
        let plan = reg.build_plan();
        // v2 arrives while v1 is being built.
        assert_eq!(
            reg.register(&req("a", "http://a:1", "v2"), None, t(2)),
            Decision::Queued
        );
        reg.finish_build(&plan, Ok(&[1]));
        assert_eq!(reg.graphs_version(), 1);
        assert_eq!(state_of(&reg, "a"), RegistryState::Pending);
        assert_eq!(reg.fetch_jobs().len(), 1, "the next rebuild fetches v2");
        // A fetch result for an outdated change is ignored.
        let stale = FetchJob {
            feed_id: "a".into(),
            url: "http://a:1".into(),
            change: 0,
        };
        reg.apply_fetch(&stale, Err("late".into()), t(3));
        assert_eq!(state_of(&reg, "a"), RegistryState::Pending);
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v2")), 1);
        assert_eq!(state_of(&reg, "a"), RegistryState::Active);
    }

    #[test]
    fn active_graph_without_linked_stops_gets_a_warning() {
        let mut reg = Registry::new(&[]);
        reg.register(&req("far", "http://far:1", "v1"), None, t(0));
        rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 0);
        let list = reg.list();
        let far = entry(&list, "far");
        assert_eq!(far.state, RegistryState::Active);
        assert_eq!(far.error.as_deref(), Some(NO_LINKED_STOPS));
    }

    #[test]
    fn static_graphs_at_startup() {
        let statics = [
            GraphSpec::required(Some("s"), "http://s:1"),
            GraphSpec {
                optional: true,
                ..GraphSpec::required(Some("o"), "http://o:1")
            },
        ];
        let mut reg = Registry::new(&statics);
        let list = reg.list();
        assert_eq!(entry(&list, "s").state, RegistryState::Pending);
        assert_eq!(entry(&list, "s").feed_version, None);
        // A registration while the static graph is still loading changes
        // nothing.
        assert_eq!(
            reg.register(&req("s", "http://s:1", "v1"), None, t(0)),
            Decision::Unchanged(RegisterStatus::Pending)
        );
        // A registration queued while loading goes into the first build.
        reg.register(&req("r", "http://r:1", "v1"), None, t(0));
        reg.static_loaded(0, &statics[0], snapshot("s", "v1"), t(1));
        reg.static_unavailable("o", Duration::from_secs(30));
        let plan = rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        let planned: Vec<&str> = plan.graphs.iter().map(|p| p.feed_id.as_str()).collect();
        assert_eq!(planned, ["s", "r"]);
        assert_eq!(plan.unavailable, ["o"]);
        assert_eq!(reg.graphs_version(), 1);
        let list = reg.list();
        assert_eq!(entry(&list, "s").state, RegistryState::Active);
        let o = entry(&list, "o");
        assert_eq!(o.state, RegistryState::Unavailable);
        assert!(o.error.is_some());
        // The optional graph registers itself later: attached.
        assert_eq!(
            reg.register(&req("o", "http://o:1", "v1"), None, t(40)),
            Decision::Queued
        );
        let plan = rebuild(&mut reg, |j| Ok(snapshot(&j.feed_id, "v1")), 1);
        assert!(plan.unavailable.is_empty());
        assert_eq!(state_of(&reg, "o"), RegistryState::Active);
        assert_eq!(ids(&reg), ["s", "o", "r"], "static order kept");
    }
}
