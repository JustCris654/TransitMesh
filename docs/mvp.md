# TransitMesh MVP: summary

Record of the first milestone (November 2026). What the project does today is in
the [README](../README.md), its current numbers in
[`bench/results/results.md`](../bench/results/results.md).

## What was built

- **M0**: the API contract ([`contracts.md`](contracts.md)), the `tm-contract`
  crate with serde types checked against every JSON example, and
  `scripts/fetch-data.sh` (ACTV GTFS and Geofabrik OSM, clipped).
- **M1**: `graph/` serves GTFS queries (feed, stops, routes, calendar,
  patterns-by-stops, trip-segments); `core/` builds the OSM walk network,
  links stops and answers `/plan` with walking; `web/` is a MapLibre planner
  with a mock mode.
- **M2**: RAPTOR in the core over patterns fetched from the graph; real-data
  validation of the graph; itinerary assembly with shapes.
- **M3**: `scripts/dev.sh`, the docker-compose setup, README and this page.

## Architecture

```
web (Vite, :5173) --Plan---> core (:8080) --patterns-by-stops--> graph (:8081)
                              street map + RAPTOR                GTFS only
```

The core owns the street map (OSM walk graph, stop linking, access, egress and
transfer walks) and runs RAPTOR; it never reads GTFS. The graph holds one
GTFS feed and no street data. Each RAPTOR round makes one batched
`POST /v1/patterns-by-stops` for the stops newly marked in the previous round
(patterns already held are excluded), so a plan needs about 4 to 5 graph calls
plus one `trip-segments` call for the final legs and one `calendar` call per
date.

## Measured numbers

Real ACTV feed (`f38f3460291c`: 2 230 stops, 96 routes, 64 166 trips), release
builds on a 4-core VM.

| What | Result |
| --- | --- |
| Graph startup to ready | about 1.6 s, RSS about 68 MB |
| Core startup to ready | about 0.3 s |
| `/plan`, Mestre station to Piazzale Roma, 08:00 (first request) | 10 ms total, 3 ms in 4 graph calls, 4 rounds |
| `/plan`, warm repeats at 08:00 | p95 10 to 12 ms |
| First plan after startup (3 pairs, first request) | 10 to 21 ms |
| Graph `patterns-by-stops`, 50 stops, 2 h | 0.92 ms median (0.85 ms over TCP) |
| Graph `patterns-by-stops`, 500 stops, 4 h | 1.94 ms median, 463 kB response |
| Graph `trip-segments`, 10 full trips | 1.13 ms (1.25 ms over TCP) |

## Stubbed or out of scope

The MVP itself had one feed (ACTV bus and tram) and one graph; planning across
several regional graphs (ACTV, MOM Treviso, Trenitalia Veneto) is now done, see
[`interregional.md`](interregional.md). Still out: vaporetto, real-time, fares,
accessibility, cycling; no authentication or HTTPS; the three-graph
docker-compose setup has been built and run (see the README); the web mock is a
fixture.

## Next steps

- Publish the container images (compose tested on 2026-11-28).
- Add the vaporetto feed (`actv_nav.zip`) as a second graph or merged feed.
- ~~Several regional graphs behind the core, with cross-region transfers.~~ Done, see [`interregional.md`](interregional.md).
- Real-time updates (GTFS-RT) and cache invalidation on `feed_version`.
- Tighten walking (stairs, bridges) and use a routable tile source.
