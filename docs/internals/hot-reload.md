# Networks at run time

A graph can join a running core, come back with a new timetable, or leave, and no plan is dropped for it. This page says how. [Use TransitMesh](../index.md#add-and-update-networks-while-it-runs) has the commands, section 3.5 of the [API contract](../contracts.md#35-graph-registration-admingraphs) the calls with all their answers.

## One picture at a time

Everything that a plan needs about the networks is in one object, the `Planner`: the stops of all networks in one numbering, each linked to its street, the walks between them, which networks touch, and a client for each graph. It never changes once it is built.

The core holds a pointer to the current planner. A request takes a copy of the pointer when it starts and uses only that. To change anything the core builds a new planner next to the old one and swaps the pointer:

- a plan under way finishes on the planner that it started with, and new ones use the next;
- the old planner goes away with its last request;
- a number for a stop means something only inside one planner, so nothing of a planner is ever kept across requests.

The streets are the largest thing in memory and do not depend on the networks. They are loaded once and shared by all planners, so a new planner costs only the stops and the walks.

## How a graph joins

```text
graph                                      core
  |  reads its timetable
  |-- POST /admin/graphs ----------------->  checks the secret
  |   feed_id, url, feed_version             asks {url}/v1/feed: is it really there?
  |<-- 202 pending -----------------------   wakes the worker
  |                                          waits 500 ms for others
  |<-- GET /v1/feed, /v1/stops, /v1/routes   fetches what changed
  |                                          builds the planner, swaps it
  |-- POST /admin/graphs, every 30 s ----->  the same version: 200 active
  |-- DELETE /admin/graphs/{feed_id} ----->  at a clean stop: builds without it
```

The registration only says who the graph is and where. The core fetches the rest itself, through the calls that it needs for planning anyway. That keeps the message small and proves that the address works from where the core is.

One worker builds planners, so two builds never run at once. It waits half a second after the first message, because a stack that starts brings many graphs together and one build is enough for them all. Then it fetches the stops of the networks that are new or changed, in parallel, keeps those of the others, and also keeps their connections and what they said about their service days.

With the three feeds of Venice, Treviso and the railway of Veneto the core linked 6,738 stops and 27,152 walks in 34 ms (November 2026, on a laptop with an Intel Core Ultra 9 185H). A new network is in use 0.54 s after it has registered, and most of that is the wait.

## What can happen

| What happens | What the core sees | What it does |
| --- | --- | --- |
| A new graph starts | An unknown `feed_id` | Builds with it |
| A graph stops cleanly | `DELETE` | Builds without it |
| It starts again, on a new file | An unknown `feed_id` | Builds with it, last in the order |
| It crashed, and starts again on a new file | A known `feed_id`, another `feed_version` | Fetches its stops again, builds |
| The core restarts | An unknown `feed_id`, at the next sign of life | Builds with it |

The last case is why the core writes no list to disk. The graphs repeat their registration every 30 seconds, so the list fills by itself and nothing stale survives a restart.

A graph that crashes sends nothing. It stays in the list, and every plan finds it silent and [goes on without it](search.md#when-a-network-does-not-answer) until it is back. It is not dropped after some time, on purpose: a short trouble of the network would then remove graphs that are well. `DELETE /admin/graphs/{feed_id}` removes one that will not come back.

## Two graphs with one name

If a known `feed_id` registers from another address, the core asks the old address first. If that one still answers for the feed, the new one gets the error `conflict`, so a graph started by mistake with the wrong name cannot take the place of the right one. If the old address is silent, the graph has moved and the core takes the new address.

## Graphs from the configuration

A graph of the `TM_GRAPHS` list and one that registers end up in the same registry, and the same worker builds with both. They differ at the edges:

- the core is not ready before every graph of the list has answered. Those marked optional are waited for up to `TM_OPTIONAL_GRAPH_WAIT_S`, then left out until they answer;
- a graph of the list cannot be removed by a call;
- a graph of the list does not have to register. The core asks each one for its `feed_version` every 10 seconds and does the rest as if the graph had registered, so one that restarts on a new file is built in again. Until then plans use its new trips with its old stops and dates;
- the graphs of the list come first in the order of the networks. The time zone of the first is the one of the core.

`GET /admin/graphs` shows all of them with their state: `pending`, `active`, `failed` with the reason, or `unavailable`. A graph that fails to load does not touch the planner that is serving.

## Safety

The three calls exist only when the core has a secret in `TM_REGISTER_TOKEN`. Without one they answer like an address that does not exist. The secret goes in the `Authorization` header and is compared in constant time. It travels in plain HTTP, so registration belongs on a private network.

## Limits

- The streets stay as they were loaded. A network outside them is accepted, but none of its stops can be linked, and its entry says `no stop linked to the street network`.
- While a graph restarts, its network is missing from new plans.
- A `DELETE` does not say which process it comes from. When a graph that got `conflict` stops, it removes the entry of the right one, which is back with its next sign of life, up to 30 seconds later.
- A core whose last network leaves is `loading` again until one comes.
