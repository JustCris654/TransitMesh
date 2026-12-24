# AGENTS.md

This file provides guidance to coding agents when working with code in this repository.

## Project

TransitMesh is a prototype interregional journey planner: a Rust workspace (`contract/`, `proto/`, `core/`, `graph/`, MSRV 1.83) plus a Vite + React + MapLibre frontend (`web/`, Node 22+). The only workflow in the repo builds the site (`.github/workflows/site.yml`); the checks below are run by hand.

`docs/` is the documentation and the source of the site: the pages at its top are the guide for whoever runs TransitMesh over their own data, `docs/internals/` says how it works (`index.md` is the architecture, `search.md` explains the search, `hot-reload.md` the planner generations). The Italian catalogs and Compose files are an example with many networks and what the project is tested with: `feeds/README.md` describes them, the guide does not depend on them. `docs/contracts.md` is the normative API specification. `core/README.md`, `graph/README.md` and `web/README.md` hold component details and measured numbers. Each fact lives in one of these places; the others link to it.

## Commands

### Rust

```bash
cargo build --release --workspace
cargo test --workspace                                  # a few seconds; fixtures and mock graph only, no data/ needed
cargo test -p tm-core --test plan_transit               # one integration test file
cargo test -p tm-core --test plan_transit <test_name>   # one test
cargo test -p tm-core raptor::                          # unit tests of one module
```

Tests on real data are `#[ignore]` and need `data/` (see "Running the stack" below):

```bash
cargo test --release -p tm-core --test interregional_real -- --ignored --nocapture --test-threads 1
cargo test --release -p tm-core --test real_extract -- --ignored --nocapture
cargo test --release -p tm-graph --test regional_smoke -- --ignored --nocapture
```

`graph/tests/actv_smoke.rs` is not ignored: it runs when `data/gtfs/actv_aut.zip` exists (about 20 s in a debug build) and is skipped otherwise.

Dependency updates must keep `Cargo.lock` compatible with Rust 1.83:
`CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo +stable update`.

### Web (`cd web`)

```bash
npm ci
npm run dev                             # :5173, proxies the gRPC-web calls to TM_CORE_URL (default http://127.0.0.1:8080)
VITE_TM_MOCK=true npm run dev           # offline, answers from src/api/mock/, no Rust services
TM_GEOCODER_URL=http://127.0.0.1:4000 npm run dev   # also addresses, from a Pelias geocoder
npm test                                # vitest run
npx vitest run src/lib/legs.test.ts     # one test file
npm run lint                            # oxlint
npm run build                           # tsc -b && vite build (this is the type check)
npm run generate                        # src/api/gen/ from ../proto (committed: run it after a .proto change)
```

### Scripts

```bash
python3 -m unittest discover -s scripts/tests                     # catalog rules, compose generation, GTFS clipping
python3 -m unittest discover -s scripts/tests -p test_feeds.py    # one file
python3 scripts/feeds.py compose                                  # regenerate docker-compose.yml
python3 scripts/feeds.py --catalog feeds/italy.json compose       # regenerate docker-compose.italy.yml
```

### Site (`cd site`)

```bash
npm ci
npm run build                           # ../docs to dist/, for any base path
npm run check                           # every link and anchor of docs, READMEs and site
npm run preview                         # http://127.0.0.1:4180/TransitMesh/
```

### Running the stack

Without any downloaded data (mock graph plus the test street grid):

```bash
cargo run -p tm-core --bin tm-mock-graph                                  # fake graph on 127.0.0.1:8081
TM_OSM_PATH=core/tests/fixtures/grid.osm.pbf cargo run -p tm-core         # core on :8080
```

With real data:

```bash
scripts/fetch-data.sh        # once; needs curl, unzip, python3, osmium-tool; writes the gitignored data/
scripts/dev.sh               # release build, one tm-graph per catalog feed, the core, the web dev server
FEEDS=actv-aut,trenitalia-veneto scripts/dev.sh
TM_SINGLE=1 scripts/dev.sh   # ACTV only, one graph
docker compose up --build    # same stack in containers (feeds/catalog.json)
```

The whole-Italy stack uses `CATALOG=feeds/italy.json scripts/fetch-data.sh` and `docker compose -f docker-compose.italy.yml up --build` (44 feeds, data in `data/italy/`). `scripts/feeds.py renew` (nightly, `docs/deploy.md`) replaces the timetables that have a new edition. Benchmarks: `bench/README.md`.

## Architecture

Three kinds of process, with a strict split of responsibilities:

- **`tm-core`** (`core/`, Axum, `:8080`) owns the OSM street network and runs the search. It links the stops of every graph into one index space, precomputes walk transfers inside and between graphs, selects the graphs relevant to a request, and runs one RAPTOR search over all of them. It never reads GTFS or NeTEx. `tm-graph` appears in its `dev-dependencies` only for tests that run real graph services in process (`tests/grpc_mobility.rs`, `tests/grpc_realtime.rs` and the ignored real-data tests) and the `ingest` example.
- **`tm-graph`** (`graph/`, Axum, `:8081..`) is one process per GTFS or NeTEx feed. It loads the feed into memory (`gtfs.rs` and `netex.rs` fill the same `Tables` of `feed.rs`), builds FIFO (non-overtaking) patterns and answers read-only `/v1/*` queries. The loaded `Feed` never changes; with `--realtime` the graph polls GTFS Realtime and SIRI sources and lays them over it (see "Real time"). It holds no street data, computes no transfers and runs no search.
- **`tm-contract`** (`contract/`) holds the wire types of both HTTP APIs and of `/admin/graphs`, and the JSON/rkyv negotiation of the graph API (`http.rs`, `wire.rs`).
- **`tm-proto`** (`proto/`) holds the `.proto` files of the public gRPC API and the code generated from them.
- **`web/`** talks to `tm-core` with gRPC-web (`PlannerService`, and what it needs of `MobilityService`, `RealtimeService` and `SharingService`). Of these only `GetInfo`, `Plan` and `ListStopsInBbox` are required: without the others the app leaves out what they show. `web/src/api/client.ts` is the only module that knows the wire format; the rest of the app uses the types of `web/src/api/contract.ts`. Addresses come from an optional Pelias geocoder, called by `web/src/api/geocoder.ts` alone: no geocoding goes into the core, and the search of stops must work without it.

### `/plan` flow (`core/src/planner.rs`, `raptor.rs`, `plan.rs`)

1. Snap origin and destination to the street graph, find access and egress stops with a bounded Dijkstra, compute the direct walk with A* (`walk.rs`, `street.rs`). An end can be a place (`from_place`, `to_place`): all its stops (`stop_search.rs`) are access or egress stops without a walk.
2. Select graphs (`graphs.rs`): endpoint graphs near either end, plus bridge graphs reached by BFS over graph adjacency that have stops inside the origin-destination corridor.
3. Check `GET /v1/calendar` per graph (cached per date in the core).
4. RAPTOR rounds. Each round sends one `POST /v1/patterns-by-stops` per graph, in parallel, only for newly marked stops and excluding patterns already held. The patterns live in a per-request `PatternStore`.
5. A search back from each arrival gives its latest departure, without graph calls. Later departures repeat the pair of searches and ask the graphs only for new stops. When the hours of timetable held are too few, one call per graph adds the missing ones and the search repeats. `arrive_by` runs the same in a mirror.
6. One `POST /v1/trip-segments` per graph for the geometry, the real-time state and the alerts of the rides that were kept.

With `on_board` the search starts on a vehicle under way: its run leaves its pattern for one of its own, which begins at a stop index that no real stop has (`RunOnBoard` in `raptor.rs`). `RefreshItinerary` (`core/src/grpc/refresh.rs`, gRPC only) says how the rides of a chosen journey stand now, without a search. The core keeps no state for it.

The log must not say where somebody or their vehicle is or goes: no trip, stop, parking place or position of a request, also not in the path or the text of a failed graph call (`GraphError::for_log`).

A graph that fails or times out (5 s) is dropped from that search with a `warnings` entry; the core answers 502 only when no graph is left.

### Planner generations and hot reload (`core/src/registry.rs`, `admin.rs`, `lib.rs`)

- `AppState` holds `RwLock<Option<Arc<Planner>>>`. A `Planner` is an immutable generation: linked stops, transfers, graph adjacency, graph clients.
- The rebuild worker (`registry::run_worker`) is the only task that builds planners. It coalesces registry changes for 500 ms, fetches snapshots only for changed graphs, runs `Planner::build` on a blocking thread and swaps the `Arc`.
- Handlers clone the `Arc<Planner>` once per request and use only that clone. `StopIdx` and `GraphIdx` values are valid only inside one generation, so never carry them across requests or generations.
- The `Arc<StreetGraph>` is loaded once at startup and shared by every generation.
- Graph order (static graphs in configuration order, then registered graphs in first-registration order) defines `GraphIdx`, the order of `/info` `feeds`, and the plan timezone (the first graph's).
- `/admin/graphs` exists only when `TM_REGISTER_TOKEN` is set; without it the routes answer 404 like any unknown path. A `tm-graph` started with `--register-url` registers itself, repeats the request as a heartbeat and sends `DELETE` on SIGINT or SIGTERM (`graph/src/register.rs`). For the static graphs `registry::watch_static_graphs` does the same every 10 s. The registry lives only in memory.

### Shared vehicles (`core/src/sharing/`)

With `TM_SHARING_FILE` the core polls public GBFS systems, one task per system, and keeps their state in `Arc<sharing::Snapshot>`, apart from the planner generations. A request clones that `Arc` once, as it does with the planner. For `/plan` the vehicles are also linked to the streets, in `Arc<Fleets>` (`core/src/fleets.rs`), by one task that follows the snapshots. `core/README.md` describes the interface and the rules.

### The traveller's own vehicle (`core/src/own.rs`, `parking.rs`, `bicycles.rs`)

`own_vehicle` in a request asks for a bicycle, kick scooter or car of the traveller: the whole way on it, left at a parking place near a stop, or a bicycle on board. The last two are searches of their own, at the same time as the usual one and each with its own `PatternStore`, so the itineraries without the vehicle stay those of a request without the field. Keep it so: a filtered answer of a graph has the `pattern_id`s of an unfiltered one with fewer trips.

- The parking places come from `TM_PARKING_PATH`, read once. Each planner generation links them to its stops (`planner.parkings`) and finds the ways by bicycle between the stops where one goes on board (`planner.bicycles`).
- A ride takes a bicycle only when the feed says so (GTFS `bikes_allowed` 1, the facilities of NeTEx). There is no third state: silence is a no, and a client shows only the yes. The graph has no rules of its own.
- A `StopWalk` or a walk leg of a journey with 0 metres but more than 0 seconds is a way on the vehicle.

### Time model

Times between core and graphs are `ServiceTime` (`i32` seconds) on the GTFS service-day clock of a reference date `D`. The graph folds the trips of `D-1` and `D+1` into the same response (shifted by -86 400 s and +86 400 s), so times can be negative or above 86 400 and the core has no midnight logic. This is also why `split_overtaking` (`graph/src/feed.rs`) checks the FIFO property under the same shifts. The public core API uses RFC 3339 timestamps with the offset at the stop (`core/src/zones.rs`): two times of one answer can have different offsets.

### Real time (`graph/src/realtime/`)

- Every source format becomes a `Snapshot` (`mod.rs`, format-independent). `Overlay::build` lays the snapshots of all sources over the `Feed`, off the request path, once per change; `AppState::set_realtime` swaps it as an `Arc`.
- A changed run (a trip on one service date) is hidden from its timetable pattern on that date and listed in a pattern of the overlay. Never put it back in a pattern of the `Feed`: it may overtake there, and the search relies on FIFO patterns.
- A handler reads the overlay once. The calls of one search must see the same one: the graph keeps the last two, and `realtime_version` in requests and answers names it.

### Data pipeline (`feeds/`, `scripts/`)

`feeds/catalog.json` (north-east Italy, 10 feeds) and `feeds/italy.json` (44 feeds) are the single source for feed ids, ports, files, licence texts, real-time sources and clip settings. `feeds/sharing.json` lists the GBFS systems of the core, for every stack. `feeds/venice-no-bicycles.geojson` is the area closed to bicycles of both catalogs (`no_bicycles_file`): what holds for one place only goes into such a data file, or into OpenStreetMap, never into the code. `scripts/feeds.py` reads the feed catalogs for downloads and clipping (`scripts/fetch-data.sh`), for the feed list of `scripts/dev.sh`, and to generate both compose files. A feed with `"format": "netex"` is used as published, without clipping.

`scripts/feeds.py` prepares a feed before the graph reads it: it clips it, and writes the `bicycles` rules of the catalog into `bikes_allowed` of `trips.txt`. The published file stays beside it (`x_published.zip`, or the `source_file` of a clipped feed). `scripts/fetch-data.sh` also cuts `data/osm/boundaries.osm.pbf` and `data/osm/parking.osm.pbf` out of the extract of OpenStreetMap.

## Changes that span several files

- **API contract.** `docs/contracts.md` is normative. Every JSON block that follows an `<!-- example: NAME -->` comment must round-trip through its Rust type (`contract/tests/doc_examples.rs`); a new example name must be added to that test or it panics. A contract change therefore touches the Rust types, the document and the core's fake graph (`core/src/mock_graph.rs`, used by the integration tests and by `tm-mock-graph`).
- **rkyv schema.** A change to a graph API type or to its JSON example changes `RKYV_SCHEMA` (`contract/src/wire.rs`): `doc_examples.rs` fails and prints the new value. A new enum variant does not trigger it: change the value by hand.
- **API section of the site.** The comments in `proto/` are the text of the API pages: write them for whoever writes a client. A new method goes into a group in `site/api/pages.mjs`, or the build stops. The examples in `site/api/examples/` are checked against the messages; `npm run record -- 127.0.0.1:8080` in `site/` asks a running core for them again (with `grpcurl`, over the data of the guide).
- **gRPC contract and web.** After a change in `proto/`, run `npm run generate` in `web/` and commit `web/src/api/gen/` (`Dockerfile.web` copies only `web/`, so a build cannot generate it). A new or changed field that the app uses also touches the conversions in `web/src/api/client.ts`, the types in `web/src/api/contract.ts` and the web mock (`web/src/api/mock/`).
- **Compose files.** `docker-compose.yml` and `docker-compose.italy.yml` are generated. Do not edit them by hand; edit the catalog or `scripts/feeds.py` and regenerate. `scripts/tests/test_compose.py` fails when a committed file is stale.
- **Feed catalogs.** Every feed must have `"usage": "open"`, and `request_headers` are rejected: this repository ships only feeds with an open licence. The same holds for the sources in `realtime`: public, no credentials, under the licence of the feed. Adding or removing a feed also changes `EXPECTED_COUNTS` in `scripts/tests/test_feeds.py` and the generated compose file. Licences and credits live only in the catalogs: the graphs take them from there and pass them on. The same rules hold for the systems of `feeds/sharing.json`: its count is in the same test.
- **Bicycle rules.** A rule in `bicycles` of a feed needs `source_url`, a page of the operator that clearly says yes or no for a bicycle that is not folded. A ticket or a reservation is a yes; "only on vehicles with the sign", "if the driver agrees" or "only at some hours" is no rule. Trenitalia's regional trains and Trenord have none on purpose.
- **Documentation.** A new page in `docs/` also goes into the list in `site/build.mjs`, or the build stops. Code comments and READMEs name documents and sections of `docs/contracts.md`: after a move run `npm run check` in `site/` and search for the old name. A document describes the present state, without history. A picture is an SVG in `docs/images` with the `<style>` block of the others, which the site replaces with its own colours. The answers in `docs/index.md`, `docs/examples.md` and `docs/more-data.md` came from a running core: run a changed command and paste what it says.
- **Web language.** UI strings and error texts shown to the user are in Italian (`web/src/api/errors.ts`, components). Code, comments and docs are in English.
