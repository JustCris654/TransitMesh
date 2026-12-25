# Deploy

A deployment is one core, one graph for each timetable and, if you want it, the web app. The core and the graphs are single programs without a database: each reads its files when it starts and keeps everything in memory.

## With Docker Compose

This stack runs the two networks of [the guide](index.md) with the files that you downloaded there. Every graph registers itself, so a new network is one more service, and the core does not restart for it. Save it as `compose.yml` in the directory that holds your copy of the repository:

```yaml
x-graph: &graph
  build:
    context: ./TransitMesh
    dockerfile: Dockerfile.rust
    args: {BIN: tm-graph}
  volumes: ["./TransitMesh/data:/app/data:ro"]
  restart: unless-stopped

services:
  core:
    build:
      context: ./TransitMesh
      dockerfile: Dockerfile.rust
      args: {BIN: tm-core}
    environment:
      TM_OSM_PATH: data/border/streets.osm.pbf
      TM_GRAPHS: ""
      TM_REGISTER_TOKEN: ${TM_REGISTER_TOKEN:?choose a secret}
    volumes: ["./TransitMesh/data:/app/data:ro"]
    ports: ["127.0.0.1:8080:8080"]
    restart: unless-stopped

  luxembourg:
    <<: *graph
    environment:
      TM_FEED_PATH: data/border/luxembourg.zip
      TM_FEED_ID: luxembourg
      TM_FEED_NAME: Luxembourg
      TM_FEED_LICENCE_NAME: CC0 1.0
      TM_FEED_LICENCE_URL: https://creativecommons.org/publicdomain/zero/1.0/
      TM_FEED_ATTRIBUTION: Administration des transports publics, Luxembourg
      TM_REGISTER_URL: http://core:8080
      TM_ADVERTISE_URL: http://luxembourg:8081
      TM_REGISTER_TOKEN: ${TM_REGISTER_TOKEN:?choose a secret}
    ports: ["127.0.0.1:8081:8081"]

  longwy:
    <<: *graph
    environment:
      TM_FEED_PATH: data/border/longwy.zip
      TM_FEED_ID: longwy
      TM_FEED_NAME: TGL Longwy
      TM_FEED_LICENCE_NAME: Licence Ouverte 2.0
      TM_FEED_LICENCE_URL: https://www.etalab.gouv.fr/licence-ouverte-open-licence/
      TM_FEED_ATTRIBUTION: TGL, réseau de transport du Grand Longwy
      TM_REGISTER_URL: http://core:8080
      TM_ADVERTISE_URL: http://longwy:8081
      TM_REGISTER_TOKEN: ${TM_REGISTER_TOKEN:?choose a secret}
    ports: ["127.0.0.1:8082:8081"]
```

```bash
TM_REGISTER_TOKEN=a-long-secret docker compose up --build
```

`TM_ADVERTISE_URL` is the address where the core reaches the graph. On one machine the graph finds it out by itself, in a container it cannot. [Configuration](configuration.md) has all the other variables.

The core can also have a fixed list, `TM_GRAPHS=one=http://one:8081,two=http://two:8081`. It then waits at the start until every network of the list answers, except those marked optional (`id?=url`), and they cannot be removed while it runs. A list and registration work side by side.

## Know when it is ready

`GET /health` answers `200` from the first moment, on the core and on every graph, and its `status` is `loading` or `ok`. A check has to look at the text:

```bash
curl -fsS http://127.0.0.1:8080/health | grep -q '"status":"ok"'
```

`GET /info` lists the networks that the core plans with, their dates, and those of the list that did not answer. The core writes one line in its log for every plan, with times and number of calls and without places. `RUST_LOG=tm_core=debug` or `RUST_LOG=tm_graph=debug` says more.

## Keep the timetables fresh

A timetable ends one day, and many publishers replace theirs every few weeks. `GET /info` has the first and the last day of each. To change one, put the new file in its place and restart its graph. The core takes the new stops within a second or so of the graph being ready, or within ten when the graph is in the list of `TM_GRAPHS`.

The repository has a script that does this every night, for as many networks as you like. It needs `python3`, a catalog that says where each file comes from, and the program `tm-graph` on this machine: the script loads every new file with it before the file is used. The guide builds it, `cargo build --release -p tm-graph` in the repository does it alone, and `--binary PATH` after `renew` names one that is somewhere else. For the stack above, save this as `data/border/feeds.json` in the repository:

```json
{
  "compose": {"data_dir": "data/border"},
  "feeds": [
    {
      "id": "luxembourg",
      "feed_name": "Luxembourg",
      "service": "luxembourg",
      "port": 8081,
      "format": "netex",
      "url": "https://data.public.lu/fr/datasets/r/2619554d-a57e-4af4-9da3-44e2eebfe8c4",
      "file": "data/luxembourg.zip",
      "usage": "open",
      "licence_name": "CC0 1.0",
      "licence_url": "https://creativecommons.org/publicdomain/zero/1.0/",
      "attribution": "Administration des transports publics, Luxembourg"
    },
    {
      "id": "longwy",
      "feed_name": "TGL Longwy",
      "service": "longwy",
      "port": 8082,
      "url": "https://www.data.gouv.fr/api/1/datasets/r/4f11e16d-e326-44fe-b18a-d83e7d041806",
      "file": "data/longwy.zip",
      "usage": "open",
      "licence_name": "Licence Ouverte 2.0",
      "licence_url": "https://www.etalab.gouv.fr/licence-ouverte-open-licence/",
      "attribution": "TGL, réseau de transport du Grand Longwy"
    }
  ]
}
```

`service` is the name in the Compose file, `port` the one on which this machine reaches the graph, and `data/` at the start of `file` stands for the directory in `data_dir`. Run it once by hand, in the repository:

```bash
python3 scripts/feeds.py --catalog data/border/feeds.json renew \
  --restart 'docker compose -f ../compose.yml restart {service}'
```

```text
unchanged: 2
```

When a publisher has a new file, its line says until when it holds, such as `renewed: longwy: until 2027-07-03, 410 stops`. Then let cron run the same line every night. The user needs to write in the data directory, cron to find `docker` in its `PATH`, and Compose to know the secret, for example from a file `.env` next to `compose.yml`. For each network the script:

1. asks the publisher for the file, only if it changed;
2. refuses it when it cannot be read, when it ends before the one in use, or when more than 30% of the stops are missing, or of the trips on the busiest weekday that both timetables cover, as long as both still run together. With `tm-graph` the script counts the trips that the graph can actually serve, after it has left out broken trips. Without that program a new NeTEx file is always refused, because nothing else can read it, and a GTFS file is only compared. A timetable that is over gives way to any that is not;
3. keeps it aside until its first day, if that is still to come;
4. puts it in the place of the old one, which goes to `previous/`, and restarts that graph alone. The network is missing from the plans while its graph starts, from less than a second to a few seconds;
5. waits until the graph is ready. After 5 minutes without that the old file comes back.

It prints what it renewed, refused or left waiting, and every timetable that ends within 14 days. The exit code is 1 when somebody has to look. A refused file is reported every night until the publisher posts another one; to take it as it is, download it again without any comparison and restart its graph:

```bash
python3 scripts/feeds.py --catalog data/border/feeds.json gtfs --force --only longwy
```

To go back to an old one, copy it from `previous/` and restart.

The map changes too, but slowly. Download it again when you like, make the [parking places](more-data.md#the-travellers-own-bicycle-or-car) from it again, and restart the core.

## Put it on the internet

Neither the core nor the graphs have accounts, TLS or a limit for each client. The core only limits the journeys that it searches at once (`TM_MAX_SEARCHES`), so one client can take the turns of all the others. Leave the graphs on the private network, where only the core needs them, and put a proxy in front of the core. Build the web app and let the same proxy serve it:

```bash
cd web
npm ci
npm run build
```

An example for [nginx](https://nginx.org), with the app copied to `/srv/transitmesh` and the core on the same machine:

```nginx
limit_req_zone $binary_remote_addr zone=plans:10m rate=10r/s;

server {
    listen 443 ssl;
    server_name transit.example.org;
    ssl_certificate     /etc/ssl/transit.crt;
    ssl_certificate_key /etc/ssl/transit.key;

    # The app.
    root /srv/transitmesh;

    # The gRPC-web calls of the app.
    location ~ ^/transitmesh\.v1\. {
        limit_req zone=plans burst=40;
        proxy_pass http://127.0.0.1:8080;
    }
}
```

Nothing else is passed on, so `/admin` stays private, if the core itself cannot be reached from outside: set `TM_CORE_ADDR=127.0.0.1:8080` and `TM_GRAPH_ADDR` alike. An app of your own that uses the JSON API needs a `location` for `/plan`, `/info` and `/stops` too. The addresses of these requests hold no places: those are in the body, which nginx does not log. Live guidance in the web app needs HTTPS, because browsers give the position only to a secure page.

- To search for addresses as well as stops, run a [Pelias](https://pelias.io) geocoder. The app calls it, the core does not: see the [README of the web app](../web/README.md#addresses-and-places).
- The map tiles come from the public server of OpenStreetMap, which has a [usage policy](https://operations.osmfoundation.org/policies/tiles/). For more than a trial set `VITE_TM_TILE_URL` to another source when you build.
- Show the [credits of the data](data-licences.md). The web app builds them from what the core tells it.

## Watch it run

Every graph has numbers about itself at `GET /metrics` on its port, in the text format of [Prometheus](https://prometheus.io). The core has them on a port of their own, which you turn on with `TM_METRICS_ADDR=127.0.0.1:9180`. Its page has the numbers of the graphs too, which it asks for when somebody reads the page, so one address is enough for a whole stack. Nothing in them says where somebody is or goes.

| Metric | Labels | What |
| --- | --- | --- |
| `tm_core_requests_total` | `method`, `result` | Answers. `result` is `ok` or the [code of the error](contracts.md#11-errors). |
| `tm_core_searches` | `state` | Searches of journeys now: `running`, `waiting` for their first turn, and `stalled` by a graph that is slow or hangs. A stalled one lets others run. |
| `tm_core_searches_refused_total` | | Those refused because too many were waiting. |
| `tm_core_search_seconds` | `le` | Histogram of the time of the others, the wait included. A search whose client went away counts until then; it has no answer in `tm_core_requests_total`. |
| `tm_core_graph_in_use` | `feed_id` | 1 when the core plans with the graph, else 0. |
| `tm_core_graph_calls_total`, `tm_core_graph_call_failures_total` | `feed_id` | Calls to a graph, one of them for every reading of the page, and those that failed or were refused. A trip or a stop that the graph does not have is no failure. |
| `tm_core_rebuild_timestamp_seconds` | | When the graphs in use last changed. |
| `tm_core_sharing_updated_timestamp_seconds` | `system_id` | Time of the shared vehicles, 0 before they are read. |
| `tm_graph_first_day_timestamp_seconds`, `tm_graph_last_day_timestamp_seconds` | `feed_id` | First and last day of the timetable, at 00:00 UTC. |
| `tm_graph_stops`, `tm_graph_trips` | `feed_id` | Size of the timetable. |
| `tm_graph_realtime_answer_timestamp_seconds` | `feed_id`, `n`, `source` | Last good answer of a real-time source, 0 before the first. An empty GTFS Realtime message is as old as it says itself. `n` is its place in the options. |
| `tm_graph_realtime_errors_total` | `feed_id`, `n`, `source` | Requests to it without a good answer. |
| `tm_graph_realtime_trips` | `feed_id`, `matched` | Trips that the sources tell about now, `true` for those that fit the timetable. |

The times are Unix times, so an age is `time()` less the metric. Two rules for Prometheus, one for a real-time source that is silent and one for a timetable that ends within 7 days:

```yaml
groups:
  - name: transitmesh
    rules:
      - alert: RealtimeSilent
        expr: time() - tm_graph_realtime_answer_timestamp_seconds > 600
        for: 5m
      - alert: TimetableEnds
        expr: tm_graph_last_day_timestamp_seconds - time() < 7 * 86400
```

The numbers of a graph that does not answer are missing from the page of the core, and its `tm_core_graph_call_failures_total` grows.

## Upgrade

Core and graphs of different versions work together, in any order of the upgrade: when their binary format differs they speak JSON. What a version adds is there when both have it. Restart the core last, also when you go back to an older version: it reads at its start which lines take bicycles.

## How much it needs

Memory, measured on an Apple M4 Max:

| What | Memory |
| --- | ---: |
| The guide: the core | 170 MB |
| Its two graphs, Luxembourg and Longwy | 155 MB and 10 MB |
| A region with 26,000 stops: the core, after a load test | 1.0 GB |
| Its ten graphs together | 430 MB |
| A country with 67.6 million nodes in its map: the core | 4.2 GB |

The first two lines are the resident memory in Linux containers after the plan of the guide, the others come from the [benchmark](../bench/results/results.md) and the [README of `tm-core`](../core/README.md#size-and-speed). While a core loads its streets it needs two to three times the memory of the finished network.

A smaller street map needs less. The core uses only the ways that somebody can walk, ride or drive on, so filtering the map beforehand (`osmium tags-filter in.osm.pbf w/highway -o out.osm.pbf`) makes the file smaller and the start faster, but not the memory.

The core uses all processors when it links the stops and one task per request when it plans. Several cores can share the same graphs: give the graphs a list in `TM_REGISTER_URL`, separated by commas, or each core the same `TM_GRAPHS`. Cores know nothing of each other and keep no sessions, so any load balancer will do.

## An example with many networks

To test it at a larger size, the repository has two Compose files with open data of Italy: 10 networks of the north-east, and 44 of the whole country. A script downloads the data, and Compose starts one graph for each network, the core and the web app on <http://localhost:5173>:

```bash
scripts/fetch-data.sh
docker compose up --build
```

```bash
CATALOG=feeds/italy.json scripts/fetch-data.sh
docker compose -f docker-compose.italy.yml up --build
```

Run one of the two at a time, because they use the same ports. They need what [the guide](index.md#what-you-need) needs, and `unzip` and `python3`. The [README of `feeds/`](../feeds/README.md) says what is in the catalogs and how to change them.
