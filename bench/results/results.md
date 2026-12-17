# TransitMesh Benchmark Results

Generated 2026-11-28T08:22:00Z by `bench/` (departure `2026-11-30T08:00:00+01:00`, Node v24.22.1).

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


## Startup and memory

Median (min-max) over 3 TransitMesh runs, cold start of fresh containers, page cache warm.

| Metric | TransitMesh (core + 3 graphs) |
| --- | --- |
| Startup to ready (total) | 4.3 (4.2-4.3) s |
| Graphs ready (3 services) | 2.5 (2.3-2.5) s (actv 2.3 (2.2-2.3) s, mom 2.4 (2.3-2.4) s, tren 2.5 (2.3-2.5) s) |
| Core ready (after graphs) | 1.8 (1.8-1.9) s |
| Peak RSS during startup | 755 (750-760) MB total (core 520 (516-525), actv 175 (175-175), mom 44 (44-44), tren 16 (16-16)) |
| Idle RSS after start | 635 (630-640) MB total (core 522 (517-527), actv 69 (69-69), mom 33 (32-33), tren 12 (11-12)) |
| On-disk graph artifacts | none (in-memory only; inputs 23.0 + 4.7 + 0.8 MB GTFS, 37.5 MB OSM) |

## Query latency, single client (ms, client-side wall time, 30 runs per pair after 500 warm-up requests)

| Pair | p50 (ms) | p95 (ms) | min (ms) | max (ms) | mean (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 16.6 | 19.5 | 15.0 | 20.6 | 16.9 |
| Mestre Piazza Ferretto → Treviso centro | 20.5 | 24.0 | 18.7 | 38.1 | 21.2 |
| Treviso centro → Padova (Corso Garibaldi) | 20.2 | 22.4 | 18.4 | 22.7 | 20.4 |
| Mestre stazione → Piazzale Roma | 14.4 | 15.7 | 13.4 | 16.2 | 14.5 |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 3.8 | 4.6 | 3.5 | 4.7 | 3.9 |
| Padova FS → Treviso Centrale | 20.6 | 23.1 | 19.4 | 25.6 | 21.0 |
| Mogliano Veneto centro → Piazzale Roma | 19.1 | 21.5 | 17.6 | 23.2 | 19.2 |
| Dolo centro → Piazzale Roma | 15.4 | 18.2 | 13.0 | 26.7 | 15.8 |
| Mira Taglio → Mestre stazione | 12.6 | 14.4 | 11.7 | 15.5 | 12.8 |
| Treviso Centrale → Venezia Santa Lucia | 24.2 | 28.0 | 22.2 | 28.7 | 24.7 |
| **median over pairs** | 17.8 | 20.5 | 16.3 | 22.9 | 18.1 |

## Concurrent load (closed loop, 20 s per level, requests cycle over the 10 pairs, client on the same machine)

| Clients | Throughput (req/s) | p50 (ms) | p95 (ms) | Errors |
| ---: | ---: | ---: | ---: | ---: |
| 4 | 211.8 | 19.5 | 27.6 | 0 |
| 16 | 296.5 | 54.6 | 80.0 | 0 |

## Itinerary output (one request per pair, 2026-11-30T08:00:00+01:00, 5 itineraries max)

Effective walking speed over all returned walk legs (48922 m total): 1.30 m/s.

| Pair | Itineraries | Earliest arrival | Min transfers | Fastest (min) | Max walk leg (m) |
| --- | ---: | :---: | ---: | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 5 | 08:48 | 0 | 40 | 794 |
| Mestre Piazza Ferretto → Treviso centro | 5 | 08:44 | 0 | 43 | 939 |
| Treviso centro → Padova (Corso Garibaldi) | 5 | 08:54 | 0 | 53 | 939 |
| Mestre stazione → Piazzale Roma | 5 | 08:16 | 0 | 15 | 394 |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 5 | 08:27 | 0 | 23 | 832 |
| Padova FS → Treviso Centrale | 5 | 09:22 | 1 | 57 | 373 |
| Mogliano Veneto centro → Piazzale Roma | 5 | 08:39 | 0 | 37 | 838 |
| Dolo centro → Piazzale Roma | 5 | 08:52 | 0 | 40 | 299 |
| Mira Taglio → Mestre stazione | 5 | 08:44 | 0 | 39 | 953 |
| Treviso Centrale → Venezia Santa Lucia | 5 | 09:14 | 1 | 61 | 483 |

Itineraries per pair (departure-arrival, minutes, transfers, walk metres, legs):

<details><summary>Piazzale Roma → Padova (Corso Garibaldi)</summary>

- 08:03-08:48 (45 min, 0 transfers, walk 1328 m): walk | rail RV | walk
- 08:03-08:48 (44 min, 1 transfers, walk 1341 m): walk | bus 6L | walk | rail RV | walk
- 08:08-08:48 (40 min, 1 transfers, walk 1126 m): walk | bus 2 | walk | rail RV | walk
- 08:11-08:54 (43 min, 0 transfers, walk 1328 m): walk | rail FR | walk
- 08:13-08:54 (40 min, 1 transfers, walk 1341 m): walk | bus 6 | walk | rail FR | walk

</details>

<details><summary>Mestre Piazza Ferretto → Treviso centro</summary>

- 08:00-08:44 (43 min, 1 transfers, walk 1360 m): walk | bus 15 | walk | rail RV | walk
- 08:03-09:04 (60 min, 1 transfers, walk 1531 m): walk | tram T2 | walk | rail REG | walk
- 08:06-09:04 (57 min, 1 transfers, walk 1808 m): walk | bus 31H | walk | rail REG | walk
- 08:09-09:04 (55 min, 1 transfers, walk 1923 m): walk | bus 2 | walk | rail REG | walk
- 08:01-09:07 (67 min, 0 transfers, walk 1468 m): walk | bus 8E | walk

</details>

<details><summary>Treviso centro → Padova (Corso Garibaldi)</summary>

- 08:00-08:54 (53 min, 1 transfers, walk 1733 m): walk | rail FR | rail FR | walk
- 08:00-09:04 (63 min, 0 transfers, walk 1733 m): walk | rail FR | walk
- 08:03-09:17 (73 min, 1 transfers, walk 1733 m): walk | rail REG | rail RV | walk
- 08:10-09:48 (97 min, 1 transfers, walk 1733 m): walk | rail REG | rail RV | walk
- 08:24-09:48 (83 min, 1 transfers, walk 1733 m): walk | rail REG | rail RV | walk

</details>

<details><summary>Mestre stazione → Piazzale Roma</summary>

- 08:00-08:16 (15 min, 1 transfers, walk 187 m): walk | bus 2 | bus 4L | walk
- 08:00-08:16 (16 min, 0 transfers, walk 226 m): walk | bus 2 | walk
- 08:01-08:19 (19 min, 2 transfers, walk 353 m): walk | bus 18 | bus 7L | bus 5 | walk
- 08:04-08:22 (17 min, 1 transfers, walk 487 m): walk | bus 7DE | bus 4L | walk
- 08:05-08:25 (19 min, 0 transfers, walk 478 m): walk | bus 6 | walk

</details>

<details><summary>Lido S.M. Elisabetta → Malamocco (ACTV only)</summary>

- 08:04-08:27 (23 min, 0 transfers, walk 963 m): walk | bus A | walk
- 08:14-08:37 (23 min, 0 transfers, walk 963 m): walk | bus B | walk
- 08:24-08:47 (23 min, 0 transfers, walk 963 m): walk | bus A | walk
- 08:29-08:52 (24 min, 0 transfers, walk 909 m): walk | bus 11 | walk
- 08:34-08:57 (23 min, 0 transfers, walk 963 m): walk | bus B | walk

</details>

<details><summary>Padova FS → Treviso Centrale</summary>

- 08:06-09:22 (76 min, 2 transfers, walk 505 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:20-09:22 (62 min, 2 transfers, walk 505 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:07-09:48 (101 min, 1 transfers, walk 569 m): walk | bus 101 | bus 170 | walk
- 08:44-09:48 (64 min, 2 transfers, walk 738 m): walk | rail FR | rail RV | walk | bus 170 | walk
- 08:51-09:48 (57 min, 2 transfers, walk 738 m): walk | rail RV | rail RV | walk | bus 170 | walk

</details>

<details><summary>Mogliano Veneto centro → Piazzale Roma</summary>

- 08:03-08:39 (37 min, 1 transfers, walk 471 m): walk | bus 8E | walk | bus 2 | walk
- 08:03-08:40 (37 min, 0 transfers, walk 383 m): walk | bus 8E | walk
- 08:09-08:55 (45 min, 0 transfers, walk 936 m): walk | bus 8E | walk
- 08:24-09:10 (45 min, 0 transfers, walk 936 m): walk | bus 8E | walk
- 08:42-09:32 (49 min, 1 transfers, walk 997 m): walk | bus 8E | walk | bus 4L | walk

</details>

<details><summary>Dolo centro → Piazzale Roma</summary>

- 08:06-08:52 (46 min, 1 transfers, walk 452 m): walk | bus 53E | walk | bus 4L | walk
- 08:06-08:55 (50 min, 0 transfers, walk 514 m): walk | bus 53E | walk
- 08:16-08:56 (40 min, 1 transfers, walk 392 m): walk | bus 53E | bus 4L | walk
- 08:26-09:09 (44 min, 0 transfers, walk 514 m): walk | bus 53E | walk
- 08:36-09:22 (46 min, 1 transfers, walk 452 m): walk | bus 53E | walk | bus 4L | walk

</details>

<details><summary>Mira Taglio → Mestre stazione</summary>

- 08:00-08:44 (44 min, 1 transfers, walk 807 m): walk | bus OMN3 | walk | rail REG | walk
- 08:05-08:44 (39 min, 0 transfers, walk 1547 m): walk | bus 53E | walk
- 08:15-08:57 (42 min, 1 transfers, walk 1350 m): walk | bus 53E | walk | bus 2 | walk
- 08:25-09:04 (39 min, 0 transfers, walk 1547 m): walk | bus 53E | walk
- 08:29-09:14 (44 min, 1 transfers, walk 848 m): walk | bus OMN3 | walk | rail REG | walk

</details>

<details><summary>Treviso Centrale → Venezia Santa Lucia</summary>

- 08:02-09:14 (72 min, 1 transfers, walk 884 m): walk | bus 7 | walk | rail REG | walk
- 08:03-09:14 (71 min, 1 transfers, walk 884 m): walk | bus 3 | walk | rail REG | walk
- 08:06-09:17 (71 min, 1 transfers, walk 640 m): walk | bus 1 | walk | rail REG | walk
- 08:12-09:17 (65 min, 1 transfers, walk 721 m): walk | bus 3 | walk | rail REG | walk
- 08:16-09:17 (61 min, 1 transfers, walk 881 m): walk | bus 120 | walk | rail REG | walk

</details>

