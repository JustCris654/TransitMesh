# Performance and memory

These benchmarks compare aspects of TransitMesh on a single machine with a local client. They do not predict production performance under real traffic. Unless otherwise specified, the measurements used an Apple M4 Max. The published figures predate the search and timetable optimisations in #75 and #77. Exact build revisions were not recorded.

## Benchmark reference

| Measurement | Results | Code or instructions |
| --- | --- | --- |
| Latency and throughput for 34 origin-destination pairs on ten feeds in Docker, plus startup and memory for a three-feed subset | [bench/results/results.md](../../bench/results/results.md) | [bench/README.md](../../bench/README.md) |
| Graph calls and RAPTOR rounds per plan | Table below | `core/tests/interregional_real.rs` |
| Street network loading, memory, walking and vehicle routing | [core/README.md](../../core/README.md#size-and-speed) | `core/examples/street_bench.rs` |
| Decoding binary and JSON graph responses | [core/README.md](../../core/README.md#processing-graph-responses) | `core/examples/ingest.rs` |
| Itinerary refresh | [core/README.md](../../core/README.md#itinerary-refresh) | |
| Feed loading and graph queries | [graph/README.md](../../graph/README.md#performance-actv-feed_version-e51d7f890eb9) | `graph/examples/bench.rs` |
| NeTEx import | [graph/README.md](../../graph/README.md#netex) | |

In the Docker benchmark published on 23 December 2026, the median p50 latency across 34 pairs was 4.9 ms. The highest pair p50 was 21.5 ms. Sixteen concurrent clients sustained 929 plans per second.

## Graph calls per plan

The release build used the street network of north-east Italy and three graph services in the same process, connected over loopback HTTP. The feeds were ACTV in Venice, MOM in Treviso and Trenitalia Veneto. Each request specified a Wednesday departure at 08:00 and up to five itineraries. The results, published on 23 December 2026, cover the first request for each pair. Only the first pair incurred the initial calendar queries. Rounds include searches for later departures.

| Journey | Total | Graph wait | Calls | Rounds | Itineraries using at least two networks |
| --- | ---: | ---: | ---: | ---: | ---: |
| Venice to Padova | 4 ms | 2 ms | 23 | 20 | 3 of 5 |
| Mestre to Treviso | 3 ms | 2 ms | 19 | 19 | 3 of 5 |
| Treviso to Padova | 4 ms | 2 ms | 27 | 18 | none |
| Mestre to Venice | 1 ms | 1 ms | 10 | 16 | none |
| Along the Lido | under 1 ms | under 1 ms | 3 | 11 | none |

Adding a graph can increase the call count with little effect on elapsed time because the core queries graphs in parallel within a round. Run the test in release mode with the following commands.

```bash
scripts/fetch-data.sh
cargo test --release -p tm-core --test interregional_real -- --ignored --nocapture --test-threads 1
```

The test uses 16 December 2026 as the service date. If your feeds cover a different period, adjust `DEPARTURE` in the test.

## The traveller's own vehicle

With `own_vehicle` the core runs additional searches in parallel. The measurements published on 24 December 2026 cover 300 random journeys around major cities in north-east Italy using ten feeds. A local client sent one request at a time.

| Vehicle use | p50 | p95 |
| --- | ---: | ---: |
| Without a vehicle | 8 ms | 20 ms |
| Bicycle parked near a stop | 11 ms | 29 ms |
| Bicycle with all three uses enabled | 11 ms | 27 ms |
| Car parked near a stop | 19 ms | 44 ms |

Requests without a vehicle showed no measurable overhead. The [core README](../../core/README.md#vehicle-search-measurements) includes national and concurrent results.

## Nationwide deployment

The core measurements published on 25 December 2026 used 44 feeds and 67.6 million OSM nodes. The core became ready in 5.3 seconds and used 4.25 GB of resident memory on macOS. Rebuilding the planner after a graph update took 1.1 seconds.

The graph measurements came from a separate Docker deployment on 2 December 2026. The 44 graphs used about 2.7 GB of resident memory in total. The largest graph served 209,000 bus trips in Tuscany, used 0.9 GB and loaded in 5 seconds on a machine with 22 threads. The processor model for that test was not recorded.
