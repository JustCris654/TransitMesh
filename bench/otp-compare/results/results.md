# TransitMesh vs OpenTripPlanner 2.10.0

Generated 2026-11-28T08:22:00Z by `bench/otp-compare` (departure `2026-11-30T08:00:00+01:00`, Node v24.22.1).

## Summary

OTP version: **2.10.0** (latest stable GitHub release, 2026-09-09; image `opentripplanner/opentripplanner:2.10.0`, Java 25).
One OTP graph with the same `region-walk.osm.pbf` and the three GTFS zips TransitMesh (TM) loads, nothing else.
Machine: the 8-core / 16 GB box, TM stack and both OTP servers running side by side (only one system is queried at a time), benchmark client on the same box.

- **Latency, single client, 10 OD pairs:** TM median p50 17.8 ms / p95 20.5 ms. OTP A median p50 48.1 ms / p95 56.9 ms, which is about 2.7x TM (range 1.8x to 5.0x by pair). OTP B (same graph, faster walk setting) median p50 61.1 / p95 82.9 ms, with two pairs at about 150 ms (they reproduced in a second pass; cause not investigated, plausibly a larger access/egress and direct-walk search at the higher speed).
- **Throughput:** at 4 clients TM 212 req/s, OTP A 80 req/s; at 16 clients TM 297 req/s, OTP A 151 req/s. No errors.
- **Memory:** TM total idle RSS about 635 MB (core 522 MB), OTP about 1.3 GB at idle with `-Xmx3g`. After the benchmark TM core grew to about 1.0 GB and each OTP to about 2.0 GB RSS, so the gap stays near 2x.
- **Build and startup:** OTP needs a 66 s graph build (peak RSS about 3 GB with `-Xmx4g`, 140 MB `graph.obj`) and then starts in 6.8 s. TM has no build step: its four processes are ready in 4.3 s from the raw files, with no file on disk.
- **Quality:** the two agree on the earliest arrival on 4 of 10 pairs and are within 4 min on 7 of 10 with OTP's native walking model (A); with the walking speed matched (B) 8 of 10 are within 3 min. Three pairs differ a lot (see below). OTP never beat TM's earliest arrival by more than 2 min (B, Lido: 2 min earlier; Mestre-Treviso: 1 min).

## Which numbers are comparable, and which are not

1. **Different jobs per request.** TM computes a Pareto set (arrival, transfers) with a RAPTOR search over the next 3 h of trips, then a few `later departure` reruns, over a walking graph it already linked at startup. OTP runs a range-Raptor search with a dynamically sized window, street routing for access, egress, direct walk and transfers on the full OSM graph (stairs, crossings, traffic signals, turn costs), generalized-cost optimisation, an itinerary filter chain and a GraphQL layer. A 2 to 5x latency gap is expected from that alone; it is not "the same algorithm, faster".
2. **TM is two hops (core to graph services over HTTP) and OTP is one process.** TM's latency includes about 8 to 15 loopback HTTP calls to the graph services and still wins.
3. **Walking model.** TM walks at a flat 1.3 m/s. OTP is configured with 1.3 m/s as well but its effective speed over the walk legs it returns is 1.08 m/s (stairs, crossings, signals), so every walk, and in Venice every bridge, takes about 20% longer. That alone explains most arrival-time differences: variant A. Variant B uses a nominal 1.55 m/s to get an effective 1.30 m/s, the same as TM, and a 770 s access/egress limit. B is a tuned setting, not OTP's default.
4. **Walk limits are in distance for TM and in time for OTP.** TM: 1000 m access/egress, 500 m (600 m between graphs) transfers. OTP: 1000 s (A) / 770 s (B) access/egress and 10 min transfers. OTP's longest walking leg was 1191 m (A, Lido), TM's 939 m. OTP created 20 599 pre-computed walk transfers, TM 27 152 (TM counts per-graph and cross-graph pairs separately).
5. **Itinerary counts.** TM asks for at most 5 and nearly always returns 5 (later departures fill the list). OTP's filter chain removes similar itineraries and returned 1 to 5. A and B differ from OTP's own default `numItineraries` (50); the `first:50` rows show that latency does not change much (the search is the same, only more is returned).
6. **Memory is not comparable like for like.** JVM RSS depends on the heap settings (`-Xmx3g`) and the GC. Peak RSS values are `VmHWM`; the build peak for OTP ranged from 2.3 to 3.2 GB across three runs because of GC timing.
7. **Noise.** Single run on a shared VM, N=30 per pair, p95 is therefore the second-highest sample. The box was paused by a VM snapshot once during the first 16-client OTP B load run (8.1 req/s, dmesg `virtual machine fork`); that cell was re-run and replaced. An earlier full pass (`results/bench-run1.json`, 20 warm-up requests per pair instead of 50) gave the same picture with higher OTP latencies (median p50 about 58 ms for A), so OTP's numbers are sensitive to JIT warm-up and a longer warm-up would lower them a little more. B's two slow pairs (Mestre to Treviso, Dolo to Piazzale Roma, about 150 ms) reproduced in both passes.
8. **TM's date handling.** The search date is 2026-11-30 08:00 (Monday), inside every feed's validity (MOM starts 2026-11-29). Both systems use the same `departure`; TM may delay the first walk to cut waiting, OTP may too, so the departure times differ by minutes.

## Quality differences

- **Same answer:** Mestre stazione to Piazzale Roma, Lido (ACTV only), Padova FS to Treviso Centrale, Treviso Centrale to Santa Lucia: same earliest arrival (+-1 min), same line numbers; 2 to 4 of the 5 itineraries have identical boarding times and routes. TM returns more alternatives (OTP's filter drops near-duplicates).
- **Walking time explains most of the rest.** Piazzale Roma to Padova: TM catches the 08:10 RV from Santa Lucia after a 534 m walk it times at 411 s (arrive 08:48). OTP's own walk from Piazzale Roma to the station area is 716 m and 672 s (to a point next to the station, with the bridge steps), so variant A cannot make that train and takes the 08:23 RV from Mestre (arrive 08:52); B walks as fast as TM and finds the 08:00 to 08:50 RV itinerary.
- **Mestre Piazza Ferretto to Treviso:** A arrives 21 min later than TM (bus 15 then the 08:14 RV vs bus 80 then REG); with the walking speed matched (B) OTP finds the same bus 15 + RV itinerary and is 1 min earlier than TM. Pure walk-time sensitivity.
- **Treviso centro to Padova:** TM boards the 08:13 Frecciarossa at Treviso Centrale after a 939 m walk with 58 s to spare, and also finds the change Frecciarossa 08:13 to Mestre 08:27, second Frecciarossa 08:30 to Padova 08:44 (arrive 08:54, with the final 10 min walk). OTP A cannot reach the 08:13 train in time (arrives 09:21). OTP B reaches it and returns the direct train (09:06), but **OTP's `similar-legs-filter-85p-1x` removes the faster FR>FR change** (checked with `itineraryFilterDebugProfile: LIST_ALL`: the 08:13 to 08:44 itinerary is found and then marked deleted). TM has no such filter, which is why it shows the earlier arrival.
- **Mira Taglio to Mestre stazione (32 min worse for OTP):** TM walks 953 m to the stop `Mira Alighieri`; OTP's shortest walk to the same stop is 2131 m (via service roads), so OTP cannot use ACTV 53E and returns one trip with 2 transfers. Both load the same walk-filtered OSM file, so one of them treats a link in that area differently (access tags, island pruning, or snapping). Not investigated further; it points at either a TM walking-graph shortcut or an OTP street-graph disconnect, and I cannot say which.
- **Walk-only itineraries:** OTP includes a direct walk when it is cost-competitive (variant B Lido: a 5.97 km, 64 min walk with the buses listed too). TM includes a walk-only itinerary only when it is at most 2 km or arrives first.
- **Modes and legs:** both report BUS/TRAM/RAIL/WALK (TM lower case); both name Trenitalia trains from the clipped feed the same way (`RV`, `REG`, `FR`). In OTP a transfer between two stops of different feeds is a separate WALK leg, as in TM. Intermediate stops and geometry were not compared. TM reports rail-to-rail changes at the same station as two rail legs with no walk, OTP the same.
- **Chioggia to Piazzale Roma** was tried and dropped from the pair list: TM found nothing in its 3 h window, OTP only a trip 4 h later.
- **Not covered:** OTP supports fares, accessibility, bikes, transfers across a larger set of modes and realtime; none of that was used, and TM has none of it.


## Graph build, startup and memory

Median (min-max) over 3 OTP runs and 3 TransitMesh runs, cold start of fresh containers, page cache warm.

| Metric | TransitMesh (core + 3 graphs) | OpenTripPlanner 2.10.0 (one graph) |
| --- | --- | --- |
| Graph build (time) | none: no build step, GTFS/OSM parsed at every start | 66.1 (65.5-66.5) s |
| Graph build peak RSS | n/a (see startup) | 3067 (2346-3245) MB (-Xmx4g) |
| Graph on disk | none (in-memory only); inputs 23.0+4.7+0.8 MB GTFS, 37.5 MB OSM | 140 (140-140) MB graph.obj |
| Startup to ready | 4.3 (4.2-4.3) s total (graphs 2.5 (2.3-2.5) s, then core 1.8 (1.8-1.9) s) | 6.8 (6.7-6.9) s (load graph.obj) |
| Peak RSS during startup | 755 (750-760) MB sum of 4 processes (core 520 (516-525)) | 1298 (1268-1426) MB (-Xmx3g) |
| Idle RSS after start | 635 (630-640) MB sum (core 522 (517-527), actv 69 (69-69), mom 33 (32-33), tren 12 (11-12)) | 1304 (1274-1432) MB |

## Query latency, single client (ms, client-side wall time, 30 runs per pair after 500 warm-up requests)

A = OTP with its native walking model (nominal 1.3 m/s, effective about 1.07), B = OTP with walk speed tuned so the effective speed matches TM (about 1.3 m/s). Both on the same graph.

| Pair | TM p50 | TM p95 | OTP A p50 | OTP A p95 | OTP B p50 | OTP B p95 | A/TM p50 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 16.6 | 19.5 | 44.6 | 52.0 | 46.0 | 65.7 | 2.7x |
| Mestre Piazza Ferretto → Treviso centro | 20.5 | 24.0 | 60.0 | 71.3 | 148.3 | 169.8 | 2.9x |
| Treviso centro → Padova (Corso Garibaldi) | 20.2 | 22.4 | 71.4 | 91.9 | 72.0 | 83.3 | 3.5x |
| Mestre stazione → Piazzale Roma | 14.4 | 15.7 | 51.1 | 65.5 | 60.3 | 82.5 | 3.6x |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 3.8 | 4.6 | 10.4 | 15.2 | 11.8 | 33.1 | 2.7x |
| Padova FS → Treviso Centrale | 20.6 | 23.1 | 47.8 | 56.2 | 53.0 | 75.8 | 2.3x |
| Mogliano Veneto centro → Piazzale Roma | 19.1 | 21.5 | 94.6 | 109.6 | 74.8 | 90.2 | 5.0x |
| Dolo centro → Piazzale Roma | 15.4 | 18.2 | 27.2 | 33.0 | 160.2 | 207.0 | 1.8x |
| Mira Taglio → Mestre stazione | 12.6 | 14.4 | 28.5 | 36.0 | 29.4 | 37.5 | 2.3x |
| Treviso Centrale → Venezia Santa Lucia | 24.2 | 28.0 | 48.3 | 57.6 | 61.9 | 85.5 | 2.0x |
| **median over pairs** | 17.8 | 20.5 | 48.1 | 56.9 | 61.1 | 82.9 | 2.7x |

`first:50` variant of OTP A (returns up to 50 itineraries instead of 5, closer to OTP's own default `numItineraries`):

| Pair | OTP A first:5 p50 / p95 | OTP A first:50 p50 / p95 |
| --- | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 44.6 / 52.0 | 47.1 / 62.0 |
| Mestre Piazza Ferretto → Treviso centro | 60.0 / 71.3 | 65.4 / 80.1 |
| Treviso centro → Padova (Corso Garibaldi) | 71.4 / 91.9 | 78.3 / 113.6 |
| Mestre stazione → Piazzale Roma | 51.1 / 65.5 | 64.9 / 86.9 |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 10.4 / 15.2 | 11.2 / 13.7 |
| Padova FS → Treviso Centrale | 47.8 / 56.2 | 53.8 / 70.1 |
| Mogliano Veneto centro → Piazzale Roma | 94.6 / 109.6 | 123.5 / 141.3 |
| Dolo centro → Piazzale Roma | 27.2 / 33.0 | 29.8 / 35.5 |
| Mira Taglio → Mestre stazione | 28.5 / 36.0 | 26.4 / 42.3 |
| Treviso Centrale → Venezia Santa Lucia | 48.3 / 57.6 | 65.6 / 97.5 |

## Concurrent load (closed loop, 20 s per level, requests cycle over the 10 pairs, client on the same machine)

| System | Clients | Throughput (req/s) | p50 ms | p95 ms | Errors |
| --- | ---: | ---: | ---: | ---: | ---: |
| TransitMesh | 4 | 211.8 | 19.5 | 27.6 | 0 |
| TransitMesh | 16 | 296.5 | 54.6 | 80.0 | 0 |
| OTP A first:5 | 4 | 79.7 | 47.8 | 95.1 | 0 |
| OTP A first:5 | 16 | 151.1 | 99.3 | 186.6 | 0 |
| OTP B first:5 | 4 | 57.7 | 55.8 | 143.6 | 0 |
| OTP B first:5 | 16 | 121.0 | 117.4 | 243.3 | 0 |
| OTP A first:50 | 4 | 70.0 | 51.8 | 110.9 | 0 |
| OTP A first:50 | 16 | 147.2 | 100.1 | 190.2 | 0 |

## Result quality (one request per pair, 2026-11-30 08:00 Europe/Rome, 5 itineraries max)

Effective walking speed over all walk legs returned: TM 1.30 m/s, OTP A 1.08 m/s, OTP B 1.30 m/s.

Earliest arrival is the earliest `end` over all returned itineraries (including walk-only). `common` = itineraries with the same boarding times and route names on every transit leg as one of TM's. Diff = OTP minus TM, minutes (positive = OTP arrives later).

| Pair | TM n / earliest / min transfers | OTP A n / earliest / min transfers | A diff | A common | OTP B n / earliest / min transfers | B diff | B common |
| --- | --- | --- | ---: | ---: | --- | ---: | ---: |
| Piazzale Roma → Padova (Corso Garibaldi) | 5 / 08:48 / 0 | 5 / 08:52 / 0 | 4 | 2 | 5 / 08:50 / 0 | 2 | 2 |
| Mestre Piazza Ferretto → Treviso centro | 5 / 08:44 / 0 | 5 / 09:05 / 0 | 21 | 0 | 5 / 08:43 / 0 | -1 | 1 |
| Treviso centro → Padova (Corso Garibaldi) | 5 / 08:54 / 0 | 5 / 09:21 / 0 | 27 | 1 | 5 / 09:06 / 0 | 12 | 2 |
| Mestre stazione → Piazzale Roma | 5 / 08:16 / 0 | 5 / 08:16 / 0 | 0 | 2 | 5 / 08:16 / 0 | 0 | 2 |
| Lido S.M. Elisabetta → Malamocco (ACTV only) | 5 / 08:27 / 0 | 5 / 08:27 / 0 | 0 | 4 | 5 / 08:25 / 0 | -2 | 4 |
| Padova FS → Treviso Centrale | 5 / 09:22 / 1 | 5 / 09:21 / 1 | 0 | 2 | 5 / 09:21 / 1 | 0 | 2 |
| Mogliano Veneto centro → Piazzale Roma | 5 / 08:39 / 0 | 3 / 08:40 / 0 | 1 | 1 | 3 / 08:40 / 0 | 0 | 1 |
| Dolo centro → Piazzale Roma | 5 / 08:52 / 0 | 5 / 08:55 / 0 | 4 | 2 | 5 / 08:55 / 0 | 3 | 2 |
| Mira Taglio → Mestre stazione | 5 / 08:44 / 0 | 1 / 09:15 / 2 | 32 | 0 | 1 / 09:15 / 2 | 32 | 0 |
| Treviso Centrale → Venezia Santa Lucia | 5 / 09:14 / 1 | 4 / 09:14 / 1 | 0 | 2 | 5 / 09:14 / 1 | 0 | 2 |

Longest single walk leg returned (m): roma-padova: TM 794, A 813, B 813; mestre-treviso: TM 939, A 948, B 948; treviso-padova: TM 939, A 948, B 948; mestrefs-roma: TM 394, A 564, B 593; lido: TM 832, A 1191, B 5965; padovafs-trevisofs: TM 373, A 371, B 812; mogliano-roma: TM 838, A 278, B 278; dolo-roma: TM 299, A 282, B 282; mira-mestrefs: TM 953, A 1158, B 1158; trevisofs-slucia: TM 483, A 477, B 504

Itineraries per pair (departure-arrival, minutes, transfers, walk metres, legs):

<details><summary>Piazzale Roma → Padova (Corso Garibaldi)</summary>

**TransitMesh**

- 08:03-08:48 (45 min, 0 transfers, walk 1328 m): walk | rail RV | walk
- 08:03-08:48 (44 min, 1 transfers, walk 1341 m): walk | bus 6L | walk | rail RV | walk
- 08:08-08:48 (40 min, 1 transfers, walk 1126 m): walk | bus 2 | walk | rail RV | walk
- 08:11-08:54 (43 min, 0 transfers, walk 1328 m): walk | rail FR | walk
- 08:13-08:54 (40 min, 1 transfers, walk 1341 m): walk | bus 6 | walk | rail FR | walk

**OTP A**

- 08:04-08:52 (48 min, 1 transfers, walk 1335 m): walk | bus 6L | walk | rail RV | walk
- 08:08-08:58 (50 min, 1 transfers, walk 1097 m): walk | bus 2 | walk | rail FR | walk
- 08:07-08:58 (51 min, 0 transfers, walk 1492 m): walk | rail FR | walk
- 08:14-09:02 (48 min, 1 transfers, walk 1335 m): walk | bus 6 | walk | rail FR | walk
- 08:20-09:08 (48 min, 1 transfers, walk 1097 m): walk | bus 2 | walk | rail FR | walk

**OTP B**

- 08:00-08:50 (49 min, 0 transfers, walk 1492 m): walk | rail RV | walk
- 08:08-08:56 (47 min, 0 transfers, walk 1492 m): walk | rail FR | walk
- 08:14-09:00 (46 min, 1 transfers, walk 1335 m): walk | bus 6 | walk | rail FR | walk
- 08:20-09:06 (46 min, 1 transfers, walk 1097 m): walk | bus 2 | walk | rail FR | walk
- 08:24-09:06 (42 min, 2 transfers, walk 951 m): walk | bus 6L | walk | rail REG | rail FR | walk

</details>

<details><summary>Mestre Piazza Ferretto → Treviso centro</summary>

**TransitMesh**

- 08:00-08:44 (43 min, 1 transfers, walk 1360 m): walk | bus 15 | walk | rail RV | walk
- 08:03-09:04 (60 min, 1 transfers, walk 1531 m): walk | tram T2 | walk | rail REG | walk
- 08:06-09:04 (57 min, 1 transfers, walk 1808 m): walk | bus 31H | walk | rail REG | walk
- 08:09-09:04 (55 min, 1 transfers, walk 1923 m): walk | bus 2 | walk | rail REG | walk
- 08:01-09:07 (67 min, 0 transfers, walk 1468 m): walk | bus 8E | walk

**OTP A**

- 08:02-09:05 (63 min, 1 transfers, walk 1295 m): walk | bus 80 | walk | rail REG | walk
- 08:06-09:08 (61 min, 0 transfers, walk 1056 m): walk | bus 8E | walk
- 08:08-09:08 (60 min, 0 transfers, walk 1105 m): walk | bus 8E | walk
- 08:23-09:20 (57 min, 1 transfers, walk 1495 m): walk | tram T2 | walk | rail RV | walk
- 08:35-09:33 (58 min, 1 transfers, walk 1613 m): walk | bus 2 | walk | rail REG | walk

**OTP B**

- 08:01-08:43 (42 min, 1 transfers, walk 1327 m): walk | bus 15 | walk | rail RV | walk
- 08:03-09:03 (60 min, 1 transfers, walk 1295 m): walk | bus 80 | walk | rail REG | walk
- 08:07-09:06 (59 min, 0 transfers, walk 1056 m): walk | bus 8E | walk
- 08:09-09:07 (58 min, 0 transfers, walk 1105 m): walk | bus 8E | walk
- 08:31-09:18 (47 min, 1 transfers, walk 1327 m): walk | bus 15 | walk | rail RV | walk

</details>

<details><summary>Treviso centro → Padova (Corso Garibaldi)</summary>

**TransitMesh**

- 08:00-08:54 (53 min, 1 transfers, walk 1733 m): walk | rail FR | rail FR | walk
- 08:00-09:04 (63 min, 0 transfers, walk 1733 m): walk | rail FR | walk
- 08:03-09:17 (73 min, 1 transfers, walk 1733 m): walk | rail REG | rail RV | walk
- 08:10-09:48 (97 min, 1 transfers, walk 1733 m): walk | rail REG | rail RV | walk
- 08:24-09:48 (83 min, 1 transfers, walk 1733 m): walk | rail REG | rail RV | walk

**OTP A**

- 08:02-09:21 (79 min, 1 transfers, walk 1761 m): walk | rail REG | rail RV | walk
- 08:39-09:52 (73 min, 1 transfers, walk 1761 m): walk | rail RV | rail RV | walk
- 08:08-09:57 (108 min, 0 transfers, walk 1295 m): walk | bus 101 | walk
- 08:53-10:08 (75 min, 1 transfers, walk 1761 m): walk | rail REG | rail FR | walk
- 08:38-10:25 (106 min, 0 transfers, walk 1295 m): walk | bus 101 | walk

**OTP B**

- 08:01-09:06 (65 min, 0 transfers, walk 1761 m): walk | rail FR | walk
- 08:04-09:19 (75 min, 1 transfers, walk 1761 m): walk | rail REG | rail RV | walk
- 08:41-09:50 (69 min, 1 transfers, walk 1761 m): walk | rail RV | rail RV | walk
- 08:10-09:55 (105 min, 0 transfers, walk 1295 m): walk | bus 101 | walk
- 08:55-10:06 (71 min, 1 transfers, walk 1761 m): walk | rail REG | rail FR | walk

</details>

<details><summary>Mestre stazione → Piazzale Roma</summary>

**TransitMesh**

- 08:00-08:16 (15 min, 1 transfers, walk 187 m): walk | bus 2 | bus 4L | walk
- 08:00-08:16 (16 min, 0 transfers, walk 226 m): walk | bus 2 | walk
- 08:01-08:19 (19 min, 2 transfers, walk 353 m): walk | bus 18 | bus 7L | bus 5 | walk
- 08:04-08:22 (17 min, 1 transfers, walk 487 m): walk | bus 7DE | bus 4L | walk
- 08:05-08:25 (19 min, 0 transfers, walk 478 m): walk | bus 6 | walk

**OTP A**

- 08:00-08:16 (16 min, 0 transfers, walk 204 m): walk | bus 2 | walk
- 08:03-08:24 (22 min, 0 transfers, walk 459 m): walk | bus 6 | walk
- 08:05-08:26 (22 min, 0 transfers, walk 626 m): walk | bus 7L | walk
- 08:11-08:27 (16 min, 0 transfers, walk 204 m): walk | bus 2 | walk
- 08:12-08:32 (20 min, 2 transfers, walk 203 m): walk | rail REG | walk | bus PK1 | bus 4L | walk

**OTP B**

- 08:00-08:16 (16 min, 0 transfers, walk 204 m): walk | bus 2 | walk
- 08:01-08:24 (23 min, 0 transfers, walk 795 m): walk | bus 53E | walk
- 08:04-08:24 (20 min, 0 transfers, walk 459 m): walk | bus 6 | walk
- 08:06-08:26 (20 min, 0 transfers, walk 626 m): walk | bus 7L | walk
- 08:11-08:27 (16 min, 0 transfers, walk 204 m): walk | bus 2 | walk

</details>

<details><summary>Lido S.M. Elisabetta → Malamocco (ACTV only)</summary>

**TransitMesh**

- 08:04-08:27 (23 min, 0 transfers, walk 963 m): walk | bus A | walk
- 08:14-08:37 (23 min, 0 transfers, walk 963 m): walk | bus B | walk
- 08:24-08:47 (23 min, 0 transfers, walk 963 m): walk | bus A | walk
- 08:29-08:52 (24 min, 0 transfers, walk 909 m): walk | bus 11 | walk
- 08:34-08:57 (23 min, 0 transfers, walk 963 m): walk | bus B | walk

**OTP A**

- 08:04-08:27 (23 min, 0 transfers, walk 899 m): walk | bus A | walk
- 08:14-08:37 (23 min, 0 transfers, walk 899 m): walk | bus B | walk
- 08:19-08:44 (25 min, 0 transfers, walk 1313 m): walk | bus C | walk
- 08:24-08:47 (23 min, 0 transfers, walk 899 m): walk | bus A | walk
- 08:34-08:57 (23 min, 0 transfers, walk 899 m): walk | bus B | walk

**OTP B**

- 08:00-09:04 (65 min, 0 transfers, walk 5965 m): walk
- 08:04-08:25 (21 min, 0 transfers, walk 899 m): walk | bus A | walk
- 08:14-08:35 (21 min, 0 transfers, walk 899 m): walk | bus B | walk
- 08:24-08:45 (21 min, 0 transfers, walk 899 m): walk | bus A | walk
- 08:34-08:55 (21 min, 0 transfers, walk 899 m): walk | bus B | walk

</details>

<details><summary>Padova FS → Treviso Centrale</summary>

**TransitMesh**

- 08:06-09:22 (76 min, 2 transfers, walk 505 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:20-09:22 (62 min, 2 transfers, walk 505 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:07-09:48 (101 min, 1 transfers, walk 569 m): walk | bus 101 | bus 170 | walk
- 08:44-09:48 (64 min, 2 transfers, walk 738 m): walk | rail FR | rail RV | walk | bus 170 | walk
- 08:51-09:48 (57 min, 2 transfers, walk 738 m): walk | rail RV | rail RV | walk | bus 170 | walk

**OTP A**

- 08:17-09:21 (64 min, 2 transfers, walk 467 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:07-09:48 (101 min, 1 transfers, walk 553 m): walk | bus 101 | bus 170 | walk
- 08:48-09:51 (63 min, 2 transfers, walk 467 m): walk | rail RV | rail RV | walk | bus 61 | walk
- 09:01-10:07 (66 min, 2 transfers, walk 759 m): walk | rail FR | rail FR | walk | bus 1 | walk
- 08:41-10:07 (86 min, 1 transfers, walk 759 m): walk | rail FR | walk | bus 1 | walk

**OTP B**

- 08:18-09:21 (64 min, 2 transfers, walk 467 m): walk | rail REG | rail RV | walk | bus 61 | walk
- 08:07-09:47 (100 min, 1 transfers, walk 553 m): walk | bus 101 | bus 170 | walk
- 08:49-09:51 (63 min, 2 transfers, walk 467 m): walk | rail RV | rail RV | walk | bus 61 | walk
- 09:02-10:00 (59 min, 2 transfers, walk 1200 m): walk | rail FR | rail FR | walk | bus 7 | walk
- 08:42-10:00 (79 min, 1 transfers, walk 1200 m): walk | rail FR | walk | bus 7 | walk

</details>

<details><summary>Mogliano Veneto centro → Piazzale Roma</summary>

**TransitMesh**

- 08:03-08:39 (37 min, 1 transfers, walk 471 m): walk | bus 8E | walk | bus 2 | walk
- 08:03-08:40 (37 min, 0 transfers, walk 383 m): walk | bus 8E | walk
- 08:09-08:55 (45 min, 0 transfers, walk 936 m): walk | bus 8E | walk
- 08:24-09:10 (45 min, 0 transfers, walk 936 m): walk | bus 8E | walk
- 08:42-09:32 (49 min, 1 transfers, walk 997 m): walk | bus 8E | walk | bus 4L | walk

**OTP A**

- 08:03-08:40 (37 min, 0 transfers, walk 370 m): walk | bus 8E | walk
- 08:18-08:55 (37 min, 0 transfers, walk 370 m): walk | bus 8E | walk
- 08:33-09:10 (37 min, 0 transfers, walk 370 m): walk | bus 8E | walk

**OTP B**

- 08:03-08:40 (36 min, 0 transfers, walk 370 m): walk | bus 8E | walk
- 08:18-08:55 (36 min, 0 transfers, walk 370 m): walk | bus 8E | walk
- 08:33-09:10 (36 min, 0 transfers, walk 370 m): walk | bus 8E | walk

</details>

<details><summary>Dolo centro → Piazzale Roma</summary>

**TransitMesh**

- 08:06-08:52 (46 min, 1 transfers, walk 452 m): walk | bus 53E | walk | bus 4L | walk
- 08:06-08:55 (50 min, 0 transfers, walk 514 m): walk | bus 53E | walk
- 08:16-08:56 (40 min, 1 transfers, walk 392 m): walk | bus 53E | bus 4L | walk
- 08:26-09:09 (44 min, 0 transfers, walk 514 m): walk | bus 53E | walk
- 08:36-09:22 (46 min, 1 transfers, walk 452 m): walk | bus 53E | walk | bus 4L | walk

**OTP A**

- 08:06-08:55 (50 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:16-08:56 (41 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:26-09:09 (44 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:46-09:30 (45 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:56-09:39 (44 min, 0 transfers, walk 483 m): walk | bus 53E | walk

**OTP B**

- 08:06-08:55 (48 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:16-08:56 (39 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:26-09:09 (42 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:46-09:30 (43 min, 0 transfers, walk 483 m): walk | bus 53E | walk
- 08:56-09:39 (42 min, 0 transfers, walk 483 m): walk | bus 53E | walk

</details>

<details><summary>Mira Taglio → Mestre stazione</summary>

**TransitMesh**

- 08:00-08:44 (44 min, 1 transfers, walk 807 m): walk | bus OMN3 | walk | rail REG | walk
- 08:05-08:44 (39 min, 0 transfers, walk 1547 m): walk | bus 53E | walk
- 08:15-08:57 (42 min, 1 transfers, walk 1350 m): walk | bus 53E | walk | bus 2 | walk
- 08:25-09:04 (39 min, 0 transfers, walk 1547 m): walk | bus 53E | walk
- 08:29-09:14 (44 min, 1 transfers, walk 848 m): walk | bus OMN3 | walk | rail REG | walk

**OTP A**

- 08:15-09:15 (60 min, 2 transfers, walk 1244 m): walk | bus OMN3 | bus OMN3 | walk | rail REG | walk

**OTP B**

- 08:18-09:15 (58 min, 2 transfers, walk 1244 m): walk | bus OMN3 | bus OMN3 | walk | rail REG | walk

</details>

<details><summary>Treviso Centrale → Venezia Santa Lucia</summary>

**TransitMesh**

- 08:02-09:14 (72 min, 1 transfers, walk 884 m): walk | bus 7 | walk | rail REG | walk
- 08:03-09:14 (71 min, 1 transfers, walk 884 m): walk | bus 3 | walk | rail REG | walk
- 08:06-09:17 (71 min, 1 transfers, walk 640 m): walk | bus 1 | walk | rail REG | walk
- 08:12-09:17 (65 min, 1 transfers, walk 721 m): walk | bus 3 | walk | rail REG | walk
- 08:16-09:17 (61 min, 1 transfers, walk 881 m): walk | bus 120 | walk | rail REG | walk

**OTP A**

- 08:02-09:14 (72 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail REG | walk
- 08:11-09:17 (66 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail REG | walk
- 08:27-09:29 (62 min, 1 transfers, walk 755 m): walk | bus 61 | walk | rail RV | walk
- 08:47-09:47 (60 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail REG | walk

**OTP B**

- 08:03-09:14 (71 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail REG | walk
- 08:12-09:17 (65 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail REG | walk
- 08:33-09:29 (57 min, 1 transfers, walk 1022 m): walk | bus 104 | walk | rail RV | walk
- 08:48-09:47 (59 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail REG | walk
- 09:07-10:14 (67 min, 1 transfers, walk 712 m): walk | bus 3 | walk | rail RV | walk

</details>

