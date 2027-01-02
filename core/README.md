# tm-core

The TransitMesh core serves the JSON and gRPC APIs on port 8080 by default (Axum). It manages the street network, links stops, computes walking transfers, tracks shared vehicles and runs the journey search. Each graph serves one timetable dataset (feed). The core retrieves timetable data from graphs over HTTP.

See [Architecture](../docs/internals/index.md), [Search algorithm](../docs/internals/search.md), [Streets and vehicles](../docs/internals/streets.md) and [Graph registration and hot reload](../docs/internals/hot-reload.md) for the design. The [guide](../docs/index.md) and [Configuration](../docs/configuration.md) cover setup. Section 3 of the [API contract](../docs/contracts.md) defines the client APIs.

For development, `cargo run -p tm-core --bin tm-mock-graph` starts a mock graph on `127.0.0.1:8081`. Override the address with `TM_MOCK_GRAPH_ADDR`. The mock uses fixture stops unless `TM_MOCK_STOPS` points to a JSON file in the format of a `GET /v1/stops` response.

Unless stated otherwise, the measurements in this README used an Apple M4 Max and were published on 23 December 2026. They predate the changes to gates and access tags in #73 and the search and timetable optimisations in #75 and #77. The build revisions were not recorded.

## Layout

A **place** groups stops that represent the same station or stop. A **pattern** groups trips with the same stop sequence and no overtaking. A **trip instance** is a trip on a particular service date. A **ride** on public transport is a transit leg. For a shared vehicle, the ride extends from pickup to return.

| Module | Responsibility |
| --- | --- |
| `osm` | Decodes PBF blobs in parallel batches and converts OSM way tags into `Access` and `Way` values. |
| `access` | Encodes permissions and speeds in a 10-bit `Access` value and defines vehicle `Profile` types. |
| `way` | Packs the street type and name index into a 4-byte `Way` and maintains the `Names` table. |
| `street` | Builds the street network from junctions and edges with geometry and `Access` data. Stores adjacency in compressed sparse row (CSR) format, identifies connected components and indexes edges in a grid for pedestrian and vehicle snapping. |
| `sidewalks` | Infers names for unnamed pavements from adjacent streets at load time. |
| `walk` | Runs bounded Dijkstra searches for multiple destinations and A* for a single path with geometry and edge IDs. |
| `steps` | Converts walking paths into directions. |
| `ride` | Routes by time on foot, by vehicle or on foot after returning a vehicle. `Router` supports multiple starting points, forward and backward searches and A* with geometry. `Places` holds targets and `VertexSet` represents zones. |
| `rental` | Implements `Fleet` and its `trip`, `access` and `egress` searches for shared vehicles. |
| `fleets` | Maintains links between sharing systems and streets in a background task and selects shared vehicle options for `/plan`. |
| `parking` | Loads `ParkingPlaces` once from `TM_PARKING_PATH`. Builds `Parkings` for each planner generation by linking nearby stops to parking facilities on foot. |
| `no_bicycles` | Reads areas from `TM_NO_BICYCLES_FILE`. `StreetGraph::build` prohibits both riding and pushing bicycles on every street that intersects these areas. |
| `own` | Uses `Own` to route the traveller's bicycle, kick scooter or car, filter itineraries and assemble vehicle legs. |
| `bicycles` | Builds `BicycleStops` for each generation, including eligible boarding stops and cycling routes between transit legs. |
| `config` | Reads the [environment variables of the core](../docs/configuration.md#core-tm-core) into `Config`, including the `GraphSpec` list (`TM_GRAPH_URL`, `TM_GRAPHS`, `TM_GRAPHS_FILE`) and `Params`. |
| `stops` | Assigns a generation-wide `StopIdx` to each `(graph, stop_id)`, links stops and computes transfers (1 km within a graph and 1 km across graphs by default). Access and egress use `max_access_m`, default 1 km. `Changes` supplies walks and, for travellers carrying a bicycle, cycling connections between transit legs. |
| `stop_search` | Groups stops across feeds by name and proximity. Supports lookup by name and municipality, stop or area. Area results prioritise rail service, then route count. |
| `locality` | Assigns each place to an Italian municipality by testing its location against administrative boundaries. |
| `graphs` | Maintains graph adjacency and selects graphs for each plan. Each `RegionalGraph` holds a client, feed metadata, routes, time zone and calendar cache. |
| `graph_client` | Identifies calls by graph ID and accumulates per-graph and total timings in `CallStats` across parallel tasks. Requests rkyv with JSON fallback (contract section 1.3). The `get` and `post` methods support endpoints whose types implement `WireType`. |
| `raptor` | Runs the round-based `Search`. Each `PatternStore` batches queries by graph and retains rkyv responses for a search. It resolves stop IDs on insertion and reads trips in place through `StoredPattern`. `RunOnBoard` isolates the traveller's current trip instance. |
| `alternatives` | Finds alternative departures and assesses tight connections using stored patterns during planning and refresh. |
| `same_train` | Identifies duplicate trains across feeds or versions for departure lists, alternative departures and itineraries. |
| `mock_graph` | Serves in-memory fixtures for tests and `tm-mock-graph`. Use `set_wire` to simulate a different graph protocol version. |
| `plan`, `planner` | Parse departure times, manage the service clock, coordinate `/plan`, select and assemble itineraries, fetch graph snapshots and run `Planner::build` on the shared street network. |
| `planner::round_trip` | Groups searches for the journey home and ranks [round trips](../docs/internals/search.md#round-trips). |
| `serve` | Serves HTTP/1.1 and h2c on one port, limits requests per connection, closes unresponsive connections and handles graceful shutdown. |
| `limit` | Bounds concurrent journey searches, queue length and total request time. A stalled search releases its slot while it waits. |
| `metrics` | Counts responses and serves metrics on `TM_METRICS_ADDR`. Each scrape also retrieves graph metrics. |
| `registry` | Tracks static and registered graphs by `feed_id`, including states, snapshots and `graphs_version`. A single worker builds and publishes planner generations. |
| `grpc` | Serves gRPC and gRPC-web on the HTTP port. `mod` configures services and reflection. `planner` implements `PlannerService` with `RefreshItinerary` in `refresh`. `mobility`, `sharing` and `realtime` implement `MobilityService`, `SharingService` and `RealtimeService`. The latter caches graph responses for 10 s and invalidates cached data when the timetable changes. `convert` maps contract types to proto messages. |
| `sharing` | Maintains system snapshots in `mod`, parses GBFS 1.1, 2.x and 3.0 in `gbfs`, applies geofencing in `zones` and runs a task per system in `poll`. |
| `docs` | Serves the gRPC reference at `GET /` from `docs/index.html` without a build step. The page uses the descriptor set at runtime. The server exposes the descriptor set and `.proto` files under `/docs/`. |
| `admin` | Handles `/admin/graphs`, including constant-time bearer token checks, synchronous `POST` validation, `GET` and `DELETE`. |

## Municipalities and place search

The core loads Italian municipal boundaries from `TM_BOUNDARIES_PATH` (`docs/contracts.md`, section 1.2) once into `locality::Localities` and shares them across generations. `StopSearch::build` assigns each place the municipality of its main stop. A ray east from the stop crosses the boundary an odd number of times if the stop lies inside. This test handles enclaves without assembling boundary ways into rings.

The boundaries come from the same OpenStreetMap extract as the streets, avoiding another download and licence. The importer keeps Italian and alternative names where available. Using the nearest settlement node would misclassify stops near borders. ISTAT boundaries would require a separate file, format and projection.

### Measurements

The regional test used the ten feeds of north-east Italy. The national test used 219 777 stops across Italy.

| Metric | North-east | Italy |
| --- | --- | --- |
| Boundary file | 4.0 MB | 17.6 MB |
| Municipalities | 1 394 complete and 133 clipped at the extract boundary | 7 894 |
| Startup read time | 45 ms | 45 ms |
| Boundary memory | 5 MB | 24 MB |
| Places | 15 335 | 158 526 |
| Search index including municipalities | 3.8 MB | 41 MB |
| Index build time including municipality lookup | 72 ms | 0.88 s |

A bounding box query scanning 158 000 places took 0.2 ms, so the core uses no spatial index for this operation. For 438 incremental text queries across Italy, median latency was 17 µs and p95 was 0.13 ms. A city name matches every place in the city. The query `roma` took 0.3 ms. Single-letter queries took up to 2.8 ms.

The municipality matched ISTAT's 2026 boundaries for 99.2% of the 158 526 places. Four out of five discrepancies lay within 50 m of a boundary that the two sources draw differently. Of the 111 places without a municipality, 71 were in Switzerland. Most of the remaining places had coordinates offshore in their feeds.

## Shared vehicles

`sharing::start` launches a polling task for each system in `TM_SHARING_FILE`. Each task reads the discovery document and schedules subsequent requests according to each document's `ttl`. The polling interval ranges from 30 s to ten minutes for vehicle and station status and from 5 minutes to one day for other documents. The task also refreshes zones when a zone starts or expires, subject to the same minimum.

Each poll parses and rebuilds the affected `System` on a blocking thread. The task publishes a new `Snapshot` through an `Arc`, independently of planner generations. If a document cannot be fetched or parsed, the task keeps the previous document and retries after 30 s. The core drops vehicle and station status after ten minutes without a successful read or three times the normal polling interval for that document, whichever is longer. The interval uses the bounded `ttl`.

For vehicle and station status, the core takes the earlier of the successful read time and the publisher's `last_updated`. When both documents are available, `System::updated_at` reports the older of those two timestamps. A successful read of old data preserves the data and exposes its age. The core logs health transitions once. It skips malformed entries individually except for zones, which it accepts or rejects as a set.

Each request retains one `Arc` from `AppState::sharing().snapshot()`. Indices into `System::vehicles` and `stations` are valid only within that snapshot. The vehicle list excludes reserved and disabled vehicles and pickups prohibited by geofencing.

`ReturnRule` determines where a rental may end. Unless the operator specifies otherwise, street pickups allow street returns within the service area and station pickups require station returns. `Station::takes_back` checks whether the station accepts returns and uses type-specific dock counts when available. A station reporting 0 free docks without a capacity has unknown availability.

`Zones::rules_at(point, vehicle type)` determines whether a ride can start, end outside a station or pass through a point. The first matching zone takes precedence. Outside all zones, GBFS 3.0 global rules apply if present. Otherwise the default permits all three actions.

One exception handles operators that publish a zone allowing every ride. Such a zone forbids nothing, so the core interprets it as a service area and prohibits returns outside all zones even when the global rules permit them. Cooltra in Turin publishes such a zone with unrestricted global rules. Without the exception a traveller could return a moped in another town. The `Arc<Zones>` remains stable until the zones change, so derived data can be cached by pointer identity.

## Street network

The core keeps every OpenStreetMap (OSM) way usable on foot, by bicycle, kick scooter, moped or car in a single street graph. Vertices represent way endpoints, nodes where a way turns back, shared or repeated nodes and signal-controlled crossings. Intermediate nodes preserve the shape of each edge as variable-length integer differences (about 4 bytes per node). Z-order numbering places nearby vertices close together in memory.

Lengths use integer millimetres, so walking distance is symmetric. For two points on one edge, the search uses the shorter of the direct path along the edge and the path via its endpoints. The core connects two points directly if the distance between them is no greater than the larger of their two distances to the street network. This handles stops on a platform that snap to opposite sides of the railway.

Each thread keeps search labels in a hash table that grows with the number of vertices visited, so search memory does not depend on the size of the network. Offsets use `u32`. Loading panics with a message if an extract needs more than 2^32 way references or shape bytes.

The reader resolves way references as it reads the extract, so input must be sorted by type and ID. Geofabrik extracts and standard osmium and osmconvert output already follow this order. Use `osmium sort` for unsorted input.

### Walking directions

The network stores 4 bytes of metadata per edge separately from routing data (`way`). Each record identifies the kind of way (street, square, footway, stairs, crossing and so on), bridge or underpass status and name index. A separate list identifies nodes with traffic signals or lifts.

OSM often represents pavements as unnamed ways without a reference to the adjacent street. During loading, `sidewalks` infers the nearest street name when a named street runs within 20 m and 30 degrees of the pavement along at least 85 % of its length. The API marks inferred names with `name_source` so clients can distinguish walking "along" a street from turning "into" it.

In a test on named pedestrian ways in north-east Italy, the algorithm recovered about nine in ten names where the adjacent street was less than 12 m away and two in three beyond 15 m. Corners account for many incorrect matches.

With `walk_steps` enabled, `steps` converts each path into structured instructions (see `docs/contracts.md`).

1. Group consecutive edges by class, distinguishing crossings, stairs, lifts, bridges, underpasses, roundabouts and ordinary paths. Combine crossings divided by a traffic island and group stairs with their bridge or underpass. Treat very short features and crossings from the centre of a street to its side as ordinary paths.
2. Start a step at each distinct feature. Omit a crossing when the path continues straight along the same street across a side road.
3. On ordinary paths, identify turns greater than 40 degrees at decision points and forks of at least 15 degrees where another path could mislead the traveller. Always start a step for the turn at the end of a street, where the path can go to either side. Suppress lateral offsets below 10 m unless another path continues more directly.
4. Emit a `continue` step when a new street name persists for at least 40 m, even on a straight path. Identify the street after a bridge, stairs or underpass to mark the end of the feature.
5. Combine turns in the same direction less than 15 m apart and use their combined angle. Keep turns in opposite directions separate.

The direction compares the 12 m of path before the manoeuvre with the 12 m after it, so it agrees with the line on the map. Turns below 60 degrees qualify as slight. The thresholds at the top of `steps.rs` were tested against maps of Mestre, Venice, Trento, Rovereto, Milan and Rome. There were no field trials.

Across 18 000 random walks averaging 0.9 km, all directions agreed with the route geometry. A simulated pedestrian following the closest match to each instruction and continuing straight between instructions strayed from the route at least once on 0.1 % of walks. A zigzag across a forecourt can still produce a step for every turn.

### Vehicles

`osm::way_access` translates way tags into an `Access` value. It encodes pedestrian access, bicycle use (prohibited, push, ride slowly or ride), 15 motor road classes plus closure, and permitted directions. The 10 bits share a `u32` with the edge length. A single read retrieves both, and profiles share the same data. The compact representation rounds the length of edges above roughly 2 km to multiples of 64 mm.

| Profile | Access | Modelled speed |
| --- | --- | --- |
| Bicycle | Ordinary roads, cycleways, tracks and paths. Motorways, motorroads, trunk roads, footways, pedestrian streets and hiking trails require explicit `bicycle` permission to ride. `oneway:bicycle=no`, `cycleway=opposite*` or a contraflow lane can permit travel against a one-way restriction. | 15 km/h normally. The slower class uses 10 km/h on pedestrian streets, unpaved ways (including most tracks and paths without a `surface` tag) and roads with a limit of 70 km/h or more without a cycle lane. |
| Kick scooter | Wherever a bicycle can ride at 15 km/h, on roads with a limit of normally at most 50 km/h. Excludes pedestrian streets, unpaved ways and travel against a one-way restriction. | 15 km/h |
| Moped | Uses roads open to cars except motorways, motorroads and trunk roads tagged `moped=no`. | Car speed capped at 40 km/h |
| Car | Applies road class and checks `motorcar`, `motor_vehicle`, `vehicle` and `access` in that order. Excludes pedestrian streets, cycleways and tracks. | Typical values are 35 km/h for a limit of 50, 58 for 70, 115 on motorways and 30 on motorway ramps with a limit up to 50. Residential and service roads have lower caps (`access::ROADS`). |

Speeds represent trip averages including signals and crossings. Where walking is permitted but riding is prohibited, travellers can generally push bicycles and kick scooters at walking speed. The model excludes pushing on trunk roads and requires `bicycle=dismount` on steps. `bicycle:pushing=no` prohibits pushing.

A `:forward` or `:backward` restriction can close a direction to cars. A motor-only restriction leaves cycling available. Explicit bicycle permission can also allow travel in that direction. Private access excludes travel unless a more specific tag permits it. The model assigns cars a speed of 10 km/h on local-access streets (`destination`, `customers`) when the restriction covers every open direction. Without a posted limit on a primary or secondary road, `lit` or a `sidewalk` indicates an urban road. Otherwise the assumed limit is 70 km/h.

The core splits a barrier into two coincident vertices with a zero-length link for permitted users. Bollards and blocks exclude motor traffic by default. Only `foot=no` or `foot=private` closes a gate to pedestrians. Bicycle tags govern riding through a gate. Travellers can push bicycles wherever walking is permitted unless the gate prohibits pushing.

A gate at a junction may belong to a driveway, so the core preserves pedestrian and cycling links there. Elsewhere a gate can prevent a shortcut, but the core retains enough links to avoid cutting off the only exit. Restrictions on the way itself still apply.

The routing model has several limitations.

- It ignores elevation, so gradients have no effect on travel time.
- It ignores turn restrictions. OSM represents them as relations, and `scripts/fetch-data.sh` filters the extract to ways with `osmium tags-filter w/highway`. Enforcing the restrictions would also require labels per edge instead of per vertex. A route can include a prohibited turn for cars or mopeds. Bicycles are often exempt.
- It ignores traffic, parking availability, restricted traffic zones without street tags and timed closures such as `motor_vehicle:conditional`.

`StreetGraph::snap_ride` selects the street where a ride can start or end, for shared vehicles and the traveller's own vehicle. It excludes motorways for motor vehicles and prefers streets in a large strongly connected component within range so the vehicle can enter and leave. Each vertex stores 2 bytes of component information for the bicycle and car networks.

### Shared vehicle routing

A rental itinerary consists of a walk to pickup, a ride and a walk from the return point. Each `rental::Fleet` groups interchangeable vehicles by system, profile and rules. The core links them to streets when the data changes. Each operation considers all vehicles in a single search.

- `trip` returns the fastest route between two points with geometry.
- `access` computes the time from a point to each stop in range.
- `egress` searches backwards to compute the time from each stop in range to a point.

The initial walk identifies reachable vehicles. Each vehicle seeds the search with the time spent reaching it. For free-floating rentals, the search maintains two states per vertex, riding and walking after return. The ride can end at any eligible junction or at the destination. The search extends a walk only where walking can improve on riding. For station-based rentals the search connects eligible stations near the origin to those near the destination.

`Returns::Anywhere { except }` and `Fleet::no_ride` represent operator zones as vertex sets. The search checks zones at junctions and, for a return at the destination, at that point. It does not detect a zone that a ride crosses between two junctions. `Limits::max_walk_ms` limits walks to pickups and stations and walks from return stations. For a street return, the search selects the return point that minimises total time.

`trip` uses A* with the profile's maximum speed to bound travel time. For the same origin, destination and limits, its duration equals that of `access` and `egress`. The core can therefore defer path reconstruction until after the timetable search. The path distinguishes `Walk`, `Push` and `Ride` segments.

```rust
let stops = Places::new(&graph, linked.snaps.clone()); // once per generation
let bicycles = Fleet {
    paces: Paces::new(Profile::Bicycle, 1.3),
    pick_ups: Spots::new(&graph, Profile::Bicycle, &positions),
    ranges_m, // by index in pick_ups, u32::MAX when not known
    returns: Returns::Anywhere { except: no_parking }, // or At(Spots::new(..))
    no_ride,
};
let to_stops = bicycles.access(&graph, &origin, &stops, &limits); // (stop, ms)
let direct = bicycles.trip(&graph, &origin, &destination, &limits);
```

The `fleets` module builds fleets from the sharing `Snapshot`. One task relinks only systems that have changed and replaces the `Arc<Fleets>` in `AppState` independently of planner generations. Each request clones the `Arc` once.

The task groups vehicles by mode, applicable zone rules and return method. A vehicle eligible for both street and station returns belongs to both groups because a zone can prohibit street returns around a station. The task caches restricted vertices until the `Arc<Zones>` or the system's coverage changes. Without an explicit service area, returns must lie within the bounding box of vehicles and stations expanded by 1 km. Separate groups represent current availability and future station rentals by mode, irrespective of current stock.

`Fleets::direct` finds the fastest trip per mode. The initial time bound is the walking time minus 5 minutes. Each improvement tightens the bound. The search skips groups that cannot serve both the origin and destination. Where range is known, it must cover 1.2 times the riding distance. The first pass uses straight-line distance. If the selected vehicle lacks range for the actual route, the core retries with that higher requirement. See `fleets::usage` for per-mode limits.

`Fleets::feeders` finds stops within 15 minutes of the origin or destination including walking, pickup and return. It retains the fastest vehicle per stop separately for current and future availability. The vehicle must save at least 5 minutes over a known walk. For stops beyond the walking search, the time must not exceed the straight-line walking time. These stops extend the access and egress sets for `/plan`. `Fleets::feeder_trip` reconstructs only the paths used in the results.

### The traveller's own vehicle

For `own_vehicle` (contract section 3.3), `Own::new` prepares the requested uses of the traveller's bicycle, kick scooter or car in parallel.

- **Direct travel.** An A* search in `Ride` mode finds the route to the destination, including sections where a bicycle must be pushed. Ordinary direct trips support bicycles and kick scooters. With `parked_at` the vehicle route starts at the parking location and supplies the final leg after retrieval. For any vehicle, a sufficiently short walk to the parked vehicle can yield an itinerary without transit (`Own::without_transit`). Transit must be faster than that alternative.
- **Parking near a stop.** A search from the origin finds all `Spots` within `max_ride_s`. Walks from each facility determine the fastest access to each stop. With `parked_at`, egress combines a walk from each eligible stop to the vehicle with the same onward vehicle route.
- **Bicycle on board.** Forward and backward searches from the origin and destination identify stops served by trips that carry bicycles. Where walking is at least as fast, the traveller pushes the bicycle to or from the stop.

`Parkings::link` retains facilities near eligible stops. Many stations lack mapped bicycle parking, so the core also includes rail, metro and ferry stops without known facilities (`none_known`). Bicycles and kick scooters share parking locations but use their respective street profiles. `MIN_WAY_WITHOUT_CAR` excludes car parks too close to the destination. Because the model ignores traffic, itineraries would otherwise drive into or beyond a city centre and use the metro for one stop.

`BicycleStops::link` searches for cycling routes of up to 15 minutes from each stop served by a route with `bicycles`. It adds `PLATFORM_S` at both ends for travel between platform and street and retains connections faster than the available walk. Separate forward and reverse tables account for one-way restrictions.

In `StopWalk` and `JourneyLeg`, distance measures walking only. A leg covering 0 m in more than 0 seconds represents vehicle travel. `own::around_s` uses this convention to identify vehicle legs.

### Size and speed

The street benchmarks, published on 23 December 2026, used `examples/street_bench.rs` on a busy 14-core Apple M4 Max. The north-east Italy extract contained 15.7 M nodes in a 160 MB PBF, with 26 125 linked stops. The table shows the best of 9 runs.

| Step | Result |
| --- | ---: |
| Load | 1.0 s, 461 MB peak heap |
| Graph | 2.32 M vertices, 2.97 M edges, 232 MB |
| Stop linking and 313 014 transfers | 65 ms |
| Snap | p50 2 µs, p95 6 µs |
| Access stops within 1 km / 5 km | p50 8 µs / 0.1 ms, p95 0.1 ms / 1.1 ms |
| Direct walk, 5 to 10 km / 15 to 19 km apart | p50 0.2 ms / 0.2 ms, p95 0.8 ms / 1.3 ms |
| Directions for a direct walk, up to 2 km / 5 to 10 km apart | p50 17 µs / 48 µs, p95 46 µs / 111 µs |

The shared vehicle benchmark used Bologna, Padova, Verona and Mestre, each with 1000 free-floating vehicles or 100 stations. Direct trips covered 5 km. Access and egress searches included every stop within 15 minutes. Values are p50 / p95 in milliseconds, taking the median of 9 runs under load.

| Search | Bicycle | Kick scooter | Moped | Car |
| --- | ---: | ---: | ---: | ---: |
| Trip, street return | 0.8 / 1.8 | 0.9 / 2.7 | 0.9 / 1.7 | 1.7 / 3.1 |
| Access, street return | 0.4 / 1.1 | 0.3 / 1.1 | 2.0 / 3.8 | 2.3 / 4.5 |
| Egress, street return | 1.0 / 2.7 | 1.0 / 3.3 | 3.3 / 5.9 | 3.5 / 6.0 |
| Trip, station return | 0.8 / 1.7 | 0.9 / 1.9 | 0.5 / 1.0 | 0.9 / 1.9 |
| Access, station return | 0.1 / 1.1 | 0.1 / 1.1 | 0.2 / 1.8 | 0.2 / 1.8 |
| Egress, station return | 0.1 / 1.1 | 0.1 / 1.1 | 0.2 / 1.8 | 0.2 / 1.8 |

Linking vehicles to streets took about 5 ms per 1000 vehicles. A refresh across seven public systems took 0.4 to 14 ms per system. Initial setup, including mapping zones to street vertices, took 9 to 97 ms per system. Requests proceed independently of these updates.

The following comparison measures `/plan` without `sharing_modes`, with bicycles only and with all four modes. Each value uses the 10th percentile of 30 to 40 interleaved runs per plan, averaged across plans. The machine's load average ranged from 30 to 40.

| Test cases | No sharing | Bicycle | All four modes |
| --- | ---: | ---: | ---: |
| 9 plans in north-east Italy, ten graphs | 3.2 ms | 4.3 ms | 4.4 ms |
| Venezia to Lido, the slowest regional plan | 75.3 ms | 80.9 ms | 70.8 ms |
| 8 plans within and between four cities with sharing, five graphs, 08:00 departure | 8.8 ms | 13.4 ms | 13.3 ms |
| Same 8 plans with immediate departure, including free-floating vehicles | 8.0 ms | 12.6 ms | 13.7 ms |

Individual requests could take more than twice as long as without sharing. The largest increase was from 0.4 to 5.2 ms where only a vehicle could reach a station, so the baseline skipped transit search entirely. For an immediate departure within Milan, latency rose from 3.1 ms without sharing to 8.5 ms with it.

#### Vehicle search measurements

These measurements were published on 24 December 2026. A local client sent `/plan` requests for 300 random journeys, first serially and then eight at a time. The regional test used the ten catalogue feeds around Venezia, Trento, Bolzano and Bologna. The national test used all 44 feeds around Milano, Roma, Venezia, Bolzano, Genova and Cagliari. The load average ranged from 10 to 16. Values are p50 / p95 in milliseconds.

| Request | North-east, serial | North-east, concurrent | Italy, serial | Italy, concurrent |
| --- | ---: | ---: | ---: | ---: |
| Without a vehicle | 8 / 20 | 15 / 39 | 6 / 36 | 12 / 62 |
| Direct bicycle trip | 8 / 20 | 16 / 39 | 8 / 39 | 18 / 74 |
| Bicycle parked near a stop | 11 / 29 | 30 / 74 | 11 / 51 | 27 / 118 |
| Bicycle on board | 9 / 21 | 22 / 61 | 9 / 36 | 21 / 74 |
| Bicycle, all three uses | 11 / 27 | 33 / 71 | 13 / 51 | 39 / 138 |
| Car parked near a stop | 19 / 44 | 40 / 74 | 19 / 56 | 38 / 140 |
| Car, up to 60 minutes | 36 / 74 | 56 / 89 | 35 / 88 | 62 / 163 |
| Return to the car | 12 / 27 | 22 / 49 | 7 / 43 | 19 / 103 |

For pairs drawn from across Italy, latency was 67 / 190 ms without a vehicle, 97 / 259 ms with all three bicycle uses and 124 / 324 ms with a car. Requests without `own_vehicle` produced the same itineraries and showed no measurable overhead compared with a build without vehicle support.

The table reports parking and cycling data on the same machine. The last two rows compare planner rebuild time and heap usage without and with these data.

| Metric | North-east | Italy |
| --- | ---: | ---: |
| Facilities in the extract (bicycle parking, park and ride, other car parks) | 9 727, 174, 60 694 | 18 925, 906, 216 146 |
| File size and startup read time | 5.4 MB, 0.06 s | 18.4 MB, 0.1 to 0.2 s |
| Linked bicycle facilities, stations without known facilities, nearby car parks | 2 788, 432, 733 | 5 841, 2 361, 3 985 |
| Parking link time per rebuild | 44 ms | 0.15 to 0.29 s |
| Stops allowing bicycles on board and cycling routes between them | 369, 1 823 | 3 885, 41 807 |
| Cycling route computation per rebuild | 7 ms | 0.19 to 0.31 s |
| Rebuild time | 0.14 and 0.19 s | 0.7 and 1.1 s |
| Heap usage | 362 and 383 MB | 1.42 and 1.49 GB |

Each thread retains buffers sized for its largest search. After 600 car requests around major Italian cities with `max_ride_s` set to 3600 and eight concurrent requests, heap usage exceeded the initial value by 0.4 GB.

#### Walking directions and national street coverage

In the 23 December measurements, enabling `walk_steps` had no effect on `/plan` latency beyond measurement noise (17 plans, 30 to 60 interleaved runs each). For ten plans in north-east Italy, mean gRPC response size rose by 28 %, from 5.2 to 6.6 kB, about 28 bytes per step. JSON responses grew by 36 %, from 20 to 27 kB. Most towns averaged 6 to 10 steps per kilometre, compared with 17 in Venice.

The Italy extract (651 MB PBF, 67.6 M nodes) produced 9.58 M vertices and a street network of 1.01 GB. Heap usage peaked at 3.1 GB during loading. Across eleven runs on the same busy machine, load time ranged from 3.9 to 6.9 s. On macOS the allocator retained freed load buffers, so process resident memory exceeded heap usage. Resident memory was 1.0 GB for north-east Italy and 4.2 GB for Italy.

## `/plan`

[Search algorithm](../docs/internals/search.md) explains the routing decisions. The following functions implement them.

1. `Planner::plan` validates the request. `prepare` snaps the origin and destination to streets and computes walks. For `from_place` and `to_place`, `StopSearch::place_of` identifies stops with a walk of 0 m regardless of `max_access_m`. If the origin and destination specify the same place, the standard access and egress lists are empty.
2. The standard transit search requires both access and egress stops. The core skips it if the shortest access and egress walks together cover at least the direct walking distance. `select` chooses graphs. `service_check` queries calendars and caches results per graph and date.
3. `transit_search` calls `options` for the initial and later departures. Each call pairs the primary search with scans in the opposite direction. `fetch` queries graphs in parallel within a round. The `PatternStore` excludes `avoid_modes` when adding responses. With a custom `walk_speed_mps` the core recomputes transfer durations from distance.
4. The search tracks `ride` and `ready` times separately. An earlier arrival on foot must not suppress a transit arrival because only a transit leg can precede egress in this search.
5. Subsequent requests to a graph specify the first response's `realtime_version`. A plan therefore uses one real-time state per graph. If the graph has discarded that version, it uses the current overlay (contract section 2.11).
6. With `leg_alternatives`, `alternatives.rs` searches the `PatternStore`, without further graph calls, for other trips in the ride's feed between stops in the same two places. It lists each train once.
7. The core batches `POST /v1/trip-segments` requests by graph for selected rides and alternative departures. Walking legs retain their search durations so consecutive legs remain contiguous.

### Starting on board

With `on_board` the core retrieves the vehicle's stops through `GET /v1/trips/{id}` and requests patterns at the remaining stops and the preceding stop. If boarding restrictions prevent a match, it also queries earlier stops. For trains it checks stops near the terminus for a continuation in another feed or version (see "One train in several feeds" below).

The core removes the trip instance from its scheduled or updated pattern and creates a separate pattern with its times. Otherwise the search could treat a delayed vehicle as a faster connection to itself. The new pattern begins at `LinkedStops::vehicle`, a synthetic stop index and the only starting point. The search omits the direct walk and later departures.

### Vehicle searches

With `own_vehicle`, `Planner::plan` can run `by_transit` three times concurrently for standard transit, parking and bicycle carriage. Each search has its own `Prepared`, `PatternStore` and `PlanGraphs`. The vehicle-specific searches use `OwnSearch`. This preserves the standard results even if a vehicle search fails.

The searches cannot share a store. Later departures can require different time bounds, and `PatternStore::with_bicycle` filters trips without changing the enclosing `pattern_id`. The bicycle carriage search (`on_board` in the list of vehicle uses) queries only graphs with at least one route advertising `bicycles`. After `describe`, `keep_with_bicycle` rejects itineraries containing rides without explicit `bicycles` permission, including responses from graphs that ignore the filter.

`Own::is_worth_it` compares vehicle options with direct vehicle travel. Outbound parking must also improve on the direct walk and transit with walking access. This second comparison does not apply to the return to a parked vehicle or to bicycle carriage, because a traveller who walks instead arrives without the vehicle. The functions `end_legs` and `ridden_legs` replace the corresponding walks with vehicle legs.

With `sharing_modes`, `Planner::fed_options` estimates separately for access and egress whether travel starts within 30 minutes of the current time. If an itinerary requires a different availability assumption, the core tries that combination. If the search finds no itinerary, it tries the remaining combinations, up to four searches in total. For later pickup at the origin the forward search can start at the end of the 30-minute interval.

The core returns shared vehicle itineraries in addition to `max_itineraries` when they meet the time and effort thresholds in `fleets::saves_time` and `Fed::spares_effort`. The core retains the standard options it would return without `sharing_modes`.

Each plan produces an info log entry with totals and per-call durations in milliseconds. Set `RUST_LOG=tm_core=debug` for search details.

`plan total_ms=.. graph_ms=.. graph_wall_ms=.. graph_calls=.. rounds=.. itineraries=.. calls=actv-aut:calendar=0.5 actv-aut:patterns-by-stops=1.4 ...`

## Startup and registration

`tm_core::start(config)` returns an `AppState` in the loading state and starts `registry::run_worker`, the only task that builds planners. See [Graph registration and hot reload](../docs/internals/hot-reload.md) and contract section 3.5. The core exits at startup if two static graphs have the same `feed_id` or a graph reports a `feed_id` other than its configured ID.

During a reload, a failed snapshot fetch or unknown time zone marks the affected entry `failed`. The core continues to serve its previous snapshot if available. A failed planner build leaves the serving planner intact and marks the entries that supplied new snapshots `failed`.

## One train in several feeds

Both `sta` and `trenord` list trains that also appear in `trenitalia`. The `italo` feed can contain several versions of a train with different connections. The core compares departures during response assembly, avoiding any startup merge. The rules in `same_train.rs` require matching numbers and compatible onward calls with small tolerances for time and station location (contract section 3.6). Conservative matching reduces the risk of hiding a distinct train.

- **Departure lists.** `list_trains_once` in `grpc/mobility.rs` compares onward stops from the graphs (contract section 2.14). These help distinguish a feed ending at a border from a train that splits en route. Scheduled times provide a common reference when only one feed reports a delay.
- **Alternative departures.** Candidates come from the same feed as the ride and already connect the same places. The comparison can therefore use train number and departure time.
- **Itineraries.** A shorter walk or a delay can make two versions of the same train appear useful. The search may even transfer between versions at a feed boundary. It reserves extra result slots for repeated train numbers and looks one option beyond the limit for a better copy. `drop_copies` compares the assembled legs using scheduled times and real-time status.
- **Travel on board.** `RunOnBoard` in `raptor.rs` removes matching versions from their patterns to prevent a transfer to the same train. A version continuing beyond the original terminus also starts at the synthetic vehicle stop. Its separate pattern prevents early alighting. It departs with the original instance because the search favours later departures, and inherits at least the same delay. A version covering only the final section is a fallback. It uses the departure time of the other versions at its first stop because the terminating instance supplies no onward dwell time.

Duplicates can remain when a train changes number at a border or the published times differ beyond the tolerance. If the search finds only one copy, that feed may lack real-time data. When only another feed reports a delay of more than two minutes for the current train, the search can still suggest a transfer to that version.

## Itinerary refresh

`RefreshItinerary` (contract section 3.6) updates the rides of a selected itinerary without repeating the search. The core requests trip details in parallel for rides from known feeds (`GET /v1/trips/{id}`). Vehicles and alerts come from `RealtimeService` responses cached for 10 s.

The core batches `patterns-by-stops` requests by graph for eligible rides when the client requests `alternatives` or the transfer margin requires checking the cost of a missed connection. The same logic in `alternatives.rs` informs the planner's `tight_change` flag. A negative margin means a lost connection. A non-negative margin below the minimum transfer time always indicates a tight connection. The core omits the transfer assessment if the ride or its predecessor is unusable as defined in contract section 3.6, or for a first ride already in progress. Batched `trip-segments` requests supply real-time status for the returned `alternatives`.

With a destination, the core can use A* to evaluate the final walk from stops in the alighting place of the last ride. With `own_vehicle` it accounts for walking to the parked vehicle and travelling onwards, or cycling from the alighting stop. Alternative departures must also accept bicycles when the traveller carries one on board. The client supplies the itinerary with each request. The core neither retains it between requests nor logs it.

The following gRPC-web measurements, published on 23 December 2026, used a local client and five graphs with live ACTV and Rome data. Latency columns report p50 / p95 for 200 calls, taking the median across three runs on an Apple M4 Max with a load average of 28. Sizes refer to uncompressed messages.

| Journey | Refresh | Size | With `alternatives` | Size | `GetTrip` for all rides |
| --- | ---: | ---: | ---: | ---: | ---: |
| Bus with live position, 8 stops | 0.3 / 0.7 ms | 554 B | 0.3 / 0.5 ms | 1.4 kB | 2.0 kB |
| Tram and train, two feeds | 0.5 / 0.7 ms | 507 B | 0.5 / 0.7 ms | 2.2 kB | 4.4 kB |
| Two buses in Rome, one with live data, 14 stops | 0.4 / 0.5 ms | 826 B | 0.4 / 0.5 ms | 1.8 kB | 9.3 kB |
| Bus without real-time data, 10 stops | 0.2 / 0.3 ms | 431 B | 0.3 / 0.4 ms | 1.5 kB | 6.9 kB |

Requests ranged from 87 to 314 bytes. On the same graphs, three runs covering 549 plans starting on board a vehicle in service gave median latency of 2.4 to 2.5 ms and p95 of 12 to 16 ms. Each plan made 10 to 11 graph calls.

## Processing graph responses

`cargo run --release -p tm-core --example ingest -- FEED` measures three stages for a `patterns-by-stops` response. The core validates rkyv or parses and archives JSON, adds the result to the `PatternStore` and runs the search. The table gives median times in milliseconds over 200 runs on an Apple M4 Max running other builds. The results were published on 23 December 2026. The benchmark used ACTV `feed_version` e51d7f890eb9, a 3 h window and stops distributed across the feed.

| Stops | Patterns | Trips | rkyv: read | add | search | JSON: read | add | search |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 20 | 37 | 165 | 0.007 | 0.022 | 0.022 | 0.217 | 0.023 | 0.023 |
| 100 | 150 | 664 | 0.026 | 0.091 | 0.095 | 0.816 | 0.092 | 0.097 |
| 2 255 | 208 | 902 | 0.034 | 0.113 | 0.102 | 1.063 | 0.118 | 0.107 |

## Tests

`cargo test -p tm-core` uses the mock graph and `tests/fixtures/grid.osm.pbf`, generated from `grid.osm` (see `tests/common/mod.rs`). Some integration tests also start graph services in process.

### Search and registration

- `tests/plan_multi_graph.rs` exercises three mock graphs from `mock_graph::multi_fixture`. `tests/plan_registration.rs` registers them dynamically with a core started by `tm_core::start`. It covers planner swaps during a request, removal, authentication, synchronous validation and conflicts. The `registry` unit tests cover entry state transitions.
- `tests/plan_transit.rs` checks `/plan` for a single ride, a walking transfer, a day without service, an after-midnight trip, a custom `search_window_s`, identical origin and destination and HTTP 502 on graph failures.
- `tests/plan_oracle.rs` compares `/plan` with an exhaustive search on random networks. It checks feasibility, earliest arrivals and corresponding latest departures, dominance and the benefit of each transfer. Cases vary `max_transfers`, `avoid_modes` and `walk_speed_mps` and cover `arrive_by`, bicycle carriage and on-board starts on both punctual and delayed vehicles.

### Client APIs

- `tests/grpc_api.rs` exercises native gRPC and gRPC-web over a real socket. `tests/grpc_mobility.rs` paginates mobility lists across three graph services with small feeds and checks departures at night, across daylight saving time transitions and during a graph outage.
- `tests/stop_search.rs` finds places by name, municipality, area and stop. `tests/grpc_realtime.rs` compares plans before and after a delay.
- `tests/grpc_live_journey.rs` follows an itinerary through delays, cancellations, skipped stops and a graph outage, and plans from on board.
- `tests/plan_round_trip.rs` checks minimum stays, return choices, timetable reuse and partial failures. The vehicle tests below also cover round trips.
- `tests/times_of_places.rs` checks local offsets for a coach serving stops in three time zones with a UTC feed.
- `tests/same_train.rs` covers a train in two feeds and two versions, with and without real-time data and with the traveller on board. A distinct train shares the same number.

### Streets and vehicles

- `tests/walk_steps.rs` uses a hand-built neighbourhood (`quarter.osm.pbf`) to check turns before bridges and at path junctions, signal-controlled crossings, bridges, underpasses with a lift or along the same street, a square and a roundabout.
- `tests/rental_trips.rs` exercises one-way streets, cycleways, stairs, zones and stations in synthetic towns. It also compares rental routing with exhaustive searches in random towns.
- `tests/plan_sharing.rs` tests `Plan` from two operators' GBFS documents through to the returned legs on `town.osm.pbf`. It checks direct trips, connections to and from a coach and vehicle availability at pickup for immediate and later departures, `arrive_by` and daylight saving time transitions.
- `tests/plan_own_vehicle.rs` compares requests with and without the traveller's vehicle over gRPC and JSON using train and bus graph services. `tests/parking_places.rs` checks facility selection and attributes in `parking.osm.pbf`.

### Real extracts and benchmarks

Run `cargo test --release -p tm-core --test real_extract -- --ignored --nocapture` to compare A* with Dijkstra on foot and with every vehicle profile. Set `TM_OSM_PATH` to select another extract. The interregional end-to-end test is also opt-in.

`examples/street_bench.rs` measures loading, stop linking, snapping, access searches, direct walks with directions, shared vehicle routing and heap usage in process. Supply a street extract and graph responses from `GET /v1/stops`.

```bash
curl -s localhost:8081/v1/stops > stops.json
cargo run --release -p tm-core --example street_bench -- data/osm/region-walk.osm.pbf stops.json
```
