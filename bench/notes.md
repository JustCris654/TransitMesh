## Summary

Benchmark of the full TransitMesh stack (`tm-core` + 3 `tm-graph` services) loading the Veneto walk street extract (`region-walk.osm.pbf`) and three GTFS feeds (`actv_aut.zip`, `mom_treviso.zip`, `trenitalia_veneto.zip`).
Measured on a single 8-core / 16 GB machine with the benchmark client running on the same host.

- **Single-client latency (10 OD pairs):** median p50 **17.8 ms**, median p95 **20.5 ms** (p50 ranges from 3.8 ms on the single-feed Lido pair to 24.2 ms on Treviso Centrale to Venezia Santa Lucia).
- **Concurrent throughput:** **211.8 req/s** at 4 clients (p50 19.5 ms, p95 27.6 ms) and **296.5 req/s** at 16 clients (p50 54.6 ms, p95 80.0 ms), with **0 errors**.
- **Memory:** ~635 MB total idle RSS after startup across all 4 containers (`tm-core` 522 MB, `actv` 69 MB, `mom` 33 MB, `tren` 12 MB); peak RSS during startup is ~755 MB total. Under sustained concurrent load, `tm-core` RSS settles around ~1.0 GB.
- **Startup time:** no offline graph build step; all 4 containers parse raw GTFS and OSM inputs in-memory and become ready in **4.3 s** total (~2.5 s for the 3 graph services in parallel, followed by ~1.8 s for `tm-core`).
- **Itinerary output:** returns 5 itineraries for all 10 OD pairs within the 3 h search window, with effective walking speed matching the configured 1.30 m/s and longest single walk leg of 953 m (within the 1000 m access/egress limit).

## Methodology and caveats

1. **Distributed 4-container stack.** Every `POST /plan` request is handled by `tm-core`, which fans out over loopback HTTP (~8–15 internal calls per query) to the three `tm-graph` services. Client-side wall time includes HTTP overhead for both the client call and all internal service hops.
2. **Routing model.** TransitMesh runs a RAPTOR search over a fixed 3 h window from the requested departure time, followed by later-departure passes to collect up to 5 Pareto-optimal itineraries on `(arrival, transfers)`. Walking uses a flat 1.3 m/s speed over the pre-linked walking graph built at startup (1000 m max access/egress, 500 m intra-graph transfer, 600 m cross-graph transfer, 60 s minimum transfer slack).
3. **Host and sample size.** The server stack and benchmark client share the same 8-core / 16 GB VM. Single-client latency uses N=30 samples per pair after 500 warm-up requests (50 per pair), so per-pair p95 is the second-highest sample. Concurrent load runs closed-loop workers for 20 s per concurrency level cycling across the 10 pairs.
4. **Search date and feed validity.** Queries depart at `2026-11-30T08:00:00+01:00` (Monday), inside the calendar validity of all three GTFS feeds (MOM starts 2026-11-29). TransitMesh may shift the initial walk departure forward to reduce wait time at the first boarding stop.
5. **Memory metrics.** Lifecycle RSS values are sampled from `/proc/[0-9]*/status` (`VmRSS` for idle after a 5 s settle period, `VmHWM` for startup peak) inside each container over 3 cold-start runs with warm OS page cache.
