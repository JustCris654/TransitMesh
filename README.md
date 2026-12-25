# TransitMesh

TransitMesh is a public transport journey planner you can run with your own data. It combines an OpenStreetMap street network with any number of GTFS or NeTEx timetables. A single itinerary can take you from a local bus to another operator's train, even when the two feeds share no stop IDs.

![Two graphs register their timetables with the core. The core connects their stops using the street network and returns itineraries to the app.](docs/images/overview.svg)

- **Independent networks.** The core manages streets and runs the search. Each graph serves one timetable dataset (feed) in a separate process. Graphs need no knowledge of each other. You can add, update or remove a feed while the others remain available.
- **Direct import.** Each graph reads the published feed at startup. The core batches registrations for half a second before it rebuilds the planner.
- **Real-time routing.** The search accounts for delays and cancellations reported through GTFS Realtime and SIRI Lite. Clients can also display alerts and vehicle positions.
- **Journey options.** Combine public transport with walking directions, shared bicycles, scooters and cars, or the traveller's own bicycle or car. Set an arrival deadline or plan the rest of a journey from on board a vehicle.
- **Privacy.** The core retains no per-request journey data. Its logs exclude travellers' locations and destinations.

TransitMesh is a prototype. Review the [limitations](docs/index.md#limitations) before deploying it.

## Performance

In the [benchmark](bench/results/results.md) published on 23 December 2026, the median of the single-client median response times was 4.9 ms across 34 origin-destination pairs. The test used Docker on an Apple M4 Max with ten feeds from north-east Italy. The build predates the search and timetable optimisations in #75 and #77. The exact build revision was not recorded.

The import estimates published on 25 December 2026 were milliseconds for a town network and about half a second for a small country. The estimates did not identify specific feeds, hardware or a build revision.

## Try it locally

Install [Rust](https://rustup.rs) 1.83 or later. The repository includes a small street grid and a mock graph with a test timetable, so you can try the planner without downloading any transport data.

```bash
git clone https://github.com/JustCris654/TransitMesh.git
cd TransitMesh
cargo build --release --workspace
target/release/tm-mock-graph                                                  # an invented timetable
TM_OSM_PATH=core/tests/fixtures/grid.osm.pbf target/release/tm-core           # in a second terminal
```

Open <http://127.0.0.1:8080/> to try each gRPC method in a browser. The [guide](docs/index.md) shows how to load two real networks and plan a cross-border journey.

![The web app shows a bus and train itinerary from Lexy in France to Luxembourg.](docs/images/web-app.jpg)

<sup>The web app uses the guide's data. Map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. Timetables: Administration des transports publics, Luxembourg (CC0); TGL, réseau de transport du Grand Longwy (Licence Ouverte 2.0).</sup>

## Documentation

Read the [documentation site](https://justcris654.github.io/TransitMesh/) or browse the source files here.

- [Set up the planner](docs/index.md), [try the API examples](docs/examples.md) and [add real-time data and vehicles](docs/more-data.md).
- [Deploy TransitMesh](docs/deploy.md) and check the [configuration reference](docs/configuration.md).
- [Build a client](docs/api.md) with the gRPC or JSON API.
- [Explore the architecture](docs/internals/index.md) and design decisions.
- [`AGENTS.md`](AGENTS.md) explains how to build, test and modify the project.

The Compose files in the repository root provide [two larger deployments](docs/deploy.md#italian-example-deployments) using open data from Italy.

## Licence

The source code is released under the [GNU General Public License v3.0](LICENSE). Copyright 2026 Cristian Scapin. The licence covers the code only. Maps and timetables have [separate licences](docs/data-licences.md).
