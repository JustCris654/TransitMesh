# Plan journeys over your own timetables

TransitMesh is a journey planner for public transport that you run yourself. You give it a street map from OpenStreetMap and any number of timetables, in GTFS or NeTEx, and it finds journeys across all of them, also where one network ends and the next one begins.

It is made of two programs. The **core** holds the streets and does the planning. A **graph** holds one timetable, and there is one for each network. A graph tells the core that it is there, so you can add, update or stop a network while the others go on.

![Two graphs, one with the timetable of Luxembourg and one with the buses of Longwy, register with a core that holds the streets. An app asks the core for journeys](images/overview.svg)

This guide sets up two networks that meet at a border: the public transport of Luxembourg, and the town buses of Longwy, a few kilometres away in France. Any laptop is enough. To use your own networks, change the files and the names.

## What you need

- [Rust](https://rustup.rs) 1.83 or later, to build the two programs. With Docker instead, see [Deploy](deploy.md#with-docker-compose).
- `curl`, [`jq`](https://jqlang.org) and [`osmium`](https://osmcode.org/osmium-tool/), which cuts and joins maps. Its package is called `osmium-tool` on Debian, Ubuntu and Homebrew.
- Room for about 260 MB of downloads.

```bash
git clone https://github.com/JustCris654/TransitMesh.git
cd TransitMesh
cargo build --release -p tm-core -p tm-graph
```

## Get a map and two timetables

The map has to cover the area of all your networks. [Geofabrik](https://download.geofabrik.de) has extracts of OpenStreetMap for most countries and regions. When one extract covers everything, download it and you are done. Here the border runs through the area, so take Luxembourg, cut the corner around Longwy out of Lorraine, and join the two:

```bash
mkdir -p data/border
curl -L -o data/border/luxembourg.osm.pbf https://download.geofabrik.de/europe/luxembourg-latest.osm.pbf
curl -L -o data/border/lorraine.osm.pbf https://download.geofabrik.de/europe/france/lorraine-latest.osm.pbf
osmium extract --bbox 5.60,49.40,6.00,49.60 data/border/lorraine.osm.pbf -o data/border/longwy.osm.pbf
osmium merge data/border/luxembourg.osm.pbf data/border/longwy.osm.pbf -o data/border/streets.osm.pbf
```

Then the timetables. Luxembourg publishes [its own as NeTEx](https://data.public.lu/fr/datasets/horaires-et-arrets-des-transport-publics-netex/), Longwy [as GTFS](https://transport.data.gouv.fr/datasets/horaires-theoriques-du-reseau-tgl):

```bash
curl -L -o data/border/luxembourg.zip https://data.public.lu/fr/datasets/r/2619554d-a57e-4af4-9da3-44e2eebfe8c4
curl -L -o data/border/longwy.zip https://www.data.gouv.fr/api/1/datasets/r/4f11e16d-e326-44fe-b18a-d83e7d041806
```

There is nothing to convert. A graph takes the zip as it was published and finds out by itself which format it is. The files of this page were downloaded on 25 December 2026, and both are valid until the beginning of July 2027.

## Start the core and the first network

Start the core with the map and a secret. The empty `TM_GRAPHS` says that every network will announce itself. With `127.0.0.1` in its address only this computer reaches it, so the secret of this page is good enough here. Choose one of your own before other machines can reach the core:

```bash
TM_CORE_ADDR=127.0.0.1:8080 \
TM_OSM_PATH=data/border/streets.osm.pbf \
TM_REGISTER_TOKEN=a-long-secret \
TM_GRAPHS= \
  target/release/tm-core
```

In a second terminal start the graph of Luxembourg. It needs the same secret, the address of the core, and a name of its own:

```bash
TM_REGISTER_TOKEN=a-long-secret \
  target/release/tm-graph --addr 127.0.0.1:8081 \
  --feed data/border/luxembourg.zip --feed-id luxembourg --name "Luxembourg" \
  --licence-name "CC0 1.0" --licence-url https://creativecommons.org/publicdomain/zero/1.0/ \
  --attribution "Administration des transports publics, Luxembourg" \
  --register-url http://127.0.0.1:8080
```

Half a second after the graph has read its file, the core plans with it. The [licence and the credit](data-licences.md) go from here to every client. Set them for each feed: without them the core says that the licence is not stated.

## Ask for a journey

This shell function sends a request and prints one line for each journey. The other pages use it too:

```bash
plan() {
  curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d "$1" |
    jq -r 'if .error then .error.message else .itineraries[] |
      "\(.departure[11:16]) to \(.arrival[11:16]): " + ([.legs[] | select(.duration_s > 0) |
        if .route then "\(.mode) \(.route.short_name) (\(.feed_id)) to \(.to.name)"
        else "\(.mode) \(.distance_m) m" end] | join(", ")) end'
}
```

From Lexy, a village on the hill above Longwy, to the station of Luxembourg, on a Tuesday morning:

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00"
}'
```

Nothing comes back. The buses of Luxembourg cross the border, but none of them stops within a walk of this village.

## Add a network while the core runs

Leave everything running, and start the graph of Longwy in a third terminal. It has another port, another file and another name:

```bash
TM_REGISTER_TOKEN=a-long-secret \
  target/release/tm-graph --addr 127.0.0.1:8082 \
  --feed data/border/longwy.zip --feed-id longwy --name "TGL Longwy" \
  --licence-name "Licence Ouverte 2.0" --licence-url https://www.etalab.gouv.fr/licence-ouverte-open-licence/ \
  --attribution "TGL, réseau de transport du Grand Longwy" \
  --register-url http://127.0.0.1:8080
```

Now ask the same question again:

```text
08:02 to 09:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:30 to 10:10: walk 264 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:30 to 11:10: walk 267 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

The two files say nothing about each other. The core knows the streets, so it found that one can walk from a stop of the first network to a stop of the second.

A third network is added in the same way. And to look after those that run:

- **Update a timetable:** stop its graph and start it on the new file.
- **Remove a network:** stop its graph with Ctrl-C or `kill`.
- **See what is there:** `curl -s http://127.0.0.1:8080/info | jq '.feeds'`.
- **Restart the core:** the graphs find it again within 30 seconds.

A graph that crashed stays in the list, and plans go on without it, until it is back or you [remove it](api-json.md#registered-networks).

## Look at it on a map

The repository has a web app, in Italian. It needs Node 22.12 or later and looks for a core on port 8080:

```bash
cd web
npm ci
npm run dev
```

Open <http://localhost:5173>, choose the two ends by name or on the map, and press "Cerca".

![The web app with a journey from Lexy to Luxembourg by bus and train](images/web-app.jpg)

*Map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. Timetables: Administration des transports publics, Luxembourg (CC0); TGL, réseau de transport du Grand Longwy (Licence Ouverte 2.0).*

An app of your own can use the [gRPC and JSON APIs](api.md) of the core. Every gRPC method can also be tried in the browser, at <http://127.0.0.1:8080/>.

## Where to go from here

- [Ask for journeys](examples.md): arrive by a time, fewer changes, directions for a walk, departures of a stop.
- [Live data and vehicles](more-data.md): delays, shared bicycles, and the traveller's own bicycle or car.
- [Deploy](deploy.md): Docker Compose, a public server, new timetables every night.
- [Architecture](internals/index.md): how it works inside, and why.

## What it does not do

TransitMesh is a prototype.

- The streets are read once, at the start of the core. A network outside the map is accepted, but none of its stops can be used until the core starts again with a larger map.
- There are no fares, no on-demand services and no wheelchair routing.
- Every change takes 60 seconds on top of the walk, whatever the station. `transfers.txt`, `levels.txt` and `frequencies.txt` of GTFS are not read.
- Times by car are without traffic, and those by bicycle without hills.
- A network that would help only through a long detour is not asked: see [the choice of the networks](internals/search.md#which-networks-are-asked).
- When the clocks change, trips of the service day before or after can be an hour wrong in a plan.
- The APIs have no accounts and no limit for each client. A public core needs [a proxy in front](deploy.md#put-it-on-the-internet).
- The web app is only in Italian, and some of its texts suppose that the networks are Italian too.
