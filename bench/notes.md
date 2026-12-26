## Summary

The benchmark used `docker compose up` with the ten feeds in `feeds/catalog.json`, `tm-core`, 10 `tm-graph` services and the web app. The street network covered the walkable ways in the full north-east Italy extract (160 MB). The client ran on the same Apple M4 Max (14 cores, 36 GB). Docker Desktop had access to all cores and 31 GB of memory. The release build predates the optimisations in #75 and #77. Its revision was not recorded.

- **Single-client latency.** Across 34 origin-destination pairs, the median p50 was **4.9 ms** and the median p95 was **5.6 ms**. Median latency for urban and short-distance cases ranged from 1.3 to 6.7 ms. The longest interregional cases took about 12 to 22 ms, with a p50 of 21.5 ms from Trento to Venezia.
- **Throughput.** The core served **516 req/s** with 4 clients (p50 6.0 ms, p95 21.5 ms) and **929 req/s** with 16 clients (p50 13.2 ms, p95 47.1 ms), with **0 errors**.
- **Startup.** The core and three Veneto feeds were ready in **2.1 s**. The graphs started in parallel in 1.0 s, followed by `tm-core` in 1.1 s. Each service read its GTFS or OSM file at startup without an offline build step.
- **Memory.** The same three-feed deployment used 686 MB at idle, including 568 MB for `tm-core` and the entire regional street network. After the load test, the ten graphs together used about 430 MB and the core used 1.0 GB.
- **Itinerary quality.** No pair produced a dominated transit itinerary. Of three cases testing gaps in service or coverage, two returned no itinerary. The night request returned the first bus of the morning.

## Method and limitations

1. **Timing.** The client measured the time from sending `POST /plan` to Docker's published port until it had received the full response body. This includes the core's calls to the graphs over the Compose network, which overlap within a round.
2. **Search settings.** The benchmark allowed up to 10 transfers and requested up to 5 itineraries. The walking speed was 1.3 m/s. Access, egress and transfer walks each had a 1000 m limit. Transfers required 60 s in addition to the walk. The departure window was 3 h. When no departure fell within the window and no direct walk was available, the core could return the next departure.
3. **Sampling.** The client recorded 30 samples per pair after 1700 warm-up requests (50 per pair). The second-highest sample determines p95. Each concurrent load level ran for 20 s. Each client waited for a response before sending its next request. The mix of short urban and long interregional searches contributes to the gap between p50 and p95.
4. **Service dates.** The default departure was Wednesday 2026-12-16 at 08:00. Individual cases override the date or time. The ferry feed (`actv-nav`) began on 2026-12-24, so the ferry cases used 2027-01-07. The core reported missing ferry coverage for relevant queries before the feed started.
5. **Startup and memory.** `measure-tm.sh` tested the core and three Veneto feeds separately across 3 cold container starts with a warm page cache. It sampled `VmRSS` after 5 s at idle and used `VmHWM` for peak resident memory.
