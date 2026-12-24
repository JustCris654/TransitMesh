# How TransitMesh is built

Many journey planners merge streets and timetables into one large graph before they serve anybody. For one region that works well. As the area grows it gets heavy, because every new timetable means building everything again. One planner per region avoids that, but then somebody has to stitch the answers together at the borders, and the best journey is often one that crosses them.

TransitMesh divides the work differently: the streets and the search are in one process, and each timetable is in a process of its own.

![The core holds streets, stops and the search. It asks each graph, one per timetable, for the lines it needs, and clients talk only to the core](../images/architecture.svg)

- **The core** (`tm-core`) owns the streets of OpenStreetMap. It knows where the stops of all networks are and which of them are within a walk of each other, and it runs every search. It never opens a timetable.
- **A graph** (`tm-graph`) owns one timetable, GTFS or NeTEx, and answers questions about it: which lines stop here in the next hours, on which days does this service run, what does the way of this trip look like. It has no streets, runs no search and does not know that other graphs exist.
- **The clients** talk to the core only. The [web app](../../web/README.md) is one of them.

"Graph" is the name of a process here: one `tm-graph` with one timetable.

## One plan, step by step

[A plan in motion](plan-in-motion.md) plays three recorded plans. In words:

1. **On the streets.** The core finds the streets next to the origin and the destination, and every stop within a walk of either.
2. **Which networks.** The networks of these stops take part. So do networks between the two places that can be reached from them on foot. All others hear nothing of this plan.
3. **Which day.** The core asks each of them whether it has service on the day, and remembers the answer for the next plans.
4. **Round after round.** In the first round the core asks for the lines that stop near the origin, and rides them. That reaches new stops. In the second round it asks for the lines at those, and so on: after round *k* it knows the earliest arrival at every stop with at most *k* rides. The questions of one round go out together, one for each network that has new stops.
5. **Back again.** From each arrival found the same search runs backward, to find the latest departure that still makes it. This asks nobody, because the core has all the lines by now.
6. **Later departures.** The two searches repeat from just after the best departure. Most lines are there already, and the core asks only about stops that it has not met before.
7. **The way on the map.** Only for the rides of the answer the core asks for the shape, the delays and the alerts.

[The search](search.md) has the rules and the limits of each step.

## Why it works well

**No borders in the search.** The core numbers the stops of all networks through and knows the walks between them. Changing from a bus of one operator to a train of another is like any other change. The graphs do not have to agree on anything, not even on ids: a stop is always meant together with its network.

**Little is asked for.** A search that crosses half a region needs a small part of its timetables, and gets it in a few questions, because everything that a round needs from one network is one request. A line once fetched is good for the rest of the plan. Over ten networks a plan takes about 5 ms in the median of the [benchmark](../../bench/results/results.md), and the longest trips 12 to 22 ms.

**Nothing is prepared in advance.** The algorithm, RAPTOR, reads plain timetables. Faster ones exist, but they need minutes to hours of preparation after every change. Here a graph reads its file in seconds and is ready, and a real-time delay is only another timetable.

**Networks come and go.** The core plans on an immutable picture of the world. When a network appears, changes or leaves, it builds a new picture next to the old one and swaps them; a plan under way finishes on the one it started with. [Networks at run time](hot-reload.md) says how.

**A failure stays small.** If a graph crashes or takes longer than 5 seconds, the plan goes on without it and says so in its `warnings`. There is an error only when no network is left.

**It does not know its users.** Nothing about a request is kept, and the logs hold no trip, stop or position. A client that follows a journey sends the journey with every call.

## Who holds what

| In the core | In each graph |
| --- | --- |
| The streets: junctions, edges, who may use them, names | Stops, lines, trips and times of one feed |
| The stops of all networks, each linked to its street | Lines grouped into patterns in which no trip overtakes another |
| The walks between stops up to 1 km apart | The calendar: which services run on which day |
| Names and places, for the search of stops | The shapes of the trips |
| Which networks touch each other | Delays, cancelled and added trips, alerts, vehicles |
| Shared vehicles, read live | |

In between is a small HTTP API. Its bodies are JSON, or a binary form that is read in place without decoding when both sides have the same version of it. The [API contract](../contracts.md) describes both APIs. Its JSON examples are checked against the Rust types by a test.

## What is in the repository

| Directory | Contents |
| --- | --- |
| `core/` | The core, its street network, search and APIs. [README](../../core/README.md) |
| `graph/` | The graph: readers of GTFS, NeTEx, GTFS Realtime and SIRI. [README](../../graph/README.md) |
| `contract/` | The types of the HTTP APIs, shared by both |
| `proto/` | The gRPC API |
| `web/` | The web app. [README](../../web/README.md) |
| `feeds/`, `scripts/` | The catalogs of open feeds, and what turns them into data and Compose files. [Feeds](../feeds.md) |
| `bench/` | The benchmark and its results. [README](../../bench/README.md) |
| `docs/`, `site/` | These pages, and the small program that makes the site from them |

To change something, start with [`AGENTS.md`](../../AGENTS.md): it has the commands for building and testing, and the changes that touch several places at once. The [design decisions](decisions.md) say what else was possible and why it is as it is.
