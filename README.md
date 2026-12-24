# TransitMesh

TransitMesh plans journeys on public transport over any number of networks at once. It reads the streets from OpenStreetMap and the timetables from GTFS or NeTEx files, and it finds journeys across all of them, inside one town or over five operators and a lagoon.

![The web app with a journey from Trento to the island of Burano, by town bus, two trains and two ferries](docs/images/web-app.jpg)

<sup>Map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. Timetables: ACTV S.p.A. / Comune di Venezia, MOM Mobilità di Marca S.p.A., Trenitalia S.p.A. / CCISS MMTIS (GTFS by deryclem/trenitalia-gtfs), Trentino trasporti S.p.A., STA via Open Data Hub, TPER S.p.A. [Licences](docs/data-licences.md).</sup>

- **One search over all networks.** Each timetable lives in a small service of its own, and none of them knows the others. The core puts them together while it searches, so a change from a bus of one operator to a train of another is like any other change.
- **Networks come and go while it runs.** Start a service and its network is in the next plans, half a second later. Restart it on a new file and the timetable is updated. Nothing else stops.
- **No preparation.** Give it the files and it is ready in seconds. There is no graph to build first.
- **Fast.** With ten networks loaded a plan takes 4.9 ms in the median of the [benchmark](bench/results/results.md), on an Apple M4 Max.
- **Real time.** Delays and cancellations from GTFS Realtime and SIRI go into the search itself, and alerts and vehicle positions come with them.
- **More than buses and trains.** Ferries, shared bicycles, scooters and cars, walking directions, arrive-by, and plans that start on board.
- **No traces.** The core keeps nothing about a request, and its logs do not say where anybody is or goes.

It is a prototype, with [limits that you should know](docs/index.md#what-it-does-not-do).

## Try it

With [Rust](https://rustup.rs) 1.83 or later, and without any data:

```bash
git clone https://github.com/JustCris654/TransitMesh.git
cd TransitMesh
cargo build --release --workspace
target/release/tm-mock-graph                                                  # a fake timetable
TM_OSM_PATH=core/tests/fixtures/grid.osm.pbf target/release/tm-core           # in a second terminal
```

Then open <http://127.0.0.1:8080/>, or go on with [a real country in a few minutes](docs/index.md#plan-over-a-gtfs-timetable).

## Documentation

The same pages are on the [documentation site](https://justcris654.github.io/TransitMesh/), which also [plays three real plans in slow motion](https://justcris654.github.io/TransitMesh/internals/plan-in-motion.html).

| To use it | |
| --- | --- |
| [Use TransitMesh](docs/index.md) | Set up a core and graphs from GTFS and NeTEx, everything it does, its limits |
| [Examples](docs/examples.md) | Requests and their answers |
| [Deploy](docs/deploy.md) | Docker, updates, a public server, memory |
| [Configuration](docs/configuration.md) | Every option of the services |
| [Feeds](docs/feeds.md) | The ready-made stacks: 10 open networks of north-east Italy, 44 of the whole country |
| [Data and licences](docs/data-licences.md) | Who made the data, and the credits to show |

| To understand or change it | |
| --- | --- |
| [How it is built](docs/internals/index.md) | The parts, one plan step by step, and why |
| [API contract](docs/contracts.md) | The normative description of the APIs |
| [`AGENTS.md`](AGENTS.md) | Commands for building and testing, and rules for changes |

## Licence

The source code is released under the [GNU General Public License v3.0](LICENSE). Copyright 2026 Cristian Scapin. The licence covers the code only: maps and timetables have [their own](docs/data-licences.md).
