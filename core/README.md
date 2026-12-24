# tm-core

TransitMesh core (Axum, port 8080): OSM street network, stop linking,
access/egress and transfer walks, `POST /plan`. API: `docs/contracts.md`
section 3. All transit data comes from the graph services over HTTP: one
graph (MVP) or several regional graphs planned as one network
([`docs/interregional.md`](../docs/interregional.md)). Graphs can also be
added and removed at runtime by registration
([`docs/graph-registration.md`](../docs/graph-registration.md), phase 1).

## Run

```bash
scripts/fetch-data.sh                       # data/osm/actv-walk.osm.pbf
cargo run --release -p tm-graph             # :8081 (or the mock below)
cargo run --release -p tm-core              # :8080, ready in ~0.3 s
```

Env: `TM_CORE_ADDR` (`0.0.0.0:8080`), `TM_GRAPH_URL` (`http://127.0.0.1:8081`),
`TM_OSM_PATH` (`data/osm/actv-walk.osm.pbf`), `TM_BOUNDARIES_PATH` (unset; the
towns, below), `RUST_LOG`. Several graphs:
`TM_GRAPHS=actv-aut=http://127.0.0.1:8081,mom-treviso=http://127.0.0.1:8082,trenitalia-veneto=http://127.0.0.1:8083`
(`id?=url` for an optional graph) or `TM_GRAPHS_FILE` (JSON), with
`TM_OSM_PATH=data/osm/region-walk.osm.pbf`; also `TM_CROSS_TRANSFER_M` (1000),
`TM_MAX_TRANSFERS` (10), `TM_OPTIONAL_GRAPH_WAIT_S` (30). `/health` reports
`loading` until the OSM graph is built, stops are linked and the graph has
answered `/v1/feed`, `/v1/stops` and `/v1/routes` (retried every 2 s).
`TM_REGISTER_TOKEN` (unset; an empty value counts as unset) turns on graph
registration (below); with it the static list may be empty (`TM_GRAPHS=` or
a file with `"graphs": []`) or all optional. `TM_SHARING_FILE` (unset) names the
catalog of the sharing systems to read (below).

Without the real graph, `cargo run -p tm-core --bin tm-mock-graph` serves a
fake graph on `127.0.0.1:8081` (`TM_MOCK_GRAPH_ADDR`). It serves the fixture
stops by default, or the stops of a `GET /v1/stops`-shaped JSON file given in
`TM_MOCK_STOPS`.

## Layout

| Module | What |
| --- | --- |
| `osm` | PBF reading (parallel blob decoding, a batch of blobs at a time) and the rules that turn the tags of a way into its `Access` and its `Way`. |
| `access` | `Access`, who may use a street and how fast in 10 bits, and the `Profile`s of vehicles. |
| `way` | `Way`, what a street is and the index of its name in 4 bytes, and the table of `Names`. |
| `street` | Street graph, "Street network" below: junctions, edges with their shape and `Access`, CSR adjacency, components, grid index, snapping to the nearest edge on foot or for a vehicle (prefers large components). |
| `sidewalks` | Names for the sidewalks that have none, from the street next to them, once when the network is loaded. |
| `walk` | Bounded Dijkstra (one-to-many) and A* with geometry and the edges it follows. |
| `steps` | The instructions of a walk, "Steps of a walk" below. |
| `ride` | Searches by time on foot, on a vehicle, or on a vehicle that is left to walk on: `Router` (from several places at once, forward or backward, A* with geometry), `Places` to be found, `VertexSet` for zones. |
| `rental` | Journeys on shared vehicles, "Journeys on shared vehicles" below: `Fleet` with `trip`, `access` and `egress`. |
| `fleets` | The vehicles of every sharing system linked to the streets, kept up to date by one task, and the trips on them that `/plan` offers. |
| `config` | Env parsing: `GraphSpec` list (`TM_GRAPH_URL`, `TM_GRAPHS`, `TM_GRAPHS_FILE`), `TM_BOUNDARIES_PATH`, `TM_REGISTER_TOKEN`, `TM_SHARING_FILE` and `Params`. |
| `stops` | Global `StopIdx` over `(graph, stop_id)`, stop linking, transfers (1 km same graph, 1 km across graphs), access/egress walks (request `max_access_m`, default 1 km). |
| `stop_search` | The places: stops of all graphs grouped into what a traveller sees as one station or stop, by name and distance. Found by name and town, by stop, or by area, those served by rail first and then those with the most routes: a call that scans 158 000 places takes 0.2 ms, so there is no spatial index. |
| `locality` | The town of every place, "Towns of the places" below: the boundaries of the Italian municipalities and the points inside them. |
| `graphs` | `RegionalGraph` (client, feed, routes, tz, calendar cache), graph adjacency, per-plan graph selection. |
| `graph_client` | Graph API client labelled with its graph id; each call adds to a `CallStats` (per graph and total, mergeable across parallel tasks). Asks for rkyv and falls back to JSON (contract 1.3); `get` and `post` work for any endpoint whose types implement `WireType`. |
| `raptor` | `PatternStore` (patterns fetched for one search, from all graphs, partitioned per graph per round) and the round-driven RAPTOR `Search`. The store keeps the graphs' rkyv answers and reads trips in place through `StoredPattern`; only stop ids are resolved when an answer is added. `RunOnBoard` takes the trip that the traveller is on out of its pattern. |
| `alternatives` | Other departures of a ride, and whether a change is a risk, from the patterns of a store: for the legs of a plan and for a refresh. |
| `same_train` | When two departures are one train, from two feeds or two versions of a feed: for the lists of departures, the other departures of a ride and the itineraries of a plan. |
| `mock_graph` | Fake graph server over in-memory data, for tests and `tm-mock-graph`. `set_wire` makes it play a graph of another version. |
| `plan`, `planner` | Departure parsing, service clock, journey selection, itinerary assembly, the `/plan` flow, graph snapshots, `Planner::build` over the shared street network. |
| `serve` | The server: HTTP/1.1 and h2c on one port, the limit of requests per connection, the end of silent connections, graceful shutdown. |
| `registry` | Graph registry keyed by `feed_id` (static and registered entries, states, stored snapshots, `graphs_version`) and the single rebuild worker that builds and swaps every planner generation. |
| `grpc` | gRPC and gRPC-web on the HTTP port: `mod` (services, reflection), `planner` (`PlannerService`), `refresh` (its `RefreshItinerary`), `mobility` (`MobilityService`), `sharing` (`SharingService`), `realtime` (`RealtimeService`, which keeps each graph's answer for 10 s), `convert` (contract types to proto messages). |
| `sharing` | Shared vehicles, "Shared vehicles" below: `mod` (the state and its spatial index), `gbfs` (documents of GBFS 1.1, 2.x and 3.0), `zones` (geofencing), `poll` (one task per system). |
| `docs` | Documentation page of the gRPC API at `GET /` (`docs/index.html`, no build step), the descriptor set it is built from at run time and the `.proto` files, under `/docs/`. |
| `admin` | `/admin/graphs` handlers: bearer token check (constant-time), the synchronous checks of `POST`, `GET`, `DELETE`. |

## Towns of the places

`locality::Localities` holds the Italian municipalities of `TM_BOUNDARIES_PATH`
(`docs/contracts.md` 1.2), read once and shared by every planner generation.
`StopSearch::build` asks it for the municipality of the main stop of every place.
A point is inside when a line from it to the east crosses the boundary an odd
number of times, so the ways of a boundary are never joined into rings, and
enclaves need no special case.

The boundaries come from the OpenStreetMap extract of the streets: no other
download and no other licence, and every municipality has its names in both
languages. The nearest place node would be wrong along the borders. The boundaries
of ISTAT are another file, format and projection.

On an Apple M4 Max, with the ten feeds of the north-east and with 219 777 stops of
the whole of Italy:

| | North-east | Italy |
| --- | --- | --- |
| File | 4.0 MB | 17.6 MB |
| Municipalities | 1 394, and 133 cut by the edge of the extract | 7 894 |
| Read at startup | 45 ms | 45 ms |
| Memory of the boundaries | 5 MB | 24 MB |
| Places | 15 335 | 158 526 |
| Index of the search, with the towns | 3.8 MB | 41 MB |
| Index built, with the towns | 72 ms | 0.88 s |

Over Italy a search takes 17 µs in the median of 438 queries as people type them,
and 0.13 ms at most in 95% of them. The name of a city looks at every place of the
city, which takes 0.3 ms for `roma`. A single letter takes up to 2.8 ms.

Against the boundaries that ISTAT publishes for 2026, 99.2% of the 158 526 places
have the same municipality; of the others, four out of five are less than 50 m
from a border, where the two sources draw it differently. Of the 111 places
without a town, 71 are in Switzerland; most of the others have a position in the
sea in their feed.

## Shared vehicles

`sharing::start` runs one task per system of `TM_SHARING_FILE`. It reads the
discovery document, then every document at its `ttl`: never below 30 s for the
vehicles and the station status, never below 5 minutes for the others. The zones
are also read again when one of them starts or ends, with the same minimum. After
each poll it parses and builds the `System` on a blocking thread and swaps it
into the current `Snapshot` (`Arc`). Only that system is rebuilt, and nothing
depends on the planner generations.

A failed document keeps its last content and is read again after 30 s. Vehicles
and station status are dropped after ten minutes without a successful read
(three times their `ttl`, if longer). `System::updated_at` is the time of the last
read, or the feed's `last_updated` when that is older; old data is shown with its
age, not dropped. A change of health is logged once. Entries
that cannot be read are left out one by one, except zones: they are used all or
not at all.

`AppState::sharing().snapshot()` gives the state to a request, which keeps that
one `Arc`. `System::vehicles_in` and `stations_in` take an `Area` (box or
circle) and a set of `Modes`, and return indices in `System::vehicles` and
`stations`; an index is valid only in its snapshot. Every vehicle listed there
can be picked up now; one that is reserved, disabled or in a zone where no ride
starts is left out. `ReturnRule` says where a rental can end. When the operator
does not, a vehicle found on the street can be left anywhere and one found at a
station goes back to a station. `Station::takes_back` combines the free docks,
also those per type. A station that reports 0 free docks without declaring a
capacity has an unknown number of them. `Zones::rules_at(point,
vehicle type)` says whether a ride may start, end (outside a station) or pass at
a point. Of overlapping zones the first wins; outside all of them the global
rules of GBFS 3.0 apply, else no restriction. One exception, on purpose: when a
system has a zone where every ride is allowed, that is taken as the area it
serves, and rides cannot end outside the zones, even if the global rules allow it.
Such a zone forbids nothing, so it has no other use, and Cooltra in Turin
publishes one together with global rules that allow everything: read literally, a
moped could be left in any town. The `Arc<Zones>` stays the same until the operator changes the zones,
so a value computed from it can be cached by pointer.

## Street network

One graph serves walking, bicycles, kick scooters, mopeds and cars: it keeps
every way that one of them may use. The vertices are the OSM nodes where a way
ends or turns back, or that are used twice; the nodes in between are the shape
of an edge, stored as varint differences (about 4 bytes per node). Vertices are
numbered along a Z-order curve, so neighbours are close in memory. Lengths are
whole millimetres: a walk is exactly as long in one direction as in the other.
Two points on the same edge are joined along it or around through its ends,
whichever is shorter. Two points closer to each other than one of them is to
its street are joined by a straight line, as a snap is to its street: stops on
a platform between the tracks may well snap to streets on opposite sides of the
railway.

A search keeps its labels in a hash table per thread that grows with the
vertices it reaches, so its memory does not depend on the size of the network.
The offsets are `u32`; `build` stops with a message if an extract needs more
than 2^32 way references or bytes of shapes.

The extract must be sorted by type and id, as the Geofabrik extracts and the
outputs of osmium and osmconvert are (`osmium sort` does it otherwise): way
references are resolved while the file is read.

### Steps of a walk

Next to the edges, where no search reads it, the network keeps what every edge
is in 4 bytes (`way`): a kind (street, square, footway, stairs, crossing and so
on), whether it is a bridge or an underpass, and the index of its name. The
nodes that are a crossing with traffic lights or a lift are in a list of their
own.

Most sidewalks in OpenStreetMap are ways without a name, and nothing says to
which street they belong. When the network is loaded, `sidewalks` gives each
one the name of the closest named street that is at most 20 m away, at an angle
of at most 30 degrees, along at least 85 % of it. Such a name is marked, and
the API tells it apart (`name_source`), so a client says "along" and not
"into". Tried on the pedestrian ways of the north-east that do have the name of
a street nearby, about nine in ten get it back when that street is below 12 m
away, and two in three above 15 m. So a name can be wrong, mostly around a
corner.

With `walk_steps` in a request, `steps` turns the edges of each walk into a few
instructions (`docs/contracts.md` lists them):

1. The path is cut into runs of the same class: crossing, stairs, lift, bridge,
   underpass, roundabout, or a plain way. Two halves of a crossing with an
   island are one run, and so are an underpass or a bridge and its stairs. A
   run too short to notice is part of the plain way, and so is a crossing that
   only leads from the middle of a street to its side.
2. A run that is not plain starts a step. Only a crossing is left out, when the
   walk goes straight over it along the same street, as over a side street.
3. On plain ways a step starts where there is another way to take: at a turn of
   more than 40 degrees, or of 15 when another way can be taken for the right
   one. At the end of a street it is always told. A move to one side of less
   than 10 m is left out, unless another way goes on straighter.
4. A new name that lasts for 40 m or more is a step too, `continue`, also
   straight ahead. So is the street after a bridge, stairs or an underpass,
   which tells where they end.
5. Turns to the same side closer than 15 m to each other become one, with the
   angle of both. Two turns to opposite sides stay two.

The direction of a step is the angle of the path at its place, measured over 12
m, so that it agrees with the line on the map. It is a slight turn below 60
degrees, halfway between the two words.

The limits are constants at the top of `steps.rs`. They were tried on maps of
Mestre, Venice, Trento, Rovereto, Milan and Rome, not on the street. In 18 000
random walks there, 0.9 km long on average, no direction contradicts the line.
In 0.1 % of them a traveller who takes the way closest to what is said, or goes
straight on when nothing is said, leaves the path at least once. A zigzag over
a forecourt gives as many steps as it has turns.

### Vehicles

`osm::way_access` reads the tags of a way into an `Access`: walkable or not,
what a bicycle can do (nothing, be pushed, ride slowly, ride), one of 15 kinds
of road for motor traffic and the directions open to vehicles. That is 10 bits,
kept in the same `u32` as the length of the edge, so a search reads both at
once and the network has no table per profile. Lengths over 2 km are multiples
of 64 mm.

| Profile | Where | Speed |
| --- | --- | --- |
| Bicycle | Roads except motorways, motorroads and trunk roads; cycleways, tracks and paths; footways and pedestrian streets with a `bicycle` tag that allows it. Against a oneway with `oneway:bicycle=no`, `cycleway=opposite*` or a contraflow lane | 15 km/h; 10 km/h on pedestrian streets, on unpaved ways and on roads with a limit of 70 km/h or more without a cycle lane |
| Kick scooter | As the bicycle, only where the limit is at most 50 km/h, never on pedestrian streets, unpaved ways or against a oneway | 15 km/h |
| Moped | Roads open to cars, without motorways, motorroads and trunk roads with `moped=no` | that of a car, at most 40 km/h |
| Car | Roads by class; `motorcar`, `motor_vehicle`, `vehicle` and `access` in this order. Never on pedestrian streets, cycleways, tracks | 35 km/h with a limit of 50, 58 with 70, 115 on a motorway, 30 on its ramps with a limit of up to 50, lower on residential and service roads (`access::ROADS`) |

Speeds are means over a trip in town, lights and crossings included. Bicycles
and kick scooters are pushed at walking speed wherever one may walk and not
ride, except on steps and trunk roads. Private roads are closed to all; streets
for local traffic (`destination`, `customers`) cost a car 10 km/h, so that
through traffic keeps off them. Where a primary or secondary road has no limit,
`lit` or a `sidewalk` make it a road in town, else it counts as one with
70 km/h.

A bollard, a block or a gate closed by its access tags stops cars and mopeds:
the road is cut there into two vertices at the same place, joined by a link of
no length for everybody else.

What the network does not know:

- hills: OSM has no elevation, a climb costs as much as a flat street;
- turn restrictions: they are relations, and the extracts are filtered to ways
  (`osmium tags-filter w/highway` in `scripts/fetch-data.sh`). A search would
  also need labels per edge instead of per vertex. A car or a moped may
  therefore be sent through a forbidden turn; bicycles are often exempt;
- limited traffic zones without tags on their streets, closures at certain
  hours (`motor_vehicle:conditional` and the like), parking, traffic.

`StreetGraph::snap_ride` finds the street where a ride starts or ends: never a
motorway, and one from which the rest of the network can be reached and left
again, if there is one in range. For this every vertex knows the large strongly
connected parts of the bicycle and of the car network it is in (2 bytes).

### Journeys on shared vehicles

A journey on a shared vehicle is a walk, a ride and a walk. `rental::Fleet`
holds the vehicles that can take the place of one another (same system, same
profile, same rules), linked to the streets when their data changes. It answers
three questions, each with all vehicles at once instead of one search each:

- `trip`: the fastest journey from one place to another, with its geometry;
- `access`: the time from a place to every stop in range;
- `egress`: the time from every stop in range to a place (it searches backward).

The first walk finds the vehicles near the origin. They are the starts of one
search, each with the time already spent. A vehicle that may be left anywhere
gives a search over two states per vertex, riding and on foot after the ride:
the rider can get off at every junction, and a way on foot is only followed
where it gets somewhere earlier than the ride. With stations the ride goes from
all of those near the origin to all of those near the destination.
`Returns::Anywhere { except }` and `Fleet::no_ride` take the zones of the
operator as sets of vertices; a border between two junctions is not seen.
`Limits::max_walk_ms` holds for the walk to a vehicle or a station and for the
one from a station; a vehicle left on the street is left where that is fastest.

`trip` is A* by time with the top speed of the profile and gives exactly the
time that `access` and `egress` give for the same places and limits, so the
path of a journey can be looked up after the search over the timetable. Its
parts say how each stretch is travelled: `Walk`, `Push` or `Ride`.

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

`fleets` makes these from the `Snapshot`. One task waits for a change of the
shared vehicles, links again the systems that changed and swaps `Arc<Fleets>` in
`AppState`, apart from the planner generations; a request takes that `Arc` once.
The vehicles of a system are split by mode, by the rules of the zones for their
type and by the way they are given back. One that can be left anywhere or at a
station is in both groups, because a zone may close the streets around a station.
Which vertices the zones close is the slow part, so it is kept until the
`Arc<Zones>` or the area of the system changes. The area is the box around its
vehicles and stations, 1 km larger: when no zone says where the operator works, a
ride cannot end outside it. What can be taken now and what can be expected later
(only stations, whatever they have now) are separate groups.

`Fleets::direct` looks for the fastest trip with each mode. The time of the walk
minus 5 minutes, then of the best trip so far, bounds the search, and a group is
skipped when an end of the trip is out of its reach. A vehicle needs a range of
1.2 times the ride: the first search assumes the distance as the crow flies, and
when the vehicle it finds cannot do the real one, a new search leaves out those
with less range than that. The limits of each mode are in `fleets::usage`.

`Fleets::feeders` looks for the stops that a vehicle brings closer: within 15
minutes of the origin, or of the destination, with everything included. It keeps
the fastest vehicle for each stop, once of what is there now and once of what
can be expected later, and only where it takes 5 minutes less than the walk; a
stop too far to be walked to only has to be reached before one could walk there.
For the search over the timetable these are more access and egress stops
("`/plan`" below). `Fleets::feeder_trip` then finds the way of the few that are
used.

### Size and speed

North-east Italy (160 MB PBF, 15.7 M nodes, 26 125 linked stops), Apple M4 Max
with 14 cores, `examples/street_bench.rs`, best of 9 runs on a machine in use:

| Step | Result |
| --- | ---: |
| Load | 1.0 s, 461 MB of heap at the peak |
| Graph | 2.32 M vertices, 2.97 M edges, 232 MB |
| Stop linking, 313 014 transfers | 65 ms |
| Snap | p50 2 us, p95 6 us |
| Access stops within 1 km / 5 km | p50 8 us / 0.1 ms, p95 0.1 ms / 1.1 ms |
| Direct walk, 5 to 10 km / 15 to 19 km apart | p50 0.2 ms / 0.2 ms, p95 0.8 ms / 1.3 ms |
| Steps of a direct walk, up to 2 km / 5 to 10 km apart | p50 17 us / 48 us, p95 46 us / 111 us |

Shared vehicles in four towns (Bologna, Padova, Verona, Mestre), 1000 free
vehicles or 100 stations in each, p50 / p95 in milliseconds, medians of 9 runs
on a busy machine. Trips are 5 km long; access and egress reach every stop
within 15 minutes:

| Search | Bicycle | Kick scooter | Moped | Car |
| --- | ---: | ---: | ---: | ---: |
| Trip, left anywhere | 0.8 / 1.8 | 0.9 / 2.7 | 0.9 / 1.7 | 1.7 / 3.1 |
| Access, left anywhere | 0.4 / 1.1 | 0.3 / 1.1 | 2.0 / 3.8 | 2.3 / 4.5 |
| Egress, left anywhere | 1.0 / 2.7 | 1.0 / 3.3 | 3.3 / 5.9 | 3.5 / 6.0 |
| Trip, stations | 0.8 / 1.7 | 0.9 / 1.9 | 0.5 / 1.0 | 0.9 / 1.9 |
| Access, stations | 0.1 / 1.1 | 0.1 / 1.1 | 0.2 / 1.8 | 0.2 / 1.8 |
| Egress, stations | 0.1 / 1.1 | 0.1 / 1.1 | 0.2 / 1.8 | 0.2 / 1.8 |

Linking the vehicles of a fleet to the streets takes about 5 ms per 1000.
For seven public systems a refresh took 0.4 to 14 ms per system, and the first
one, which also lays the zones over the streets, 9 to 97 ms. Requests do not
wait for it.

Time of a `/plan` request without `sharing_modes`, with bicycles only and with
all four modes: the 10th percentile of 30 to 40 interleaved runs of each plan,
then the mean over the plans. The machine had a load average of 30 to 40:

| Plans | None | Bicycle | All four |
| --- | ---: | ---: | ---: |
| 9 in north-east Italy, ten graphs | 3.2 ms | 4.3 ms | 4.4 ms |
| Venezia to Lido, the slowest one there | 75.3 ms | 80.9 ms | 70.8 ms |
| 8 in and between four cities with shared vehicles, five graphs, at 08:00 | 8.8 ms | 13.4 ms | 13.3 ms |
| The same 8, leaving now (free vehicles too) | 8.0 ms | 12.6 ms | 13.7 ms |

A single plan can take more than twice as long. The worst one went from 0.4 to
5.2 ms: only a vehicle reaches a station there, so without one there is nothing
to search. Leaving now inside Milan went from 3.1 to 8.5 ms.

`walk_steps` does not change the time of a `/plan` request by more than the
noise (17 plans, 30 to 60 interleaved runs of each). It makes the answer
larger: in ten plans in the north-east by 28 % over gRPC, from 5.2 to 6.6 kB on
average, about 28 bytes per step, and by 36 % as JSON, from 20 to 27 kB. A walk
has 6 to 10 steps per kilometre in most towns and 17 in Venice.

The whole of Italy (651 MB PBF, 67.6 M nodes) takes 9.58 M vertices and 1.01
GB, with 3.1 GB of heap at the peak of the load. The load took 3.9 to 6.9 s in
eleven runs on the same busy machine. The resident memory of the process is
higher than the heap where the allocator keeps the freed load buffers, as on
macOS: 1.0 GB for north-east Italy and 4.2 GB for the whole of Italy.

## Startup and planner generations

`tm_core::start(config)` returns the `AppState` (loading) and spawns the
rebuild worker (`registry::run_worker`), the only task that builds planners:

1. The OSM extract is read once into an `Arc<StreetGraph>` shared by every
   planner generation; meanwhile the static graphs are fetched in parallel
   (required ones retried every 2 s forever, optional ones for at most
   `TM_OPTIONAL_GRAPH_WAIT_S`, then `unavailable` and listed in `/info`
   `unavailable_graphs`). A graph reporting a `feed_id` other than its
   configured id, or two graphs with one `feed_id`, still stops the core.
2. The first planner is built from the static graphs plus every graph that
   registered meanwhile, and swapped in: `/health` is `ok` from then on.
   With an empty static list the core stays `loading` until the first
   registered graph is built in.
3. Each registry change wakes the worker, which waits 500 ms more (a burst
   of registrations gives one rebuild), fetches the snapshots of the changed
   graphs in parallel (5 s timeout each), reuses the stored snapshots of the
   others, runs `Planner::build` on a blocking thread and swaps.

`AppState` holds the planner in an `RwLock<Option<Arc<Planner>>>`. Handlers
clone the `Arc` once per request, so a request runs entirely on the
generation it started with (old `StopIdx` and `GraphIdx` values included);
the old planner is dropped with its last request. Between generations the
`GraphClient` (same URL) and the calendar cache (same `feed_id` and
`feed_version`, `RegionalGraph.calendar` is an `Arc<Mutex<..>>`) carry over;
stop linking, transfers and adjacency are recomputed. Graph order, hence
`GraphIdx`, `/info` `feeds` and the plan timezone (the first graph's), is
static graphs in configuration order, then registered graphs in
first-registration order.

## Graph registration (`/admin/graphs`)

Contract: `docs/contracts.md` 3.5. The routes exist only with
`TM_REGISTER_TOKEN`; without it they answer 404 `not_found` like any unknown
path. Every request needs `Authorization: Bearer <token>` (401
`unauthorized` otherwise). They answer while the core is loading.

- `POST /admin/graphs` `{feed_id, url, feed_version}`: 400 on a bad body,
  `feed_id` slug or `url`; then `GET {url}/v1/feed` (502
  `graph_unavailable` if unreachable or non-2xx, 400 if its `feed_id` or
  `feed_version` differs). A new graph, a new `feed_version` or a `failed`
  (or `unavailable`) entry gives 202 `pending` and a rebuild; the same URL
  and version gives 200 with the entry's status (heartbeat). A known
  `feed_id` at another URL: 409 `conflict` if the old URL still serves it,
  else the URL is replaced (static entries stay static) and 202.
- `GET /admin/graphs`: `graphs_version` (0 before the first planner, +1 per
  swap) and every entry with `source`, `state`, `feed_version`,
  `registered_at`, `last_seen`, `error`.
- `DELETE /admin/graphs/{feed_id}`: 202 and a rebuild without it; 404 for
  an unknown id, 409 for a static graph.

A snapshot that cannot be fetched (or has an unknown timezone) marks only
its entry `failed`, with `error`; the entry keeps the snapshot it has in the
serving planner, if any. A build error keeps the serving planner and marks
the graphs whose new snapshot went into it `failed`. An `active` graph with
no stop linked to the street network gets
`error: "no stop linked to the street network"` and a warning in the log.
Removing the last graph leaves no planner: the core is `loading` again
until a graph registers.

```bash
TM_REGISTER_TOKEN=dev TM_GRAPHS=actv-aut=http://127.0.0.1:8081 cargo run -p tm-core
curl -s -H 'Authorization: Bearer dev' localhost:8080/admin/graphs
```

## `/plan` (M2)

1. Snap origin and destination, walk (Dijkstra) to the access and egress
   stops within `max_access_m` (request field, 100 to 5 000 m, default
   1 km), and the direct walk (A*, at most 5 km). Access/egress stops whose
   walk alone is as long as the direct walk are dropped: such journeys are
   never offered. With `from_place` or `to_place` all stops of that place
   (`StopSearch::place_of`) are access or egress stops with a walk of 0 m, whatever
   `max_access_m`, and they are dropped at the other end. With the same place at both
   ends the two lists are empty. All that follows, from the choice of the graphs to
   the alternatives, reads them.
2. Transit is skipped when no stop is near enough, or when the nearest
   access plus nearest egress walk is already as long as the direct walk
   (e.g. origin = destination).
3. `GET /v1/calendar?from=D-1&to=D` (or `D+1` when the search can go on after
   midnight), cached per date: no service on any of those days, no search.
   The graph itself folds the trips of `D-1` and `D+1` into the reference
   date `D`, so after-midnight trips need nothing more.
4. RAPTOR from the departure `t`, at most 11 rounds (10 transfers, fewer with
   `max_transfers`). Round `k`
   makes one `POST /v1/patterns-by-stops` with the stops marked in round
   `k-1` that were never requested and every pattern already held in
   `exclude_pattern_ids`; a round whose stops are all known makes no call. The
   window of the calls is 1.5 h plus the time of the trip at 30 km/h. An option
   that arrives after it could be beaten by a vehicle not loaded yet: then, or
   when nothing is found, one call per graph gets the missing hours for the
   stops asked so far and the search runs again. Then routes are scanned and walking transfers (precomputed
   at startup, 1 km) relaxed. A change takes 60 s plus the walk, whose stored
   duration is computed again from its length for a `walk_speed_mps`. The
   patterns of `avoid_modes` are left out when an answer is added to the
   `PatternStore`. Walk arrivals
   never prune rides, since the destination is only reached after a ride.
   Times are the best known ones (contract 2.11); the calls after a graph's
   first answer name its `realtime_version`, so one plan sees one state.
5. For each option of that search (Pareto set of arrival x transfers) a
   backward RAPTOR from its arrival gives its latest departure, over the
   patterns already held and only through stops that the forward search
   reached in time. The pair of searches then runs again from 2 minutes after
   the departure of the fastest option, for one later option each time, until
   `max_itineraries` are found; these ask the graphs only for stops not seen
   before, which are few because the first search goes on 20 minutes past its
   best arrival. An option has to save 2 minutes, by later departure plus earlier
   arrival, for every transfer it has more than another one, and arrives at
   most 30 minutes per transfer it spares after the fastest. All leave within
   `search_window_s` (request field, 30 min to 12 h, default 3 h); if none does
   and there is no direct walk, the next departures within 24 h are the answer.
   The direct walk
   takes a place when it is at most 2 km or first to arrive. Journeys walking
   at least as far as the direct walk are dropped.
   With `arrive_by` steps 4 and 5 run in a mirror: back from the destination
   at the requested arrival, then forward from each departure found.
6. With `leg_alternatives`, `alternatives.rs` lists for each ride the other trips
   of the `PatternStore` between the stops of the same two places (`StopSearch`), each
   train once ("One train in several feeds" below). It also marks a `tight_change`, with or without
   the option: only a change with little time to spare looks for the next
   departure.
7. One `POST /v1/trip-segments` for the rides of the kept itineraries and those
   other departures (geometry, real-time state and alerts),
   A* for the walk legs (timed with the search's walk durations, so legs
   stay contiguous).

With `on_board` the plan starts on a vehicle. `GET /v1/trips/{id}` gives its
stops, one more call asks for the patterns at those still ahead and at the one
before them (and another one at those behind, when nobody gets on any more), and
the run is taken out of its pattern, with its times, into one of its own. That
pattern begins at a stop index that no real stop has (`LinkedStops::vehicle`),
the only place the search starts from: staying on board, getting off and
changing are then a ride like any other. When the vehicle should already have
left its next stop, it is that much late from there on. If the run stayed in its
pattern too, a late vehicle could be overtaken by itself. The direct walk and
the later departures are left out: there is one departure. Of a train the stops
near its last one are asked for too: another feed or version can have it going on
("One train in several feeds" below).

With `sharing_modes`, step 1 also finds the fastest trip from door to door on a
shared vehicle of each mode, and the stops that one feeds ("Journeys on shared
vehicles" above). Their graphs count in the selection. The search from `t` runs
once more, before the others, with these stops next to those in walking
distance; all searches share the patterns fetched. It first guesses for each end
whether the journey is there within 30 minutes from now, and so what can be
taken. When it finds a journey that is there at another time, another search
takes what is there then, and when it finds nothing the other combinations have
their turn (`Planner::fed_options`, four searches at most); one for later starts
when the 30 minutes are over. The options that take a vehicle are offered on top of
`max_itineraries` when they save enough time (`fleets::saves_time`,
`Fed::spares_effort`). The searches on foot, and so their answers, are those of
a request without `sharing_modes`.

So `graph_calls` = rounds that met new stops + 1, plus 1 every time the window
of the timetable grows and 1 for the first plan of a date (per graph, with
several graphs). Each plan logs one info line:
`plan total_ms=.. graph_ms=.. graph_calls=.. rounds=.. itineraries=.. calls=calendar=0.5 patterns-by-stops=1.4 ...`
(per-call milliseconds; `RUST_LOG=tm_core=debug` adds search details).
Graph errors and timeouts answer 502 `graph_unavailable`.

## One train in several feeds

Feeds overlap: `sta` and `trenord` have trains that `trenitalia` has too, and
`italo` has several versions of a train with its connections. `same_train.rs` says
when two departures are one train, from what is there when the answer is put
together: nothing is merged and nothing is computed at startup. The number, the
minute, the station and the way have to agree (contract 3.6), because to hide a
train is worse than to show it twice.

- **Departures** (`list_trains_once` in `grpc/mobility.rs`): the graphs give the
  stops ahead of every train (contract 2.14), which tell a feed that ends at a
  border from a train that splits on the way. Times are those of the timetable: a
  delay is often known to one feed only.
- **Other departures of a ride** come from the feed of the ride, so only its
  versions are compared. Both go between the same places, and the number and the
  minute are enough.
- **Itineraries** (`drop_copies`): the search does not know of the same train in
  two feeds, and offers both when the walk or a delay makes one leave later, or
  a change from one to the other where the first ends. It goes on for one more
  option when the numbers of an option are those of another, or when the list ends
  with a train, whose better copy can be next. The choice is made on the legs, which
  have the timetable and the state in real time.
- **On board** (`RunOnBoard` in `raptor.rs`): the other versions of the train that
  the traveller is on are taken out of their patterns with its run, or the plan
  would say to get off and board the same train. One that goes on after the end of
  the run starts from the vehicle too, in a pattern of its own that nobody leaves
  before that end. It departs with the run, because the search prefers what departs
  later, and is at least as late. One that has only the end of the way is the last
  choice, and leaves its first stop when the others do: the run does not say how long
  the train stays where it ends.

A train stays twice when its feeds give it different numbers, as trains that
change their number at a border, or when the times of two versions are farther
apart. When only one copy is found by a search, it can be the one without real
time. When only the feed of the other version knows that the train on board is more
than two minutes late, that version stays a vehicle to change to.

## Following a journey

`RefreshItinerary` (contract 3.6) says how the rides of a chosen journey stand
now. It does not search: it asks for one trip per ride (`GET /v1/trips/{id}`), all
at once, and takes vehicles and alerts from the answers that `RealtimeService`
keeps for 10 s. One `patterns-by-stops` per graph follows when `alternatives` are
asked for, or when a change has less to spare than a risky one may have
(`tight_change`): then the next departure decides. Its rules are those of
`alternatives.rs`, so a refresh judges a change as a plan does. One more
`trip-segments` per graph tells which of the `alternatives` are live. With the
destination in the request, one A* for each stop of the last place gives the walk
from there. The journey is in the request, so nothing is kept between two calls, and
nothing of it is logged.

Median / 95th percentile of 200 calls as gRPC-web, with the client on the same
machine, five graphs with the live data of ACTV and Rome, median of three runs on an
Apple M4 Max with a load average of 28. Sizes are those of the messages, without
compression:

| Journey | Refresh | Size | With `alternatives` | Size | `GetTrip` of its rides |
| --- | ---: | ---: | ---: | ---: | ---: |
| A live bus with its position, 8 stops | 0.3 / 0.7 ms | 554 B | 0.3 / 0.5 ms | 1.4 kB | 2.0 kB |
| Tram and train, two feeds | 0.5 / 0.7 ms | 507 B | 0.5 / 0.7 ms | 2.2 kB | 4.4 kB |
| Two buses in Rome, one of them live, 14 stops | 0.4 / 0.5 ms | 826 B | 0.4 / 0.5 ms | 1.8 kB | 9.3 kB |
| A bus in a feed without real time, 10 stops | 0.2 / 0.3 ms | 431 B | 0.3 / 0.4 ms | 1.5 kB | 6.9 kB |

A request takes 87 to 314 bytes. On the same graphs 549 plans from on board a
running vehicle, in three runs, took 2.4 to 2.5 ms (median) and 12 to 16 ms (95th
percentile), with 10 to 11 graph calls each.

## Several graphs (M4a)

Per plan the core selects the graphs that can matter (endpoint graphs with
stops near the origin or destination, plus corridor graphs connected to them
by interchange walks), checks each one's calendar, and per RAPTOR round
sends one `patterns-by-stops` per graph with newly marked stops, all graphs
in parallel; then one `trip-segments` per graph. A failing graph is dropped
with a `warnings` entry; 502 only when no graph is left. Details, numbers and
limits: [`docs/interregional.md`](../docs/interregional.md).

Times and graph calls per plan on real data are in
[`docs/interregional.md`](../docs/interregional.md#measured-real-data), and
latency, throughput, startup and memory of a whole stack in
[`bench/results/results.md`](../bench/results/results.md).

## Reading graph answers

`cargo run --release -p tm-core --example ingest` times what the core does
with one `patterns-by-stops` answer: read it (validate rkyv, or parse JSON and
archive it), add it to the `PatternStore`, search over it. Median ms of 200
runs on an Apple M4 Max that was also running other builds, ACTV
`feed_version` e51d7f890eb9, 3 h window, stops spread over the feed:

| Stops | Patterns | Trips | rkyv: read | add | search | JSON: read | add | search |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 20 | 37 | 165 | 0.007 | 0.022 | 0.022 | 0.217 | 0.023 | 0.023 |
| 100 | 150 | 664 | 0.026 | 0.091 | 0.095 | 0.816 | 0.092 | 0.097 |
| 2 255 | 208 | 902 | 0.034 | 0.113 | 0.102 | 1.063 | 0.118 | 0.107 |

## Tests

`cargo test -p tm-core` uses `tests/fixtures/grid.osm.pbf` (generated from
`grid.osm`, see `tests/common/mod.rs`) and the mock graph.
`tests/plan_multi_graph.rs` runs three mock graphs (`mock_graph::multi_fixture`)
for the multi-graph behaviour, `tests/plan_registration.rs` the same graphs
registered at runtime against a core started with `tm_core::start` (swap
during a plan, removal, auth, synchronous checks, conflicts); `registry` has
unit tests for the entry transitions. `raptor` has
unit tests on hand-made patterns; `tests/plan_transit.rs` covers `/plan`
with transit (single ride, transfer with a walk, no service day,
after-midnight trip, per-request `search_window_s` and `max_access_m`,
origin = destination, 502 on graph failures). `tests/plan_oracle.rs` compares
`/plan` with a brute-force reference search on random networks: every
itinerary can be travelled, the earliest arrivals are there with their latest
departure, no journey beats a returned one, and every change is worth it, also
with fewer `max_transfers`, `avoid_modes` or another `walk_speed_mps`; the
same with `arrive_by`, seen in a mirror, and from on board a vehicle that is on
time or late.
`tests/grpc_api.rs` calls the gRPC
API on a real socket, natively and as gRPC-web; `tests/grpc_mobility.rs` walks the
mobility lists over three real graph services with small feeds and asks them
for the next departures, also at night, when the clock changes and while one of
them is down; `tests/stop_search.rs` finds places by name, town, area and stop;
`tests/grpc_realtime.rs` plans before and after a delay;
`tests/grpc_live_journey.rs` follows a journey through delays, canceled trips,
skipped stops and a graph that is down, and plans from on board.
`tests/times_of_places.rs` has a coach whose feed is in UTC and whose stops are in
three timezones: every answer has the offset at the stop.
`tests/same_train.rs` has a train in two feeds and in two versions, with and
without real time and from on board, and one that only shares its number.
`tests/walk_steps.rs` checks the steps of walks through a small quarter made by
hand (`quarter.osm.pbf`): turns, also just before a bridge or where a path
meets a street, a crossing with lights, bridges, underpasses with a lift or
along the same street, a square and a roundabout.
`tests/rental_trips.rs` checks the searches for shared vehicles in hand-made
towns (oneways, cycleways, steps, zones, stations) and against an exhaustive
search in random ones. `tests/plan_sharing.rs` runs `Plan` with shared vehicles
from the GBFS documents of two operators to the legs, over the streets of
`town.osm.pbf`: from door to door, to and from a coach, now, later, with
`arrive_by` and while the clocks change, and that what a journey takes is there
when it comes. The A* vs Dijkstra checks on the real extract, on foot and with
every vehicle, are opt-in:
`cargo test --release -p tm-core --test real_extract -- --ignored --nocapture`
(`TM_OSM_PATH` names another extract), and so is the interregional end-to-end
test above. `examples/street_bench.rs` times the street network alone, in
process: load, stop linking, snaps, access searches, direct walks with their steps
and journeys on shared vehicles, with the heap they use. It takes an extract and the
`GET /v1/stops` answers of the graphs:

```bash
curl -s localhost:8081/v1/stops > stops.json
cargo run --release -p tm-core --example street_bench -- data/osm/region-walk.osm.pbf stops.json
```
