# TransitMesh Benchmark

Startup, memory, latency, throughput and itinerary benchmark for a running TransitMesh stack, and a comparison of two builds.
The latest published results (the ten feeds of `feeds/catalog.json`, Docker) are in [`results/results.md`](results/results.md), with the latency chart in [`results/latency.png`](results/latency.png).

Requires Node >= 22.18 (native TypeScript execution, no install step) and Python 3. The client runs on the same machine as the stack.

## What is measured

- **34 OD pairs** ([`pairs.ts`](pairs.ts)). The first 10 run on the three Veneto feeds; the others need the north-east stack (`feeds/catalog.json`): urban trips in Venezia, Bologna and Trento, long interregional trips, trains that two feeds publish, rural trips, night departures, origin close to destination, and pairs where nothing runs. A pair that the core refuses (outside the street network of a smaller stack) is reported and left out of the timings.
- **Itineraries** (one request per pair): earliest arrival, travel time, transfers and walking, and how many options are dominated. An option is dominated when another one departs no earlier than it, arrives no later and has no more transfers. The direct walk takes no part in this.
- **Latency**, single client, p50 and p95 per pair, with the server's own `timing`: total, wall time waiting for graphs, graph calls, RAPTOR rounds.
- **Throughput** with 4 and 16 clients that cycle over the pairs.
- **Startup time and RSS** of the processes.

| Parameter | Value |
| --- | --- |
| Departure | `2026-12-16T08:00:00+01:00` (Wednesday); some pairs have their own date or time |
| Max itineraries | `5` |
| Walk speed | `1.3 m/s` flat |
| Max access / egress walk | `1000 m` |
| Max walking transfer | `1000 m` |
| Time to change vehicles | `60 s` plus the walk |
| Search window | `3 h` from departure |

The departure must be inside the validity of the downloaded feeds. The ferry feed (`actv-nav`) starts on 2026-12-24, so the two ferry pairs depart on 2027-01-07.

## Compare two builds

Start the stack of each build in turn on the same data, measure it, then compare. `START` is any command that starts a native stack and `STOP` one that stops it; the ports are the core's first, then the graphs':

```bash
START="./start-stack.sh" STOP="./stop-stack.sh" RUNS=3 \
  bench/measure-native.sh 8080 8081 8082 8083 > before-lifecycle.json
./start-stack.sh
node bench/bench.ts --tm http://127.0.0.1:8080 --lifecycle before-lifecycle.json --out before.json
./stop-stack.sh
# the same with the other build into after-lifecycle.json and after.json, then:
node bench/bench.ts compare before.json after.json
```

`compare` prints a Markdown table (before, after, change in percent) and the pairs whose itineraries got better, worse or mixed: earliest arrival, options lost or gained (differences under a minute are ignored), dominated options. An option is lost when no option of the other result is as good in departure, arrival and transfers.

Latency depends on the load of the machine: measure on a quiet one, and first compare a build with itself to see how large the noise is.

## Publish results

With the images built (`docker compose build`) and the data in `data/` (`scripts/fetch-data.sh`), from the repo root:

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

## Flags of `bench.ts`

- `--tm URL`: core base URL (default `http://127.0.0.1:8080`)
- `--departure ISO`: departure timestamp (default above)
- `--runs N`: timed requests per pair (default `30`)
- `--warmup N`: warm-up requests per pair before timing (default `20`)
- `--conc LIST`: client counts for concurrent load (default `4,16`)
- `--conc-seconds S`: seconds per client count (default `20`)
- `--phases LIST`: subset of `quality,latency,load` to run and merge into `--out`
- `--lifecycle PATH`: output of `measure-native.sh` to store in the result, for `compare`
- `--out PATH`: output JSON (default `bench/results/bench.json`)

## Files

- `bench.ts`, `pairs.ts`: query benchmark, comparison, and the OD pairs.
- `measure-native.sh`: startup and RSS of native processes (`lsof`, `ps`; macOS and Linux). Without `START` it measures the RSS of a running stack.
- `measure-tm.sh`: startup and RSS of the Docker containers (`VmRSS` / `VmHWM`). `lib.sh`: helpers of both scripts.
- `report.py`, `notes.md`: generate `results/results.md` and `results/latency.png` from `results/*.json`.
- `results/`: raw JSON and generated report.

## Caveats

- With 30 samples per pair, p95 is the second-highest sample.
- Native "peak" RSS is sampled about every 50 ms or slower while the stack starts, so a short peak can be missed.
- macOS compresses memory of idle processes, and `ps` does not count it: compare RSS right after a start, as the script does, and not on a stack that has been idle for minutes.
