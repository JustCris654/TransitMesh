# tm-graph

Regional graph service of the TransitMesh MVP: loads one GTFS feed and
answers the transit data questions of [`docs/contracts.md`](../docs/contracts.md)
section 2. No street data, no search.

## Run

```bash
scripts/fetch-data.sh                        # or just download data/gtfs/actv_aut.zip
cargo run --release -p tm-graph              # 0.0.0.0:8081, data/gtfs/actv_aut.zip
cargo run --release -p tm-graph -- --port 9081 --gtfs path/to/feed.zip
```

| Flag | Env | Default |
| --- | --- | --- |
| `--addr HOST:PORT` | `TM_GRAPH_ADDR` | `0.0.0.0:8081` |
| `--port PORT` (overrides only the port) | | |
| `--gtfs PATH` (zip, or a directory of `.txt` files) | `TM_GTFS_PATH` | `data/gtfs/actv_aut.zip` |
| `--feed-id ID` | `TM_FEED_ID` | `actv-aut` |
| `--name NAME` | `TM_FEED_NAME` | preset for the feed id |
| `--licence-name NAME` | `TM_FEED_LICENCE_NAME` | preset |
| `--licence-url URL` | `TM_FEED_LICENCE_URL` | preset |
| `--attribution TEXT` | `TM_FEED_ATTRIBUTION` | preset |
| `--register-url URL[,URL..]` | `TM_REGISTER_URL` | disabled |
| `--advertise-url URL` | `TM_ADVERTISE_URL` | bind URL, wildcard hosts become 127.0.0.1 |
| `--register-interval-s N` | `TM_REGISTER_INTERVAL_S` | 30 seconds (1..=3600) |
| | `TM_REGISTER_TOKEN` | unset |

`--feed-id` selects built-in name and licence texts for `actv-aut`,
`mom-treviso` and `trenitalia-veneto` (`FeedMeta::preset`); any other id gets
the ACTV texts unless overridden. Several regional graphs are just several
processes, one feed each (`docs/interregional.md`):

```bash
cargo run --release -p tm-graph -- --port 8082 --gtfs data/gtfs/mom_treviso.zip --feed-id mom-treviso
cargo run --release -p tm-graph -- --port 8083 --gtfs data/gtfs/trenitalia_veneto.zip --feed-id trenitalia-veneto
```

Flags win over env vars. `RUST_LOG=tm_graph=debug` logs every request with
its latency. The port is bound before loading, so `/health` says `loading`
(and `/v1/*` answers 503 `not_ready`) until the feed is in memory. A feed that
fails to load exits the process with status 1.

## Registration

Set `TM_REGISTER_TOKEN` to the core’s shared secret. On the same host, run:

```bash
cargo run -p tm-graph -- --register-url http://127.0.0.1:8080
```

Once ready, the graph registers with each configured core and repeats the request
as a heartbeat. On SIGINT or SIGTERM it attempts to remove its registration.
Core URLs require plain HTTP. In containers, set `--advertise-url` to an address
reachable from the core. See [graph registration](../docs/graph-registration.md).

## Endpoints

`GET /health`, `GET /v1/feed`, `GET /v1/stops[?bbox=]`, `GET /v1/routes`,
`GET /v1/calendar?from=[&to=]`, `POST /v1/patterns-by-stops`,
`POST /v1/trip-segments`. Every error, including unknown paths and wrong
methods (404 `not_found`), has the contract's JSON error body.

Bodies are JSON by default. A client with the same rkyv schema can ask for
binary answers and send binary requests (contract 1.3): the `WireFormat` and
`WireBody` extractors and the `WireResponse` answer of `tm_contract::http` do
the negotiation for every handler in `src/api.rs`. A POST body is parsed as
JSON unless its `Content-Type` is `application/x-rkyv`.

## How it works

- `src/gtfs.rs`: zip or directory source, streaming CSV with named columns
  (BOM and whitespace tolerant), time/date/colour parsing.
- `src/feed.rs`: loads the tables (shapes on a second thread), names a trip
  without `trip_headsign` after its `stop_headsign` when that is the same along
  the whole trip, resolves each
  trip's stop times (sorted by `stop_sequence`, missing times interpolated,
  times that go back by up to 5 minutes clamped, trips that go back further
  dropped), groups trips by `(route_id, stop sequence,
  boarding and alighting restrictions)` and splits each group into the fewest greedy lanes in which no trip overtakes
  another. Lanes compare arrivals and departures at every stop, and also
  compare each trip with the others shifted by ±24 h, because a response
  mixes trips of `date - 1`, `date` and `date + 1`. Times are stored
  row-major per pattern; patterns are indexed by stop.
- `src/calendar.rs`: active services per date from `calendar.txt` plus
  `calendar_dates.txt` (either may be missing; MOM Treviso has only
  `calendar_dates.txt`). `valid_from`/`valid_to` are the first and last dates
  on which a service with at least one trip runs; dates before the feed's
  `feed_start_date` do not count (some feeds park unused services in 1970).
- `src/query.rs`: one function per endpoint. Per pattern and service date,
  trip rows are cut with two binary searches (first departure `<= to`,
  running max of last arrival `>= from`), then filtered by active service.
- `src/geometry.rs`: cuts the shape by `shape_dist_traveled` when the trip's
  stop times and the shape both have it and it leads within 500 m of every stop
  of the trip (in some feeds the two are in different units), else projects the
  stops onto the shape in order (earliest pass within 50 m of the closest). A
  ride with a stop more than 500 m from the shape, or no shape, gives straight
  lines and `from_shape: false`.
- `pattern_id` is `{route_id}:{n}`, numbered per route in a deterministic
  order (direction, first departure, `trip_id`).

## Tests

`cargo test -p tm-graph` runs unit tests, the endpoint tests in
`tests/fixture.rs` against the hand-written feed in `tests/fixtures/tiny`
(see its README), and `tests/actv_smoke.rs` against `data/gtfs/actv_aut.zip`
(or `TM_GTFS_PATH`), which is skipped when the file is absent. The smoke test
also checks the contract's ACTV examples when the zip is the one they came
from. In a debug build it spends about 20 s loading the real feed.
`tests/regional_smoke.rs` (ignored) loads the real MOM Treviso feed
(`calendar_dates.txt` only; 4 358 stops, 1 185 patterns, 0.5 s) and the
clipped Trenitalia Veneto feed (150 stations, 379 patterns, 0.1 s):
`cargo test --release -p tm-graph --test regional_smoke -- --ignored --nocapture`.
Routes carry `agency_name` from `agency.txt`.

## Performance (ACTV)

`cargo run --release -p tm-graph --example bench` measures in process, without
HTTP: the query, then its answer written and read as JSON and as rkyv (reading
rkyv is its validation). Median ms of 200 runs on an Apple M4 Max that was
also running other builds, `feed_version` e51d7f890eb9, Monday 2026-12-07,
stops nearest to Mestre station:

| Case | Patterns | Query | JSON write / read | JSON | rkyv write / read | rkyv |
| --- | --- | --- | --- | --- | --- | --- |
| 20 stops, 07:00 + 2 h | 55 | 0.06 | 0.09 / 0.25 | 115 kB | 0.01 / 0.009 | 80 kB |
| 50 stops, 07:00 + 2 h | 86 | 0.10 | 0.13 / 0.38 | 174 kB | 0.02 / 0.014 | 121 kB |
| 100 stops, 07:00 + 2 h | 89 | 0.11 | 0.13 / 0.38 | 176 kB | 0.02 / 0.014 | 122 kB |
| 100 stops, 07:00 + 3 h | 92 | 0.12 | 0.17 / 0.46 | 219 kB | 0.02 / 0.015 | 150 kB |
| Round 2: 829 stops, 89 excluded, 3 h | 131 | 0.30 | 0.15 / 0.46 | 196 kB | 0.03 / 0.018 | 137 kB |
| All 2 255 stops, 3 h | 242 | 0.72 | 0.35 / 1.05 | 467 kB | 0.06 / 0.039 | 322 kB |
| `trip-segments`, 20 full-length trips | | 0.65 | 0.25 / 0.84 | 288 kB | 0.01 / 0.002 | 213 kB |

The numbers below are from a 4-core cloud VM with `feed_version` f38f3460291c
and JSON bodies.

Over HTTP on loopback (curl, release server) the 20 to 100 stop cases take
1.0 to 1.6 ms p50. `trip-segments` for 20 full-length trips takes 1.6 ms.
Startup to ready is about 1.6 s; RSS is about 68 MB once loaded (peak 175 MB
while loading; freed load buffers are returned to the OS with `malloc_trim`).
The feed has 64 166 trips in 744 distinct stop sequences, which become 745
patterns.

## M2 real-data numbers

ACTV zip `f38f3460291c`, release build. Each latency is the median of 20
sequential HTTP/1.1 requests after three warm-ups on one persistent connection,
timed through reading the last response byte. Client JSON decoding is outside
the timer. Measured first over two local OS pipes (the thread's sandbox had no TCP),
then re-run by the orchestrator over TCP loopback with
`python3 graph/examples/bench_http.py 127.0.0.1:8081` against the release
server (TCP medians in brackets).

| Request | 2 h median | 4 h median |
| --- | ---: | ---: |
| 50 stops | 0.92 ms (0.85) | 1.17 ms (1.08) |
| 200 stops | 1.40 ms (1.19) | 1.75 ms (1.63) |
| 500 stops | 1.77 ms (1.82) | 1.94 ms (1.90) |

The windows start at 07:00 on Monday 2026-11-30. Stops are the nearest boarding
locations to Mestre station (45.4826, 12.2316), with no excluded patterns.
The 500-stop, 4 h response was 462,832 bytes. Ten full-length segments (first
trip of each of the first ten patterns in the 50-stop, 2 h response) took
**1.13 ms** (TCP 1.25 ms) for 127,990 bytes.

| Calendar date | Active service | Trips |
| --- | --- | ---: |
| Mon 2026-11-30 | AUT_798_6B1601_000 | 4,571 |
| Sun 2026-12-06 | AUT_798_6B1606_000 | 2,252 |
| Fri 2026-12-25 | AUT_798_6B1609_000 | 1,433 |

All three dates were in range. The counts match `trips.txt` for the active
services. Christmas removes the usual Friday service and adds the holiday
service in `calendar_dates.txt`.

- At Mestre Centro and Venezia Corsia platforms, Monday 24:00–25:00 and
  Tuesday 00:00–01:00 returned the same 23 Monday trips. Every arrival and
  departure shifted by exactly −86,400 seconds. For example,
  `AUT_ACTV_798_2052` runs 23:55–24:09 in the source and spans −300 to 540
  on Tuesday's clock.
- Mestre Centro B4 (stop 458) served 12 patterns intersecting Monday 07:00–09:00.
- T1 trip `AUT_ACTV_798_3262` (indices 1–13) returned 213 coordinates and
  bus 12L trip `AUT_ACTV_798_926` (indices 1–10) returned 201. Both returned
  the requested stop slice and exact stop endpoints. Every interior coordinate
  occurred in order on the trip's GTFS shape, and both reported `from_shape: true`.
- The graph loader reads GTFS only. Segment geometry comes from GTFS shape
  vertices and stop coordinates. The `tm-graph` dependency tree contains no
  OSM reader or street-routing engine.
