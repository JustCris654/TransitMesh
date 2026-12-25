# Configuration

Configure the core, which plans journeys, with environment variables. Each graph serves one timetable feed and accepts command-line options and environment variables. Command-line options take precedence.

## Core (`tm-core`)

| Variable | Default | Description |
| --- | --- | --- |
| `TM_CORE_ADDR` | `0.0.0.0:8080` | Listen address and port for both the JSON and gRPC APIs. |
| `TM_OSM_PATH` | required | OpenStreetMap street extract in `.osm.pbf` format, sorted by object type and ID. Geofabrik extracts use this order. |
| `TM_GRAPHS` | | Comma-separated list of static graphs in the form `id=url,id=url`. Use `id?=url` for an optional graph. Each `id` must match the graph's `--feed-id`. |
| `TM_GRAPHS_FILE` | | Path to a JSON file containing the static graphs, for example `{"graphs": [{"id": "one", "url": "http://127.0.0.1:8081", "optional": false}]}`. Overrides `TM_GRAPHS`. |
| `TM_GRAPH_URL` | `http://127.0.0.1:8081` | URL of a single graph with any feed ID. Applies only when neither static list is set. |
| `TM_REGISTER_TOKEN` | off | A non-empty shared secret enables `/admin/graphs` and allows an empty or entirely optional static list. To rely on registration alone, set `TM_GRAPHS=` explicitly. If you omit both lists, the core waits for the graph at `TM_GRAPH_URL`. |
| `TM_OPTIONAL_GRAPH_WAIT_S` | `30` | Startup timeout for optional graphs, in seconds (`0` to `3600`). The core continues checking unavailable graphs after startup. |
| `TM_SHARING_FILE` | off | JSON file listing [vehicle sharing systems](more-data.md#shared-bicycles-scooters-and-cars) to poll. |
| `TM_BOUNDARIES_PATH` | off | An `.osm.pbf` extract of municipal boundaries for displaying town names alongside stops. The core recognises only Italian municipalities. |
| `TM_PARKING_PATH` | off | An `.osm.pbf` extract of [parking facilities for the traveller's own vehicle](more-data.md#the-travellers-own-bicycle-or-car). |
| `TM_NO_BICYCLES_FILE` | off | GeoJSON file defining [areas where bicycles and kick scooters are prohibited](#areas-without-bicycles), even when pushed. |
| `TM_MAX_TRANSFERS` | `10` | Maximum transfers per itinerary (`0` to `10`). A request can lower this limit. |
| `TM_CROSS_TRANSFER_M` | `1000` | Maximum walking distance for a transfer between feeds, in metres (`0` to `2000`). |
| `TM_MAX_SEARCHES` | available processor count | Maximum concurrent journey searches (`1` to `10000`). The queue holds four times this many searches. When the queue is full, the core rejects further searches and tells clients when to retry. Other requests bypass the queue. If the processor count is unavailable, the default is four. |
| `TM_METRICS_ADDR` | off | Listen address and port for [Prometheus metrics](deploy.md#monitoring), for example `127.0.0.1:9180`. |
| `RUST_LOG` | `info` | Log filter, for example `tm_core=debug`. |

## Graph (`tm-graph`)

| Option | Variable | Default | Description |
| --- | --- | --- | --- |
| `--feed PATH` | `TM_FEED_PATH` | required | Path to a timetable feed. For GTFS, use a ZIP archive or a directory of `.txt` files. For NeTEx, use plain, gzipped or zipped XML, or a directory containing these files. The aliases `--gtfs` and `TM_GTFS_PATH` also accept either format. |
| `--feed-id ID` | `TM_FEED_ID` | required | Feed ID, unique within a core. Use ASCII letters, digits, `.`, `_` and `-`. |
| `--addr HOST:PORT` | `TM_GRAPH_ADDR` | `0.0.0.0:8081` | Listen address and port. |
| `--port PORT` | | | Override just the port in the listen address. |
| `--name NAME` | `TM_FEED_NAME` | feed ID | Network display name. |
| `--licence-name NAME` | `TM_FEED_LICENCE_NAME` | `not stated` | Name of the feed's data licence. |
| `--licence-url URL` | `TM_FEED_LICENCE_URL` | | Link to the licence text. |
| `--attribution TEXT` | `TM_FEED_ATTRIBUTION` | publisher | Credit clients must display. |
| `--realtime KIND=URL` | `TM_REALTIME` | none | Real-time source. Repeat the option for multiple sources or use a comma-separated list in the variable. Supplying the option replaces the entire list. |
| `--realtime-interval-s N` | `TM_REALTIME_INTERVAL_S` | `30` | Polling interval in seconds (`1` to `300`). |
| `--register-url URL` | `TM_REGISTER_URL` | off | Base URL of the core to register with, or a comma-separated list for multiple cores. Registration supports only plain `http`. |
| `--advertise-url URL` | `TM_ADVERTISE_URL` | derived from listen address | URL the core uses to reach this graph. Set it explicitly for containers and remote hosts. |
| `--register-interval-s N` | `TM_REGISTER_INTERVAL_S` | `30` | Registration heartbeat interval in seconds (`1` to `3600`). |
| | `TM_REGISTER_TOKEN` | | Shared secret for registration. The graph accepts it only through the environment to keep it out of command-line arguments. |
| | `RUST_LOG` | `info` | Log filter, for example `tm_graph=debug`. |

The default attribution uses the feed publisher's name or, if absent, the first agency's name. If you omit the licence name, the graph logs a warning. See [Data licences](data-licences.md).

## Real time

The graph overlays delays, cancellations, added trips, alerts and vehicle positions on its timetable. Set `KIND` to match each source.

| Kind | Source |
| --- | --- |
| `gtfs-rt` | GTFS Realtime, including any combination of trip updates, vehicle positions and alerts |
| `siri-et` | SIRI Lite Estimated Timetable |
| `siri-vm` | SIRI Lite Vehicle Monitoring |
| `siri-sx` | SIRI Lite Situation Exchange |

The [real-time data guide](more-data.md#delays-and-alerts) shows how to configure two sources.

Use sources whose identifiers match the loaded feed. The graph has no separate API key setting and cannot send custom authentication headers. See [SIRI support](internals/siri.md) for the supported messages and public endpoints.

## Areas without bicycles

The core follows OpenStreetMap access restrictions. Where `bicycle=no` prohibits riding, the planner allows the traveller to push the bicycle if walking and pushing are permitted. Some areas, such as Venice's historic centre, also prohibit pushing a bicycle. OpenStreetMap uses `bicycle:pushing=no` for that restriction. If the tag is missing, define the affected area in a file.

1. In [geojson.io](https://geojson.io), draw a polygon for each area. Add a `name` and a `source` to document the restriction.
2. Save the areas as a GeoJSON `FeatureCollection`. Each `Polygon` must have a single closed ring with no holes. Specify coordinates in `[longitude, latitude]` order.
3. Start the core with `TM_NO_BICYCLES_FILE=my-areas.geojson`.

```json
{"type": "FeatureCollection", "features": [{
  "type": "Feature",
  "properties": {"name": "Old town", "source": "https://example.org/rules"},
  "geometry": {"type": "Polygon", "coordinates": [[
    [12.33, 45.43], [12.35, 45.43], [12.35, 45.44], [12.33, 45.44], [12.33, 45.43]
  ]]}
}]}
```

The core excludes every street segment that touches an area from bicycle and kick scooter routes, including sections where the traveller would push the vehicle. This applies to shared vehicles and the traveller's own vehicle. Walking and driving routes are unaffected.

At startup the core logs the area names and the number of affected streets. If no streets match, check the warning and make sure you haven't reversed longitude and latitude. An invalid file prevents startup. For invalid geometry, the error identifies the affected area. Restart the core after editing the file.

See [`feeds/venice-no-bicycles.geojson`](../feeds/venice-no-bicycles.geojson) for an example. Where possible, record the restriction in OpenStreetMap so other applications can use it too.

## Web app

The development server forwards API calls to `TM_CORE_URL` (default `http://127.0.0.1:8080`). See the [web app README](../web/README.md#configuration) for all settings.
