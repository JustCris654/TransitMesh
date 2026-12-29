# AGENTS.md

## Writing

Use natural, precise technical English in documentation, code comments, commit messages, pull requests and prompts or briefs for other agents.
Use standard domain terms and direct sentences. Name the actor and state the condition.
Avoid literal translations and circumlocutions. Write "transfer" for "change of vehicles", "snapshot" for "picture" and "the graph returns" for "the graph gives back".
Keep the UI strings of the web app and the errors it shows in Italian. API error messages are in English.

## Project

TransitMesh is a prototype interregional journey planner. The Rust workspace (`contract/`, `proto/`, `core/`, `graph/`) has an MSRV of 1.83. The Vite, React and MapLibre frontend (`web/`) uses Node 22.12 or later.

On pull requests and pushes to `main`, [CI](.github/workflows/ci.yml) tests the Rust workspace on the MSRV, runs Clippy on stable, checks the web app and its generated client, and tests the feed scripts and Compose files. The [site workflow](.github/workflows/site.yml) builds the documentation and checks links. Run benchmarks and tests that need real data locally.

`docs/` is the source for the site. Keep each fact in one place and link to it from other documents.

- The top-level guide explains how to run TransitMesh with your own data. `docs/contracts.md` is the normative API specification.
- `docs/internals/` covers the architecture (`index.md`), journey search (`search.md`) and planner generations (`hot-reload.md`).
- `feeds/README.md` describes the Italian catalogues and Compose files. These provide a multi-network example and test data. The guide works independently of them.
- `core/README.md`, `graph/README.md` and `web/README.md` cover component details and measurements.

## Commands

### Rust

```bash
cargo build --release --workspace
cargo test --workspace                                  # a few seconds; fixtures and mock graph only, no data/ needed
cargo test -p tm-core --test plan_transit               # one integration test file
cargo test -p tm-core --test plan_transit <test_name>   # one test
cargo test -p tm-core registry::                        # unit tests of one module
```

The following tests use real data and carry the `#[ignore]` attribute. Populate `data/` first (see "Running the stack" below).

```bash
cargo test --release -p tm-core --test interregional_real -- --ignored --nocapture --test-threads 1
cargo test --release -p tm-core --test real_extract -- --ignored --nocapture
cargo test --release -p tm-graph --test regional_smoke -- --ignored --nocapture
```

`graph/tests/actv_smoke.rs` runs automatically when the ACTV feed is available. It checks `data/gtfs/actv_aut.zip` by default and skips the test if the file is absent. The estimates published on 17 December 2026 were a few seconds for the fixture tests and about 20 s for the ACTV test in a debug build. The hardware and build revision were not recorded.

Keep `Cargo.lock` compatible with Rust 1.83. Update dependencies with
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

To run the mock graph and the test street grid without downloading data, start each process in a separate terminal.

```bash
cargo run -p tm-core --bin tm-mock-graph                                  # fake graph on 127.0.0.1:8081
TM_OSM_PATH=core/tests/fixtures/grid.osm.pbf cargo run -p tm-core         # core on :8080
```

For real data, download the files once, then choose a native or containerised stack.

```bash
scripts/fetch-data.sh        # once; needs curl, unzip, python3, osmium-tool; writes the gitignored data/
scripts/dev.sh               # release build, one tm-graph per catalog feed, the core, the web dev server
FEEDS=actv-aut,trenitalia-veneto scripts/dev.sh
docker compose up --build    # same stack in containers (feeds/catalog.json)
```

For nationwide coverage in Italy, run `CATALOG=feeds/italy.json scripts/fetch-data.sh` and `docker compose -f docker-compose.italy.yml up --build` (44 feeds in `data/italy/`). `scripts/feeds.py renew`, meant for a nightly job on a server, installs new timetable editions (see `docs/deploy.md`). See `bench/README.md` for benchmarks.

## Architecture

Keep the responsibilities of the core, graphs and web app separate.

- **`tm-core`** (`core/`, Axum, `:8080`) owns the OpenStreetMap (OSM) street network and runs the search. The core assigns each stop a unique index across all graphs, precomputes walking transfers within and between graphs, selects the graphs relevant to each request and runs RAPTOR across them. The core never reads GTFS or NeTEx. Keep `tm-graph` in `dev-dependencies` only. Tests that run graph services in process (`tests/grpc_mobility.rs`, `tests/grpc_realtime.rs` and the ignored tests with real data) and the `ingest` example use it.
- **`tm-graph`** (`graph/`, Axum, `:8081..`) serves one timetable dataset (feed) per process. The GTFS and NeTEx importers (`gtfs.rs` and `netex.rs`) populate the same in-memory `Tables` in `feed.rs`. At import time, the graph builds FIFO patterns and groups trips within each pattern whose times match after accounting for whole-day offsets. Trips in a pattern follow the same stop sequence without overtaking. The graph serves read-only `/v1/*` queries. The loaded `Feed` is immutable. With `--realtime`, the graph polls GTFS Realtime and SIRI sources and builds an overlay (see "Real-time data"). Graphs store no street data, compute no transfers and run no searches.
- **`tm-contract`** (`contract/`) defines the wire types for both HTTP APIs and `/admin/graphs`. It handles JSON/rkyv content negotiation for the graph API (`http.rs`, `wire.rs`).
- **`tm-proto`** (`proto/`) contains the public gRPC API definitions (`.proto` files) and the code generated from them.
- **`web/`** calls `tm-core` over gRPC-web (`PlannerService` and selected methods of `MobilityService`, `RealtimeService` and `SharingService`). Only `GetInfo`, `Plan` and `ListStopsInBbox` are required. The app hides features that depend on unavailable methods. Confine wire format handling to `web/src/api/client.ts`. Use the types in `web/src/api/contract.ts` elsewhere. Only `web/src/api/geocoder.ts` calls the optional Pelias geocoder for addresses. Keep geocoding out of the core. Stop search must work without a geocoder.

### `/plan` request flow (`core/src/planner.rs`, `raptor.rs`, `plan.rs`)

1. The core snaps the origin and destination to the street graph, finds access and egress stops with a bounded Dijkstra search and computes the direct walking route with A* (`walk.rs`, `street.rs`). A place groups stops that represent the same station or stop (`stop_search.rs`). If the request specifies a place (`from_place` or `to_place`), all its stops qualify for access or egress without a walk.
2. The core selects endpoint graphs that serve access or egress stops. A breadth-first search of the graph adjacency list finds connected bridge graphs with at least two linked stops in the origin-destination corridor (`graphs.rs`).
3. The core checks `GET /v1/calendar` for each graph and caches the result by date.
4. In each RAPTOR round the core sends at most one `POST /v1/patterns-by-stops` request per graph, in parallel. It requests patterns for newly marked stops and excludes patterns already in the search's `PatternStore`.
5. A backward search finds the latest departure for each arrival without further graph calls. Searches for later departures reuse the patterns and, where possible, the time bounds from the first search. The core queries new stops as needed. If the schedule window is too short, the core fetches the additional interval in one request per relevant graph and repeats the search. `arrive_by` reverses the search directions.
6. The core batches `POST /v1/trip-segments` requests by graph to fetch geometry, real-time status and alerts for the selected transit legs.

With `on_board`, the traveller starts on a vehicle already in service. The core moves that trip instance (a trip on a particular service date) to a separate pattern that starts at a synthetic stop index (`RunOnBoard` in `raptor.rs`). The gRPC-only `RefreshItinerary` method (`core/src/grpc/refresh.rs`) updates the status of the rides (transit legs) in a selected itinerary. The core runs no new search and retains no itinerary state.

Never log the location or destination of travellers or of their vehicles. No log line may contain a trip, stop, parking place or position from a request, not even in the path or the error message of a failed graph call (`GraphError::for_log`).

If a graph fails or times out (5 s) during the search, the core excludes it and adds an entry to `warnings`. If only its segment request fails, the core adds the same warning but keeps the itineraries, with straight lines between stops and no real-time details for the legs of that graph. The core returns HTTP 502 only if all graphs queried for the plan fail, including on the segment request.

### Planner generations and hot reload (`core/src/registry.rs`, `admin.rs`, `lib.rs`)

- `AppState` holds `RwLock<Option<Arc<Planner>>>`. Each `Planner` represents an immutable generation of linked stops, transfers, graph adjacency and graph clients.
- Only the rebuild worker (`registry::run_worker`) builds planners. It batches registry changes for 500 ms, fetches snapshots only for changed graphs, runs `Planner::build` on a blocking thread and swaps the `Arc`.
- Handlers clone the `Arc<Planner>` once per request and use only that clone. Never reuse `StopIdx` or `GraphIdx` values across requests or generations. Each index is valid only in its own generation.
- All generations share the `Arc<StreetGraph>` loaded at startup.
- Static graphs appear in configuration order, followed by dynamic graphs in order of first registration. This order determines `GraphIdx` and the order of `feeds` in `/info`. The first graph supplies the planning time zone.
- The core exposes `/admin/graphs` only with a non-empty `TM_REGISTER_TOKEN`. Otherwise these routes return 404 like any unknown path. With `--register-url`, `tm-graph` registers with each core and repeats the request as a heartbeat. On SIGINT or SIGTERM, it sends `DELETE` only to cores that accepted its registration and have not since rejected it (`graph/src/register.rs`). The core checks static graphs every 10 s (`registry::watch_static_graphs`). The registry exists only in memory.

### Shared vehicles (`core/src/sharing/`)

With `TM_SHARING_FILE`, the core polls public GBFS systems in separate tasks, one per system. It stores their state in `Arc<sharing::Snapshot>` independently of planner generations. Each request clones that `Arc` once, just as it clones the planner. A single task monitors snapshots and links vehicles to the street network for `/plan`, storing the result in `Arc<Fleets>` (`core/src/fleets.rs`). See `core/README.md` for the interface and rules.

### The traveller's own vehicle (`core/src/own.rs`, `parking.rs`, `bicycles.rs`)

With `own_vehicle`, a traveller can cycle or ride a kick scooter directly to the destination, park a bicycle, kick scooter or car near a stop, or take a bicycle on board. Parking and bicycle carriage each run as a separate search alongside the standard search. Give each search its own `PatternStore`, because a filtered graph response has the same `pattern_id` values as an unfiltered one but fewer trips. The itineraries without the vehicle must stay those of a request without the field.

- The core loads parking facilities once from `TM_PARKING_PATH`. Each planner generation links them to stops (`planner.parkings`) and computes cycling routes between stops where travellers can board with a bicycle (`planner.bicycles`).
- Allow bicycles on board only with explicit permission in the feed (GTFS `bikes_allowed` set to 1 or the corresponding NeTEx facilities). Treat missing information as a refusal. Clients display only explicit permission. Graphs add no rules of their own.
- In the search, a `StopWalk` or walking leg with a distance of 0 metres and a duration greater than 0 seconds represents travel by vehicle.

### Time model

The core and graphs exchange `ServiceTime` values (`i32` seconds) on the GTFS service-day clock for reference date `D`. Graphs include trips from `D-1` and `D+1` in the same response, shifting their times by -86 400 s and +86 400 s respectively. Times can be negative or exceed 86 400 seconds, so the core needs no special handling for midnight. `split_overtaking` (`graph/src/feed.rs`) checks FIFO ordering under the same shifts. The core's public API returns RFC 3339 timestamps with the local UTC offset at each stop (`core/src/zones.rs`). Offsets can differ within a response.

### Real-time data (`graph/src/realtime/`)

- Each source parser produces a format-independent `Snapshot` (`mod.rs`). Whenever the snapshots change, `Overlay::build` combines them with the `Feed` outside the request path. `AppState::set_realtime` swaps in the new `Arc`.
- The graph hides a changed trip instance from its scheduled pattern on that date. Updated trips appear in separate overlay patterns. Never put them back into a pattern of the `Feed`. They could overtake other trips and violate the FIFO property the search relies on.
- Read the overlay once per request. Use `realtime_version` in requests and responses to keep calls within a search on the same version. The graph retains the two most recent versions and falls back to the current version if the requested version has expired.

### Data pipeline (`feeds/`, `scripts/`)

`feeds/catalog.json` (north-east Italy, 10 feeds) and `feeds/italy.json` (44 feeds) are the sole source of feed IDs, ports, files, licence text, real-time sources and clipping settings. Both stacks use the GBFS systems in `feeds/sharing.json`. Both catalogues specify `feeds/venice-no-bicycles.geojson` as the area where bicycles are prohibited (`no_bicycles_file`). Keep everything that holds for a single place in a data file like this one or in OpenStreetMap. Never put it into the code.

`scripts/feeds.py` reads the catalogues to download and clip feeds for `scripts/fetch-data.sh`, list feeds for `scripts/dev.sh` and generate both Compose files. It uses feeds with `"format": "netex"` as published, without clipping.

Before a graph loads a GTFS feed, `scripts/feeds.py` applies any clipping settings and writes the catalogue's `bicycles` rules to `bikes_allowed` in `trips.txt`. It retains the published file alongside the prepared copy (`x_published.zip` or the `source_file` of a clipped feed). `scripts/fetch-data.sh` also extracts `data/osm/boundaries.osm.pbf` and `data/osm/parking.osm.pbf` from OpenStreetMap.

## Changes that span several files

- **API contract.** `docs/contracts.md` is normative. Every JSON block following an `<!-- example: NAME -->` comment must round-trip through its Rust type. Register each new example name in `contract/tests/doc_examples.rs` or the test panics. Update the Rust types, the specification and the core's mock graph (`core/src/mock_graph.rs`, used by integration tests and `tm-mock-graph`) together.
- **rkyv schema.** When a graph API type or its JSON example changes, update `RKYV_SCHEMA` in `contract/src/wire.rs`. The failing `doc_examples.rs` test prints the new value. For a new enum variant, change the value manually because the test cannot detect the addition.
- **API reference.** Write comments in `proto/` for client developers. These comments supply the API reference text. Add each new method to a group in `site/api/pages.mjs` or the build fails. The site validates `site/api/examples/` against the message definitions. To refresh the examples, run `npm run record -- 127.0.0.1:8080` in `site/` with `grpcurl` installed and a core running on the guide's data.
- **gRPC contract and web app.** After changing `proto/`, run `npm run generate` in `web/` and commit `web/src/api/gen/`. The image build cannot generate these files because `Dockerfile.web` copies only `web/`. For each new or changed field the app uses, update the conversions in `web/src/api/client.ts`, the types in `web/src/api/contract.ts` and the mock in `web/src/api/mock/`.
- **Compose files.** Never edit `docker-compose.yml` or `docker-compose.italy.yml` by hand. Edit the catalogue or `scripts/feeds.py` and regenerate the files. `scripts/tests/test_compose.py` fails if a committed file is out of date.
- **Feed catalogues.** Every feed must have `"usage": "open"`. The scripts reject `request_headers`. Include only openly licensed public feeds that require no credentials. Each source in `realtime` must meet the same conditions and share its feed's licence. When adding or removing a feed, update `EXPECTED_COUNTS` in `scripts/tests/test_feeds.py` and regenerate the Compose file. Store licences and credits only in the catalogues. Graphs pass them on to clients. Apply the same rules to systems in `feeds/sharing.json` and update their count in the same test.
- **Bicycle rules.** Each rule in a feed's `bicycles` list needs a `source_url` linking to an HTTPS page from the operator that explicitly permits or prohibits unfolded bicycles. A ticket or reservation requirement still counts as permission. Do not infer a rule from conditions such as "only on vehicles with the sign", "if the driver agrees" or "only at some hours". The omission of rules for Trenitalia regional trains and Trenord is intentional.
- **Documentation.** List each new page under `docs/` in `site/build.mjs` or the build fails. Code comments and READMEs refer to documents and sections of `docs/contracts.md`. After moving content, run `npm run check` in `site/` and search for the old name. Describe current behaviour without project history. Store diagrams as SVGs in `docs/images` and reuse the existing `<style>` block so the site can apply its own colours. The examples in `docs/index.md`, `docs/examples.md` and `docs/more-data.md` use responses from a running core. If you change a command, run it and paste the actual output.
- **Web app language.** Write UI strings and user-facing errors in Italian (`web/src/api/errors.ts` and components). Use English for code, comments and documentation.
