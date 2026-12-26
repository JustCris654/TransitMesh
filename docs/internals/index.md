# Architecture

Most journey planners combine the streets and all timetables in a single routing graph. This works well for one region, but the graph grows with every network and a new timetable requires a rebuild. Separate regional planners avoid that cost at the expense of journeys across regional boundaries.

TransitMesh separates street routing and journey search from timetable storage. The **core** manages the streets and runs the search. Each **graph** serves one timetable dataset, or **feed**, in a separate process. The core knows where the stops are across all feeds and requests the relevant trips as the search progresses.

![The core links stops from all feeds to the street network, computes walking transfers and searches across networks. Each graph serves one timetable and its real-time updates.](../images/architecture.svg)

## One core, many graphs

Data that changes together belongs in the same process. Operators update their timetables independently, often every few weeks. Street maps may need updating only a few times a year. Each graph therefore holds everything that belongs to one feed: the timetable, calendar, route geometry and real-time updates. Graphs need no knowledge of each other. Stop IDs need only be unique within a feed because the core identifies a stop by its feed and stop ID.

This makes a network cheap to add and safe to lose. The timetable of a town loads in milliseconds and its graph uses [10 MB of memory](../deploy.md#memory-and-scaling). Graphs can run on several machines, close to their data, and several cores can share them.

If a graph fails or takes more than 5 seconds to respond, the core plans with the remaining graphs and reports the failure in `warnings`. It returns an error only if all queried graphs fail.

Each additional network requires a process to manage. A plan can also involve dozens of network calls in place of memory reads. Deploying the services in the same data centre limits latency, and [batching timetable queries](#timetable-queries-by-round) limits the number and size of requests.

## Streets and search in the core

The streets between their stops are what connects two networks. The core therefore holds the streets, and only the core can search across networks. When it builds a planner, it links stops to nearby streets and computes walking transfers within and between feeds, up to 1 km by default. Operators need not publish any common transfer information. The search treats a transfer between operators like any other transfer.

The core never reads a timetable file. Its index of stops, routes and transfers stays small relative to the street network even with 44 feeds, and needs no entry per scheduled trip.

Each core must hold the entire street network in memory. In the [street network benchmark](../../core/README.md#size-and-speed) published on 23 December 2026, the core used 4.2 GB on macOS for an extract with 67.6 million nodes. The core loads streets once at startup, so a map update requires a restart.

See [Streets and vehicles](streets.md) and [Timetables and real-time updates](graphs.md) for the two data models.

## Timetable queries by round

RAPTOR searches in rounds. The first round finds stops reachable with one transit leg, the second considers journeys with two legs, and so on. Rounds suit a timetable held in other processes. Before each round the core knows which stops it has just reached, so it can request all the patterns that serve them in the schedule window at once. A pattern groups trips that serve the same sequence of stops without overtaking.

The core queries graphs in parallel, usually with one pattern request per graph per round. It splits larger stop lists into batches. Each response covers the whole pattern for the requested interval, so the core can reuse it at other stops and in later rounds.

![The core queries the bus graph in round one, both graphs in round two and the rail graph in round three. A walk connects the village bus to the train into the city. No further transfer improves the arrival time.](../images/rounds.svg)

A search loads only the small part of the timetables that it needs, and graphs outside its area receive no request. With ten feeds the [median latency](../../bench/results/results.md) was about 5 ms (23 December 2026, Apple M4 Max, before #75 and #77).

Graphs build patterns and the core computes walking transfers. This precomputation took milliseconds to seconds in the [published tests](performance.md). Neither service precomputes journeys, so a new timetable is available almost as soon as it has loaded. Algorithms that precompute shortcuts answer faster, but each timetable update invalidates minutes or hours of preprocessing. To keep the number of requests low, the core queries only the networks near the origin and destination and connected networks in a corridor between them. This heuristic can miss journeys that require a long detour.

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

Matching updates to the timetable can be ambiguous. If the source uses unfamiliar trip IDs, the graph applies an update only if the other information identifies a unique trip, and omits it otherwise. See the [real-time overlay and retention rules](graphs.md#real-time).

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
