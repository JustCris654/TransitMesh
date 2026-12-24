# Configuration

The core is configured with environment variables, a graph with options or environment variables. An option wins over its variable.

## Core (`tm-core`)

| Variable | Default | Meaning |
| --- | --- | --- |
| `TM_CORE_ADDR` | `0.0.0.0:8080` | Address and port of the JSON and gRPC APIs. |
| `TM_OSM_PATH` | `data/osm/actv-walk.osm.pbf` | Street map, an `.osm.pbf` file sorted by type and id, as the ones of Geofabrik are. |
| `TM_GRAPHS` | | The graphs, `id=url,id=url`. `id?=url` marks one that the core can start without. `id` is the `--feed-id` of the graph. |
| `TM_GRAPHS_FILE` | | The same list in a JSON file: `{"graphs": [{"id": "one", "url": "http://127.0.0.1:8081", "optional": false}]}`. Wins over `TM_GRAPHS`. |
| `TM_GRAPH_URL` | `http://127.0.0.1:8081` | One graph with any id. Used when neither of the two above is set. |
| `TM_REGISTER_TOKEN` | off | Secret that graphs send to register themselves. It turns on `/admin/graphs`, and lets the core start with an empty list. The list has to be set to nothing then (`TM_GRAPHS=`), else the core waits for the graph of `TM_GRAPH_URL`. |
| `TM_OPTIONAL_GRAPH_WAIT_S` | `30` | How long the start waits for an optional graph, `0` to `3600` seconds. |
| `TM_SHARING_FILE` | off | Catalog of the shared vehicles to read, for example `feeds/sharing.json`. Any public [GBFS](https://gbfs.org) system can be in it: [format](contracts.md#12-processes-and-configuration). |
| `TM_BOUNDARIES_PATH` | off | `.osm.pbf` file with the Italian municipalities, for the town next to the name of a stop. `scripts/fetch-data.sh` makes it. |
| `TM_PARKING_PATH` | off | `.osm.pbf` file with the parking places for bicycles and cars, where a traveller can leave their own. Without it no car can be left, and a bicycle only at stations, where no place is known. `scripts/fetch-data.sh` makes it. |
| `TM_NO_BICYCLES_FILE` | off | GeoJSON file with areas where nobody may take a bicycle or a kick scooter, not even pushed: see [below](#areas-without-bicycles). |
| `TM_MAX_TRANSFERS` | `10` | Most changes in a journey, `0` to `10`. A request can ask for fewer. |
| `TM_CROSS_TRANSFER_M` | `1000` | Longest walk between stops of two networks, `0` to `2000` metres. |
| `TM_MAX_SEARCHES` | the processors | Journeys searched at once, `1` to `10000`. Four times as many wait in a queue, and beyond that the answer is an error that says when to try again. Other questions do not wait. |
| `TM_METRICS_ADDR` | off | Address and port of the [metrics](deploy.md#watch-it-run), for example `127.0.0.1:9180`. |
| `RUST_LOG` | `info` | What goes into the log, for example `tm_core=debug`. |

### Areas without bicycles

Where riding is forbidden the core lets a traveller push the bicycle, as people do. Some places forbid that too, such as the old town of Venice. OpenStreetMap has a tag for it, `bicycle:pushing=no`, and the core follows it. Where the map does not have the tag yet, draw the area:

1. Draw one polygon for each area, for example on [geojson.io](https://geojson.io), and give it a `name`, and a `source` for whoever reads the file later.
2. Save it as GeoJSON: a `FeatureCollection` of `Polygon`s without holes, each point as `[longitude, latitude]`.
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

At the start the core logs the names of the areas and how many streets it closed, and warns when there is none, which often means that longitude and latitude are swapped. A file with a mistake stops the start and names the area. People on foot and cars are not affected, and without the variable nothing is closed. The file is read once: restart the core after a change. [`feeds/venice-no-bicycles.geojson`](../feeds/venice-no-bicycles.geojson) is a real one.

The better place for the rule is OpenStreetMap itself, where everybody gains from it.

## Graph (`tm-graph`)

| Option | Variable | Default | Meaning |
| --- | --- | --- | --- |
| `--feed PATH` | `TM_FEED_PATH` | `data/gtfs/actv_aut.zip` | The timetable. GTFS: a zip or a directory of `.txt` files. NeTEx: an XML file, plain, gzipped or in a zip, or a directory with any number of them. `--gtfs` and `TM_GTFS_PATH` mean the same. |
| `--feed-id ID` | `TM_FEED_ID` | `actv-aut` | Name of the network, unique under one core: letters, digits, `.`, `_` and `-`. |
| `--addr HOST:PORT` | `TM_GRAPH_ADDR` | `0.0.0.0:8081` | Address and port. |
| `--port PORT` | | | Only the port. |
| `--name NAME` | `TM_FEED_NAME` | | Name for people. |
| `--licence-name NAME` | `TM_FEED_LICENCE_NAME` | | Licence of the data. |
| `--licence-url URL` | `TM_FEED_LICENCE_URL` | | Where its text is. |
| `--attribution TEXT` | `TM_FEED_ATTRIBUTION` | | The credit that every client must show. |
| `--realtime KIND=URL` | `TM_REALTIME` | none | A real-time source, see below. The option can be repeated, the variable takes a list with commas. |
| `--realtime-interval-s N` | `TM_REALTIME_INTERVAL_S` | `30` | Seconds between two requests to the sources, `1` to `300`. |
| `--register-url URL` | `TM_REGISTER_URL` | off | The core to register with, or several with commas. Plain `http` only. |
| `--advertise-url URL` | `TM_ADVERTISE_URL` | from the address | Where that core reaches this graph. Set it in containers and across machines. |
| `--register-interval-s N` | `TM_REGISTER_INTERVAL_S` | `30` | Seconds between two signs of life to the core, `1` to `3600`. |
| | `TM_REGISTER_TOKEN` | | The secret of the core. There is no option for it, so that it does not show in the list of processes. |
| | `RUST_LOG` | `info` | What goes into the log, for example `tm_graph=debug`. |

The name and the licence have built-in texts for three ids of the catalogs (`actv-aut`, `mom-treviso`, `trenitalia-veneto`). Every other id gets those of `actv-aut` until you set your own.

## Real time

A graph lays delays, cancellations, added trips, alerts and vehicle positions over its own timetable. `KIND` says what the source speaks:

| Kind | Source |
| --- | --- |
| `gtfs-rt` | GTFS Realtime, any mix of trip updates, vehicle positions and alerts |
| `siri-et` | SIRI Lite, Estimated Timetable |
| `siri-vm` | SIRI Lite, Vehicle Monitoring |
| `siri-sx` | SIRI Lite, Situation Exchange |

The feed of the buses and trams of Venice has two sources, for example:

```bash
target/release/tm-graph --feed data/gtfs/actv_aut.zip \
  --realtime gtfs-rt=https://tpl.actv.it/aut/GTFSRT/tripUpdates \
  --realtime gtfs-rt=https://tpl.actv.it/aut/GTFSRT/vehiclePositions
```

A source must speak of the feed that the graph has loaded. The requests carry no key and no header of their own, so a source that asks for one cannot be read. What the reader understands of SIRI, with public endpoints to try, is in [SIRI real time](internals/siri.md).

## Web app

The settings of the web app are in its [README](../web/README.md#configuration). The one that matters first is `TM_CORE_URL`, the core that the development server passes the calls to (`http://127.0.0.1:8080`).
