# TransitMesh vs OpenTripPlanner

A reproducible comparison of TransitMesh (core + 3 graph services) with one OpenTripPlanner (OTP)
graph built from **exactly the same inputs**. Results and the numbers behind the PR description are in
[`results/results.md`](results/results.md), chart in [`results/latency.png`](results/latency.png).

OTP version: **2.10.0** (GitHub release of 2026-09-09, the latest stable `v2.10.0`; image
`opentripplanner/opentripplanner:2.10.0`, Java 25). The Docker `latest` tag is 2.11.0 snapshot builds, not a release.

## Same data

| Input | File | TransitMesh | OTP |
| --- | --- | --- | --- |
| Street map | `data/osm/region-walk.osm.pbf` (37.5 MB, `highway=*` ways only) | `TM_OSM_PATH` in `docker-compose.yml` | `osm` in `otp/build-config.json` |
| ACTV | `data/gtfs/actv_aut.zip` | `graph-actv` | `transitFeeds` |
| MOM Treviso | `data/gtfs/mom_treviso.zip` | `graph-mom` | `transitFeeds` |
| Trenitalia (clipped to Veneto) | `data/gtfs/trenitalia_veneto.zip` | `graph-tren` | `transitFeeds` |

Nothing else is loaded (no elevation, no other OSM, no realtime, no NeTEx).

## Settings kept comparable

| | TransitMesh | OTP (`otp/router-config.json`, variant A) |
| --- | --- | --- |
| Search | `2026-11-30T08:00:00+01:00`, `max_itineraries: 5` | `planConnection`, `earliestDeparture` the same, `first: 5` |
| Walk speed | 1.3 m/s flat | `walk.speed` 1.3 (nominal; OTP adds time for stairs, crossings, signals) |
| Max access/egress walk | 1000 m | `accessEgress.maxDuration` PT16M40S (OTP limits by time, 1000 s is about 1 km at OTP's effective ~1.07 m/s) |
| Max walking transfer | 500 m same graph, 600 m between graphs | `maxTransferDuration` PT10M (precomputed in the graph, again a time limit) |
| Min transfer time | 60 s | `transferSlack` PT1M |
| Search window | trips in the next 3 h | OTP computes it (default, dynamic) |
| Itineraries | at most 5, Pareto on (arrival, transfers) | `numItineraries` 5 (OTP's own default is 50) |

OTP **variant B** (`otp-b/`, port 8091) is the same graph with a walk speed of 1.55 m/s, which gives an
effective 1.30 m/s (measured over all walk legs), i.e. the speed TM assumes, and a 770 s access/egress limit.
Variant A is OTP as a user would run it; B removes the walking-speed difference from the comparison.

## Run it

Needs Docker, `data/` from `scripts/fetch-data.sh`, Node >= 22.18 (runs the TypeScript directly, no install),
and the TransitMesh stack up (`docker compose up -d`, core on :8080). From the repo root:

```bash
# 1. OTP: build the graph (also measures time, peak RSS, graph size) and start it on :8090, then variant B on :8091
bench/otp-compare/measure-otp.sh | tee bench/otp-compare/results/otp-lifecycle-1.json
docker compose -f bench/otp-compare/docker-compose.otp.yml up -d otp-b

# 2. TransitMesh startup/RSS, on a private copy of the stack (the running one is not touched)
bench/otp-compare/measure-tm.sh > bench/otp-compare/results/tm-lifecycle.json

# 3. Queries: quality, latency (N=30 per pair after warm-up), concurrent load (4 and 16 clients, 20 s each)
node bench/otp-compare/bench.ts --runs 30 --warmup 50 --conc 4,16 --conc-seconds 20

# 4. Tables (+ chart if matplotlib is installed) from results/*.json
python3 bench/otp-compare/report.py
```

`OTP_BUILD_XMX` (default 4g) and `OTP_XMX` (default 3g) cap the OTP heap. `measure-otp.sh` can be repeated
(`otp-lifecycle-N.json`, `report.py` takes the median).

## Files

- `otp/build-config.json`, `otp/router-config.json`: OTP configuration (variant A). `otp-b/`: variant B.
- `docker-compose.otp.yml`: `otp-build` (profile `build`), `otp` (:8090), `otp-b` (:8091).
- `bench.ts`, `pairs.ts`: the query benchmark and the ten OD pairs.
- `measure-otp.sh`, `measure-tm.sh`, `lib.sh`: build/startup/RSS measurement (RSS is `VmRSS` / `VmHWM` of the container's processes).
- `report.py`: results tables and chart. `notes.md`: the written findings that go into `results.md`.
- `results/`: raw JSON of the run behind the published numbers.

## Read the numbers with care

The two systems do different jobs. See the caveats in `results/results.md`: TM is a prototype that plans over
a pre-built walking graph with a flat walking speed and a fixed 3 h window and returns a Pareto set; OTP routes on
the full street graph with stairs, crossing and signal costs, adds an itinerary filter chain and a GraphQL layer.
The benchmark client runs on the same 8-core box as both servers.
