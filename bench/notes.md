## Summary

`docker compose up` with the ten feeds of `feeds/catalog.json` (`tm-core`, 10 `tm-graph` services, the web app) and the walkable ways of the whole north-east extract (160 MB).
Measured on an Apple M4 Max (14 cores, 36 GB; Docker Desktop with all the cores and 31 GB), with the benchmark client on the same machine.

- **Single-client latency (34 OD pairs):** median p50 **4.9 ms**, median p95 **5.6 ms**. Urban pairs take 1.3 to 6.7 ms, the longest interregional ones 12 to 22 ms (Trento to Venezia: p50 21.5 ms).
- **Concurrent throughput:** **516 req/s** with 4 clients (p50 6.0 ms, p95 21.5 ms) and **929 req/s** with 16 clients (p50 13.2 ms, p95 47.1 ms), with **0 errors**.
- **Startup time** (core and the three Veneto feeds): ready in **2.1 s**, 1.0 s for the graphs in parallel and then 1.1 s for `tm-core`. There is no offline build step: every process reads its GTFS or OSM file at start.
- **Memory** (same three feeds): 686 MB idle, of which 568 MB for `tm-core` and its street network of the whole north-east. After the load test the ten graphs together hold about 430 MB and the core 1.0 GB.
- **Itinerary output:** no dominated option on any pair. Of the three pairs where nothing runs, two answer with no itinerary and the night one with the first bus of the morning.

## Methodology and caveats

1. **What is timed.** Client-side wall time of `POST /plan`, through the port that Docker publishes. The core calls the graphs over the network of the compose stack, so the numbers include one container hop per search round.
2. **Search.** Defaults of the core and of the request: up to 10 changes, 5 itineraries, 1.3 m/s, 1000 m of access, egress and transfer walk, 60 s to change vehicles, 3 h search window (extended when it holds too few itineraries).
3. **Sample size.** N=30 per pair after 1700 warm-up requests (50 per pair), so p95 is the second-highest sample. Concurrent load runs closed-loop clients for 20 s per level, cycling over the pairs: short urban searches and long interregional ones are mixed, hence the distance between p50 and p95.
4. **Date.** Departure on Wednesday 2026-12-16 at 08:00, inside the validity of the feeds. The ferry feed (`actv-nav`) starts on 2026-12-24: its pairs depart on 2027-01-07, and on the other dates the core reports that the feed has no service.
5. **Startup and memory.** Measured by `measure-tm.sh` on a separate stack of the core and the three Veneto feeds, over 3 cold starts with a warm page cache: `VmRSS` after 5 s of rest, `VmHWM` for the peak.
