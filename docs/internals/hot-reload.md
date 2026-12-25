# Graph registration and hot reload

The core can add a graph, replace its timetable or remove it while requests are in progress. A graph serves one timetable dataset (feed). The core links stops across feeds and uses those links to plan journeys. See the [guide](../index.md#add-a-network-while-the-core-runs) for commands and section 3.5 of the [API contract](../contracts.md#35-graph-registration-admingraphs) for registration requests and responses.

## Planner generations

Each `Planner` holds a common index of stops across all feeds, links to the street network, walking transfers, graph adjacency and a client for each graph. These structures remain fixed for the lifetime of the planner.

The core holds a reference to the current planner. Each request copies that reference once. While the current planner serves requests, the core builds the next generation and then replaces the reference in a single operation.

- Requests already in progress finish on their original generation. Subsequent requests use the new generation.
- The core releases the old planner when the last reference to it disappears.
- Stop and graph indices are valid only within a generation. Never reuse them across requests.

Generations can coexist without duplicating the street network, the largest data structure in memory. The core loads it once at startup and shares it across all planners.

## Registration and batching

![The graph registers its feed ID, URL and version. The core verifies the feed, returns "pending", batches registrations for half a second, fetches stops and routes, then builds and activates the new planner. By default the graph sends a heartbeat every 30 seconds. On shutdown it unregisters from cores that accepted its registration and have not since rejected it.](../images/registration.svg)

The graph sends only its identity, version and address. The core verifies the feed at that address and retrieves its data through the same API it uses for planning. This keeps registration requests small and checks that the core can reach the graph.

A single worker serialises rebuilds. It waits half a second after the first change so that graphs starting together can share a rebuild. The worker fetches snapshots of new or changed feeds in parallel. For unchanged graphs it reuses snapshots, clients and cached calendar data.

On 29 November 2026 a release build on an Intel Core Ultra 9 185H linked 6,738 stops and computed 27,152 walking transfers in 34 ms. MOM Treviso and Trenitalia Veneto registered with a core already serving ACTV. Activation took 0.54 s from registration, mostly the batching delay. The exact build revision was not recorded.

## Registry updates

| Event | Registry entry | Core action |
| --- | --- | --- |
| First registration | Unknown `feed_id` | Append the graph and rebuild the planner. |
| Orderly shutdown | `DELETE` for a registered graph | Remove the graph and rebuild. |
| Restart with a new file after removal | Unknown `feed_id` | Append the graph at the end of the list and rebuild. |
| Restart with a new file after a crash | Known `feed_id` with a different `feed_version` | Refresh the snapshot and rebuild without changing the order. |
| Core restart | Unknown `feed_id` on the next heartbeat from a registered graph | Register the graph again and rebuild. |

Graphs repeat registration every 30 seconds by default. These heartbeats reconstruct the registry after a core restart, so the core needs no persistent list of registrations.

A missed heartbeat does not remove a graph. The core cannot distinguish a crash from a temporary network failure. Requests that need an unresponsive graph follow the [graph failure rules](search.md#graph-failures) until it recovers. If you retire a registered graph permanently, remove it with `DELETE /admin/graphs/{feed_id}`.

## Conflicting feed IDs

If a graph registers a known `feed_id` at a different address, the core probes the previous address. If that address still serves the feed, the core returns `conflict`. This prevents accidental replacement of a live graph. Otherwise the core accepts the new address as a move.

## Static graphs

Static graphs configured through `TM_GRAPHS` share the registry and rebuild worker with registered graphs. The core handles them differently in four respects.

- At startup the core waits for every required graph. It waits up to `TM_OPTIONAL_GRAPH_WAIT_S` for optional graphs and excludes missing ones until they respond.
- The registration API cannot remove a static graph.
- Static graphs need not register. The core checks each `feed_version` every 10 seconds and queues a reload when the version changes. Until the rebuild completes, a plan can combine new trips with the stops and validity dates of the previous version.
- The core lists static graphs in configuration order, then registered graphs in order of first registration. The first graph supplies the planning time zone.

`GET /admin/graphs` lists all graphs with their state: `pending`, `active`, `failed` with a reason, or `unavailable`. A failed reload leaves the serving planner in place.

## Access control

The core exposes the three admin endpoints only when `TM_REGISTER_TOKEN` is non-empty. Otherwise they behave like unknown paths. The core compares the token in the `Authorization` header in constant time. Registration uses plain HTTP, so keep it on a private network.

## Limitations

- Registration cannot extend street coverage. The core accepts a feed outside the street network but reports `no stop linked to the street network` if it cannot link any stops.
- A graph cannot supply trips to new searches while it restarts.
- A `DELETE` identifies the feed, not the process. A graph unregisters only from cores that accepted its registration and have not since rejected a heartbeat with a 4xx response. If another process has taken over the feed ID, the old process can still remove its replacement until the replacement's next heartbeat.
- When the last graph leaves, the core reports `loading` until another planner is ready.
