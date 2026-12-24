# TransitMesh

TransitMesh is a journey planner for public transport that you run over your own data. Give it a street map from OpenStreetMap and any number of timetables, in GTFS or NeTEx, and it finds journeys across all of them, also from a bus of one operator to a train of another.

![Two graphs, each with one timetable, register with a core that holds the streets. An app asks the core for journeys](docs/images/overview.svg)

- **Each network in a process of its own.** The core has the streets and the search, a graph has one timetable, and none of them knows the others. Networks can join, change and leave while the rest goes on.
- **Nothing to prepare.** Point a graph at the file as it was published. A town loads in milliseconds, a small country in half a second, and the core plans with it half a second later.
- **Real time in the search.** Delays and cancellations from GTFS Realtime and SIRI Lite, with alerts and vehicle positions.
- **More than timetables.** Shared bicycles, scooters and cars, the traveller's own bicycle or car up to the station, directions for walks, arrive-by, and plans that start on board.
- **Fast.** With ten networks loaded a plan takes 4.9 ms in the median of the [benchmark](bench/results/results.md), on an Apple M4 Max.
- **No traces.** The core keeps nothing about a request, and its logs do not say where anybody is or goes.

It is a prototype, with [limits that you should know](docs/index.md#what-it-does-not-do).

## Try it

With [Rust](https://rustup.rs) 1.83 or later. The repository has a tiny street grid and a program that plays a timetable, so this needs no data:

```bash
git clone https://github.com/JustCris654/TransitMesh.git
cd TransitMesh
cargo build --release --workspace
target/release/tm-mock-graph                                                  # an invented timetable
TM_OSM_PATH=core/tests/fixtures/grid.osm.pbf target/release/tm-core           # in a second terminal
```

Then open <http://127.0.0.1:8080/>, which has a form for every method of the API. [The guide](docs/index.md) goes on with real data: two networks that meet at a border, and a journey that crosses it.

![The web app with a journey from Lexy in France to Luxembourg, by bus and train](docs/images/web-app.jpg)

<sup>The web app over the data of the guide. Map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. Timetables: Administration des transports publics, Luxembourg (CC0); TGL, réseau de transport du Grand Longwy (Licence Ouverte 2.0).</sup>

## Documentation

It is on the [documentation site](https://justcris654.github.io/TransitMesh/), and here:

- [Guide](docs/index.md): from nothing to a core with your own networks. Then [requests with their answers](docs/examples.md), [live data and vehicles](docs/more-data.md), [deployment](docs/deploy.md) and [configuration](docs/configuration.md).
- [API](docs/contracts.md): the gRPC and the JSON API, for apps.
- [Architecture](docs/internals/index.md): how it works inside, and why.
- [`AGENTS.md`](AGENTS.md): how to build, test and change it.

The Compose files at the root are [an example with many networks](docs/deploy.md#an-example-with-many-networks), over open data of Italy.

## Licence

The source code is released under the [GNU General Public License v3.0](LICENSE). Copyright 2026 Cristian Scapin. The licence covers the code only. Maps and timetables have [licences of their own](docs/data-licences.md).
