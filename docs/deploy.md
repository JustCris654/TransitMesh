# Deploy TransitMesh

Run one core to plan journeys and one graph to serve each timetable feed. The web app is optional. The core and graphs load their files into memory at startup and require no database.

## Docker Compose

This example uses the two feeds and street map from the [setup guide](index.md). Each graph registers with the core, so you can add a network by starting another graph service while the core runs.

Save the following as `compose.yml` in the parent directory of the repository, alongside the TransitMesh directory.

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

From that parent directory, start the stack. Replace the example token with a private value for your deployment.

```bash
TM_REGISTER_TOKEN=a-long-secret docker compose up --build
```

Set `TM_ADVERTISE_URL` to the address the core uses to reach the graph. The graph derives a suitable address from its bind address for local use. In containers, specify a URL that resolves on the Compose network. See [Configuration](configuration.md) for all settings.

You can also configure a static list, for example `TM_GRAPHS=one=http://one:8081,two=http://two:8081`. At startup the core waits for every required graph. Mark a graph optional with `id?=url` to limit the wait. You can combine static graphs with dynamic registration. To remove a static graph, edit the configuration and restart the core.

## Readiness checks

Once a service starts listening, `GET /health` returns `200` even while the core or graph is loading. Check the `status` field for `ok` before sending requests. A graph reports `loading` until it has read its feed. The core reports `loading` until its first planner is ready, and again if the last registered graph is removed.

```bash
curl -fsS http://127.0.0.1:8080/health | grep -q '"status":"ok"'
```

`GET /info` lists the feeds in the active planner, their validity dates and any optional static graphs still unavailable after startup. For each plan the core logs timing and call counts without recording locations. Set `RUST_LOG=tm_core=debug` or `RUST_LOG=tm_graph=debug` for more detail.

## Timetable updates

Many publishers issue a new timetable every few weeks. Check the validity dates in `GET /info`. To update a feed manually, replace the file and restart its graph. The core batches registrations for half a second before it rebuilds the planner. For static graphs in `TM_GRAPHS`, the core checks for updates every ten seconds. Allow additional time for the rebuild.

### Schedule nightly updates

The renewal script uses `python3`, `curl` and a feed catalogue. To test imports before installation, the script needs the `tm-graph` binary on the host. The Luxembourg feed requires this check because it uses NeTEx. The setup guide builds the binary. To build it separately, run `cargo build --release -p tm-graph` from the repository root. To use a binary elsewhere, pass `--binary PATH` after `renew`.

For the Compose stack above, save this catalogue as `data/border/feeds.json` in the repository.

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

Set `service` to the Compose service name and `port` to the port the host uses to reach the graph. The script resolves the `data/` prefix in `file` relative to `data_dir`.

Run the renewal command once from the repository root.

```bash
python3 scripts/feeds.py --catalog data/border/feeds.json renew \
  --restart 'docker compose -f ../compose.yml restart {service}'
```

If both feeds are current and neither is close to expiry, expect the following summary.

```text
unchanged: 2
```

The script reports the new expiry date and stop count. For a first installation, the report might include `renewed: longwy: until 2027-07-03, 410 stops`. Schedule the same command nightly with cron. Give the cron user write access to the data directory and include `docker` in the job's `PATH`. Make the registration token available to Compose, for example in an `.env` file next to `compose.yml`.

### Validation and rollback

The renewal script processes each feed independently. The main service period of a timetable runs from the first to the last day with at least 5% of the busiest day's trip count. A timetable counts as expired only when no trip at all runs from today on.

1. The script checks for a new file using a conditional download where the publisher supports it. Otherwise it compares the downloaded contents. Even if the download fails, it checks any pending timetable.
2. It rejects unreadable or expired timetables. With `tm-graph` available, it compares the trips the graph can serve after import, excluding invalid trips. Without the binary, the script can compare GTFS files directly but rejects new NeTEx feeds.
3. If the current timetable has expired, the script accepts any valid replacement that has not expired. Otherwise, it rejects replacements whose main service period ends earlier or that lose more than 30% of the stops. It applies the same threshold to trip counts if both editions have service on a common weekday today or later. For the comparison, it considers all shared weekdays, including past dates, and selects the day with the highest minimum trip count across the two editions.
4. While the current timetable still runs, the script holds a replacement until its main service period starts and it offers at least a third as many trips today as the current edition.
5. The script backs up the current file in `previous/`, installs the replacement and restarts only that graph. The feed may be unavailable during startup.
6. It checks readiness for up to 5 minutes. If the graph fails to become ready and a backup exists, the script restores the previous file and restarts the graph again. If the restart command itself fails, the script reports the failure and retries on the next scheduled invocation.

The summary lists updates, rejections, pending feeds, failures and timetables whose main service period ends within 14 days. The script exits with code 1 for a failed download or restart, a rejected file or an expired timetable. It reports a rejected file on every run until the publisher releases another one or a later check accepts it. To accept a replacement without comparing it with the current edition, force a fresh download, then restart the graph.

```bash
python3 scripts/feeds.py --catalog data/border/feeds.json gtfs --force --only longwy
```

To roll back manually, copy the old feed from `previous/` to its original location and restart the graph.

Update the street map separately. After downloading a new extract, regenerate the [parking data](more-data.md#the-travellers-own-bicycle-or-car) and restart the core.

## Public access

The core and graphs provide no user accounts, TLS or per-client rate limits. The core limits concurrent searches with `TM_MAX_SEARCHES`, but a single client can consume all the available capacity. Keep graphs on a private network and put a reverse proxy in front of the core. Build the web app so the same proxy can serve it.

```bash
cd web
npm ci
npm run build
```

For the following [nginx](https://nginx.org) configuration, copy the contents of the build output directory to `/srv/transitmesh` and run the core on the same host.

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

This configuration forwards only requests to the app's gRPC-web service paths. To keep `/admin` private, prevent direct external access to the core and graphs. For native services on the same host, set `TM_CORE_ADDR=127.0.0.1:8080` and bind each graph to loopback with `TM_GRAPH_ADDR`.

A client using the JSON API also needs `location` rules for `/plan`, `/info` and `/stops`. The planner receives journey coordinates in the request body, but the stops endpoint takes a bounding box in the URL. Check your proxy's access logs for query strings before enabling that endpoint. Serve the app over HTTPS so browsers can provide location data for live guidance.

- For address search, run a [Pelias](https://pelias.io) geocoder. The web app calls it directly. See the [web app README](../web/README.md#addresses-and-places).
- The default map tiles come from OpenStreetMap's public tile server. Review its [usage policy](https://operations.osmfoundation.org/policies/tiles/). For deployments beyond a trial, set `VITE_TM_TILE_URL` to another tile source at build time.
- Display the [data attributions](data-licences.md). The web app derives them from the core's responses.

## Monitoring

Each graph exposes `GET /metrics` on its service port in [Prometheus](https://prometheus.io) text format. To enable the core's separate metrics listener, set `TM_METRICS_ADDR=127.0.0.1:9180`. On each scrape, the core requests metrics from the graphs in the active planner and includes them in its response. You can monitor the stack through this single endpoint. The metrics contain no traveller locations or destinations.

| Metric | Labels | Meaning |
| --- | --- | --- |
| `tm_core_requests_total` | `method`, `result` | Responses by method. The `result` label contains `ok`, an [API error code](contracts.md#11-errors), a gRPC status name or an HTTP status number. |
| `tm_core_searches` | `state` | Current searches. A search can be `running`, `waiting` for its first slot or `stalled` while it waits for a slow or unresponsive graph. A stalled search releases its slot. |
| `tm_core_searches_refused_total` | | Searches rejected because the queue was full. |
| `tm_core_search_seconds` | `le` | Duration histogram for admitted searches, including queue time. If the client disconnects, timing stops at disconnection and `tm_core_requests_total` records no response. |
| `tm_core_graph_in_use` | `feed_id` | 1 if the active planner uses the graph, otherwise 0. |
| `tm_core_graph_calls_total`, `tm_core_graph_call_failures_total` | `feed_id` | Calls to each graph, including a call per scrape, and failed calls. A missing trip or stop does not count as a failure. |
| `tm_core_rebuild_timestamp_seconds` | | Time of the last change to the active graph set. |
| `tm_core_sharing_updated_timestamp_seconds` | `system_id` | Latest vehicle data update for the sharing system, or 0 before the first update. |
| `tm_graph_first_day_timestamp_seconds`, `tm_graph_last_day_timestamp_seconds` | `feed_id` | First and last timetable dates at 00:00 UTC. |
| `tm_graph_stops`, `tm_graph_trips` | `feed_id` | Stop and trip counts in the loaded feed. |
| `tm_graph_realtime_answer_timestamp_seconds` | `feed_id`, `n`, `source` | Time of the last valid response from a real-time source, or 0 before the first. For an empty GTFS Realtime message, the timestamp in the message. The `n` label identifies the source by its position in the configuration, starting at one. |
| `tm_graph_realtime_errors_total` | `feed_id`, `n`, `source` | Requests to the real-time source without a valid response. This includes unreadable and outdated messages. |
| `tm_graph_realtime_trips` | `feed_id`, `matched` | Trips currently reported by real-time sources, grouped by whether they match the timetable (`true` for a match). |

Timestamps are Unix times in seconds. To calculate the age of an update, subtract the timestamp from `time()`. These Prometheus rules flag stale real-time sources and timetables that expire within 7 days.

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

If a graph fails to respond, the core omits that graph's metrics and increments `tm_core_graph_call_failures_total`.

## Upgrades and rollbacks

The core and graphs can run different versions during an upgrade. If their binary schemas differ, they exchange JSON. New features require support on both sides. The services keep working together in any upgrade order. For both upgrades and rollbacks, still restart the core last. It reads which routes carry bicycles when it loads a feed, and does not read them again while the timetable stays the same.

## Memory and scaling

The table shows resident memory on an Apple M4 Max for earlier builds. The exact build revisions were not recorded.

| Dataset and process | Resident memory |
| --- | ---: |
| Luxembourg and Longwy, core | 170 MB |
| Luxembourg and Longwy, graphs respectively | 155 MB and 10 MB |
| North-east Italy, 26,000 stops, core after load testing | 1.0 GB |
| North-east Italy, ten graphs combined after load testing | 430 MB |
| Italy, 67.6 million street map nodes, core | 4.2 GB |

The Luxembourg and Longwy figures, published on 25 December 2026, measure release builds in Linux containers after the guide's journey request. The regional [Docker benchmark](../bench/results/results.md) and the [`tm-core` street network measurements on macOS](../core/README.md#size-and-speed) were published on 23 December 2026. All predate the search and timetable optimisations in #75 and #77.

While the core loads the streets, its heap peaks at two to three times the size of the finished street network. On macOS the allocator keeps the freed buffers, so the figure for Italy already includes this peak. For graph restarts, estimates published on 24 December 2026 range from less than a second to a few seconds. The feeds, hardware and build revision for the restart estimates were not recorded.

Use a smaller map extract to reduce memory use. The core retains only ways that support walking, cycling or motor vehicles. Filtering the input first (`osmium tags-filter in.osm.pbf w/highway -o out.osm.pbf`) reduces file size and startup time but leaves the resulting street network the same size.

The core parallelises stop linking across available processors and handles each planning request in a separate task. Multiple cores can share graphs. Supply a comma-separated list of core URLs in `TM_REGISTER_URL` on each graph, or configure the same `TM_GRAPHS` on each core. Cores operate independently and keep no client sessions, so the load balancer needs no session affinity.

## Italian example deployments

The repository includes two Compose stacks based on open data from Italy. Each starts one graph per feed, the core and the web app at <http://localhost:5173>. Choose one stack at a time because they share ports.

For the 10 networks in north-east Italy, run the following commands.

```bash
scripts/fetch-data.sh
docker compose up --build
```

For all 44 networks across Italy, use the national catalogue.

```bash
CATALOG=feeds/italy.json scripts/fetch-data.sh
docker compose -f docker-compose.italy.yml up --build
```

For either stack, install Docker Compose, `unzip`, `python3` and the download and map processing tools listed in the [setup guide](index.md#what-you-need). The [`feeds/` README](../feeds/README.md) describes the contents of each catalogue and how to edit it.
