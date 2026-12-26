# TransitMesh benchmark results

The `bench/` client recorded these results at 2026-12-23T09:20:58.133Z with a default departure of `2026-12-16T08:00:00+01:00` and Node v26.13.1.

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


## Startup and memory

The table reports the median and range (minimum to maximum) across 3 cold starts with fresh containers and a warm page cache.

| Metric | TransitMesh (core + 3 graphs) |
| --- | --- |
| Total time to readiness | 2.1 (1.9-2.1) s |
| Time until all 3 graphs were ready | 1 (0.8-1) s (actv 0.9 (0.7-0.9) s, mom 0.9 (0.8-0.9) s, tren 1 (0.8-1) s) |
| Additional time until the core was ready | 1.1 (1.1-1.1) s |
| Sum of individual peak RSS values | 818 (809-821) MB total (core 580 (570-581), actv 183 (182-184), mom 34 (34-34), tren 21 (21-21)) |
| Idle RSS after startup | 686 (664-701) MB total (core 568 (546-583), actv 77 (77-77), mom 24 (24-24), tren 17 (17-17)) |

## Single-client latency

The client measured elapsed time in milliseconds for 30 requests per pair after 1700 warm-up requests.

| Pair | p50 (ms) | p95 (ms) | min (ms) | max (ms) | mean (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 4.8 | 5.5 | 4.4 | 5.7 | 4.9 |
| Mestre Piazza Ferretto → Treviso centro | 5.4 | 6.2 | 5.0 | 6.3 | 5.5 |
| Treviso centro → Padova (Corso Garibaldi) | 6.3 | 6.9 | 6.0 | 7.1 | 6.3 |
| Mestre stazione → Piazzale Roma | 3.2 | 3.5 | 2.9 | 3.7 | 3.2 |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 1.8 | 2.1 | 1.6 | 2.3 | 1.9 |
| Padova FS → Treviso Centrale | 5.7 | 6.4 | 5.4 | 7.0 | 5.8 |
| Mogliano Veneto centro → Piazzale Roma | 4.3 | 4.9 | 4.0 | 5.0 | 4.4 |
| Dolo centro → Piazzale Roma | 4.3 | 5.0 | 4.1 | 5.1 | 4.4 |
| Mira Taglio → Mestre stazione | 3.5 | 4.7 | 3.1 | 5.0 | 3.6 |
| Treviso Centrale → Venezia Santa Lucia | 8.1 | 9.2 | 7.6 | 9.4 | 8.1 |
| Venezia Ferrovia → Lido (ferry) | 4.5 | 5.0 | 4.2 | 5.8 | 4.6 |
| Rialto → Mestre Piazza Ferretto (ferry) | 4.9 | 5.3 | 4.4 | 5.4 | 4.9 |
| Bologna Piazza Maggiore → Fiera | 4.8 | 5.2 | 4.5 | 5.9 | 4.9 |
| Bologna Borgo Panigale → Sant'Orsola | 6.7 | 7.7 | 6.3 | 7.8 | 6.8 |
| Bologna Centrale → aeroporto | 3.9 | 4.4 | 3.5 | 4.5 | 4.0 |
| Trento Duomo → Povo | 3.7 | 4.0 | 3.4 | 4.2 | 3.7 |
| Trento FS → Venezia Santa Lucia | 21.5 | 24.4 | 20.8 | 28.2 | 22.0 |
| Bolzano FS → Bologna Centrale | 15.7 | 17.1 | 15.3 | 17.2 | 15.8 |
| Bolzano Piazza Walther → Bologna Piazza Maggiore | 17.2 | 17.7 | 16.4 | 17.9 | 17.2 |
| Bologna Piazza Maggiore → Treviso centro | 16.7 | 17.5 | 15.9 | 18.1 | 16.7 |
| Ferrara castello → Padova (Corso Garibaldi) | 7.7 | 8.4 | 7.3 | 8.5 | 7.7 |
| Bolzano FS → Verona Porta Nuova, 12:30 | 12.2 | 13.9 | 11.8 | 15.2 | 12.4 |
| Merano FS → Trento FS, 13:30 | 8.2 | 8.9 | 7.7 | 9.9 | 8.2 |
| Cavalese → Predazzo | 4.6 | 5.1 | 4.2 | 6.2 | 4.6 |
| Malles → Merano | 4.4 | 5.6 | 4.1 | 6.0 | 4.5 |
| Comacchio → Ferrara castello, 06:00 | 6.5 | 7.3 | 6.1 | 7.7 | 6.6 |
| Montebelluna FS → Valdobbiadene | 7.7 | 9.0 | 7.4 | 9.3 | 7.8 |
| Mestre Piazza Ferretto → Piazzale Roma, 23:50 | 2.7 | 3.2 | 2.5 | 3.9 | 2.8 |
| Padova FS → Mestre Piazza Ferretto, 23:00 | 5.2 | 6.9 | 4.8 | 8.2 | 5.3 |
| Mestre Piazza Ferretto → Corso del Popolo (900 m) | 2.7 | 3.2 | 2.3 | 3.6 | 2.7 |
| Bologna Piazza Maggiore → via Indipendenza (300 m) | 1.3 | 1.7 | 0.9 | 1.9 | 1.3 |
| Cavalese → Predazzo, 23:30 (nothing runs) | 2.1 | 2.6 | 1.9 | 3.0 | 2.2 |
| Montebelluna FS → Valdobbiadene, Christmas (nothing runs) | 6.1 | 7.0 | 5.7 | 7.8 | 6.2 |
| Asolo → Treviso centro (no stop within 1000 m) | 1.0 | 1.2 | 0.7 | 1.2 | 1.0 |
| **Median across pairs** | 4.9 | 5.6 | 4.4 | 6.1 | 4.9 |

## Concurrent load

Local clients ran in a closed loop for 20 s per load level, cycling through all 34 pairs.

| Clients | Throughput (req/s) | p50 (ms) | p95 (ms) | Errors |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 516.1 | 6.0 | 21.5 | 0 |
| 16 | 929.2 | 13.2 | 47.1 | 0 |

## Itinerary quality

The client sent one request per pair (default departure 2026-12-16T08:00:00+01:00, 5 itineraries maximum).

Across all walking legs (107220 m in total), the effective walking speed was 1.30 m/s.

| Pair | Itineraries | Dominated | Earliest arrival | Fewest transfers | Shortest duration (min) | Longest walk (m) |
| --- | ---: | ---: | :---: | ---: | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 5 | 0 | 08:48 | 0 | 40 | 794 |
| Mestre Piazza Ferretto → Treviso centro | 5 | 0 | 09:04 | 0 | 49 | 939 |
| Treviso centro → Padova (Corso Garibaldi) | 5 | 0 | 08:54 | 0 | 53 | 939 |
| Mestre stazione → Piazzale Roma | 5 | 0 | 08:16 | 0 | 16 | 534 |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 5 | 0 | 08:27 | 0 | 23 | 832 |
| Padova FS → Treviso Centrale | 5 | 0 | 09:22 | 1 | 57 | 813 |
| Mogliano Veneto centro → Piazzale Roma | 5 | 0 | 08:40 | 0 | 37 | 285 |
| Dolo centro → Piazzale Roma | 5 | 0 | 08:55 | 0 | 41 | 299 |
| Mira Taglio → Mestre stazione | 5 | 0 | 08:44 | 0 | 39 | 953 |
| Treviso Centrale → Venezia Santa Lucia | 5 | 0 | 09:14 | 1 | 57 | 927 |
| Venezia Ferrovia → Lido (ferry) | 5 | 0 | 08:43 | 0 | 41 | 730 |
| Rialto → Mestre Piazza Ferretto (ferry) | 5 | 0 | 08:47 | 1 | 38 | 481 |
| Bologna Piazza Maggiore → Fiera | 5 | 0 | 08:27 | 0 | 27 | 981 |
| Bologna Borgo Panigale → Sant'Orsola | 5 | 0 | 09:02 | 1 | 58 | 923 |
| Bologna Centrale → aeroporto | 5 | 0 | 08:20 | 0 | 15 | 303 |
| Trento Duomo → Povo | 5 | 0 | 08:23 | 0 | 17 | 521 |
| Trento FS → Venezia Santa Lucia | 4 | 0 | 10:44 | 1 | 147 | 85 |
| Bolzano FS → Bologna Centrale | 1 | 0 | 13:01 | 2 | 258 | 227 |
| Bolzano Piazza Walther → Bologna Piazza Maggiore | 1 | 0 | 13:20 | 3 | 281 | 448 |
| Bologna Piazza Maggiore → Treviso centro | 3 | 0 | 11:04 | 2 | 144 | 939 |
| Ferrara castello → Padova (Corso Garibaldi) | 5 | 0 | 09:14 | 1 | 59 | 794 |
| Bolzano FS → Verona Porta Nuova, 12:30 | 5 | 0 | 14:14 | 0 | 90 | 74 |
| Merano FS → Trento FS, 13:30 | 5 | 0 | 15:34 | 1 | 85 | 231 |
| Cavalese → Predazzo | 3 | 0 | 09:32 | 0 | 32 | 597 |
| Malles → Merano | 5 | 0 | 09:47 | 1 | 101 | 434 |
| Comacchio → Ferrara castello, 06:00 | 5 | 0 | 07:40 | 1 | 79 | 673 |
| Montebelluna FS → Valdobbiadene | 5 | 0 | 09:08 | 0 | 35 | 152 |
| Mestre Piazza Ferretto → Piazzale Roma, 23:50 | 5 | 0 | 00:10 | 0 | 21 | 510 |
| Padova FS → Mestre Piazza Ferretto, 23:00 | 2 | 0 | 23:50 | 1 | 38 | 481 |
| Mestre Piazza Ferretto → Corso del Popolo (900 m) | 5 | 0 | 08:08 | 0 | 8 | 921 |
| Bologna Piazza Maggiore → via Indipendenza (300 m) | 1 | 0 | 08:04 | 0 | 5 | 360 |
| Cavalese → Predazzo, 23:30 (nothing runs) | 1 | 0 | 06:48 | 0 | 36 | 597 |
| Montebelluna FS → Valdobbiadene, Christmas (nothing runs) | 0 | 0 | - | - | - | 0 |
| Asolo → Treviso centro (no stop within 1000 m) | 0 | 0 | - | - | - | 0 |

Each entry lists departure and arrival times, duration in minutes, transfers, walking distance in metres and the sequence of legs.

<details><summary>Piazzale Roma → Padova (Corso Garibaldi)</summary>

Warnings: graph_out_of_range

- 08:03-08:48 (45 min, transfers 0, walking distance 1328 m): walk | rail RV | walk
- 08:11-08:54 (43 min, transfers 0, walking distance 1328 m): walk | rail FR | walk
- 08:13-08:58 (44 min, transfers 1, walking distance 1341 m): walk | bus 6 | walk | rail FR | walk
- 08:20-09:04 (44 min, transfers 1, walking distance 1126 m): walk | bus 2 | walk | rail FR | walk
- 08:23-09:04 (40 min, transfers 2, walking distance 966 m): walk | bus 6L | walk | rail REG | rail FR | walk

</details>

<details><summary>Mestre Piazza Ferretto → Treviso centro</summary>

- 08:09-09:04 (55 min, transfers 1, walking distance 1923 m): walk | bus 2 | walk | rail REG | walk
- 08:07-09:07 (61 min, transfers 0, walking distance 1070 m): walk | bus 8E | walk
- 08:30-09:20 (49 min, transfers 1, walking distance 1360 m): walk | bus 15 | walk | rail RV | walk
- 08:37-09:37 (61 min, transfers 0, walking distance 1070 m): walk | bus 8E | walk
- 08:43-09:44 (60 min, transfers 1, walking distance 1531 m): walk | tram T2 | walk | rail RV | walk

</details>

<details><summary>Treviso centro → Padova (Corso Garibaldi)</summary>

Warnings: graph_out_of_range

- 08:00-08:54 (53 min, transfers 1, walking distance 1733 m): walk | rail FR | rail FR | walk
- 08:00-09:04 (63 min, transfers 0, walking distance 1733 m): walk | rail FR | walk
- 08:03-09:04 (60 min, transfers 1, walking distance 1733 m): walk | rail REG | rail FR | walk
- 08:40-09:48 (67 min, transfers 1, walking distance 1733 m): walk | rail RV | rail RV | walk
- 08:54-10:17 (82 min, transfers 1, walking distance 1733 m): walk | rail REG | rail RV | walk

</details>

<details><summary>Mestre stazione → Piazzale Roma</summary>

Warnings: graph_out_of_range

- 08:00-08:16 (16 min, transfers 0, walking distance 226 m): walk | bus 2 | walk
- 08:02-08:20 (18 min, transfers 0, walking distance 621 m): walk | rail RV | walk
- 08:05-08:25 (19 min, transfers 0, walking distance 478 m): walk | bus 6 | walk
- 08:08-08:26 (18 min, transfers 0, walking distance 621 m): walk | rail RV | walk
- 08:11-08:27 (16 min, transfers 0, walking distance 226 m): walk | bus 2 | walk

</details>

<details><summary>Lido S.M. Elisabetta → Malamocco (ACTV only)</summary>

Warnings: graph_out_of_range

- 08:04-08:27 (23 min, transfers 0, walking distance 963 m): walk | bus A | walk
- 08:14-08:37 (23 min, transfers 0, walking distance 963 m): walk | bus B | walk
- 08:24-08:47 (23 min, transfers 0, walking distance 963 m): walk | bus A | walk
- 08:34-08:57 (23 min, transfers 0, walking distance 963 m): walk | bus B | walk
- 08:44-09:07 (23 min, transfers 0, walking distance 963 m): walk | bus A | walk

</details>

<details><summary>Padova FS → Treviso Centrale</summary>

Warnings: graph_out_of_range

- 08:20-09:22 (62 min, transfers 2, walking distance 505 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:07-09:48 (101 min, transfers 1, walking distance 569 m): walk | bus 101 | bus 170 | walk
- 08:44-10:01 (77 min, transfers 1, walking distance 1218 m): walk | rail FR | walk | bus 7 | walk
- 09:04-10:01 (57 min, transfers 2, walking distance 1218 m): walk | rail FR | rail FR | walk | bus 7 | walk
- 09:07-10:40 (93 min, transfers 1, walking distance 569 m): walk | bus 101 | bus 120 | walk

</details>

<details><summary>Mogliano Veneto centro → Piazzale Roma</summary>

Warnings: graph_out_of_range

- 08:03-08:40 (37 min, transfers 0, walking distance 383 m): walk | bus 8E | walk
- 08:18-08:55 (37 min, transfers 0, walking distance 383 m): walk | bus 8E | walk
- 08:33-09:10 (37 min, transfers 0, walking distance 383 m): walk | bus 8E | walk
- 08:51-09:32 (41 min, transfers 1, walking distance 444 m): walk | bus 8E | walk | bus 4L | walk
- 09:03-09:40 (37 min, transfers 0, walking distance 383 m): walk | bus 8E | walk

</details>

<details><summary>Dolo centro → Piazzale Roma</summary>

Warnings: graph_out_of_range

- 08:06-08:55 (50 min, transfers 0, walking distance 514 m): walk | bus 53E | walk
- 08:16-08:56 (41 min, transfers 0, walking distance 514 m): walk | bus 53E | walk
- 08:26-09:09 (44 min, transfers 0, walking distance 514 m): walk | bus 53E | walk
- 08:46-09:30 (45 min, transfers 0, walking distance 514 m): walk | bus 53E | walk
- 08:56-09:39 (44 min, transfers 0, walking distance 514 m): walk | bus 53E | walk

</details>

<details><summary>Mira Taglio → Mestre stazione</summary>

- 08:05-08:44 (39 min, transfers 0, walking distance 1547 m): walk | bus 53E | walk
- 08:15-08:57 (42 min, transfers 1, walking distance 1350 m): walk | bus 53E | walk | bus 2 | walk
- 08:25-09:04 (39 min, transfers 0, walking distance 1547 m): walk | bus 53E | walk
- 08:35-09:14 (39 min, transfers 0, walking distance 1547 m): walk | bus 53E | walk
- 08:45-09:25 (40 min, transfers 0, walking distance 1547 m): walk | bus 53E | walk

</details>

<details><summary>Treviso Centrale → Venezia Santa Lucia</summary>

Warnings: graph_out_of_range

- 08:03-09:14 (71 min, transfers 1, walking distance 721 m): walk | bus 3 | walk | rail REG | walk
- 08:32-09:29 (57 min, transfers 1, walking distance 1014 m): walk | bus 104 | walk | rail RV | walk
- 08:48-09:51 (63 min, transfers 1, walking distance 721 m): walk | bus 3 | walk | rail REG | walk
- 09:07-10:14 (67 min, transfers 1, walking distance 721 m): walk | bus 3 | walk | rail RV | walk
- 09:28-10:55 (88 min, transfers 2, walking distance 1729 m): walk | bus 115 | bus 8E | walk | bus 2 | walk

</details>

<details><summary>Venezia Ferrovia → Lido (ferry)</summary>

- 08:02-08:43 (41 min, transfers 0, walking distance 210 m): walk | ferry 5.1 | walk
- 08:11-08:53 (42 min, transfers 0, walking distance 842 m): walk | ferry 6 | walk
- 08:22-09:03 (41 min, transfers 0, walking distance 210 m): walk | ferry 5.1 | walk
- 08:31-09:13 (42 min, transfers 0, walking distance 842 m): walk | ferry 6 | walk
- 08:42-09:23 (41 min, transfers 0, walking distance 210 m): walk | ferry 5.1 | walk

</details>

<details><summary>Rialto → Mestre Piazza Ferretto (ferry)</summary>

- 08:06-08:47 (41 min, transfers 1, walking distance 694 m): walk | ferry 2/ | walk | bus 6E | walk
- 08:11-08:51 (40 min, transfers 1, walking distance 724 m): walk | ferry 2 | walk | bus 4L | walk
- 08:18-08:55 (38 min, transfers 2, walking distance 499 m): walk | ferry 2/ | walk | bus 43 | bus 9E | walk
- 08:23-09:01 (38 min, transfers 1, walking distance 724 m): walk | ferry 2 | walk | bus 4L | walk
- 08:30-09:07 (38 min, transfers 1, walking distance 711 m): walk | ferry 2/ | walk | bus 7E | walk

</details>

<details><summary>Bologna Piazza Maggiore → Fiera</summary>

- 08:00-08:27 (27 min, transfers 1, walking distance 194 m): walk | bus A | bus 35 | walk
- 08:08-08:35 (27 min, transfers 0, walking distance 1075 m): walk | bus 28 | walk
- 08:10-08:38 (28 min, transfers 1, walking distance 194 m): walk | bus A | bus 35 | walk
- 08:22-08:49 (27 min, transfers 0, walking distance 1075 m): walk | bus 28 | walk
- 08:30-09:00 (30 min, transfers 0, walking distance 912 m): walk | bus 35 | walk

</details>

<details><summary>Bologna Borgo Panigale → Sant'Orsola</summary>

- 08:02-09:02 (61 min, transfers 2, walking distance 690 m): walk | bus 87 | walk | bus 87 | walk | bus 89 | walk
- 08:06-09:10 (64 min, transfers 1, walking distance 964 m): walk | bus 22 | walk | bus 19 | walk
- 08:16-09:15 (58 min, transfers 3, walking distance 778 m): walk | bus 54 | walk | bus 23 | bus 87 | walk | bus 32 | walk
- 08:10-09:15 (64 min, transfers 2, walking distance 927 m): walk | bus 23 | bus 23 | bus 19 | walk
- 08:19-09:25 (65 min, transfers 3, walking distance 154 m): walk | bus 23 | bus 23 | bus 19 | bus 14 | walk

</details>

<details><summary>Bologna Centrale → aeroporto</summary>

- 08:05-08:20 (15 min, transfers 0, walking distance 567 m): walk | rail MEX | walk
- 08:13-08:28 (15 min, transfers 0, walking distance 567 m): walk | rail MEX | walk
- 08:21-08:36 (15 min, transfers 0, walking distance 567 m): walk | rail MEX | walk
- 08:29-08:44 (15 min, transfers 0, walking distance 567 m): walk | rail MEX | walk
- 08:37-08:52 (15 min, transfers 0, walking distance 567 m): walk | rail MEX | walk

</details>

<details><summary>Trento Duomo → Povo</summary>

- 08:02-08:23 (21 min, transfers 0, walking distance 855 m): walk | bus 5/ | walk
- 08:08-08:29 (21 min, transfers 0, walking distance 855 m): walk | bus 5/ | walk
- 08:13-08:30 (17 min, transfers 0, walking distance 409 m): walk | bus 5 | walk
- 08:19-08:40 (21 min, transfers 0, walking distance 855 m): walk | bus 5/ | walk
- 08:29-08:46 (17 min, transfers 0, walking distance 409 m): walk | bus 5 | walk

</details>

<details><summary>Trento FS → Venezia Santa Lucia</summary>

Warnings: graph_out_of_range

- 08:08-10:44 (156 min, transfers 1, walking distance 148 m): walk | rail RV | walk | rail FR | walk
- 08:31-11:14 (163 min, transfers 1, walking distance 128 m): walk | rail REG | rail FR | walk
- 09:17-11:44 (147 min, transfers 1, walking distance 128 m): walk | rail FR | rail FR | walk
- 09:35-12:44 (189 min, transfers 1, walking distance 148 m): walk | rail REG | walk | rail EC | walk

</details>

<details><summary>Bolzano FS → Bologna Centrale</summary>

Warnings: graph_out_of_range

- 08:44-13:01 (258 min, transfers 2, walking distance 298 m): walk | rail FR | rail FR | rail FR | walk

</details>

<details><summary>Bolzano Piazza Walther → Bologna Piazza Maggiore</summary>

Warnings: graph_out_of_range

- 08:39-13:20 (281 min, transfers 3, walking distance 857 m): walk | rail FR | rail FR | rail FR | walk | bus A | walk

</details>

<details><summary>Bologna Piazza Maggiore → Treviso centro</summary>

Warnings: graph_out_of_range

- 08:37-11:04 (146 min, transfers 2, walking distance 2517 m): walk | bus 11 | walk | rail FR | rail REG | walk
- 09:39-12:33 (174 min, transfers 2, walking distance 2038 m): walk | bus 35 | walk | rail FR | walk | bus 101 | walk
- 10:37-13:02 (144 min, transfers 2, walking distance 1839 m): walk | bus 21 | walk | rail FR | rail REG | walk

</details>

<details><summary>Ferrara castello → Padova (Corso Garibaldi)</summary>

- 08:12-09:14 (62 min, transfers 1, walking distance 1113 m): walk | bus 11 | walk | rail FR | walk
- 08:27-10:01 (94 min, transfers 1, walking distance 1113 m): walk | bus 11 | walk | rail RV | walk
- 09:15-10:14 (59 min, transfers 1, walking distance 1046 m): walk | bus 66 | walk | rail FR | walk
- 09:27-11:01 (94 min, transfers 1, walking distance 1113 m): walk | bus 11 | walk | rail RV | walk
- 10:12-11:14 (62 min, transfers 1, walking distance 1113 m): walk | bus 11 | walk | rail FR | walk

</details>

<details><summary>Bolzano FS → Verona Porta Nuova, 12:30</summary>

- 12:30-14:14 (105 min, transfers 0, walking distance 145 m): walk | rail RV | walk
- 13:11-14:40 (90 min, transfers 0, walking distance 145 m): walk | rail FR | walk
- 13:35-15:56 (142 min, transfers 0, walking distance 145 m): walk | rail REG | walk
- 14:24-16:14 (111 min, transfers 0, walking distance 145 m): walk | rail RV | walk
- 15:11-16:40 (90 min, transfers 0, walking distance 145 m): walk | rail FR | walk

</details>

<details><summary>Merano FS → Trento FS, 13:30</summary>

- 13:44-15:34 (110 min, transfers 1, walking distance 462 m): walk | rail REG | walk | rail REG | walk
- 14:14-15:42 (87 min, transfers 1, walking distance 197 m): walk | rail REG | walk | rail FR | walk
- 14:44-16:32 (108 min, transfers 1, walking distance 227 m): walk | rail REG | walk | rail REG | walk
- 15:14-16:55 (100 min, transfers 1, walking distance 206 m): walk | rail REG | walk | rail REG | walk
- 15:44-17:09 (85 min, transfers 1, walking distance 243 m): walk | rail REG | walk | rail RV | walk

</details>

<details><summary>Cavalese → Predazzo</summary>

- 09:00-09:32 (32 min, transfers 0, walking distance 629 m): walk | bus B104 | walk
- 09:56-10:32 (36 min, transfers 0, walking distance 1078 m): walk | bus B101 | walk
- 10:56-11:32 (36 min, transfers 0, walking distance 1078 m): walk | bus B101 | walk

</details>

<details><summary>Malles → Merano</summary>

- 08:00-09:47 (107 min, transfers 1, walking distance 888 m): walk | bus B250 | walk | bus 1 | walk
- 08:30-10:17 (107 min, transfers 1, walking distance 888 m): walk | bus B250 | walk | bus 1 | walk
- 08:44-10:25 (101 min, transfers 1, walking distance 883 m): walk | rail REG | walk | bus 4 | walk
- 09:00-10:47 (107 min, transfers 1, walking distance 888 m): walk | bus B250 | walk | bus 1 | walk
- 09:30-11:17 (107 min, transfers 1, walking distance 888 m): walk | bus B250 | walk | bus 1 | walk

</details>

<details><summary>Comacchio → Ferrara castello, 06:00</summary>

- 06:14-07:40 (86 min, transfers 1, walking distance 1028 m): walk | bus 331 | bus 331 | walk
- 06:22-07:41 (79 min, transfers 1, walking distance 1028 m): walk | bus 331 | bus 331 | walk
- 07:04-08:57 (113 min, transfers 3, walking distance 881 m): walk | bus 333 | bus 322 | bus 322 | walk | bus 1 | walk
- 07:26-10:32 (186 min, transfers 1, walking distance 1028 m): walk | bus 331 | bus 331 | walk
- 08:34-13:51 (317 min, transfers 3, walking distance 1209 m): walk | bus 333 | bus 636 | walk | bus 312 | bus 314 | walk

</details>

<details><summary>Montebelluna FS → Valdobbiadene</summary>

- 08:27-09:08 (41 min, transfers 0, walking distance 258 m): walk | bus 110 | walk
- 08:33-09:08 (35 min, transfers 1, walking distance 258 m): walk | bus 131 | bus 110 | walk
- 09:33-10:13 (40 min, transfers 0, walking distance 258 m): walk | bus 110 | walk
- 09:59-10:51 (52 min, transfers 1, walking distance 259 m): walk | rail REG | walk | bus 126 | walk
- 10:35-11:18 (43 min, transfers 0, walking distance 258 m): walk | bus 110 | walk

</details>

<details><summary>Mestre Piazza Ferretto → Piazzale Roma, 23:50</summary>

Warnings: graph_out_of_range

- 23:50-00:10 (21 min, transfers 0, walking distance 530 m): walk | bus 12L | walk
- 23:55-00:21 (26 min, transfers 0, walking distance 486 m): walk | bus 2 | walk
- 00:03-00:24 (22 min, transfers 0, walking distance 362 m): walk | bus N1 | walk
- 00:05-00:29 (24 min, transfers 0, walking distance 515 m): walk | bus 7E | walk
- 00:08-00:29 (21 min, transfers 0, walking distance 603 m): walk | bus 4L | walk

</details>

<details><summary>Padova FS → Mestre Piazza Ferretto, 23:00</summary>

Warnings: graph_out_of_range

- 23:04-23:50 (46 min, transfers 1, walking distance 734 m): walk | rail FR | walk | bus 2 | walk
- 23:20-23:58 (38 min, transfers 2, walking distance 692 m): walk | rail RV | rail REG | walk | bus 4L | walk

</details>

<details><summary>Mestre Piazza Ferretto → Corso del Popolo (900 m)</summary>

- 08:00-08:08 (8 min, transfers 0, walking distance 528 m): walk | bus 15 | walk
- 08:00-08:11 (12 min, transfers 0, walking distance 921 m): walk
- 08:03-08:15 (12 min, transfers 0, walking distance 873 m): walk | tram T2 | walk
- 08:07-08:17 (10 min, transfers 0, walking distance 805 m): walk | bus 9E | walk
- 08:11-08:22 (11 min, transfers 0, walking distance 778 m): walk | bus 4L | walk

</details>

<details><summary>Bologna Piazza Maggiore → via Indipendenza (300 m)</summary>

- 08:00-08:04 (5 min, transfers 0, walking distance 360 m): walk

</details>

<details><summary>Cavalese → Predazzo, 23:30 (nothing runs)</summary>

- 06:12-06:48 (36 min, transfers 0, walking distance 1078 m): walk | bus B101 | walk

</details>

<details><summary>Montebelluna FS → Valdobbiadene, Christmas (nothing runs)</summary>

- No itinerary returned.

</details>

<details><summary>Asolo → Treviso centro (no stop within 1000 m)</summary>

- No itinerary returned.

</details>

