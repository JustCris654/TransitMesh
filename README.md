# TransitMesh

**TransitMesh** is a prototype multimodal, interregional journey planner written in Rust (with a React + MapLibre web interface), built around a simple idea: **a single route search across any number of public transit networks, with no borders, no client-side stitching, and zero-downtime hot add, update and removal of graphs**.

---

## Contents

- [Architecture](#architecture)
- [Strengths and graph hot reloading](#strengths-and-graph-hot-reloading)
- [What runs on the core and what data it holds](#what-runs-on-the-core-and-what-data-it-holds)
- [What runs on the graphs and what data they hold](#what-runs-on-the-graphs-and-what-data-they-hold)
- [What the core asks each graph](#what-the-core-asks-each-graph)
- [Algorithms](#algorithms)
- [Time model](#time-model)
- [Repository layout](#repository-layout)
- [Running and testing](#running-and-testing)
- [Current limitations](#current-limitations)
- [Technical documentation](#technical-documentation)
- [Licence](#licence)

---

## Architecture

Unlike monolithic planners (which merge the street map and all timetables into one offline-compiled artefact) or multi-router architectures (where each area runs its own isolated search and the client tries to stitch results at the borders), TransitMesh separates the **street network and search engine** from **public transit data**:

```mermaid
flowchart TB
    web["<b>web</b><br/>React + TypeScript · MapLibre GL"]

    subgraph core["tm-core (Axum, :8080)"]
        osm["OSM street network<br/>(Arc&lt;StreetGraph&gt;)"]
        stops["Stop linking<br/>and OSM transfers"]
        reg["Registry + Rebuild Worker<br/>(atomic hot swap)"]
        raptor["Graph selection (corridor + BFS)<br/>+ Distributed RAPTOR engine"]
        osm ~~~ stops
        reg ~~~ raptor
    end

    subgraph graphs["Public transit microservices (timetable data only)"]
        g1["<b>tm-graph (:8081)</b><br/>1 GTFS or NeTEx dataset"]
        g2["<b>tm-graph (:8082)</b><br/>1 GTFS or NeTEx dataset"]
        gn["<b>tm-graph (:808N)</b><br/>1 GTFS or NeTEx dataset"]
    end

    web -->|"gRPC-web<br/>plans, stops, vehicles, real time"| core
    core -->|"HTTP/rkyv or JSON (/v1/*) in parallel"| graphs
    graphs -.->|"POST · DELETE /admin/graphs"| core
```

Responsibilities are strictly separated and checked against the typed contract (`tm-contract`):

- **`tm-core`** owns the entire street network (OpenStreetMap), links every stop from every graph into a single index space, precomputes intra-network and inter-network walk transfers, and runs a single **RAPTOR** search across all relevant networks. **It never reads GTFS or NeTEx files.**
- **`tm-graph`** is a lightweight microservice that holds no search state: it loads **a single GTFS or NeTEx dataset** into memory, indexes it into RAPTOR-ready patterns, and answers point queries over transit data. **It holds no street maps, computes no transfers, and runs no route searches.**
- **`tm-contract`** defines the Rust types shared by both APIs, with their JSON (`serde`) and binary (`rkyv`, graph API only) forms. A test suite (`contract/tests/doc_examples.rs`) checks that every JSON example in [`docs/contracts.md`](docs/contracts.md) matches the compiled types.
- **`web/`** is the user interface (React + MapLibre). It talks to `tm-core` with gRPC-web ([`proto/transitmesh/v1/`](proto/transitmesh/v1/)) and, when one is configured, to a [Pelias](https://pelias.io) geocoder that finds addresses ([`web/README.md`](web/README.md)). It includes an offline mock mode.

---

## Strengths and graph hot reloading

### 1. Zero-downtime graph hot reloading (`/admin/graphs`)

The system's main architectural strength is **dynamic hot management** of the graph fleet, built on **immutable generations and atomic swap** ([`core/src/registry.rs`](core/src/registry.rs), [`docs/graph-registration.md`](docs/graph-registration.md)):

```mermaid
sequenceDiagram
    participant G as tm-graph<br/>(new or updated)
    participant A as tm-core<br/>(/admin handler)
    participant W as tm-core<br/>(rebuild worker)

    Note over G: 1. Loads GTFS → /health = "ok"
    G->>A: POST /admin/graphs<br/>{ feed_id, url, feed_version }
    Note over A: 2. Verifies Bearer token (CT)<br/>GET {url}/v1/feed (synchronous)<br/>Conflict check (409 if live)
    A->>W: 3. Updates Registry + wake
    A-->>G: 202 { status: "pending" }

    Note over W: 4. Coalescing wait (500 ms)<br/>5. Fetches snapshots only for<br/>changed graphs (in parallel)<br/>6. Planner::build on blocking thread<br/>(shares StreetGraph)<br/>7. Atomic Planner swap<br/>(graphs_version += 1)

    G->>A: POST /admin/graphs (30 s heartbeat)
    A-->>G: 200 { status: "active" }

    Note over G: On SIGINT / SIGTERM
    G->>A: DELETE /admin/graphs/{feed_id}
    A-->>G: 202 Accepted
    A->>W: Wake → rebuild without this graph
```

Key properties of this mechanism:

- **One path for four operational scenarios:**
  1. **Hot add:** a new `tm-graph` started with `--register-url` announces itself as soon as `/health` returns `"ok"`, and is added to the planner without restarting the core.
  2. **Hot timetable update:** restarting a single `tm-graph` with an updated GTFS changes its `feed_version` (SHA-256 hash). On the next registration, the core fetches the new data, updates stops and transfers, and swaps in a new generation without touching the other graphs.
  3. **Clean hot remove:** on `SIGINT` or `SIGTERM`, the graph sends `DELETE /admin/graphs/{feed_id}` (best-effort, 2 s timeout) and the core rebuilds the planner without that graph.
  4. **Auto-recovery after a core restart:** the `Registry` lives only in memory (no stale state persisted on disk). Graphs repeat `POST /admin/graphs` as a **heartbeat** (every 30 s by default, configurable `1..=3600`), so a restarted core automatically picks up all running graphs again, even when started with an empty static list.
- **Zero downtime and isolation of in-flight requests:**
  - `AppState` holds the active planner inside an `RwLock<Option<Arc<Planner>>>`.
  - Each HTTP request clones the `Arc<Planner>` on entry and releases the lock right away. During a swap, requests already in flight finish consistently on the old generation (with its old `StopIdx` and `GraphIdx` indices), while new requests immediately see the new generation. The old generation is dropped automatically once its last request finishes.
- **Reuse of heavy resources across generations:**
  - The street network (`Arc<StreetGraph>`, the largest structure in RAM) is loaded **once at startup** and shared across all generations. The OSM PBF file is never re-read or duplicated in memory.
  - For unchanged graphs, the core reuses their previously fetched snapshots, their `GraphClient` (keeping the HTTP connection pool), and their `CalendarCache` (`Arc<Mutex<...>>`) as long as `(feed_id, feed_version)` does not change.
- **Burst coalescing and serialised builds:**
  - A single asynchronous *rebuild worker* runs rebuilds, so two builds never run at the same time. After a notification, it waits through a **500 ms coalescing window**: when several graphs register together as a stack starts up, the core runs a single combined rebuild.
- **Security and integrity:**
  - The `/admin/graphs` endpoints are disabled by default (returning `404 not_found`) until `TM_REGISTER_TOKEN` is set.
  - `Authorization: Bearer <token>` authentication uses **constant-time** comparison and restricted CORS (it does not expose `Authorization`).
  - Synchronous reachability check (`GET {url}/v1/feed`) before accepting registration, plus conflict detection (`409 conflict` if another live process already answers for the same `feed_id` on a different URL, preventing accidental hijacks).
  - If fetching or building a graph fails, the error stays isolated to that entry (`state: "failed"`) without disrupting the generation currently serving traffic.

### 2. No offline graph build step

There is no offline pre-compilation step on disk to regenerate after every timetable change. Both `tm-core` and `tm-graph` load raw data into memory at startup in a few seconds and return temporary loading buffers to the OS (`malloc_trim`). Updating a single network only requires restarting its `tm-graph` process.

### 3. Unified multi-graph search without borders

A single RAPTOR search runs over the global stop space of all active graphs, connected by real walk transfers computed on the OSM street network. Transfers across operators or regions work the same way as any other transfer, preserving Pareto optimality on `(arrival time, number of transfers)` across the entire trip.

### 4. Fault isolation and graceful degradation

Each graph runs in its own process. If a graph crashes or exceeds the 5 s timeout during a `/plan` request, the core disables it for that search, adds a `graph_unavailable` warning to the response, and keeps planning with the remaining graphs (returning `502 graph_unavailable` only if every involved graph fails). If only the final geometry request (`trip-segments`) fails, the core keeps the itineraries and falls back to straight-line polylines between stops for that graph.

### 5. Low latency and native parallelism

Even though processes communicate over HTTP, graph calls run **in parallel per graph and batched per round** (one `POST /v1/patterns-by-stops` per graph per round, excluding already fetched patterns). On the ten north-east feeds a plan takes about 5 ms, and about 20 ms on the longest trips ([`bench/results/results.md`](bench/results/results.md)).

---

## What runs on the core and what data it holds

### What runs on `tm-core`

| Area / module | Responsibilities on the core |
| --- | --- |
| **OSM loading** (`osm.rs`, `street.rs`) | Parallel decoding of PBF blobs, keeping the ways open to walkers, bicycles or motor vehicles, building the CSR street graph, connected components and spatial snapping grid. |
| **Stop linking and transfers** (`stops.rs`) | Global numbering of all stops across all graphs (`StopIdx`), parallel snapping (Rayon) onto `StreetGraph`, precomputation of all intra-graph and inter-graph walk transfers. |
| **Places** (`stop_search.rs`) | Groups the stops of all graphs into the stations and stops a traveller sees, by name and distance, and finds them by the starts of their words, by area or by one of their stops (`MobilityService.SearchStops`, `ListPlacesInBbox`, `GetPlaces`). Built with the planner: 3.1 MB for the 26 000 linked stops of the north-east. |
| **Graph adjacency and selection** (`graphs.rs`) | Building the adjacency graph between regional graphs; for each `/plan`, dynamically selecting `endpoint` and `bridge` graphs inside the elliptical corridor. |
| **Walk routing** (`walk.rs`, `steps.rs`) | Access/egress stop search (bounded Dijkstra), direct walk calculation, walk geometry reconstruction for final itineraries (A\*), and the instructions of a walk. |
| **Shared vehicles** (`sharing/`, `rental.rs`, `ride.rs`, `fleets.rs`) | With `TM_SHARING_FILE`: reads the GBFS systems, links their vehicles and stations to the streets, and finds the trips on them, from door to door and to the stops. |
| **RAPTOR engine** (`raptor.rs`) | Round-based search, forward or backward in time, over a `PatternStore` populated lazily from the graphs; Pareto front on `(arrival, transfers)`, each option with its latest departure. |
| **`/plan` orchestration** (`planner.rs`, `plan.rs`) | Request validation, `ServiceClock` and timezone handling, parallel HTTP calls to graphs, itinerary filtering/deduplication, and assembly of contiguous `Leg` entries. |
| **Registry and hot reload** (`registry.rs`, `admin.rs`) | `/admin/graphs` API, graph state machine, coalescing (500 ms), asynchronous rebuilds, and atomic swap of `Planner` generations. |
| **Client API** (`lib.rs`, `grpc/`, `docs.rs`) | gRPC and gRPC-web: `PlannerService`, `MobilityService`, `SharingService`, `RealtimeService`. JSON: `GET /health`, `GET /info`, `GET /stops` (served directly from core RAM without calling graphs) and `POST /plan`. Documentation page at `GET /`. |

> **What does NOT run on the core:** the core never opens or parses GTFS or NeTEx files and never permanently stores public transit timetables, trips or shapes.

### What data `tm-core` holds in memory

1. **Shared street network (`Arc<StreetGraph>`)** (built once at startup, immutable across generations):
   - Vertices only where ways end or meet, with compact `i32` coordinates (precision $10^{-7}$ degrees).
   - Undirected edge list with, in one `u32`, the Haversine length in millimetres (steps of 64 mm above 2 km) and 10 bits for who may use it and how fast, and, for each edge, the nodes in between as varint differences (about 4 bytes each).
   - What each edge is (street, footway, crossing, stairs and so on) and the index of its name in 4 bytes, apart from the edges because no search reads it, and one table of names.
   - Adjacency list in **CSR** (*Compressed Sparse Row*) format (`first_out`, `out`).
   - **Connected component** labels and sizes.
   - **CSR spatial grid** ($0.002^\circ \times 0.003^\circ$ cells, roughly $220 \times 235\text{ m}$ at $45^\circ\text{ N}$) mapping each cell to the edges with a segment whose bounding box intersects it.
2. **Linked stops and transfers (`LinkedStops`)** (rebuilt for each `Planner` generation):
   - All boarding stops from all active graphs concatenated into one global `StopIdx` (`u32`) space, with ownership `graph_of: Vec<GraphIdx>` (`u16`) and per-graph slices `ranges`.
   - Per-graph reverse map `HashMap<stop_id, StopIdx>` (since GTFS IDs are only unique within a single graph).
   - `snaps: Vec<Option<Snap>>` linking each stop to the nearest street edge within 500 m (stops with no street in range stay unlinked).
   - `by_node`, `by_edge` and `by_lat` indices to look up the stops reached during a street Dijkstra search, on the same edge or off the streets nearby.
   - Precomputed walk transfer lists `transfers: Vec<Vec<StopWalk>>` (destination stop, distance in metres, duration in seconds), sorted by ascending distance (default radius 1 000 m intra-graph and 1 000 m inter-graph).
3. **Graph metadata and clients (`Vec<RegionalGraph>`)**:
   - `FeedInfo` (validity, bbox, `feed_version`, licence/attribution, counts), the graph's `Route` map, timezone `Tz`, and HTTP `GraphClient` (5 s timeout).
   - Per-graph **calendar cache**: `Arc<Mutex<HashMap<NaiveDate, ServiceDay>>>` (shared across generations as long as `(feed_id, feed_version)` stays the same).
4. **Graph adjacency (`Vec<BTreeSet<GraphIdx>>`)**:
   - Two graphs are connected if at least one walk transfer exists between a stop in the first and a stop in the second.
5. **Registry state (`Registry`)**:
   - Static and dynamically registered graph entries (`source`, `state`, `url`, `feed_version`, `registered_at`, `last_seen`, `error`), latest fetched snapshots, and the `graphs_version` counter.
6. **Per-request ephemeral state (`PatternStore`)** (allocated for a single `POST /plan` and dropped once the response is sent):
   - The `rkyv` answers fetched round by round from the graphs, whose patterns and trips are read in place, the `StopIdx` of every pattern stop with the list of the visits to each stop, per-stop `fetched` flags, and per graph the `pattern_id` values already `held`.

---

## What runs on the graphs and what data they hold

### What runs on `tm-graph`

Each `tm-graph` instance is a standalone process serving **exactly one dataset**: GTFS (a `.zip` archive or a directory of `.txt` files) or [NeTEx](graph/README.md#netex) (XML files, plain, gzipped or zipped, or a directory of them). The format is detected from the content:

1. **Early bind and readiness state:** opens its HTTP port immediately (`GET /health` returns `200` with `"status": "loading"`, while `/v1/*` endpoints return `503 not_ready`) and loads the feed on a blocking thread.
2. **Parallel GTFS loading and sanitisation** (`gtfs.rs`, `feed.rs`):
   - Computes `feed_version` (first 6 bytes / 12 hex characters of the SHA-256 hash of the file or directory).
   - Streams CSV files (tolerant of BOMs and whitespace), loading `shapes.txt` in parallel on a second thread.
   - Resolves stop times for each trip: sorts by `stop_sequence`, discards invalid trips (< 2 stops, duplicate sequences, endpoints without times, or times that go back by more than 5 minutes), interpolates missing intermediate times (proportional to `shape_dist_traveled` or stop index), and repairs times that go back by less.
   - A NeTEx dataset (`netex.rs`: European, Italian and Nordic profiles) is streamed file by file in parallel, references across files are resolved at the end, and the result is the same tables, with `ServiceJourney`, `Quay` and `Line` ids as `trip_id`, `stop_id` and `route_id`.
3. **FIFO pattern construction** (`feed.rs`): groups trips by `(route_id, stop sequence, boarding and alighting restrictions)` and splits them into non-overtaking lanes (see the [`split_overtaking` algorithm](#3-non-overtaking-fifo-patterns-and-patterns-by-stops-queries)).
4. **Calendar resolution** (`calendar.rs`): combines weekly rules from `calendar.txt` with exceptions (additions and removals) from `calendar_dates.txt` (both optional) and computes `valid_from..=valid_to` over services that have at least one trip, ignoring dates before `feed_start_date`.
5. **Read-only query execution** (`query.rs`, `geometry.rs`): answers HTTP requests from the core for metadata, stops, routes, calendar, patterns by stops in a time window, and geometry clipping.
6. **Real time** (`realtime/`, optional): with `--realtime KIND=URL` a background task polls GTFS Realtime or SIRI Lite sources ([`docs/siri.md`](docs/siri.md)) and lays delays, cancellations, skipped stops and added trips over the timetable. `Feed` stays immutable: a trip that differs from its timetable on a service date is hidden from its pattern and listed in a pattern of its own overlay, which is built off the request path, swapped atomically, and pinned by its version for all calls of one `/plan`. The search therefore needs no special case for real time.
7. **Optional self-registration** (`register.rs`): when started with `--register-url` and `TM_REGISTER_TOKEN`, once loading finishes it spawns a task for each configured core to handle initial registration (exponential backoff on network/5xx errors), periodic heartbeats, and `DELETE` on `SIGINT`/`SIGTERM`.

> **What does NOT run on the graph:** no OpenStreetMap data, no walk or transfer calculations, no knowledge of other graphs, and no route search algorithms.

### What data each `tm-graph` holds in memory

Everything lives in an immutable `Feed` struct shared across HTTP handlers:

| Structure | In-memory contents |
| --- | --- |
| `FeedInfo` | `feed_id`, name, publisher, timezone, language, bounding box of served stops, `valid_from`/`valid_to`, `feed_version`, licence/attribution, counts (stops, routes, trips, patterns). |
| `stops: Vec<StopRec>` | GTFS stops (coordinates, name, code, `parent_station`) with an `is_boarding` flag (`location_type` empty or `0`), the timezone where it is not the feed's (`stop_timezone`) and a sorted `boarding_stops` index. |
| `routes: Vec<Route>` | Routes with `route_id`, `agency_id`, `agency_name`, names, `route_type`, normalised `mode` (`bus`, `tram`, `rail`, `ferry`), colours. |
| `trips: Vec<TripRec>` | Per-trip metadata (`trip_id`, references to route/service/shape/pattern and row inside the pattern, `headsign`, `id_rank` for deterministic tie-breaking without string comparisons, `shape_dist_traveled` per stop). |
| `patterns: Vec<PatternRec>` | Stop sequence (`Vec<u32>`), positions where boarding or alighting is forbidden (`no_pickup`, `no_drop_off`), trips sorted by first departure and `id_rank`, `arrivals` and `departures` matrices in **contiguous row-major layout** (`rows = trips`, `columns = stops`), and a monotonic `max_last_arrival` vector for binary search. |
| `stop_patterns: Vec<Vec<u32>>` | **Inverted index** mapping each stop $\to$ sorted, deduplicated list of patterns serving it. `boarding_patterns` has the same form and lists only the patterns that can be boarded there. |
| `calendar: Calendar` & `trips_per_service` | Weekly rules per service, `date -> added/removed exceptions` maps, and trip counts per service. |
| `shapes: Vec<Shape>` | `[lon, lat]` coordinate sequences in $10^{-7}$ degrees (`i32`) and their `shape_dist_traveled` values (`f32`, when complete and non-decreasing). |
| Lookup maps | `stop_by_id`, `trip_by_id`, `pattern_by_id` (`HashMap<String, u32>`). |

---

## What the core asks each graph

All communication between `tm-core` and `tm-graph` uses HTTP/1.1 (`docs/contracts.md`, section 2) with a **5 s** timeout per call. Bodies are `rkyv` archives when both sides have the same schema, JSON otherwise (section 1.3). When multiple graphs are involved, the core always issues calls **in parallel** (one Tokio task per graph).

| Lifecycle phase | Endpoint called by the core | What the core sends | What the graph returns | Frequency |
| --- | --- | --- | --- | --- |
| **Core startup / hot reload (snapshot)** | `GET /v1/feed` | — | Metadata, timezone, bbox, validity, `feed_version`, licence, counts | Once at startup or on each `feed_version` change / registration |
| **Core startup / hot reload (snapshot)** | `GET /v1/stops` | — (optional `?bbox=...`) | All boarding stops sorted by `stop_id` | Once per generation / graph update |
| **Core startup / hot reload (snapshot)** | `GET /v1/routes` | — | All routes with `mode`, names, colours and `agency_name` | Once per generation / graph update |
| **Registration verification** | `GET /v1/feed` | — | Confirms reachability and matching `feed_id` / `feed_version` (and checks conflicts on the old URL) | Synchronous on `POST /admin/graphs` |
| **Service check for `/plan`** | `GET /v1/calendar` | `from=D-1&to=D` (or `D+1` if the search can go on after midnight; max 31 days) | For each date: `in_feed_range`, active `service_ids`, `trip_count` | Once per `(graph, date)`, then served from the core's `CalendarCache` |
| **RAPTOR search (round $k$)** | `POST /v1/patterns-by-stops` | `stop_ids` (only newly marked stops in that graph not yet queried, max 10 000), `date`, `[from_time, to_time]` (max 36 h), `exclude_pattern_ids` (patterns the core already holds) | Every non-excluded pattern that can be boarded at one or more of those stops, with **all** active trips on `D-1`, `D`, `D+1` intersecting the window (times already shifted onto `D`'s clock), plus referenced `routes` and `unknown_stop_ids` | 1 call per graph per round that reaches new stops (typically 2–5 rounds) |
| **Final itinerary assembly** | `POST /v1/trip-segments` | List of `(trip_id, service_date, from_index, to_index)` only for trips actually used in the selected itineraries (batches of max 200) | Segment `stop_ids` sequence, GeoJSON `LineString` geometry clipped from the GTFS shape (`from_shape: true/false`), real-time state with the timetable, and alerts | 1 call per graph appearing in the final itineraries |
| **gRPC lists and live data** | `GET /v1/trips`, `/v1/trips/{id}`, `/v1/stops/{id}`, `/v1/alerts`, `/v1/vehicles` | Filters, ids, date | Trips, timetables, alerts, positions | When a client asks; alerts and positions are kept for 10 s |
| **gRPC next departures** | `POST /v1/departures` | `stop_ids` (max 200), time window (max 36 h), `max_per_line` | Per stop, the departures of the window from every service day, with their real-time state; their routes; alerts | 1 call per graph that has one of the stops, when a client asks |

> **Why call counts stay low:** in `POST /v1/patterns-by-stops`, trip selection depends on the **pattern** and the time window, not on the individual queried stop. A pattern fetched in round 1 is therefore complete for all subsequent rounds and for the searches of later departures. With `exclude_pattern_ids` and per-stop `fetched` tracking, the core never downloads the same pattern twice or queries the same stop twice during a `/plan` request, except to add the hours that are missing when the window grows.

---

## Algorithms

### 1. Building and indexing the street network (`StreetGraph`)

- **OSM filter (`core/src/osm.rs`):** decodes PBF blobs in parallel and keeps the `way` elements that can be walked, cycled or driven on, with 10 bits that say by whom, how fast and in which direction (`core/src/access.rs`; rules and limits in [`core/README.md`](core/README.md#street-network)). Walkers use the ways with walkable `highway` tags (excludes `motorway`, `motorway_link`, `construction`, `proposed`, `planned`, `abandoned`, `disused`, `razed`, `raceway`, `bus_guideway`, `escape`, `via_ferrata`, `no`, and any road with `motorroad=yes`; respects `foot=*` precedence over `access=*` and `motorroad`). All walkable ways are treated as bidirectional.
- **Compact representation (`core/src/street.rs`):** the vertices are the nodes where a way ends or turns back, or that are used twice; the nodes in between are kept as the shape of an edge, so geometries stay exact. Edges are stored in a **CSR** adjacency structure with Haversine weights in millimetres (steps of 64 mm above 2 km), so a walk has the same length in both directions.
- **Connected components and snapping:** an iterative DFS labels connected components and records their sizes. `snap(point, radius)` uses a uniform CSR grid ($0.002^\circ \times 0.003^\circ$) and projects the point onto the edges of the cells within the radius, nearest cells first, **preferring components with at least 200 nodes** (`MIN_MAJOR_COMPONENT_NODES`, counting OSM nodes): enclosed courtyards or isolated platforms are only used when no main street lies within range. Two points closer to each other than one of them is to its street are joined by a straight line (stops on a platform between the tracks).

### 2. Walk routing: bounded Dijkstra and A\*

Both algorithms (`core/src/walk.rs`) work in millimetres (duration converted at `1.3 m/s`, or at the `walk_speed_mps` of the request, rounded up to a whole second) over a **`thread_local!`** hash table of labels that grows with the vertices a search reaches, so both its time and its memory depend on the search rather than on the size of the whole street network.

- **Bounded Dijkstra (one-to-many):**
  - Uses a binary priority queue and stops once past the distance limit.
  - Used at startup and rebuild to precompute in parallel (Rayon) all **walk transfers** between stops (default `1 000 m` intra-graph and `TM_CROSS_TRANSFER_M`, default `1 000 m`, inter-graph).
  - Used on every `/plan` to find **access** stops from the origin and **egress** stops to the destination within `max_access_m` (default `1 000 m`, configurable per request from `100` to `5 000 m`). Because the walk network is symmetric, the same routine handles both access and egress. When the request names a place as an end (`from_place`, `to_place`), each of its stops is one too, with a walk of `0 m`: a journey starts or ends at any of them.
- **A\* (one-to-one with geometry):**
  - Uses local planar distance to the target scaled by `0.99` as its heuristic (keeping it admissible relative to geodesic distance) and exits immediately in $O(1)$ if origin and destination lie in different connected components.
  - Used to compute the **direct walk** (up to `5 km`) and to reconstruct GeoJSON geometries for the walking legs of the final itineraries.

### 3. Non-overtaking FIFO patterns and `patterns-by-stops` queries

RAPTOR requires trips within each "route" (pattern) to be ordered and satisfy the **FIFO** property (no trip may overtake another along the stop sequence). Because GTFS feeds do not guarantee this (for example, express and local trips sharing the same stop sequence), `tm-graph` implements `split_overtaking` (`graph/src/feed.rs`):

- Trips are grouped by `(route_id, exact stop sequence, boarding and alighting restrictions)`.
- A **greedy first-fit** algorithm places each trip into the first **lane** where, inserted in departure order, it precedes the next trip and follows the previous one across **all** arrivals and departures, checking consistency under **$-86\thinspace 400$, $0$ and $+86\thinspace 400$ second** shifts as well (because one response combines trips from days `D-1`, `D` and `D+1`). If no lane fits, it opens a new one (`pattern_id = "{route_id}:{n}"`).
- Each pattern stores times in **row-major** arrays and precomputes the monotonic vector `max_last_arrival[r] = max(last arrivals of rows 0..=r)`.
- In `POST /v1/patterns-by-stops` (`graph/src/query.rs`), for each candidate pattern found via the `boarding_patterns` inverted index and for each day offset $o \in \lbrace -1, 0, +1 \rbrace$, the graph locates the relevant row slice with **two binary searches** (`first_departure <= to` and `max_last_arrival >= from`), then filters to rows whose service is active. Cost per pattern is $O(\log T + k)$, where $k$ is the number of trips in the window.

### 4. Per-request dynamic graph selection

When many graphs are active, the core avoids querying networks irrelevant to the journey (`core/src/graphs.rs`):

1. **`endpoint` graphs:** every graph with at least one access stop (near the origin) or egress stop (near the destination).
2. **Elliptical corridor:** a linked stop $s$ belongs to the origin–destination corridor if
   $$d(O, s) + d(s, D) \le 1.5 \cdot d(O, D) + 2\text{ km}$$
   (Haversine distances; an ellipse with foci at $O$ and $D$).
3. **`bridge` graphs:** a breadth-first search (**BFS**) over the graph adjacency structure starting from the `endpoint` graphs, adding each adjacent graph that has at least `2` stops in the corridor (`MIN_CORRIDOR_STOPS`) and continuing the traversal from bridge graphs too (supporting chains of multiple intermediate networks).
4. Graphs whose validity range does not cover the requested date are excluded with a `graph_out_of_range` warning. When they are all that one end of the journey has and nothing is found, the answer is the error `date_out_of_range`. Unselected graphs receive no HTTP calls.

### 5. Distributed RAPTOR with lazy loading (*Lazy Round-Driven RAPTOR*)

The search engine (`core/src/raptor.rs`) implements **RAPTOR** (*Round-bAsed Public Transit Optimized Router*, Delling, Pajor, Werneck) adapted to a distributed data source:

- **Initial pruning:** before starting transit search, access and egress stops whose walk alone already exceeds the direct walk are discarded. If `min_access + min_egress >= direct_walk`, transit search is skipped altogether.
- **Round 0:** each access stop is ready for boarding at `t0 + access_duration` and gets marked.
- **Rounds $k = 1 \dots M + 1$** (where $M$ is `TM_MAX_TRANSFERS`, default `10` transfers $\Rightarrow$ `11` rounds, configurable in `0..=10`):
  1. **Parallel lazy fetch:** collects marked stops that have not been queried yet, partitions them by graph, and sends one `POST /v1/patterns-by-stops` in parallel per graph with the hours of timetable the search covers (see *Timetable window* below) and already known patterns in `exclude_pattern_ids`.
  2. **Pattern scan:** scans every pattern touching a marked stop once, from its earliest marked position, unless its last trip is gone or its first one leaves after the best arrival. Along the pattern:
     - *Alighting:* if the current trip improves `ride[s]` and is not later than the best arrival at the destination (target pruning), updates it.
     - *Boarding:* if `ready[s]` allows catching an earlier trip, uses **binary search** to find the first trip departing at $\ge \text{ready}[s]$.
  3. **Transfer relaxation:** from stops improved by a transit ride, relaxes precomputed walk transfers (`transfers[s]`) to update `ready[t]` (at most one walk transfer between two rides). `ride` and `ready` are kept separate: a walk never prunes an arriving ride, preventing valid solutions from being hidden near the destination.
  4. **Target evaluation and marking:** updates the best arrival via `ride[s] + egress[s]` and marks stops whose `ready` time improved (a change of vehicle takes `min_transfer_s = 60 s` on top of the walk).
- **Pareto front:** because each round only enters the result set when it strictly improves the best arrival, the solutions form the exact Pareto front on `(arrival, number of transfers)`.
- **Backward search:** for each of these solutions the same rounds run once more from the destination, backward in time from its arrival and with no more rides than it has. This gives the **latest departure** for that arrival, so nobody waits on the way for a vehicle that a later departure catches too. Where the same vehicle can be left or boarded at several stops, the change with the least walking is taken. The backward search is a forward one with time negated and patterns read from their end, and it only follows stops that the forward search reached in time. It therefore scans little and needs no pattern that is not loaded.

- **Timetable window:** a search starts with the trips of the next `1.5 h` plus the time of the trip at `30 km/h`. An arrival after the end of the loaded timetable is not certain to be the best: a vehicle that leaves later may still be faster. Then, or when nothing is found, the core asks for the missing hours of every stop it already asked for (one parallel call per graph) and searches again. A connection of any length is thus found with its real best arrival.

- **Arrive by:** with `arrive_by` the two directions change places. The rounds that ask the graphs run back from the destination at the requested arrival (with `alighting` in the calls, for the patterns that can be left at a stop) and give the latest departure per number of transfers; a forward search from each gives its earliest arrival. All rules below hold with time reversed.

### 6. Later departures, itinerary selection and geometries

- **Later departures:** to fill slots up to `max_itineraries` (`3..=5`, default `3`), the core repeats the pair of searches from 2 minutes after the latest departure of the fastest option (what leaves closer to it is hardly another choice, often the same vehicle in two feeds). Patterns stay in the `PatternStore`, so only stops that no search reached before are asked for. The first search goes on **20 minutes** past its best arrival (`NEXT_STOPS_S`), so most of these stops are part of its own calls. No option of a later pair can be worse than an earlier one in every respect, nor the other way round.
- **Selection:** next to an itinerary with no more changes, every other one saves time: the later departure and the earlier arrival add up to at least **2 minutes per extra change** (`MIN_GAIN_PER_CHANGE_S`), or it is left out. Solutions that walk at least as far as the direct walk are left out too. An option with fewer changes than the fastest one arrives at most **30 minutes later per change** it spares (`MAX_DELAY_PER_CHANGE_S`). The direct walk is included if it is $\le 2\text{ km}$ or arrives no later than the first transit option; over `5 km` it is not an option.
- **Search window and next departure:** itineraries leave within `search_window_s` (default `3 h`, per request `30 min .. 12 h`) of the requested time, and arrive whenever they do. When nothing leaves in it and there is no direct walk either, the answer is the next departure, up to `24 h` later.
- **Options of a request:** `max_transfers` limits the rounds, `avoid_modes` keeps the patterns of these modes out of the `PatternStore`, and `walk_speed_mps` changes how long access, egress and transfer walks take (their limits are distances). With `leg_alternatives` every ride also lists other departures between its two stops that keep the connections, and the next one after it, from the patterns already held. With `on_board` the search starts on a vehicle under way, which is a ride like the others: staying on, getting off and changing compete. With `walk_steps` every walk lists its instructions, made from the edges of its path (rules in [`core/README.md`](core/README.md), "Steps of a walk").
- **After the choice:** `RefreshItinerary` takes the rides of a journey and says how they stand now, whether each change still works and what else could be taken, with one call per ride and no search ([`core/README.md`](core/README.md), "Following a journey").
- **Shared vehicles:** with `sharing_modes` the stops that a shared vehicle brings within 15 minutes join those in walking distance, and the search from the requested time runs once more with them over the same `PatternStore`, and again, four times at most, when a vehicle would be taken much earlier or later than guessed or nothing is found: what is there now counts for 30 minutes. A journey with a vehicle is offered on top of the others when it saves at least **5 minutes** next to all of them. The fastest trip from door to door on each kind of vehicle needs no timetable (rules in [`core/README.md`](core/README.md), "Journeys on shared vehicles").
- **Graph-side geometry clipping (`graph/src/geometry.rs`):** for each selected leg, slices the GTFS `Shape` using `shape_dist_traveled` when available on both the trip and the shape and when it leads within `500 m` of every stop of the trip (some feeds use different units in the two files); otherwise projects stops in order along the polyline, picking the first pass within `50 m` of the closest point (handling loops and out-and-back routes properly). Beyond `500 m` of deviation, or when no shape is present, it falls back to a straight-line polyline between stops (`from_shape: false`).

---

## Time model

All times exchanged between the core and graphs are `ServiceTime` (`i32`) integers in seconds on the **GTFS service-day clock** for a reference date `D` (zero is *"local noon on `D` minus 12 hours"*, keeping times consistent even across DST transitions).

- **Graph-side folding of `D-1`, `D` and `D+1`:** for a request on date `D`, the graph also returns overnight trips from the previous day (shifted by `-86 400 s`, so times may be negative) and trips from the next day (shifted by `+86 400 s`, so times may be `>= 86 400 s`) in the same response, tagged with their `service_date`. That way the core needs no special midnight-crossing logic.
- **Core-side `ServiceClock`:** the plan's timezone is taken from the first graph. Any graphs in other timezones get a per-date offset subtracted from outbound windows and added to inbound times. The external `tm-core` API always exposes **RFC 3339 timestamps with the offset at the stop** (`zones.rs`): that of its `stop_timezone`, else of the feed, else, for a feed in UTC, of the first graph.

---

## Repository layout

| Path | Contents |
| --- | --- |
| [`contract/`](contract/) | `tm-contract` crate: wire types for the graph, core and admin APIs, the content negotiation of the graph API, plus tests verifying the JSON examples in `docs/contracts.md`. |
| [`proto/`](proto/) | `.proto` files of the public gRPC API (`transitmesh.v1`) and the `tm-proto` crate generated from them. |
| [`core/`](core/) | `tm-core` crate: OSM street network, stop linking, transfers, graph selection, RAPTOR, `Registry` + hot reloading, HTTP and gRPC APIs (`:8080`), and the `tm-mock-graph` test binary. |
| [`graph/`](graph/) | `tm-graph` crate: GTFS and NeTEx loading, FIFO pattern construction, calendar, `/v1/*` queries, geometry clipping and self-registration (`:8081`). |
| [`web/`](web/) | Vite + React + TypeScript + MapLibre GL frontend (`:5173`), with an offline mock mode (`VITE_TM_MOCK=true`). |
| [`docs/`](docs/) | API contract specification, architectural design, hot-reloading details, interregional planning and data licences. |
| [`scripts/`](scripts/) | Helper scripts for data preparation, GTFS/OSM clipping, Compose file generation and local startup. |
| [`bench/`](bench/) | Benchmark suite (latency, throughput, RAM, startup times and itinerary output). |
| [`Dockerfile.rust`](Dockerfile.rust), [`Dockerfile.web`](Dockerfile.web) | Container images for the Rust binaries (`BIN=tm-graph` / `BIN=tm-core`) and the web app. |

---

## Running and testing

### Prerequisites

- **Rust 1.83+** (MSRV set in the workspace `Cargo.toml`)
- **Node.js 22+** (for the `web/` frontend)
- Optional for building local extracts: `osmium-tool`, `python3`, `curl`, `unzip`

### Building

```bash
cargo build --release --workspace
```

### Mode 1: static multi-graph configuration

Start one `tm-graph` process per GTFS or NeTEx dataset and point `tm-core` at them via `TM_GRAPHS` (use `id?=url` for optional graphs) or `TM_GRAPHS_FILE`:

```bash
target/release/tm-graph --port 8081 --feed path/to/feed-a.zip --feed-id feed-a &
target/release/tm-graph --port 8082 --feed path/to/feed-b.zip --feed-id feed-b &

TM_OSM_PATH=path/to/walk.osm.pbf \
TM_GRAPHS="feed-a=http://127.0.0.1:8081,feed-b=http://127.0.0.1:8082" \
  target/release/tm-core
```

### Mode 2: hot reloading (dynamic self-registration)

Set `TM_REGISTER_TOKEN` on the core (even with an empty static list `TM_GRAPHS=`), then start, update or stop graphs at any time:

```bash
# 1. Start the core with registration enabled
TM_REGISTER_TOKEN=dev-secret \
TM_OSM_PATH=path/to/walk.osm.pbf \
TM_GRAPHS="" \
  target/release/tm-core &

# 2. Start one or more graphs: they register automatically as soon as they are ready
TM_REGISTER_TOKEN=dev-secret \
  target/release/tm-graph --port 8081 --feed path/to/feed-a.zip --feed-id feed-a \
    --register-url http://127.0.0.1:8080 &

TM_REGISTER_TOKEN=dev-secret \
  target/release/tm-graph --port 8082 --feed path/to/feed-b.zip --feed-id feed-b \
    --register-url http://127.0.0.1:8080 &

# 3. Inspect registry state and the active generation version
curl -s -H "Authorization: Bearer dev-secret" http://127.0.0.1:8080/admin/graphs
```

In containerised environments, pass `--advertise-url` (or `TM_ADVERTISE_URL`) with the address reachable from the core (for example, `http://graph-a:8081`).

### Example `POST /plan` request

```bash
curl -s http://127.0.0.1:8080/plan \
  -H 'content-type: application/json' \
  -d '{
    "from": { "lat": 45.4825, "lon": 12.2318 },
    "to": { "lat": 45.4381, "lon": 12.3197 },
    "departure": "2026-12-01T08:00:00+01:00",
    "max_itineraries": 5,
    "search_window_s": 10800,
    "max_access_m": 1000
  }'
```

### Example gRPC request

`tm-core` serves the same planner over gRPC and gRPC-web on the same port ([`docs/contracts.md`](docs/contracts.md), section 3.6). Open <http://127.0.0.1:8080/> for the documentation of every method, with a form that calls it. Reflection is on, so [`grpcurl`](https://github.com/fullstorydev/grpcurl) needs no `.proto` file:

```bash
grpcurl -plaintext 127.0.0.1:8080 describe transitmesh.v1.PlannerService

grpcurl -plaintext -d '{
    "from": { "lat": 45.4825, "lon": 12.2318 },
    "to": { "lat": 45.4381, "lon": 12.3197 },
    "departure": "2026-12-01T08:00:00+01:00"
  }' 127.0.0.1:8080 transitmesh.v1.PlannerService/Plan
```

### Web frontend

```bash
cd web && npm install && npm run dev
# Offline mock mode without Rust services:
cd web && VITE_TM_MOCK=true npm run dev
# With addresses from a Pelias geocoder:
cd web && TM_GEOCODER_URL=http://127.0.0.1:4000 npm run dev
# After a change in proto/: regenerate the TypeScript client (web/src/api/gen/, committed):
cd web && npm run generate
```

### Main environment variables

| Service | Variable | Default | Description |
| --- | --- | --- | --- |
| `tm-core` | `TM_CORE_ADDR` | `0.0.0.0:8080` | Listen address of the HTTP and gRPC APIs |
| `tm-core` | `TM_OSM_PATH` | `data/osm/...` | `.osm.pbf` file for the street network |
| `tm-core` | `TM_BOUNDARIES_PATH` | disabled | `.osm.pbf` file with the Italian municipalities, for the town of every place, e.g. `data/osm/boundaries.osm.pbf` |
| `tm-core` | `TM_GRAPHS` / `TM_GRAPHS_FILE` / `TM_GRAPH_URL` | `http://127.0.0.1:8081` | Static graph list (`id=url`, optional `id?=url`) |
| `tm-core` | `TM_REGISTER_TOKEN` | disabled | Enables `/admin/graphs` (Bearer token) and allows an empty static list |
| `tm-core` | `TM_MAX_TRANSFERS` | `10` (`0..=10`) | Maximum number of transfers (RAPTOR rounds = value + 1) |
| `tm-core` | `TM_CROSS_TRANSFER_M` | `1000` (`0..=2000`) | Maximum walk transfer distance between different graphs (m) |
| `tm-core` | `TM_OPTIONAL_GRAPH_WAIT_S` | `30` (`0..=3600`) | Maximum startup wait for optional static graphs (s) |
| `tm-core` | `TM_SHARING_FILE` | disabled | Catalog of the GBFS systems to read (shared bicycles, scooters, mopeds and cars), e.g. `feeds/sharing.json` |
| `tm-graph` | `TM_GRAPH_ADDR` / `--addr` / `--port` | `0.0.0.0:8081` | Listen address/port |
| `tm-graph` | `TM_FEED_PATH` / `--feed` | `data/gtfs/actv_aut.zip` | Path to the GTFS zip or directory, or to the NeTEx file or directory. `TM_GTFS_PATH` and `--gtfs` mean the same |
| `tm-graph` | `TM_FEED_ID` / `--feed-id` | — | Unique graph identifier |
| `tm-graph` | `TM_FEED_NAME`, `TM_FEED_LICENCE_*`, `TM_FEED_ATTRIBUTION` | — | Metadata and attribution exposed on `/v1/feed` |
| `tm-graph` | `TM_REALTIME` / `--realtime` | none | Real-time sources, `KIND=URL` with `KIND` `gtfs-rt`, `siri-et`, `siri-vm` or `siri-sx`, comma-separated or repeated |
| `tm-graph` | `TM_REALTIME_INTERVAL_S` / `--realtime-interval-s` | `30` (`1..=300`) | Seconds between two requests to the real-time sources |
| `tm-graph` | `TM_REGISTER_URL` / `--register-url` | disabled | One or more comma-separated core URLs for self-registration |
| `tm-graph` | `TM_ADVERTISE_URL` / `--advertise-url` | from `--addr` | URL sent to the core for calling back into the graph |
| `tm-graph` | `TM_REGISTER_INTERVAL_S` / `--register-interval-s` | `30` (`1..=3600`) | Heartbeat interval to the core (s) |
| `tm-graph` | `TM_REGISTER_TOKEN` | — | Shared Bearer token with the core (env only) |
| `web` | `TM_GEOCODER_URL` | disabled | Pelias geocoder that the dev server passes `/geocoder/` on to. The other variables are in [`web/README.md`](web/README.md) |

### Tests

```bash
cargo test --workspace            # Rust unit and integration tests (fixtures and mock graph)
cd web && npm test                # vitest
cd web && npm run lint            # oxlint
cd web && npm run build           # tsc -b && vite build
```

> MSRV note: `Cargo.lock` is kept compatible with Rust 1.83 (run `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo +stable update` when updating dependencies).

---

## Current limitations

- **Fixed street network at runtime:** the OSM extract is loaded once when the core starts. A hot-registered graph whose stops fall outside the extract is accepted into the registry, but ends up with `0` linked stops.
- **Public transit, walking and shared vehicles only:** no bicycle or car of one's own, fares or accessibility.
- **Real time per feed:** only feeds whose publisher has open GTFS Realtime data get predictions: ACTV, and Rome in the whole-Italy stack.
- **Simplified transfer model:** every change takes `60 s` on top of the walk, whatever the station. `transfers.txt` and `levels.txt` are currently ignored.
- **Corridor heuristic:** a `bridge` graph that is only useful via a detour longer than $1.5 \cdot d(O,D) + 2\text{ km}$ is not queried.
- **No persistent pattern cache:** across separate requests, the core only caches `/v1/calendar` per `(graph, date)`.

---

## Technical documentation

- [`docs/contracts.md`](docs/contracts.md) — Normative API specification (`tm-graph`, `tm-core`, `/admin/graphs`) with JSON examples validated by tests.
- [`proto/transitmesh/v1/`](proto/transitmesh/v1/): messages and services of the public gRPC API.
- [`docs/decisions.md`](docs/decisions.md): the choices behind the current design, with the options that were left out.
- [`docs/graph-registration.md`](docs/graph-registration.md) — Detailed design of self-registration, the rebuild worker and generation hot swaps.
- [`docs/interregional.md`](docs/interregional.md) — Multi-graph planning, elliptical corridor selection and fault handling.
- [`docs/transitmesh-design.md`](docs/transitmesh-design.md) — Design vision for the prototype.
- [`core/README.md`](core/README.md), [`graph/README.md`](graph/README.md), [`web/README.md`](web/README.md) — Component-level details.
- [`docs/data-licences.md`](docs/data-licences.md) — Licences and attribution requirements for external and map data.

---

## Licence

The source code in this repository is released under the **[GNU General Public License v3.0 (GPL-3.0)](https://www.gnu.org/licenses/gpl-3.0.html)** (full text in [`LICENSE`](LICENSE)). Copyright 2026 Cristian Scapin.

This licence covers **source code only**. OpenStreetMap map data is subject to [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/) (`© OpenStreetMap contributors`), while the open licences and attributions for downloaded GTFS datasets are documented separately in [`docs/data-licences.md`](docs/data-licences.md).
