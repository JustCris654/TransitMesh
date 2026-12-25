# Architecture

Combining streets and timetables in a single routing graph makes regional searches fast, but a new timetable can require a rebuild of the entire graph. Separate regional planners avoid that cost at the expense of journeys across regional boundaries.

TransitMesh separates street routing and journey search from timetable storage. One service, the **core**, manages the streets and runs the search. Each **graph** serves one timetable dataset, or **feed**, in a separate process. The core knows where the stops are across all feeds and requests the relevant trips as the search progresses.

![The core links stops from all feeds to the street network, computes walking transfers and searches across networks. Each graph serves one timetable and its real-time updates.](../images/architecture.svg)

## One core, many graphs

Operators update their timetables independently, often every few weeks. Street maps may need updating only a few times a year. Each graph holds the data that changes together for one feed, including the calendar, route geometry and real-time updates. Graphs need no knowledge of each other. Stop IDs need only be unique within a feed because the core identifies a stop by its feed and stop ID.

Operators can deploy graphs near their data and share them among cores. A small urban feed can load in milliseconds. In the [guide deployment](../deploy.md), the Longwy graph used 10 MB after the example request. The figures published on 25 December 2026 used release builds in Linux containers. The host hardware and build revision were not recorded.

If a graph fails during a search or exceeds the 5-second timeout, the core continues with the remaining graphs and reports the failure in `warnings`. If all queried graphs fail, the core returns an error.

Each additional network requires a process to manage. A plan can also involve dozens of network calls in place of memory reads. Deploying the services in the same data centre limits latency, and [batching timetable queries](#timetable-queries-by-round) limits the number and size of requests.

## Streets and search in the core

A walking path between stops can connect networks whose operators publish no common transfer information. When the core builds a planner, it links stops to nearby streets and computes walking transfers within and between feeds, up to 1 km by default. The search then treats a transfer between operators like any other transfer.

The core never reads a timetable file. Its index of stops, routes and transfers stays small relative to the street network even with 44 feeds, and needs no entry per scheduled trip.

Each core must hold the entire street network in memory. In the [street network benchmark](../../core/README.md#size-and-speed) published on 23 December 2026, the core used 4.2 GB on macOS for an extract with 67.6 million nodes. The core loads streets once at startup, so a map update requires a restart.

See [Streets and vehicles](streets.md) and [Timetables and real-time updates](graphs.md) for the two data models.

## Timetable queries by round

RAPTOR searches in rounds. The first round finds stops reachable with one transit leg, the second considers journeys with two legs, and so on. Before each round the core requests patterns serving newly reached stops in the schedule window. A pattern groups trips that serve the same stops without overtaking.

The core queries graphs in parallel, usually with one pattern request per graph per round. It splits larger stop lists into batches. Each response covers the whole pattern for the requested interval, so the core can reuse it at other stops and in later rounds.

![The core queries the bus graph in round one, both graphs in round two and the rail graph in round three. A walk connects the village bus to the train into the city. No further transfer improves the arrival time.](../images/rounds.svg)

A search usually needs only a fraction of the available timetables. In the ten-feed [Docker benchmark](../../bench/results/results.md) published on 23 December 2026, median p50 latency across the test pairs was about 5 ms on an Apple M4 Max. These measurements predate the search and timetable optimisations in #75 and #77.

Graphs build patterns and the core computes walking transfers. This precomputation took milliseconds to seconds in the [published tests](performance.md). Neither service precomputes journeys. Algorithms that precompute shortcuts can answer faster, but minutes or hours of preprocessing may need repeating after each timetable update. TransitMesh also limits queries to networks near the origin and destination and connected networks in a corridor between them. This heuristic can miss journeys that require a long detour.

[Search algorithm](search.md) describes the rounds. [Journey search in motion](plan-in-motion.md) illustrates them with recorded requests.

## Graph registration

A graph can register its feed ID, address and version with the core at startup. The core retrieves the stops and links them to the street network. A new feed version triggers a reload. On shutdown the graph unregisters from cores that accepted its registration and have not since rejected it.

Registration lets operators add networks without maintaining a central configuration file. Graphs repeat the request every 30 seconds by default, so a core can reconstruct its in-memory registry after a restart.

Anyone with the registration token can introduce a network into the search. The core must also tolerate stale registrations. It cannot distinguish a crash from a transient network failure, so an unresponsive graph stays registered until it returns or an operator removes it.

## Immutable planner generations

A planner holds the stop index across all feeds, walking transfers, graph adjacency and graph clients. When a graph joins, leaves or changes timetable, the core builds a new planner while the current one continues to serve requests.

![The core serves requests with planner 1 while building planner 2. Requests already in progress finish on planner 1. New requests use planner 2 after the swap.](../images/generations.svg)

The core holds the planner lock only long enough to copy or replace a reference. Each request uses the same generation throughout, so a rebuild cannot invalidate its stop indices. The core also replaces shared vehicle snapshots atomically, as each graph does with its real-time overlay.

Successive planners coexist in memory until the last request releases the old generation. They share the street network. The core waits half a second to batch registrations before it fetches data and builds the next planner. [Graph registration and hot reload](hot-reload.md) explains the timing and failure cases.

## Real-time overlays

Each graph keeps its published timetable intact. If a delay changes a trip's times, the graph hides that trip on the affected service date and includes it in a separate pattern with predicted times.

![Buses are scheduled for 8:10, 8:20 and 8:30. The 8:10 bus is delayed until 8:24. The search uses the updated departure order of 8:20, 8:24 and 8:30.](../images/realtime.svg)

The search can use the same algorithm for scheduled and updated trips. When predictions expire, scheduled times remain available. The core requests the same overlay version throughout a search, subject to the graph's retention limit.

Matching updates to the timetable can be ambiguous. If the source uses unfamiliar trip IDs, the graph applies an update to a scheduled trip only if the other identifiers resolve to a unique match. See the [real-time matching and retention rules](graphs.md#real-time).

## Traveller privacy

The core retains no per-request journey data after sending a response. It has no accounts or sessions. Logs include timings and call counts and exclude trips, stops, parking locations and positions from requests.

Any core behind a load balancer can handle the next request. The app must retain the selected itinerary and any parked vehicle location, send the relevant details with each refresh and poll for delays. The core sends no notifications.

## Repository layout

- `core/` contains the [street network, search and client APIs](../../core/README.md).
- `graph/` contains the [GTFS, NeTEx, GTFS Realtime and SIRI importers and query handlers](../../graph/README.md).
- `contract/` defines the [HTTP API types](../contracts.md) for both services.
- `proto/` defines the [gRPC API](../api.md) for clients.
- `web/` contains the [web app](../../web/README.md).
- `bench/` contains the [benchmark and its results](../../bench/README.md).
- `feeds/` and `scripts/` provide the [multi-network examples](../../feeds/README.md).
- `docs/` contains the documentation and `site/` builds the site.

See [`AGENTS.md`](../../AGENTS.md) for build and test commands and changes that require coordinated edits.
