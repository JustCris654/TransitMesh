# Plan journeys with your own timetables

TransitMesh is a public transport journey planner you can host yourself. It combines an OpenStreetMap street network with any number of GTFS or NeTEx timetables to find journeys across operators and borders.

The **core** loads the street network and plans journeys. Each **graph** serves one timetable dataset, called a **feed**. Graphs can register with a running core, so you can add, update or remove a feed while other networks remain available.

![The Luxembourg and Longwy graphs register with the core. The core uses the street network to connect their stops and returns itineraries to the app.](images/overview.svg)

In this guide you'll plan a cross-border journey using Luxembourg's public transport network and the local buses in Longwy, France. You can run both networks on a laptop. To use your own feeds, substitute your map, timetable files and network names.

## What you need

- [Rust](https://rustup.rs) 1.83 or later to build the core and graph. For a containerised setup, see [Docker Compose](deploy.md#docker-compose).
- `curl`, [`jq`](https://jqlang.org) and [`osmium`](https://osmcode.org/osmium-tool/) to download the data, inspect responses and process map extracts. Debian, Ubuntu and Homebrew package Osmium as `osmium-tool`.
- About 260 MB for downloads, based on the files available on 25 December 2026.

Clone the repository and build both programs.

```bash
git clone https://github.com/JustCris654/TransitMesh.git
cd TransitMesh
cargo build --release -p tm-core -p tm-graph
```

## Download the map and timetables

Choose a map that covers all your networks. [Geofabrik](https://download.geofabrik.de) provides OpenStreetMap extracts for most countries and regions. If a single extract covers your area, you can use it directly. For this example, download the Luxembourg and Lorraine extracts, clip Lorraine to the area around Longwy and merge the two maps.

```bash
mkdir -p data/border
curl -L -o data/border/luxembourg.osm.pbf https://download.geofabrik.de/europe/luxembourg-latest.osm.pbf
curl -L -o data/border/lorraine.osm.pbf https://download.geofabrik.de/europe/france/lorraine-latest.osm.pbf
osmium extract --bbox 5.60,49.40,6.00,49.60 data/border/lorraine.osm.pbf -o data/border/longwy.osm.pbf
osmium merge data/border/luxembourg.osm.pbf data/border/longwy.osm.pbf -o data/border/streets.osm.pbf
```

Download the [Luxembourg NeTEx feed](https://data.public.lu/fr/datasets/horaires-et-arrets-des-transport-publics-netex/) and the [Longwy GTFS feed](https://transport.data.gouv.fr/datasets/horaires-theoriques-du-reseau-tgl).

```bash
curl -L -o data/border/luxembourg.zip https://data.public.lu/fr/datasets/r/2619554d-a57e-4af4-9da3-44e2eebfe8c4
curl -L -o data/border/longwy.zip https://www.data.gouv.fr/api/1/datasets/r/4f11e16d-e326-44fe-b18a-d83e7d041806
```

The graph detects the format and reads each ZIP archive directly. Both feeds used in this guide were downloaded on 25 December 2026 and cover dates through early July 2027.

## Start the core and the Luxembourg graph

Set the map path and a shared registration token. An empty `TM_GRAPHS` tells the core to start without any preconfigured graphs. Binding to `127.0.0.1` restricts access to this computer. Use the example token only for local testing. Choose a private token before allowing access from other machines.

```bash
TM_CORE_ADDR=127.0.0.1:8080 \
TM_OSM_PATH=data/border/streets.osm.pbf \
TM_REGISTER_TOKEN=a-long-secret \
TM_GRAPHS= \
  target/release/tm-core
```

In a second terminal, start the Luxembourg graph. Supply the same token, the core's URL and a unique feed ID.

```bash
TM_REGISTER_TOKEN=a-long-secret \
  target/release/tm-graph --addr 127.0.0.1:8081 \
  --feed data/border/luxembourg.zip --feed-id luxembourg --name "Luxembourg" \
  --licence-name "CC0 1.0" --licence-url https://creativecommons.org/publicdomain/zero/1.0/ \
  --attribution "Administration des transports publics, Luxembourg" \
  --register-url http://127.0.0.1:8080
```

After the graph loads its feed and registers, the core waits half a second to batch registrations, then builds the planner. Wait until the core is [ready](deploy.md#readiness-checks) before planning a journey. Set the [licence and attribution](data-licences.md) for each feed so clients can display the correct credits. If you omit the licence, the core reports it as unspecified.

## Request an itinerary

Define this shell function in another terminal. It sends a planning request and prints one line per itinerary. The other examples in this guide also use the function.

```bash
plan() {
  curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d "$1" |
    jq -r 'if .error then .error.message else .itineraries[] |
      "\(.departure[11:16]) to \(.arrival[11:16]): " + ([.legs[] | select(.duration_s > 0) |
        if .route then "\(.mode) \(.route.short_name) (\(.feed_id)) to \(.to.name)"
        else "\(.mode) \(.distance_m) m" end] | join(", ")) end'
}
```

Plan a journey from Lexy, a village above Longwy, to Luxembourg's central station on a Tuesday morning.

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00"
}'
```

The function prints no itineraries. Luxembourg's buses cross the border, but the nearest stop is beyond the default walking distance from the origin in Lexy.

## Add a network while the core runs

Leave the core and the Luxembourg graph running. In a separate terminal, start the Longwy graph with its own port, feed file and ID.

```bash
TM_REGISTER_TOKEN=a-long-secret \
  target/release/tm-graph --addr 127.0.0.1:8082 \
  --feed data/border/longwy.zip --feed-id longwy --name "TGL Longwy" \
  --licence-name "Licence Ouverte 2.0" --licence-url https://www.etalab.gouv.fr/licence-ouverte-open-licence/ \
  --attribution "TGL, réseau de transport du Grand Longwy" \
  --register-url http://127.0.0.1:8080
```

Once the Longwy feed appears in the core's feed list, repeat the previous request. You should now see three itineraries.

```text
08:02 to 09:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:30 to 10:10: walk 264 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:30 to 11:10: walk 267 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

Neither feed references the other. The core uses the street network to find walking transfers between their stops. In the first itinerary, you get off the bus at PEM Gare in Longwy and walk to the station to catch the train to Luxembourg.

Repeat the registration procedure to add more networks. You can manage them independently.

- To **update a timetable**, stop its graph and restart it with the new file.
- To **remove a network**, stop its graph with Ctrl-C or `kill`.
- To **list active feeds**, run `curl -s http://127.0.0.1:8080/info | jq '.feeds'`.
- If you **restart the core**, graphs register again on their next successful heartbeat. The default interval is 30 seconds.

If a graph crashes, the core keeps its registration and continues planning with the remaining graphs until the failed graph recovers or you [remove it](api-json.md#registered-networks).

## View itineraries on a map

The repository includes an Italian-language web app. It requires Node 22.12 or later and connects to the core on port 8080 by default. Start the development server from the repository root.

```bash
cd web
npm ci
npm run dev
```

Open <http://localhost:5173>, select the origin and destination by name or on the map, then press "Cerca".

![The web app shows the bus and train journey from Lexy to Luxembourg, with the walking transfer in Longwy.](images/web-app.jpg)

*Map © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors. Timetables: Administration des transports publics, Luxembourg (CC0); TGL, réseau de transport du Grand Longwy (Licence Ouverte 2.0).*

To build your own client, use the core's [gRPC or JSON API](api.md). You can try each gRPC method in a browser at <http://127.0.0.1:8080/>.

## Next steps

- [Try the API examples](examples.md) to set an arrival deadline, limit transfers, get walking directions or list departures at a stop.
- [Add real-time data and vehicles](more-data.md) to account for delays, shared bicycles or the traveller's own bicycle or car.
- [Deploy TransitMesh](deploy.md) with Docker Compose, configure public access and schedule nightly timetable updates.
- [Explore the architecture](internals/index.md) and the reasons behind the design.

## Limitations

TransitMesh is a prototype.

- The core loads streets only at startup. It accepts feeds outside the map, but to route to stops beyond street coverage you need to restart the core with a larger map.
- The planner does not support fares, on-demand services or wheelchair routing.
- The minimum transfer time is 60 seconds plus walking time at every station. The GTFS importer ignores `transfers.txt`, `levels.txt` and `frequencies.txt`.
- Driving times exclude traffic delays. Cycling times ignore gradients.
- The core may exclude networks reachable only by a long detour. See [graph selection](internals/search.md#which-networks-are-asked).
- At a daylight saving time transition, times for trips on the previous or following service day can be off by an hour.
- The public APIs provide no user accounts or per-client rate limits. Configure a [reverse proxy](deploy.md#public-access) before exposing the core to the internet.
- The web app is available only in Italian.
