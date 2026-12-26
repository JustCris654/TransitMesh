# TransitMesh benchmark

Use the benchmark to measure startup time, memory, latency, throughput and itinerary quality on a running TransitMesh deployment, or to compare two builds. The report [`results/results.md`](results/results.md) and chart [`results/latency.png`](results/latency.png) cover the ten feeds in `feeds/catalog.json` running in Docker. The startup and memory tests use the three Veneto feeds. The measurements date from 23 December 2026 and predate the search and timetable optimisations in #75 and #77.

Run the client on the same machine as the services. Install Python 3 and Node >= 22.18. Node runs the TypeScript files directly. The client needs no package installation.

## Workload and metrics

- **34 origin-destination pairs.** The first 10 in [`pairs.ts`](pairs.ts) use the three Veneto feeds. The remaining cases require the north-east Italy deployment (`feeds/catalog.json`). They cover urban journeys in Venezia, Bologna and Trento, long interregional journeys, duplicate train listings, rural routes, night departures, short distances and gaps in service. The benchmark reports rejected requests separately and excludes those pairs from timing. This can happen when a smaller deployment lacks street coverage.
- **Itineraries.** One request per pair measures earliest arrival, duration, transfers, walking distance and the number of dominated itineraries. An itinerary dominates another if it departs no earlier, arrives no later and requires no more transfers. For identical results on all three criteria, only the first counts as undominated. The comparison excludes direct walks.
- **Latency.** A single client measures p50 and p95 per pair. The core's `timing` field supplies total time, wall time waiting for graphs, graph calls and RAPTOR rounds.
- **Throughput.** Concurrent clients cycle through the pairs at two load levels, 4 and 16 clients.
- **Startup and memory.** Separate scripts measure time to readiness and resident set size (RSS).

| Parameter | Default |
| --- | --- |
| Departure | `2026-12-16T08:00:00+01:00` (Wednesday), subject to per-pair date and time overrides |
| Maximum itineraries | `5` |
| Walking speed, regardless of gradient | `1.3 m/s` |
| Maximum access or egress walk | `1000 m` |
| Maximum walking transfer | `1000 m` |
| Minimum transfer time | `60 s` in addition to the walk |
| Departure window | `3 h` from the requested time |

Choose dates within the validity periods of the relevant feeds. In the published dataset the ferry feed (`actv-nav`) starts on 2026-12-24, so both ferry cases use 2027-01-07.

## Compare two builds

Run each build in turn with the same data. Set `START` and `STOP` to commands that start and stop your native deployment. List the core port first, followed by the graph ports.

```bash
START="./start-stack.sh" STOP="./stop-stack.sh" RUNS=3 \
  bench/measure-native.sh 8080 8081 8082 8083 > before-lifecycle.json
./start-stack.sh
node bench/bench.ts --tm http://127.0.0.1:8080 --lifecycle before-lifecycle.json --out before.json
./stop-stack.sh
# the same with the other build into after-lifecycle.json and after.json, then:
node bench/bench.ts compare before.json after.json
```

`compare` prints a Markdown table of values for each build and percentage changes. It classifies pairs as better, worse or mixed based on earliest arrival, lost or gained itineraries and the count of dominated itineraries. An undominated transit itinerary counts as lost if the other build has no transit itinerary that departs at most one minute earlier, arrives at most one minute later and requires no more transfers. An earliest arrival difference of at least one minute counts separately.

Run on an otherwise idle machine. Compare a build with itself first to estimate the noise in latency measurements.

## Publish results

From the repository root, build the images with `docker compose build` and populate `data/` with `scripts/fetch-data.sh`. Then run the benchmark and generate the report.

```bash
# 1. Startup time and RSS on an isolated stack of three feeds, with nothing else running
bench/measure-tm.sh > bench/results/tm-lifecycle.json
# 2. Itineraries, latency and load, with tm-core on :8080
docker compose up -d
node bench/bench.ts --runs 30 --warmup 50
# 3. Update the settings and numbers quoted in bench/notes.md, which opens results.md
# 4. results.md and the chart (the chart needs matplotlib)
python3 bench/report.py
```

## `bench.ts` options

- `--tm URL` sets the core base URL (default `http://127.0.0.1:8080`).
- `--departure ISO` overrides the default departure timestamp above.
- `--runs N` sets the number of timed requests per pair (default `30`).
- `--warmup N` sets the number of warm-up requests per pair (default `20`).
- `--conc LIST` selects concurrent client counts (default `4,16`).
- `--conc-seconds S` sets the duration of each load level in seconds (default `20`).
- `--phases LIST` runs a subset of `quality,latency,load` and merges the results into `--out`.
- `--lifecycle PATH` includes the output of `measure-native.sh` in the result for `compare`.
- `--out PATH` sets the output JSON path (default `bench/results/bench.json`).

## Files

- `bench.ts` runs queries and compares builds. `pairs.ts` defines the test cases.
- `measure-native.sh` uses `lsof` and `ps` on macOS and Linux. Without `START` it measures the RSS of a running deployment.
- `measure-tm.sh` measures Docker startup and memory with `VmRSS` and `VmHWM`. Both measurement scripts use `lib.sh`.
- `report.py` combines `notes.md` with `results/*.json` to generate `results/results.md` and `results/latency.png`.
- `results/` contains the raw JSON and generated report.

## Interpreting the results

- With 30 samples per pair, p95 is the second-highest sample.
- The native script samples RSS at intervals of about 50 ms or longer during startup and can miss brief peaks.
- On macOS, `ps` excludes compressed memory from RSS. Compare measurements taken shortly after startup, as the script does, because idle processes can lose resident pages to compression.
