# Graph self-registration (hot add of graphs)

Status: phase 1 implemented (contract section 3.5). Written 2026-11-28
against `master` at `7938ff7` (M4a interregional core, three graphs).

## Goal

A `tm-graph` process that starts after the core announces itself to the
core. The core fetches its data, links its stops, rebuilds its planner
state in the background and, from then on, uses the new graph in `/plan`,
`/stops` and `/info`. No core restart.

Same mechanism, same code path:

- a graph restarted on a new GTFS (new `feed_version`) is picked up with its
  new stops;
- a graph shut down cleanly is removed;
- a static optional graph that missed the startup deadline can be attached
  later (phase 2).

Non-goals: changing the street network at runtime (the OSM extract stays
fixed for the life of the core process), service discovery systems,
multi-core consensus.

## Today

From `docs/interregional.md` and `core/src/planner.rs`:

- The graph list comes from `TM_GRAPH_URL`, `TM_GRAPHS` or `TM_GRAPHS_FILE`
  and is fixed at startup.
- `Planner::load` reads the OSM extract and fetches every graph snapshot
  (`/v1/feed`, `/v1/stops`, `/v1/routes`) in parallel, then `Planner::build`
  numbers all stops into one global `StopIdx` space, snaps them to the
  street network and precomputes transfers (500 m within a graph, 600 m
  across graphs) and the graph adjacency.
- `AppState` holds the planner in a `OnceLock<Arc<Planner>>`: set once,
  never replaced. Each request clones the `Arc` and works on that snapshot.
- `Planner` owns the `StreetGraph` by value (most of the 531 MB RSS on the
  region data).
- Optional graphs that miss `TM_OPTIONAL_GRAPH_WAIT_S` stay out until
  restart. A graph that changes `feed_version` only logs
  `graph feed_version changed; restart the core to reload stops`.

The planner state is immutable and indexed globally, so adding a graph is
a rebuild of everything except the street network. The design keeps that
property: rebuild a new `Planner` next to the old one and swap it
atomically.

## Overview

```
tm-graph (new, :8084)                     tm-core
  |  load GTFS, /health "ok"
  |-- POST /admin/graphs ---------------->  check token, body
  |   {feed_id, url, feed_version}          GET {url}/v1/feed (sync check)
  |<-- 202 {status: "pending"} -----------  queue a registry change
  |                                         rebuild worker:
  |<-- GET /v1/feed, /v1/stops, /v1/routes   fetch snapshot
  |                                           Planner::build (shared street)
  |                                           swap Arc<Planner>
  |                                         /plan now uses the new graph
  |-- POST /admin/graphs (every 30 s) ---->  same feed_version: 200 "active"
  ...
  |-- DELETE /admin/graphs/{feed_id} ---->  on clean shutdown: rebuild without it
```

The registration carries only identity: `feed_id`, the URL the core must
call, and `feed_version`. The core then pulls everything else through the
existing graph API. Reasons:

- one source of truth: the graph API (contract section 2) already defines
  feed metadata, stops and routes, and `fetch_graph_snapshot` already reads
  them;
- the pull proves the advertised URL is reachable from the core, which the
  core needs for every plan anyway;
- the registration body stays small and stable.

## Graph side

### Configuration

| Flag | Env | Default | Meaning |
| --- | --- | --- | --- |
| `--register-url URL` | `TM_REGISTER_URL` | unset | Core base URL. Comma-separated for several cores. Unset: no registration, the graph behaves as today. |
| `--advertise-url URL` | `TM_ADVERTISE_URL` | from the bind address | URL the core must use to reach this graph. Default `http://{host}:{port}` of `--addr`, with `0.0.0.0` and `[::]` replaced by `127.0.0.1` (right for one host; containers must set it, for example `http://graph-mom:8082`). |
| `--register-interval-s N` | `TM_REGISTER_INTERVAL_S` | `30` | Heartbeat period. |
| | `TM_REGISTER_TOKEN` | unset | Shared secret sent as `Authorization: Bearer`. Env only, so it stays out of the process list. |

### Behaviour

1. Registration starts only after `Feed::load` succeeds (`/health` is
   `"ok"`). A graph never announces itself while it would answer 503.
2. First `POST /admin/graphs`. On a network error or a 5xx, retry with
   backoff 1, 2, 4, ... seconds, capped at the heartbeat period, logging a
   warning each time.
3. After a 2xx, re-send the same `POST` every `TM_REGISTER_INTERVAL_S` as a
   heartbeat. The heartbeat makes registration survive a core restart (the
   core keeps the registry in memory only) and a lost first request.
4. A 4xx (`unauthorized`, `invalid_request`, `conflict`) is a configuration
   error: log it at error level with the core's message and keep retrying
   at the heartbeat period, so fixing the core side needs no graph
   restart. The graph never exits because of registration.
5. On SIGINT or SIGTERM (SIGTERM is new: `docker stop` sends it), send
   `DELETE /admin/graphs/{feed_id}` to every core, best effort with a 2 s
   timeout, then stop the server. A crash sends nothing: the core keeps the
   graph and the existing per-plan failure handling drops it with a
   `graph_unavailable` warning while it is down.

### Implementation notes

- New module `graph/src/register.rs`, one tokio task per core URL, spawned
  by `main.rs` after the feed is set.
- HTTP client: `hyper`, `hyper-util` and `http-body-util`, the same crates
  and versions `tm-core` already uses, so `Cargo.lock` gains no new package
  and stays on the 1.83 MSRV.
- The registration types live in `tm-contract` (below), shared by both
  sides.

## Registration API (core)

New core API section 3.5. Admin endpoints are not used by the web app.

| Method | Path | Purpose |
| --- | --- | --- |
| POST | `/admin/graphs` | Register a graph, or heartbeat an already registered one. |
| GET | `/admin/graphs` | The registry: every graph the core knows, static or registered, with its state. |
| DELETE | `/admin/graphs/{feed_id}` | Remove a registered graph. |

### Authentication

`TM_REGISTER_TOKEN` on the core enables the three endpoints. Unset, they
answer 404 `not_found` exactly like an unknown path, so the feature is off
by default and an existing deployment does not grow an open admin surface.
Requests must send `Authorization: Bearer <token>`; a missing or wrong
token answers 401 `unauthorized`. The comparison is constant-time.

The global CORS layer allows only the `content-type` request header, so a
browser cannot send the `Authorization` header cross-origin. The Vite dev
server proxies only `/plan`, `/info`, `/stops` and `/health`, never
`/admin`.

### `POST /admin/graphs`

Request:

```json
{
  "feed_id": "mom-treviso",
  "url": "http://127.0.0.1:8082",
  "feed_version": "a1b2c3d4e5f6"
}
```

Synchronous checks, in order, before answering:

1. Token (401), JSON shape (400 `invalid_request`), `feed_id` is a slug and
   `url` an `http`/`https` base URL (same rules as `GraphSpec` parsing in
   `core/src/config.rs`, 400).
2. `GET {url}/v1/feed` with the graph timeout (5 s). No answer or non-2xx:
   502 `graph_unavailable` (the core cannot reach the URL it was given). A
   different `feed_id` or `feed_version` than the body: 400
   `invalid_request`.
3. Conflicts on `feed_id` (the registry key):
   - unknown id: new entry, state `pending`;
   - known id, same `url`, same `feed_version`: heartbeat, update
     `last_seen`, answer 200 `active` (or the current state if a rebuild
     is still pending);
   - known id, same `url`, new `feed_version`: the graph reloaded its GTFS,
     state `pending`, rebuild;
   - known id, different `url`: if the graph at the old URL still answers
     `/v1/feed` with the same `feed_id`, answer 409 `conflict` (two live
     processes claim one feed; note that `--feed-id` defaults to
     `actv-aut`, so a misconfigured graph would otherwise hijack ACTV);
     if the old URL is down, the graph moved: replace the URL, state
     `pending`.

The rest (snapshot fetch, linking, swap) runs in the background, so the
handler answers in milliseconds even when the rebuild takes seconds.

Response, 202 when a change is queued, 200 when nothing changes:

```json
{
  "feed_id": "mom-treviso",
  "status": "pending",
  "graphs_version": 3
}
```

`status` is `pending` (a rebuild including this change is queued or
running) or `active` (the graph is in the current planner with this URL
and version). `graphs_version` is the version of the planner currently
serving requests; it increases by one at each swap. A client that needs to
wait for the graph polls `GET /admin/graphs` until the entry is `active`
(tests do this).

Registration is accepted while the core is still loading the OSM extract.
The change waits in the registry and goes into the first planner build.

### `GET /admin/graphs`

```json
{
  "graphs_version": 4,
  "graphs": [
    {
      "feed_id": "actv-aut",
      "url": "http://127.0.0.1:8081",
      "source": "static",
      "state": "active",
      "feed_version": "f38f3460291c",
      "registered_at": null,
      "last_seen": "2026-11-28T10:00:02Z",
      "error": null
    },
    {
      "feed_id": "mom-treviso",
      "url": "http://127.0.0.1:8082",
      "source": "registered",
      "state": "active",
      "feed_version": "a1b2c3d4e5f6",
      "registered_at": "2026-11-28T10:00:05Z",
      "last_seen": "2026-11-28T10:00:35Z",
      "error": null
    }
  ]
}
```

- `source`: `static` (from `TM_GRAPH_URL` / `TM_GRAPHS` / `TM_GRAPHS_FILE`)
  or `registered`.
- `state`: `pending`, `active`, `failed` (the last snapshot fetch or build
  for this entry failed; `error` says why; the previous planner keeps
  serving and the next heartbeat retries), `unavailable` (static optional
  graph that did not answer at startup).
- Order: static graphs in configuration order, then registered graphs in
  first-registration order. This is also the `GraphIdx` order in the
  planner and the order of `/info` `feeds`.

### `DELETE /admin/graphs/{feed_id}`

Removes a registered graph: 202 with the same body as `POST` (`status`
`pending`), then a rebuild without it. Unknown id: 404 `not_found`. A
static graph: 409 `conflict` (static graphs are configuration; change the
configuration and restart to drop one).

### New error codes

Additive to `ErrorCode` and section 1.1: `unauthorized` (401, core) and
`conflict` (409, core).

## Core side

### Shared street network

`Planner.street` becomes `Arc<StreetGraph>`. The street network is built
once at startup and shared by every planner generation, so a rebuild never
re-reads the PBF and never doubles the biggest allocation. All existing
uses go through `&StreetGraph` and keep working through `Deref`.

### Swappable planner

`AppState` changes from `OnceLock<Arc<Planner>>` to
`RwLock<Option<Arc<Planner>>>` (std, no new dependency). Handlers take the
read lock only to clone the `Arc`, then release it. The swap takes the
write lock only to replace the `Arc`. Consequences:

- a request runs entirely on the planner generation it started with; a
  plan in flight during a swap finishes on the old graphs, with the old
  `StopIdx` and `GraphIdx` values, and never mixes generations;
- the old planner is dropped when its last request ends;
- `/health` is `"ok"` once the first planner is set, as today.

### Registry and rebuild worker

`core/src/registry.rs` (new):

- `Registry`: `feed_id -> Entry { url, source, state, feed_version,
  registered_at, last_seen, error, seq, snapshot: Option<Arc<GraphSnapshot>> }`
  behind a `Mutex`, plus `graphs_version`. Static graphs are entries with
  `source: static`, created from the config at startup.
- Admin handlers validate, update the registry, and send a wake-up on a
  `tokio::sync::mpsc` channel (or a `Notify`).
- One rebuild worker task, started by `main.rs`. It waits for the street
  network, then loops:
  1. wait for a wake-up, then 500 ms more to coalesce bursts (three graphs
     starting together cause one rebuild, not three);
  2. fetch snapshots for `pending` entries in parallel
     (`fetch_graph_snapshot`, same 5 s timeout), keep the stored snapshots
     of unchanged entries (no refetch);
  3. `Planner::build` on a blocking thread with the shared street and the
     snapshots of all entries that have one, in registry order;
  4. on success, swap the planner, increase `graphs_version`, mark the
     entries `active`; on failure of one graph's snapshot, mark only that
     entry `failed` and build without it; on a build error, keep the old
     planner and mark the changed entries `failed`.
- Only the worker builds planners, so rebuilds never run concurrently.

### What carries over between generations

- `GraphClient` of unchanged graphs (keeps the HTTP connection pool).
- The per-graph calendar cache: `RegionalGraph.calendar` becomes
  `Arc<Mutex<..>>` and is reused when `(feed_id, feed_version)` is
  unchanged, so a rebuild does not make the next plan of every graph pay a
  `GET /v1/calendar` again.
- Nothing else: `LinkedStops`, transfers and adjacency are recomputed.

### Plan timezone

Unchanged rule: the timezone of the first graph in order. Static graphs
come first, so a deployment with one static graph keeps a stable plan
timezone whatever registers later. With no static graph, the first
registered graph sets it. A registered graph in another timezone uses the
existing per-date clock offset.

### Startup without static graphs

Today the config rejects an empty graph list. New rule: an empty list is
valid when `TM_REGISTER_TOKEN` is set. The core then loads the OSM extract,
answers `/health` `"loading"` and `/plan` 503 `not_ready` until the first
registered graph is built in, then `"ok"`. With static graphs, required
ones still block readiness exactly as today.

### Coverage limit

The street network is fixed. A registered graph whose stops fall outside
the OSM extract gets no linked stops: it is accepted, but its entry gets
`error: "no stop linked to the street network"` and a warning in the log,
and `/info` shows `stop_count: 0`. Covering a new area still needs a larger
extract and a core restart.

## Web

Attribution is a licence obligation. `useInfo` fetches `/info` once, so a
feed registered later would be used in itineraries without its credit
line. Change: the web refetches `/info` when a `/plan` or `/stops` response
contains a `feed_id` that is not in its current `feeds`, and shows the
result only after the refetch (or with a generic credit while it runs).
No contract change is needed for this. A removed graph leaves its credit
line until the next refetch, which over-attributes and is harmless.

## Contract changes

Following the rule in `CLAUDE.md`, together:

1. `docs/contracts.md`: section 3.5 with the three endpoints and example
   blocks `core.admin.register.request`, `core.admin.register.response`,
   `core.admin.graphs.response`; the two error codes in 1.1; the new env
   vars in 1.2 (core: `TM_REGISTER_TOKEN`; graph: `TM_REGISTER_URL`,
   `TM_ADVERTISE_URL`, `TM_REGISTER_INTERVAL_S`, `TM_REGISTER_TOKEN`); in 3.2,
   `feeds` is "one entry per active graph" and can change between calls.
2. `contract/src/admin.rs` (new): `RegisterRequest`, `RegisterResponse`,
   `RegistryResponse`, `RegistryEntry`, `GraphSource`, `RegistryState`;
   `ErrorCode::Unauthorized`, `ErrorCode::Conflict`. New example names in
   `EXPECTED_EXAMPLES` in `contract/tests/doc_examples.rs`.
3. `web/src/api/contract.ts`: only the two new error codes (the web does
   not call admin endpoints).

All additive: an old graph without registration works with a new core, a
new graph without `TM_REGISTER_URL` works with an old core.

## Running it

Same host, core first, graphs whenever:

```bash
TM_REGISTER_TOKEN=dev TM_OSM_PATH=data/osm/region-walk.osm.pbf \
  TM_GRAPHS=actv-aut=http://127.0.0.1:8081 target/release/tm-core &
target/release/tm-graph --port 8081 --feed-id actv-aut &
TM_REGISTER_TOKEN=dev target/release/tm-graph --port 8082 \
  --gtfs data/gtfs/mom_treviso.zip --feed-id mom-treviso \
  --register-url http://127.0.0.1:8080 &
curl -s -H 'Authorization: Bearer dev' localhost:8080/admin/graphs
```

Docker Compose: each graph service gets `TM_REGISTER_URL:
http://core:8080`, `TM_ADVERTISE_URL: http://graph-mom:8082` and the token;
the core no longer needs `depends_on` on the graphs, and a new feed is a
new service (`docker compose up -d graph-new`) with no core restart.
The committed `docker-compose.yml` (generated from `feeds/catalog.json` by
`scripts/feeds.py compose`, nord-est milestone 3) does not do this: it keeps
the static `TM_GRAPHS` list as the source of truth and `depends_on` every
graph. Registration stays an opt-in for a hand-written override file.

## Cost

To measure when implemented (release, same 4-core VM as the README
numbers), on the region data with a graph registered after startup:

- rebuild time: snapshot fetch plus `Planner::build`. The startup figure
  (core ready about 4.1 s after start, of which 1.8 s is the street graph)
  suggests about 2 s for linking 6 738 stops and 27 152 transfers;
- peak RSS during the rebuild (old and new `LinkedStops` side by side, one
  shared street network);
- plan latency during a rebuild (`rayon` linking competes for the cores
  with plans; if it hurts, cap the rebuild's thread pool);
- heartbeat cost: one `GET /v1/feed` per graph per 30 s.

Record the numbers in `docs/interregional.md` and `core/README.md` with
date, data version and hardware.

First measurement (phase 1, 2026-11-29, details in
`docs/interregional.md`): a rebuild with the three real graphs links 6 738
stops and 27 152 transfers in 34 ms on a 22-thread laptop, so the swap is
dominated by the 500 ms coalescing delay; the incremental append of phase 3
is not needed at this size.

## Tests

- Contract: the new example blocks round-trip (`doc_examples.rs`).
- Core unit (`registry`): new entry, heartbeat, new `feed_version`, URL
  conflict with a live old URL (409), URL takeover with a dead old URL,
  delete of a static graph (409), coalescing of three registrations into
  one rebuild, order static then registered.
- Core integration with `mock_graph::multi_fixture`: core with one static
  graph; register the second with `POST`; poll `GET /admin/graphs` until
  `active`; a plan that must change graph (bus then rail) now succeeds and
  `/info` lists both feeds; a plan in flight during the swap (mock graph
  with an artificial delay) completes on the old generation; `DELETE`
  removes the graph; no token configured gives 404, wrong token 401; core
  with an empty static list becomes ready on the first registration.
- Graph: `register.rs` against a fake core (axum router recording calls):
  first call only after the feed is loaded, backoff on 503, heartbeat
  period, `DELETE` on shutdown, advertise URL default.
- Web: unknown `feed_id` in a plan triggers an `/info` refetch (vitest,
  mock client).
- Real data, ignored: `interregional_real` variant that starts the core with
  `actv-aut` only and registers MOM and Trenitalia, then runs the same
  reference trips; prints the rebuild timings.

## Phases

1. Core: shared street, swappable planner, registry, rebuild worker, the
   three admin endpoints, token. Graph: registration task, heartbeat,
   SIGTERM handling, deregistration. Contract and docs. Web: `/info`
   refetch on unknown feed.
2. Same path for existing cases: background re-attach of static optional
   graphs (retry every 30 s instead of giving up at
   `TM_OPTIONAL_GRAPH_WAIT_S`); a plan that sees a changed `feed_version`
   queues a refresh of that graph instead of only logging; optional lease
   (`TM_GRAPH_LEASE_S`, default off) that removes a registered graph not
   heard from for that long.
3. Only if the measured rebuild is too slow: incremental append. A new
   graph's stops go at the end of the `StopIdx` space, so existing indices
   stay valid; snap only the new stops, run the transfer Dijkstra only from
   them, and add the reverse transfers to old stops by symmetry (walks are
   symmetric, see `LinkedStops::walks_from`). Removal and replacement stay
   full rebuilds.

## Alternatives considered

- **Core watches `TM_GRAPHS_FILE`** and reloads on change. No graph change,
  but someone must edit the file; it does not give "a graph that starts
  is used".
- **Graph pushes its full snapshot** (stops, routes) in the registration
  body. Duplicates the graph API, makes the body large (MOM has 4 358
  stops), and does not prove the core can reach the graph.
- **Mutate the planner in place** under a lock. Blocks plans during the
  relink, and index shifts would break plans in flight. Rebuild and swap is
  simpler and keeps the planner immutable.
- **External service discovery** (Consul, Kubernetes endpoints). Too much
  for a prototype; a sidecar could later call the same admin endpoint.

## Open questions

- Persist the registry to disk so a restarted core knows registered graphs
  before their next heartbeat? Proposed: no, the heartbeat recovers within
  30 s and avoids stale state.
- Lease expiry on by default? Proposed: off; the per-plan failure handling
  already copes with a dead graph, and expiry would remove a graph during a
  short network hiccup.
- Should a registered graph with zero linked stops be rejected (4xx)
  instead of accepted with an error? Proposed: accept, so `GET
  /admin/graphs` shows why it is useless.
