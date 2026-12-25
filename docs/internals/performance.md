# Performance and memory

Most of these numbers have a program behind them that you can run again. All were taken on one machine with the client on it, an Apple M4 Max unless another one is named, so they compare parts of TransitMesh with each other. They say little about a server under real traffic.

## Where the numbers are

| What | Where | How to repeat it |
| --- | --- | --- |
| Latency, throughput, start and memory of the ten-network stack in Docker, 34 journeys | [bench/results/results.md](../../bench/results/results.md) | [bench/README.md](../../bench/README.md) |
| Calls and rounds of single plans | below | `core/tests/interregional_real.rs` |
| Street network: load, memory, walks, shared vehicles | [core/README.md](../../core/README.md#size-and-speed) | `core/examples/street_bench.rs` |
| Reading an answer of a graph, binary and JSON | [core/README.md](../../core/README.md#reading-graph-answers) | `core/examples/ingest.rs` |
| Following a journey that is under way | [core/README.md](../../core/README.md#following-a-journey) | |
| Questions to one graph, and loading its feed | [graph/README.md](../../graph/README.md#performance-actv-feed_version-e51d7f890eb9) | `graph/examples/bench.rs` |
| Loading NeTEx | [graph/README.md](../../graph/README.md#netex) | |

In short: over ten networks the median journey takes 4.9 ms, the slowest of the 34 takes 21.5 ms, and sixteen clients together get 929 plans per second.

## Calls of a plan

Three graphs (Venice, Treviso, the railway) under a core with the streets of the whole north-east, over HTTP on one machine, a Wednesday at 08:00, five itineraries each. The rounds are those of all searches that can ask the graphs.

| Journey | Total | Waited for graphs | Calls | Rounds | Itineraries over two networks |
| --- | ---: | ---: | ---: | ---: | ---: |
| Venice to Padova | 4 ms | 2 ms | 23 | 20 | 3 of 5 |
| Mestre to Treviso | 3 ms | 2 ms | 19 | 19 | 3 of 5 |
| Treviso to Padova | 4 ms | 2 ms | 27 | 18 | none |
| Mestre to Venice | 1 ms | 1 ms | 10 | 16 | none |
| Along the Lido | under 1 ms | under 1 ms | 3 | 11 | none |

With one network more the calls go up. The waiting hardly does, because the calls of a round overlap.

```bash
scripts/fetch-data.sh
cargo test --release -p tm-core --test interregional_real -- --ignored --nocapture --test-threads 1
```

The test plans on 16 December 2026, so it needs timetables that hold on that day. For newer ones change `DEPARTURE` in it.

## With a vehicle of one's own

A plan with `own_vehicle` makes more searches at once. Medians over 300 random journeys around the large towns, with the ten networks: 8 ms without a vehicle, 11 ms with a bicycle that is left near a stop or in all three uses, 19 ms with a car. 95% of them need less than 20, 29, 27 and 44 ms. A request that does not ask for a vehicle pays nothing. The [README of the core](../../core/README.md#journeys-on-a-vehicle-of-ones-own) has the numbers for a whole country and for many clients.

## A whole country

With the 44 networks of the whole of Italy and its 67.6 million nodes the core is ready in 5.3 seconds, and the process has 4.25 GB on macOS. When a network changes, it builds the next planner in 1.1 seconds. The 44 graphs take about 2.7 GB together. The largest, the buses of Tuscany with 209,000 trips, has 0.9 GB and loaded in 5 seconds on a machine with 22 threads.
