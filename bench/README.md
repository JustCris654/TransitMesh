# TransitMesh Benchmark

Reproducible startup, memory, latency, throughput, and itinerary benchmark for TransitMesh (`tm-core` + 3 `tm-graph` services).
Latest results are in [`results/results.md`](results/results.md), with the latency chart in [`results/latency.png`](results/latency.png).

## Inputs

| Input | File | Service |
| --- | --- | --- |
| Street map | `data/osm/region-walk.osm.pbf` (37.5 MB, `highway=*` ways only) | `tm-core` (`TM_OSM_PATH`) |
| ACTV | `data/gtfs/actv_aut.zip` (23.0 MB) | `graph-actv` |
| MOM Treviso | `data/gtfs/mom_treviso.zip` (4.7 MB) | `graph-mom` |
| Trenitalia (clipped to Veneto) | `data/gtfs/trenitalia_veneto.zip` (0.8 MB) | `graph-tren` |

Only these static files are loaded (no elevation data, no realtime feeds).

## Benchmark settings

| Parameter | Value |
| --- | --- |
| Departure | `2026-11-30T08:00:00+01:00` (Monday) |
| Max itineraries | `5` (Pareto-optimal on arrival and transfers) |
| Walk speed | `1.3 m/s` flat |
| Max access / egress walk | `1000 m` |
| Max walking transfer | `500 m` within a graph, `600 m` across graphs |
| Min transfer time | `60 s` |
| Search window | `3 h` from departure |
| OD pairs | 10 realistic Veneto trips (interregional, regional, and ACTV-only) |

## Run it

Requires Docker, dataset files in `data/` (fetched via `scripts/fetch-data.sh`), Node >= 22.18 (native TypeScript execution, no install step), and the TransitMesh stack running (`docker compose up -d`, `tm-core` on `:8080`). From the repo root:

```bash
# 1. Measure cold startup time and RSS on an isolated copy of the stack (running stack is untouched)
bench/measure-tm.sh > bench/results/tm-lifecycle.json

# 2. Run query benchmark: itinerary output, single-client latency (N=30/pair after warm-up), and concurrent load (4 & 16 clients, 20 s each)
node bench/bench.ts --runs 30 --warmup 50 --conc 4,16 --conc-seconds 20

# 3. Generate markdown tables and latency chart (requires matplotlib for latency.png)
python3 bench/report.py
```

### Useful flags for `bench.ts`

- `--tm URL`: TransitMesh core base URL (default `http://127.0.0.1:8080`)
- `--departure ISO`: departure timestamp (default `2026-11-30T08:00:00+01:00`)
- `--runs N`: timed requests per OD pair (default `30`)
- `--warmup N`: warm-up requests per OD pair before timing (default `20`)
- `--conc LIST`: comma-separated client counts for concurrent load (default `4,16`)
- `--conc-seconds S`: duration in seconds per concurrency level (default `20`)
- `--phases LIST`: subset of `quality,latency,load` to run and merge into `--out`
- `--out PATH`: output JSON path (default `bench/results/bench.json`)

## Files

- `bench.ts`, `pairs.ts`: query benchmark runner and the 10 OD pairs.
- `measure-tm.sh`, `lib.sh`: container startup and RSS measurement (`VmRSS` / `VmHWM`).
- `report.py`: generates `results/results.md` and `results/latency.png` from `results/*.json`.
- `notes.md`: summary and methodology notes included at the top of `results/results.md`.
- `results/`: raw JSON measurements (`bench.json`, `tm-lifecycle.json`) and generated report artifacts.

## Caveats

- The benchmark client and all 4 TransitMesh containers run on the same 8-core / 16 GB machine.
- Single-client latency uses N=30 samples per pair (p95 is the second-highest sample).
- TransitMesh uses a flat 1.3 m/s walking speed and a fixed 3 h RAPTOR window without street-level turn, stair, or signal penalties.
