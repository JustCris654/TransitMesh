# Speed and size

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

Three graphs (Venice, Treviso, the railway) under a core with the streets of the whole north-east, over HTTP on one machine, a Wednesday at 08:00, five itineraries. "First" is the first plan of the pair; the very first of all also asks for the three calendars. The rounds are those of all searches that can ask the graphs.

| Pair | run | total ms | graph ms | wall ms | calls | per graph | rounds | itineraries | >= 2 graphs |
| --- | --- | ---: | ---: | ---: | ---: | --- | ---: | ---: | ---: |
| Piazzale Roma -> Padova | first | 4 | 4 | 2 | 23 | actv 9/2, mom 7/1, rail 7/1 | 20 | 5 | 3 |
| Piazzale Roma -> Padova | repeat | 3 | 3 | 1 | 20 | actv 8/1, mom 6/0, rail 6/0 | 20 | 5 | 3 |
| Mestre -> Treviso | first | 3 | 2 | 2 | 19 | actv 9/1, mom 6/0, rail 4/0 | 19 | 5 | 3 |
| Mestre -> Treviso | repeat | 3 | 2 | 2 | 19 | actv 9/1, mom 6/0, rail 4/0 | 19 | 5 | 3 |
| Treviso -> Padova | first | 4 | 4 | 2 | 27 | actv 9/1, mom 10/1, rail 8/0 | 18 | 5 | 0 |
| Treviso -> Padova | repeat | 4 | 3 | 2 | 27 | actv 9/1, mom 10/1, rail 8/0 | 18 | 5 | 0 |
| Mestre station -> Piazzale Roma | first | 1 | 1 | 1 | 10 | actv 5/0, mom 2/0, rail 3/0 | 16 | 5 | 0 |
| Mestre station -> Piazzale Roma | repeat | 1 | 1 | 1 | 10 | actv 5/0, mom 2/0, rail 3/0 | 16 | 5 | 0 |
| Lido S.M. Elisabetta -> Malamocco | first | 0 | 0 | 0 | 3 | actv 3/0 | 11 | 5 | 0 |

`per graph` is calls and milliseconds. The last column counts the itineraries that use two networks or more. With one network more the calls go up, the waiting hardly does, because the calls of a round overlap.

```bash
scripts/fetch-data.sh
cargo test --release -p tm-core --test interregional_real -- --ignored --nocapture --test-threads 1
```

The test plans on 16 December 2026, so it needs timetables that hold on that day. For newer ones change `DEPARTURE` in it.

## The whole country

The street network of Italy (67.6 million nodes) loads in 4 to 7 seconds and leaves the core with 4.2 GB. The 44 graphs take about 2.7 GB together; the largest, the buses of Tuscany with 209,000 trips, has 0.9 GB and loaded in 5 seconds on a machine with 22 threads. The core with the stops of all 44 linked has not been measured.
