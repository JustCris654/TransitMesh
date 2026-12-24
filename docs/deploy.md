# Deploy

A deployment is one core, one graph for each timetable and, if you want it, the web app. The core and the graphs are single programs without a database: each reads its files when it starts and keeps everything in memory.

## The ready-made stacks

The repository has two [Docker Compose](https://docs.docker.com/compose/) files, with open feeds and the open data of OpenStreetMap:

| Stack | Networks | File |
| --- | ---: | --- |
| North-east Italy | 10 | `docker-compose.yml` |
| The whole of Italy | 44 | `docker-compose.italy.yml` |

A script downloads and prepares the data. It needs `curl`, `unzip`, `python3` and [`osmium`](https://osmcode.org/osmium-tool/) (the package is called `osmium-tool` on Debian, Ubuntu and Homebrew):

```bash
scripts/fetch-data.sh
docker compose up --build
```

The web app is then on <http://localhost:5173> and the core on port 8080. For the whole country:

```bash
CATALOG=feeds/italy.json scripts/fetch-data.sh
docker compose -f docker-compose.italy.yml up --build
```

Run one stack at a time, because both use the same ports. [Feeds](feeds.md) lists the networks and says how to change them.

`scripts/dev.sh` runs the north-east stack without Docker, with a release build and the web app in development mode. It needs bash 4 or later, which macOS does not have by itself (`brew install bash`). `FEEDS=actv-aut,trenitalia-veneto scripts/dev.sh` starts only some of the networks.

## A stack of your own

In this Compose file the graphs register themselves, so a new network is one more service and the core never restarts for it. It uses the data of [the guide](index.md#plan-over-a-gtfs-timetable). Save it as `compose.yml` in a directory of its own, with the repository next to it:

```yaml
services:
  core:
    build:
      context: ./TransitMesh
      dockerfile: Dockerfile.rust
      args: {BIN: tm-core}
    environment:
      TM_OSM_PATH: data/luxembourg/streets.osm.pbf
      TM_GRAPHS: ""
      TM_REGISTER_TOKEN: ${TM_REGISTER_TOKEN:?choose a secret}
    volumes: ["./TransitMesh/data:/app/data:ro"]
    ports: ["127.0.0.1:8080:8080"]

  luxembourg:
    build:
      context: ./TransitMesh
      dockerfile: Dockerfile.rust
      args: {BIN: tm-graph}
    environment:
      TM_FEED_PATH: data/luxembourg/gtfs.zip
      TM_FEED_ID: luxembourg
      TM_FEED_NAME: Luxembourg public transport
      TM_FEED_LICENCE_NAME: CC BY 4.0
      TM_FEED_LICENCE_URL: https://creativecommons.org/licenses/by/4.0/
      TM_FEED_ATTRIBUTION: Administration des transports publics, data.public.lu
      TM_REGISTER_URL: http://core:8080
      TM_ADVERTISE_URL: http://luxembourg:8081
      TM_REGISTER_TOKEN: ${TM_REGISTER_TOKEN:?choose a secret}
    volumes: ["./TransitMesh/data:/app/data:ro"]
```

```bash
TM_REGISTER_TOKEN=a-long-secret docker compose up --build
```

`TM_ADVERTISE_URL` is the address where the core reaches the graph. On one machine the graph finds it out by itself, in a container it cannot.

Choose by who decides what runs:

- With a list in `TM_GRAPHS` the core waits at the start until every network answers, except those marked optional (`id?=url`). The two ready-made stacks work this way.
- With registration a network can come at any time, also when the core did not know of it.
- Both together are fine too. The networks of the list cannot be removed while the core runs, the registered ones can.

## Know when it is ready

`GET /health` answers `200` from the first moment, on the core and on every graph, and its `status` is `loading` or `ok`. A check has to look at the text:

```bash
curl -fsS http://127.0.0.1:8080/health | grep -q '"status":"ok"'
```

`GET /info` lists the networks that the core plans with, their dates, and those of the list that did not answer. The core writes one line in its log for every plan, with times and number of calls and without places. `RUST_LOG=tm_core=debug` or `RUST_LOG=tm_graph=debug` says more.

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

## Keep the timetables fresh

A timetable ends one day, and many publishers replace theirs every few weeks. `GET /info` has the first and the last day of each. To change one, put the new file in its place and restart its graph:

- a registered graph tells the core, which takes the new stops within a second or so of the graph being ready. The first plan after that uses them;
- a graph of the `TM_GRAPHS` list is asked by the core every 10 seconds, so its new stops and dates come a little later.

With the ready-made stacks one command does it for all the networks. Run it every night, for example from cron:

```
15 3 * * * cd /srv/transitmesh && python3 scripts/feeds.py renew --restart 'docker compose restart {service}'
```

For the whole of Italy, put `--catalog feeds/italy.json` before `renew` and `-f docker-compose.italy.yml` after `docker compose`. The user needs to write in the data directory, and cron to find `docker` in its `PATH`. For each network the command:

1. asks the publisher for the file, only if it changed;
2. prepares it in `data/next/`, as `scripts/fetch-data.sh` does;
3. refuses it when it cannot be read, when it ends before the one in use, or when more than 30% of the stops are missing, or of the trips of a working day. If there is a release build of `tm-graph`, or one is named with `--binary`, it also has to load there. A timetable that is over gives way to any that is not;
4. keeps it in `data/waiting/` until its first day, if that is still to come. A file that comes in the meantime takes its place there only if it is good and starts no later;
5. puts it in the place of the old one, which goes to `data/previous/`, and restarts that graph alone. The network is missing from the plans while its graph starts, from less than a second to a few seconds;
6. asks `http://127.0.0.1:PORT/health`, with the port of the catalog, until the graph is ready. After 5 minutes without that (`--timeout`, in seconds) the old file comes back, the graph starts again and the new file is refused.

A restart command that fails is run again the next night. Without `--restart` the command needs a `tm-graph` to load the files, and the restart is up to you.

A file in use goes through steps 2 to 6 again when the catalog says something else about how to prepare it, for example after an update of the repository.

It prints what it renewed and what waits, was refused or failed, and names every timetable that ends within 14 days. The exit code is 1 when somebody has to look: a source failed, a file was refused, a restart failed or a timetable is over.

A refused file is reported every night, until the publisher posts another one. To take it as it is, run `python3 scripts/feeds.py gtfs --force --only ID --report /dev/null` and restart its graph. To go back to the old one, copy it from `data/previous/` and restart: it stays until the publisher posts another file.

`FORCE=1 scripts/fetch-data.sh` downloads everything again without comparing, the streets too.

Core and graphs of different versions work together, in any order of the upgrade: when their binary format differs they speak JSON.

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

Nothing else is passed on, so `/admin` stays private, if the core itself cannot be reached from outside: set `TM_CORE_ADDR=127.0.0.1:8080` and `TM_GRAPH_ADDR` alike. The ready-made Compose files publish every port on all addresses; put `127.0.0.1:` before the ports, or a firewall in front. An app of your own that uses the JSON API needs a `location` for `/plan`, `/info` and `/stops` too. The addresses of these requests hold no places: those are in the body, which nginx does not log. Live guidance in the web app needs HTTPS, because browsers give the position only to a secure page.

- To search for addresses as well as stops, run a [Pelias](https://pelias.io) geocoder. The app calls it, the core does not: see the [README of the web app](../web/README.md#addresses-and-places).
- The map tiles come from the public server of OpenStreetMap, which has a [usage policy](https://operations.osmfoundation.org/policies/tiles/). For more than a trial set `VITE_TM_TILE_URL` to another source when you build.
- Show the credits. OpenStreetMap and most timetables ask for them; the web app builds them from what the core tells it. [Data and licences](data-licences.md) has the texts.

## How much it needs

Memory, measured on an Apple M4 Max:

| What | Memory |
| --- | ---: |
| Luxembourg: core and one GTFS graph | 151 MB and 52 MB |
| North-east Italy: core and ten graphs, after a load test | 1.0 GB and 430 MB |
| Whole Italy: core, streets only, no stops linked | 4.2 GB |

The first line is the resident memory in a Linux container after the plan of the guide; the second is from the [benchmark](../bench/results/results.md), the third from the [README of `tm-core`](../core/README.md#size-and-speed). While a core loads its streets it needs two to three times the memory of the finished network. The 44 graphs of the whole country take about 2.7 GB, of which the network of Tuscany alone has 0.9 GB.

A smaller street map needs less. The core uses only the ways of an extract that somebody can walk, ride or drive on, so filtering it beforehand (`osmium tags-filter in.osm.pbf w/highway -o out.osm.pbf`) makes the file smaller and the start faster, but not the memory.

The core uses all processors when it links the stops and one task per request when it plans. Several cores can share the same graphs: give the graphs a list in `TM_REGISTER_URL`, separated by commas, or each core the same `TM_GRAPHS`. Cores know nothing of each other and keep no sessions, so any load balancer will do.
