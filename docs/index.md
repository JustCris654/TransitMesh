# Plan a journey across networks that know nothing of each other

TransitMesh is a journey planner for public transport. You give it a street map and any number of timetables, in GTFS or NeTEx, and it plans over all of them as if they were one. Each timetable runs in a small process of its own, so you can add, update or remove a network while the others keep answering.

This is one journey that it found, over the timetables of five networks:

<!-- board: Canazei to Chioggia, Tuesday 29 December 2026 -->
| Leaves | From | Line | To | Arrives | Network |
| --- | --- | --- | --- | --- | --- |
| 09:38 | Canazei, Via Pareda | Bus B101 | Cavalese | 10:53 | Trentino trasporti |
| 11:02 | Cavalese | Bus B140 | Ora station | 11:48 | Trentino trasporti |
| 11:55 | Ora | Train REG | Verona Porta Nuova | 13:56 | STA, South Tyrol |
| 14:00 | Verona Porta Nuova | Train FR | Venezia S. Lucia | 15:12 | Trenitalia |
| 15:24 | Ferrovia "C" | Ferry 5.1 | Lido S.M.E. | 16:02 | ACTV ferries |
| 16:10 | Santa Maria Elisabetta | Bus 11 | Pellestrina Cimitero | 16:53 | ACTV buses |
| 17:00 | Pellestrina Cimitero | Ferry 11 | Chioggia | 17:25 | ACTV ferries |

You can [watch how it was found](internals/plan-in-motion.md), call by call.

## Try it without any data

You need [Rust](https://rustup.rs) 1.83 or later, `curl` and [`jq`](https://jqlang.org). The repository has a tiny street grid and a fake timetable, enough to see an answer:

```bash
git clone https://github.com/JustCris654/TransitMesh.git
cd TransitMesh
cargo build --release --workspace
target/release/tm-mock-graph
```

That is the fake timetable, on port 8081. In a second terminal start the core, on port 8080:

```bash
TM_OSM_PATH=core/tests/fixtures/grid.osm.pbf target/release/tm-core
```

In a third one ask for a journey:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 45.4931, "lon": 12.2399},
  "to": {"lat": 45.4899, "lon": 12.2443},
  "departure": "2026-11-30T08:00:00+01:00"
}' | jq -c '.itineraries[] | [.departure, .arrival, [.legs[].mode]]'
```

```json
["2026-11-30T08:00:00+01:00","2026-11-30T08:08:50+01:00",["walk"]]
["2026-11-30T08:09:54+01:00","2026-11-30T08:14:06+01:00",["walk","bus","walk"]]
["2026-11-30T08:19:54+01:00","2026-11-30T08:24:06+01:00",["walk","bus","walk"]]
```

Stop both with Ctrl-C before you go on.

## Plan over a GTFS timetable

You need two things: a street map of the area in OpenStreetMap's `.osm.pbf` format, and a timetable. This example takes Luxembourg, because the whole country is a download of 66 MB:

```bash
mkdir -p data/luxembourg
curl -L -o data/luxembourg/streets.osm.pbf https://download.geofabrik.de/europe/luxembourg-latest.osm.pbf
curl -L -o data/luxembourg/gtfs.zip https://data.public.lu/fr/datasets/r/d99461d8-62f4-4bbe-99d8-482a9fb7dd08
```

The timetable is the one [published on 24 December 2026](https://data.public.lu/fr/datasets/horaires-et-arrets-des-transport-publics-gtfs/) and holds until 2 July 2027. For a later one take the link of the newest file on that page.

Start a graph, the process that serves one timetable:

```bash
target/release/tm-graph --port 8081 --feed data/luxembourg/gtfs.zip \
  --feed-id luxembourg --name "Luxembourg public transport" \
  --licence-name "CC BY 4.0" --licence-url https://creativecommons.org/licenses/by/4.0/ \
  --attribution "Administration des transports publics, data.public.lu"
```

Then, in another terminal, the core. It holds the streets and does the planning, and `TM_GRAPHS` tells it where the graph is:

```bash
TM_OSM_PATH=data/luxembourg/streets.osm.pbf \
TM_GRAPHS=luxembourg=http://127.0.0.1:8081 \
  target/release/tm-core
```

Both are ready in less than a second. From the airport to the castle of Vianden, on the morning of 12 January 2027:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.9340, "lon": 6.2050},
  "departure": "2027-01-12T09:00:00+01:00"
}' | jq -r '.itineraries[0].legs[] | select(.duration_s > 0) |
  [.departure[11:16], .mode, .route.short_name, "to", .to.name] | map(select(.)) | join(" ")'
```

```text
09:15 walk to Findel - Luxembourg Airport
09:17 tram T1 to Kirchberg, Rout Bréck - Pafendall (Tram)
09:35 walk to Pfaffenthal-Kirchberg, Gare
09:48 rail RE to Ettelbruck, Gare
10:13 walk to Ettelbruck, Gare routière
10:26 bus 170 to Holzthum, Um Schinker
10:51 bus 182 to Vianden, Bréck
11:13 walk to Destination
```

For more networks, start one `tm-graph` for each, on its own port and with its own `--feed-id`, and list them all: `TM_GRAPHS=one=http://127.0.0.1:8081,two=http://127.0.0.1:8082`. The street map must cover the area of all of them.

The four licence options are the name and the credit that the core passes on to every client. Set them for each feed: without them a graph shows texts of the default feed, which are wrong for yours.

## Plan over a NeTEx timetable

NeTEx needs no conversion and no other option. A graph takes an XML file, plain or gzipped, a zip, or a directory of any of these, and finds out by itself what it has been given. Luxembourg publishes its timetable in this format too:

```bash
curl -L -o data/luxembourg/netex.zip https://data.public.lu/fr/datasets/r/2619554d-a57e-4af4-9da3-44e2eebfe8c4
```

Stop the graph and the core, and start the graph on the other file:

```bash
target/release/tm-graph --port 8081 --feed data/luxembourg/netex.zip \
  --feed-id luxembourg --name "Luxembourg public transport" \
  --licence-name CC0 --licence-url https://creativecommons.org/publicdomain/zero/1.0/ \
  --attribution "Administration des transports publics, data.public.lu"
```

Then start the core with the same command as before, and ask the same question. A core with a list in `TM_GRAPHS` reads the stops of its graphs once, when it starts. The next section does without that restart.

GTFS and NeTEx graphs can stand side by side under one core. Some publishers keep the coordinates of the stops in a national registry, a file of its own: put it in one directory with the timetable and give the directory to the graph. What the reader takes from a NeTEx file, and what it leaves out, is in the [README of `tm-graph`](../graph/README.md#netex).

## Add and update networks while it runs

Stop the graph and the core again. This time give the core a secret and no list of graphs, and let every graph announce itself:

```bash
TM_REGISTER_TOKEN=a-long-secret TM_GRAPHS= \
TM_OSM_PATH=data/luxembourg/streets.osm.pbf \
  target/release/tm-core
```

```bash
TM_REGISTER_TOKEN=a-long-secret \
  target/release/tm-graph --port 8081 --feed data/luxembourg/gtfs.zip \
  --register-url http://127.0.0.1:8080 \
  --feed-id luxembourg --name "Luxembourg public transport" \
  --licence-name "CC BY 4.0" --licence-url https://creativecommons.org/licenses/by/4.0/ \
  --attribution "Administration des transports publics, data.public.lu"
```

About half a second after a graph is ready the core plans with it. Ask the core which graphs it knows:

```bash
curl -s -H "Authorization: Bearer a-long-secret" http://127.0.0.1:8080/admin/graphs |
  jq -c '.graphs[] | [.feed_id, .state, .feed_version]'
```

```json
["luxembourg","active","d7ffe53db945"]
```

- To add a network, start another graph with `--register-url`.
- To update a timetable, stop its graph and start it again on the new file. The other networks keep working in between.
- To remove a network, stop its graph with Ctrl-C or `kill`. One that crashed stays in the list, and answers carry a warning, until it is back or you remove it with `DELETE /admin/graphs/{feed_id}`. Without any network the core answers that it is not ready.
- When the core restarts, the graphs find it again within 30 seconds.

[Deploy](deploy.md) says how to do this across machines and containers, and how to run the ready-made stacks: ten networks of north-east Italy, or 44 of the whole country.

## Use the web app

The repository has a map in the browser, in Italian. It needs Node 22.12 or later, and finds a core on port 8080:

```bash
cd web
npm ci
npm run dev
```

Open <http://localhost:5173>. Choose the origin and the destination by name or on the map, then press "Cerca". `VITE_TM_MOCK=true npm run dev` shows the app with invented answers, without any other service.

![The web app with a journey from Trento to the island of Burano: the options on the left, the chosen one on the map, by town bus, two trains and two ferries](images/web-app.jpg)

*Map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. Timetables: ACTV S.p.A. / Comune di Venezia, MOM Mobilità di Marca S.p.A., Trenitalia S.p.A. / CCISS MMTIS (GTFS by deryclem/trenitalia-gtfs), Trentino trasporti S.p.A., STA via Open Data Hub, TPER S.p.A. Licences: [Data and licences](data-licences.md).*

For your own app there are two APIs on the same port: gRPC and gRPC-web with everything, and a small JSON one. Open <http://127.0.0.1:8080/> for a page with every gRPC method and a form to try it. [Examples](examples.md) has requests with their answers.

## What it does

**Plans**

- Public transport of any number of networks in one search, with walks between them along real streets.
- Leave after a time, or arrive by one.
- Up to 10 changes, or fewer when you say so. You can leave out buses, trams, trains or ferries.
- Up to three options, or five when you ask for them, each with the latest departure for its arrival, so nobody waits longer than needed.
- The next departure within 24 hours when nothing leaves in the hours you asked about.
- From or to a station as a whole, so that any of its platforms counts, or from a point on the map.
- From on board: what to do from the bus or train that you are on.
- Journeys on shared bicycles, kick scooters, mopeds and cars, from door to door or to and from a stop. The core reads the vehicles from public GBFS feeds: name them in [`TM_SHARING_FILE`](configuration.md#core-tm-core).
- Your walking speed, and how far you are willing to walk to a stop.

**Tells you about the journey**

- The way of every ride and walk on the map, and the steps of a walk: turns, stairs, crossings, bridges.
- Other departures of the same ride, and a warning when a change is tight.
- Delays, cancelled and added trips, skipped stops, alerts and vehicle positions, from GTFS Realtime or SIRI.
- How a journey that you have chosen stands now, without a new search.

**Finds stops and timetables**

- Stations and stops by name or area, in Italy also by [town](configuration.md#core-tm-core), with the stops of all networks grouped as a traveller sees them.
- The next departures of any stop, and the timetable of any trip or line.
- What moves now: vehicles of public transport, all alerts, shared vehicles and stations with free docks, range and price.
- A web app that shows all this and guides a traveller through the journey, stop by stop.

**Runs**

- One process per timetable, in GTFS or NeTEx, ready in seconds and without a build step before.
- Networks that come, go and change while the core serves.
- A network that does not answer is left out of the plan, and the answer says so.
- About 5 ms for a plan with ten networks loaded, in the [published benchmark](../bench/results/results.md).
- No log of where somebody is or goes.

## What it does not do

TransitMesh is a prototype.

- The streets are read once, when the core starts. A new network outside the street map is accepted, but none of its stops can be used until the core restarts with a larger map.
- There is public transport, walking and shared vehicles. Your own bicycle or car, fares, on-demand services and wheelchair access are not there.
- Real time depends on the publisher. Of the feeds in the two catalogs only those of ACTV (Venice) and Rome have an open source for it.
- Every change takes 60 seconds on top of the walk, whatever the station. `transfers.txt` and `levels.txt` of GTFS are not read, and neither is `frequencies.txt`.
- A network that would help only through a long detour is not asked: see [the choice of the networks](internals/search.md#which-networks-are-asked).
- The APIs have no accounts and no limit for each client. Put a proxy in front of a public one, see [Deploy](deploy.md#put-it-on-the-internet).
- When the clocks change, trips of the service day before or after can be an hour wrong in a plan.
- The web app is only in Italian, and some of its texts suppose that the networks are Italian too.
