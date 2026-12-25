# API contract

This document defines the normative contract between TransitMesh services and their clients.
The Rust types in `contract/` (crate `tm-contract`) mirror the HTTP fields. During
`cargo test`, `contract/tests/doc_examples.rs` checks that each marked JSON example
round-trips through its Rust type.

![Clients use gRPC, gRPC-web or JSON to reach the core. The core queries each graph over HTTP for patterns serving selected stops.](images/architecture.svg)

- A **graph** serves one **feed**, a timetable dataset. It answers transit queries and can
  overlay real-time data on the timetable (2.11). Graphs store no street data and run no
  journey searches.
- The **core** manages the street network, links stops to streets, computes walking routes
  and [searches across graphs](internals/search.md). It obtains all transit data from the
  graphs and never reads a feed directly.
- Clients communicate only with the core. See [API for apps](api.md) for an introduction and
  [Journey examples](examples.md) for sample requests and responses.

A **place** groups stops that represent the same station or stop. A **trip instance** is a
trip on a particular service date. A **pattern** groups trips that serve the same sequence
of stops without overtaking. In an itinerary, a **ride** on public transport is a transit
leg between boarding and alighting. A shared vehicle ride covers the interval between pickup
and return.

## 1. Conventions (both APIs)

| Topic | Rule |
| --- | --- |
| Transport | Both HTTP APIs use HTTP/1.1 with UTF-8 JSON bodies and `Content-Type: application/json`. Clients may request binary encoding from a graph (1.3). |
| Field names | `snake_case`. |
| Optional fields | **Responses include every field** unless its definition specifies when to omit it. See 3.3 for `/plan`. Unknown values are `null` and empty lists are `[]`. Clients may omit optional request fields. Both services ignore unknown request fields. |
| IDs | Treat `stop_id`, `route_id`, `trip_id` and `service_id` as opaque, case-sensitive strings. Never parse them. Graphs preserve the GTFS or NeTEx identifiers (see `graph/README.md` for the NeTEx mapping). The graph generates `pattern_id`, which is stable only within a single `feed_version`. IDs are unique only within a graph. Identify a stop or trip in a core response by the pair (`feed_id`, ID). |
| Graph ID | Each graph uses its `feed_id` as its identifier (2.2). |
| Coordinates | Coordinates use WGS84 degrees. A point is an object `{"lat": .., "lon": ..}`. A geometry is a GeoJSON `LineString` of `[lon, lat]` pairs. A bounding box uses the order `[min_lon, min_lat, max_lon, max_lat]`. |
| Dates | Service dates use `YYYY-MM-DD` in the feed's time zone. |
| Graph times | The **reference date** is the service date that anchors the GTFS service-day clock for a query. Graphs express times in integer seconds from "noon minus 12 h" on that date. This origin coincides with local midnight except on days with a daylight saving time (DST) transition. Times may be negative (2.6) or `>= 86400` for service after midnight (up to 29:xx on ACTV). |
| Core times | RFC 3339 strings include the local UTC offset, e.g. `2026-11-30T06:23:00+01:00`. The core uses the first non-UTC time zone specified for the stop (2.3) or feed, in that order, then falls back to the time zone in `/info`. Compare instants because offsets may differ within a response. Access and egress legs use the offset at the associated stop. Itineraries without stops use the time zone in `/info`. gRPC alert and vehicle timestamps use the feed's time zone, falling back to the planning time zone for UTC feeds. Sharing system status uses UTC. Durations are integer seconds (`*_s`) and distances are integer metres (`*_m`). |
| Unix times | For times independent of a service day (alerts, vehicle positions and the window in 2.14), the graph uses integer seconds since 1970-01-01 UTC. |
| Mode | The basic modes are `walk`, `bus`, `tram`, `rail` and `ferry`. The graph maps GTFS `route_type` values to modes with `Mode::from_gtfs_route_type`. Values `0, 5, 900-999` map to tram, `1, 2, 7, 12, 100-199, 400-499, 1400-1499` to rail, `4, 1000-1299` to ferry and all others to bus. Only the core returns `/plan` legs by shared vehicle (`bicycle`, `scooter`, `moped` or `car`) or by the traveller's own vehicle. |
| Colours | Uppercase `"#RRGGBB"` or `null`. |
| Health | Both services expose `GET /health` (2.1 / 3.1). |

### 1.1 Errors

Both services return the following JSON structure for application errors. An HTTP error
outside the application may have a different body. For example, an unsupported HTTP method
on a known path returns 405 with an empty body on the core. The graph treats an unsupported
method as an unknown path and returns 404 `not_found`.

<!-- example: common.error -->
```json
{
  "error": {
    "code": "invalid_request",
    "message": "to_time must be >= from_time"
  }
}
```

| `code` | HTTP | Used by | When |
| --- | --- | --- | --- |
| `invalid_request` | 400 | both | The request body is malformed, a required field is missing or a value has the wrong type or falls outside the permitted range. |
| `unauthorized` | 401 | core | The request lacks a valid bearer token for an admin endpoint (3.5). |
| `not_found` | 404 | both | The path is unknown, `/v1/trip-segments` specifies an unknown `trip_id`, or a request in 2.8 to 2.10 or `on_board` in `/plan` refers to an unknown trip, stop or route. Also applies to admin endpoints when registration is disabled (3.5) and to an unknown graph in `DELETE /admin/graphs/{feed_id}`. |
| `conflict` | 409 | core | A live graph at another URL already serves the requested `feed_id`, or the client attempts to remove a static graph (3.5). |
| `payload_too_large` | 413 | graph | The request exceeds a documented list limit or the request body size limit. |
| `outside_coverage` | 422 | core | The origin or destination is outside the street network or more than 500 m from the nearest walkable way. |
| `date_out_of_range` | 422 | core | No feed covers the requested date within its inclusive `valid_from..=valid_to` range. If the search finds no itinerary, the core also checks the origin and destination separately. An endpoint with nearby feeds triggers this error if none covers the date. The `message` lists their validity periods (`2026-11-16..2027-01-15, ...`). If both endpoints qualify, the core reports only the endpoint whose last available timetable expires first. Otherwise, the core excludes individual out-of-range graphs with a warning. |
| `too_many_requests` | 429 | core | All `/plan` search slots are in use and the queue is full. `Retry-After` specifies how many seconds to wait before retrying. Only `/plan` returns this error. |
| `not_ready` | 503 | both | The graph is loading its feed, or the core has no active planner (during startup or while waiting for a graph). |
| `graph_unavailable` | 502 | core | A graph request failed, timed out or returned a non-2xx status. For a plan, this error applies when all graphs queried by the standard search fail, including during segment retrieval, or when a graph failure prevents the core from loading the traveller's current trip. Otherwise the core reports failures in `warnings` (3.3). |
| `timeout` | 504 | core | A `/plan` request exceeded the deadline of 30 seconds, including time in the queue. |
| `internal` | 500 | both | Any other server error. |

### 1.2 Processes and configuration

| Service | Default listen address | Environment variables |
| --- | --- | --- |
| Graph (`tm-graph`) | `0.0.0.0:8081` | `TM_GRAPH_ADDR`, `TM_FEED_PATH` (or `TM_GTFS_PATH`, required), `TM_FEED_ID` (required), `TM_FEED_NAME`, `TM_FEED_LICENCE_NAME`, `TM_FEED_LICENCE_URL`, `TM_FEED_ATTRIBUTION`. Real-time data (2.11) uses `TM_REALTIME` and `TM_REALTIME_INTERVAL_S`. Registration (3.5) uses `TM_REGISTER_URL`, `TM_ADVERTISE_URL`, `TM_REGISTER_INTERVAL_S` and `TM_REGISTER_TOKEN`. |
| Core (`tm-core`) | `0.0.0.0:8080` | `TM_CORE_ADDR`, `TM_GRAPH_URL` (default `http://127.0.0.1:8081`), `TM_OSM_PATH` (required), `TM_BOUNDARIES_PATH`, `TM_PARKING_PATH` and `TM_NO_BICYCLES_FILE` (below). Multi-graph configuration uses `TM_GRAPHS`, `TM_GRAPHS_FILE`, `TM_MAX_TRANSFERS`, `TM_CROSS_TRANSFER_M` and `TM_OPTIONAL_GRAPH_WAIT_S`. `TM_MAX_SEARCHES` limits concurrent searches (5). `TM_METRICS_ADDR` enables [metrics](deploy.md#monitoring), `TM_REGISTER_TOKEN` enables registration (3.5) and `TM_SHARING_FILE` configures shared vehicles. |
| Web app (Vite development server) | `localhost:5173` | The server proxies gRPC-web calls to the core at `TM_CORE_URL` (default `http://127.0.0.1:8080`). The optional `TM_GEOCODER_URL` points to a Pelias geocoder outside the scope of this contract. |

**Static graphs.** The core uses the first configured source in this order.

1. `TM_GRAPHS_FILE` specifies a JSON file of the form
   `{"graphs": [{"id": "actv-aut", "url": "http://127.0.0.1:8081", "optional": false}, ...]}`.
2. `TM_GRAPHS` specifies a comma-separated list of `id=url` entries. Use `id?=url` for an
   optional graph.
3. `TM_GRAPH_URL` specifies one required graph. The core obtains its ID from `/v1/feed`.

For both `TM_GRAPHS_FILE` and `TM_GRAPHS`, each `id` must match the graph's `feed_id` or the
core exits at startup. At least one graph must be required unless registration is enabled
(non-empty `TM_REGISTER_TOKEN`).
With registration enabled, all static graphs may be optional or the list may be empty
(`TM_GRAPHS=` or a file with `"graphs": []`). Graphs can then register themselves (3.5).

The following example configures three required graphs.

```
TM_OSM_PATH=data/osm/region-walk.osm.pbf
TM_GRAPHS=actv-aut=http://127.0.0.1:8081,mom-treviso=http://127.0.0.1:8082,trenitalia-veneto=http://127.0.0.1:8083
```

**Municipal boundaries.** The core reads the `.osm.pbf` file specified by
`TM_BOUNDARIES_PATH` once at startup. For Italian municipalities, `scripts/fetch-data.sh`
extracts OpenStreetMap relations with `admin_level=8` and a `ref:ISTAT` tag, including
member ways with coordinates. If the variable is unset or the file is unreadable, the core
logs the condition and omits `locality` from places (3.6).

**Parking.** The core reads the `.osm.pbf` file specified by `TM_PARKING_PATH` once at
startup to locate parking for the traveller's own vehicle (3.3). `scripts/fetch-data.sh`
extracts OpenStreetMap features tagged `amenity=bicycle_parking` or `amenity=parking`,
including coordinates on ways. If the variable is unset or the file is unreadable, the core
logs the condition and offers no car parking. Bicycles and kick scooters can then use only
the station fallback for missing parking data.

**Bicycle restrictions.** `TM_NO_BICYCLES_FILE` specifies a GeoJSON file for areas where
bicycles and kick scooters are prohibited even when pushed and the map lacks
`bicycle:pushing=no`. The file must contain a `FeatureCollection` of `Polygon` features,
each with a single closed ring of `[longitude, latitude]` pairs and no holes. The core
excludes every street that touches a polygon from bicycle and kick scooter routes.
The core reads `name` from each feature's `properties` for logging. If the variable is unset, no
additional restrictions apply. If the file is unreadable, startup fails. See
[Configuring restricted areas](configuration.md#areas-without-bicycles).

**Shared vehicles.** `TM_SHARING_FILE` specifies a JSON catalogue of public GBFS systems
(3.6). The core ignores fields outside the following list. If the variable is unset, the
core polls no systems.

```
{"systems": [{
  "id": "odh-merano",
  "name": "Bike sharing Merano",
  "url": "https://gbfs.otp.opendatahub.com/me/2.1/gbfs.json",
  "website": "https://www.comune.merano.bz.it/it/Bikesharing",
  "mode": "bicycle",
  "licence_name": "...", "licence_url": "...", "attribution": "..."
}]}
```

Each `id` must be a slug unique within the file. The API exposes it as `system_id`. The
`url` points to the GBFS discovery document. Both `website` and `mode` are optional. The
core uses `mode` (`bicycle`, `scooter`, `moped` or `car`) to select a default vehicle type
when the feed omits a vehicle's type. The default is the first available type in the feed,
or `bicycle` if neither the feed nor the catalogue specifies a type. An unreadable catalogue
prevents startup.

**Real-time sources.** `TM_REALTIME` lists comma-separated `kind=url` entries (`http` or
`https`). The graph polls each source every `TM_REALTIME_INTERVAL_S` seconds (default 30). A
`gtfs-rt` feed may combine trip updates, vehicle positions and alerts. The `siri-et`,
`siri-vm` and `siri-sx` sources are SIRI Lite services (see [SIRI real-time
data](internals/siri.md)). The following example configures separate GTFS Realtime sources
for trip updates and vehicle positions.

```
TM_REALTIME=gtfs-rt=https://tpl.actv.it/aut/GTFSRT/tripUpdates,gtfs-rt=https://tpl.actv.it/aut/GTFSRT/vehiclePositions
```

`RUST_LOG` controls logging for both Rust services. The core sends
`Access-Control-Allow-Origin: *` so the web app can also call it directly.

### 1.3 Binary bodies (graph API)

Every graph endpoint under `/v1` supports binary request and response bodies. The binary
format uses aligned, little-endian [rkyv](https://docs.rs/rkyv/0.8) 0.8 archives with 32-bit
relative pointers. Clients can read archived values in place without decoding them. JSON
remains the default. Section 2 describes the same types in JSON.

| Header | Value |
| --- | --- |
| `Accept` (request) | Include `application/x-rkyv` to request a binary response. |
| `Content-Type` | Use `application/x-rkyv` for binary bodies. The graph interprets any other or missing `Content-Type` as JSON. |
| `X-TM-Rkyv-Schema` | The sender must include its schema identifier with every binary body and every request for a binary response. |

Archives contain no schema description. The schema identifier (`RKYV_SCHEMA` in
`contract/src/wire.rs`) must change whenever a graph API type changes.

- If a client requests a binary response but omits the schema identifier or supplies a
  different one, the graph returns JSON.
- The graph rejects a binary request body with 400 `invalid_request` if the schema
  identifier is missing or differs, or if the archive is invalid.
- The graph always returns errors (1.1) and `/health` responses in JSON.

The core requests rkyv from every graph and accepts JSON. It sends binary request bodies
only after receiving an rkyv response from that graph. If the graph rejects a binary request
with 400, the core retries the same request as JSON. Operators can therefore upgrade the
core and graphs in either order.

New features require support in both services. The core reads graph metadata, stops and
routes (2.2 to 2.4) at startup and whenever `feed_version` changes. If a graph upgrade adds
`bicycles` without changing the feed version, restart the core to load the route flags.
Older graphs omit `bicycles`, so the core excludes them from searches for bicycle carriage.
Restart the core after downgrading a graph to such a version.

## 2. Graph API (`graph/`)

Only the core calls this API. Transit queries use the `/v1` prefix. The health check uses
`/health`. The examples use JSON. Section 1.3 describes binary encoding.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/health` | Liveness and readiness. |
| GET | `/v1/feed` | Feed name, time zone, bounding box, validity period, licence and version. |
| GET | `/v1/stops[?bbox=..]` | All boarding stops or those in a bounding box. The core links stops at startup. |
| GET | `/v1/routes` | Routes with modes, names and colours. |
| GET | `/v1/calendar?from=..[&to=..]` | Active `service_id` values for each date. |
| POST | `/v1/patterns-by-stops` | Patterns serving the requested stops, with trips and stop times for a specified window, in one request per RAPTOR round. |
| POST | `/v1/trip-segments` | Stops and geometry between boarding and alighting for selected transit legs. |
| GET | `/v1/trips?limit=..` | One page of trips, optionally filtered by route, date or direction. |
| GET | `/v1/trips/{trip_id}` | Route, stop times and geometry for a trip. |
| GET | `/v1/stops/{stop_id}?date=..` | Routes serving a stop and departures on a service date. |
| GET | `/v1/alerts` | Currently active alerts. |
| GET | `/v1/vehicles` | Latest known vehicle positions. |
| POST | `/v1/departures` | Departures from specified stops within a time window across service dates. |

### 2.1 `GET /health`

The graph returns HTTP 200 with `status` set to `"loading"` while it loads the feed and
`"ok"` when it can serve queries. During loading, all `/v1` endpoints return 503
`not_ready`.

<!-- example: common.health -->
```json
{
  "status": "ok",
  "service": "graph",
  "version": "0.1.0"
}
```

### 2.2 `GET /v1/feed`

- `bbox` encloses all stops served by at least one trip.
- `valid_from` and `valid_to` are the first and last dates with active service, inclusive.
  For GTFS, the graph combines `calendar.txt` and `calendar_dates.txt` and excludes dates
  before `feed_start_date` in `feed_info.txt`.
- `feed_version` contains the first 12 hexadecimal characters of the feed file's SHA-256
  digest. The core must discard cached patterns when this value changes.
- Graph configuration (`TM_FEED_ID` and related variables) supplies `feed_id`, the display
  `name` and the `licence`. By default, `name` equals `feed_id`, `licence.name` is
  `"not stated"`, `url` is empty and the `attribution` that clients display is the
  `publisher_name`. The graph derives the other fields from the feed.
- `counts.patterns` gives the number of patterns built at load time (2.6).

<!-- example: graph.feed.response -->
```json
{
  "feed_id": "actv-aut",
  "name": "ACTV automobilistico (bus + tram)",
  "publisher_name": "ACTV S.p.a",
  "publisher_url": "http://www.actv.it/",
  "timezone": "Europe/Rome",
  "lang": "it",
  "bbox": [11.882432, 45.044678, 12.384969, 45.661823],
  "valid_from": "2026-11-16",
  "valid_to": "2027-01-15",
  "feed_version": "f38f3460291c",
  "licence": {
    "name": "IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)",
    "url": "https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf",
    "attribution": "Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia"
  },
  "counts": {
    "stops": 2230,
    "routes": 96,
    "trips": 64166,
    "patterns": 1180
  }
}
```

The example value of `counts.patterns` is illustrative.

### 2.3 `GET /v1/stops`

The graph returns boarding locations (GTFS `location_type` empty or `0`) in `stop_id` order.
It excludes stations and entrances. Specify `bbox=min_lon,min_lat,max_lon,max_lat` to
restrict the result to a bounding box. An invalid bounding box returns 400. Omit the
parameter to retrieve all stops.

The ACTV figures here and in 2.4 were published on 16 December 2026 in commit 892bf70d.
The counts match the feed example above. The full stops response contained 2 230 stops and
occupied about 300 kB. The hardware and measured build were not recorded.

`GET /v1/stops?bbox=12.24,45.49,12.25,45.50`

<!-- example: graph.stops.response -->
```json
{
  "stops": [
    {
      "stop_id": "6027",
      "name": "MESTRE CENTRO A1",
      "lat": 45.49316,
      "lon": 12.245396,
      "code": "6027",
      "parent_station": null
    },
    {
      "stop_id": "6055",
      "name": "San Marco Manuzio",
      "lat": 45.492332,
      "lon": 12.24823,
      "code": "6055",
      "parent_station": null
    }
  ],
  "stop_routes": [[0, 1], [0]],
  "stop_timezones": [{ "timezone": "Europe/Vienna", "stops": [1] }]
}
```

`stop_routes` contains one entry per stop in the same order as `stops`. Each entry lists the
routes with at least one trip serving that stop on any date. The values are ascending
indices into the response from `GET /v1/routes` (2.4). Older graphs may omit this field. The
core cannot search those stops by name (3.6).

`stop_timezones` identifies stops whose time zone differs from the feed's (2.2), in
ascending index order within `stops`. The example uses a fictitious override. The graph
omits the field if no stop qualifies. It uses the stop's `stop_timezone`, falling back to
the parent station's time zone, and treats invalid IANA names as missing. Graph times remain
on the feed's service-day clock. The core uses these overrides to format local UTC offsets
(1).

### 2.4 `GET /v1/routes`

The graph returns all routes sorted by `route_id`. The core may fetch this list once at
startup. For the ACTV dataset described in 2.3, the graph returned 96 routes.

`agency_name` comes from the route operator's `agency_name` in `agency.txt`. If `agency_id`
is empty or unknown, the graph uses the sole agency if the feed has only one. Older graphs
may omit the field, which the core interprets as `null`. Responses from
`/v1/patterns-by-stops` embed the same `Route` objects.

The graph includes `bicycles: true` if at least one trip on the route permits bicycles
(2.7). It omits the field otherwise.

<!-- example: graph.routes.response -->
```json
{
  "routes": [
    {
      "route_id": "11_UL",
      "agency_id": "ACTV",
      "agency_name": "ACTVs.p.a",
      "short_name": "11",
      "long_name": "Santa Maria Elisabetta - Pellestrina Cimitero",
      "route_type": 3,
      "mode": "bus",
      "color": "#5B5B5B",
      "text_color": "#FFFFFF"
    },
    {
      "route_id": "T1_UM",
      "agency_id": "ACTV",
      "agency_name": "ACTVs.p.a",
      "short_name": "T1",
      "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
      "route_type": 0,
      "mode": "tram",
      "color": "#E31E24",
      "text_color": "#FFFFFF"
    }
  ]
}
```

### 2.5 `GET /v1/calendar`

Supply `from=YYYY-MM-DD` and optionally `to=YYYY-MM-DD`. The end date defaults to `from` and
must fall between the start date and 31 days after `from`, inclusive. An invalid range
returns 400. The response contains one entry per date in chronological order. Dates outside
the feed's validity period have `in_feed_range: false` and usually no active services.

`GET /v1/calendar?from=2026-11-30&to=2026-12-01`

<!-- example: graph.calendar.response -->
```json
{
  "days": [
    {
      "date": "2026-11-30",
      "in_feed_range": true,
      "service_ids": ["AUT_798_6B1601_000"],
      "trip_count": 4571
    },
    {
      "date": "2026-12-01",
      "in_feed_range": true,
      "service_ids": ["AUT_798_6B1602_000"],
      "trip_count": 4588
    }
  ]
}
```

### 2.6 `POST /v1/patterns-by-stops` (one call per RAPTOR round)

**Pattern construction.** At load time the graph groups trips by `route_id`, exact stop
sequence and boarding and alighting restrictions. It splits each group into patterns so that
arrival and departure times at every stop are non-decreasing in trip order, including across
service dates. Each pattern corresponds to a RAPTOR "route". Treat `pattern_id` as opaque.

**Request.**

| Field | Type | Rule |
| --- | --- | --- |
| `stop_ids` | string[] | Supply 1 to 10 000 IDs. An empty list returns 400 and a longer list returns 413. The graph reports unknown IDs without rejecting the request. |
| `date` | `YYYY-MM-DD` | Reference date for all request and response times. |
| `from_time`, `to_time` | int | Inclusive window relative to the reference date. Both `to_time >= from_time` and `to_time - from_time <= 129600` (36 h) must hold, otherwise the graph returns 400. |
| `exclude_pattern_ids` | string[] | Optional. The graph omits these previously retrieved patterns. |
| `alighting` | bool | Optional, defaults to false. Set to true for a backward search to select patterns that allow alighting at any of the requested `stop_ids`. |
| `realtime_version` | int | Optional. Supply the `realtime_version` from an earlier response to reuse the same real-time snapshot (2.11). |
| `bicycles` | bool | Optional, defaults to false. Set to true to include only trips that permit bicycles (2.7). |

**Pattern selection.** By default, the graph selects every pattern that allows boarding at
one or more of the requested `stop_ids`. A trip ending at a stop or allowing only alighting
there does not qualify at that stop. With `alighting`, the reverse applies. A trip starting
at a stop or allowing only boarding there does not qualify. The graph removes excluded
patterns and patterns with no qualifying trips.

**Trip selection.** A trip must satisfy both conditions.

1. Its service is active on `date - 1`, `date` or `date + 1`.
2. Its interval `[departures[0], arrivals[last]]` intersects `[from_time, to_time]` after
   conversion to the reference clock. The graph adds `+86400` seconds for `date + 1` and
   `-86400` seconds for `date - 1`. The latter shift can produce negative times.

The graph selects trips for the whole pattern. A pattern fetched in round 1 therefore
remains valid at every stop in later rounds of the same search.

**Duplicate departures.** A trip appears at most once per service date. The `service_date`
distinguishes instances on different dates. The graph treats trips in the same pattern with
identical scheduled times at every stop on the reference clock as one departure. For
example, a feed may list the same departure at 28:36 on the previous service day and 04:36
on the next, or list two vehicles travelling together.

The graph prefers the instance with real-time data, then the earliest service date, then the
first `trip_id` in sort order. The following exceptions preserve distinct departures.

- Trains with different numbers remain distinct.
- On the same service date, an instance with a cancellation or skipped stop cannot replace
  another instance.
- If both instances have predictions, the graph merges them only when their states, times,
  stops and restrictions agree.

**Response order and validation.** Each pattern includes the full stop sequence. The
`arrivals` and `departures` arrays must each have the same length as `stop_ids`. The graph
sorts trips by `departures[0]`, then `trip_id`. The core treats a violation of either rule
as a failed graph call. The `routes` list contains each referenced route exactly once.

**Restrictions.** The graph represents restrictions as ascending lists of 0-based indices
into `stop_ids` and omits empty lists.

- `no_pickup` lists stops where boarding is prohibited on all trips in the pattern (GTFS
  `pickup_type` 1). The last stop is never in `no_pickup`.
- `no_drop_off` lists stops where alighting is prohibited (GTFS `drop_off_type` 1). The
  first stop is never in `no_drop_off`.

The graph treats request stops (types 2 and 3) as ordinary stops.

**Bicycles.** With `bicycles` enabled, the graph filters trips before resolving duplicate
departures. A filtered pattern retains its `pattern_id` but may contain fewer trips. If only
one of two duplicates permits bicycles, the graph keeps that trip. The core stores filtered
patterns separately from those of other searches.

**Trains.** The graph includes `trip_short_name` only when a train number is available under
the rules in 2.10.

**Real-time data.** The window applies to the best available times (2.11). The response
identifies the snapshot in `realtime_version`, or returns `null` when the graph uses only
the timetable.

<!-- example: graph.patterns_by_stops.request -->
```json
{
  "stop_ids": ["6027", "6084", "6055"],
  "date": "2026-11-30",
  "from_time": 22500,
  "to_time": 33300,
  "exclude_pattern_ids": ["T2_UM:0"],
  "realtime_version": 412,
  "bicycles": true
}
```

The following response shows one pattern and two of its trips.

<!-- example: graph.patterns_by_stops.response -->
```json
{
  "date": "2026-11-30",
  "feed_version": "f38f3460291c",
  "patterns": [
    {
      "pattern_id": "T1_UM:0",
      "route_id": "T1_UM",
      "direction_id": 0,
      "stop_ids": ["6001", "6003", "6005", "6007", "6009", "6011", "6013", "6015", "6017", "6019", "6021", "6023", "6025", "6027", "6055", "6057", "6059", "6061", "6063", "6065", "6067", "6071", "6084"],
      "no_pickup": [21],
      "no_drop_off": [1],
      "trips": [
        {
          "trip_id": "AUT_ACTV_798_2534",
          "service_date": "2026-11-30",
          "headsign": "VENEZIA CORSIA C",
          "arrivals":   [21840, 21960, 22020, 22080, 22140, 22200, 22260, 22320, 22380, 22500, 22560, 22620, 22740, 22920, 23100, 23160, 23220, 23340, 23400, 23460, 23520, 23640, 24180],
          "departures": [21840, 21960, 22020, 22080, 22140, 22200, 22260, 22320, 22380, 22500, 22560, 22620, 22740, 22980, 23100, 23160, 23220, 23340, 23400, 23460, 23520, 23640, 24180]
        },
        {
          "trip_id": "AUT_ACTV_798_2604",
          "service_date": "2026-11-30",
          "headsign": "VENEZIA CORSIA C",
          "arrivals":   [22440, 22560, 22620, 22680, 22740, 22800, 22860, 22920, 22980, 23100, 23160, 23220, 23340, 23520, 23700, 23760, 23820, 23940, 24000, 24060, 24120, 24240, 24780],
          "departures": [22440, 22560, 22620, 22680, 22740, 22800, 22860, 22920, 22980, 23100, 23160, 23220, 23340, 23580, 23700, 23760, 23820, 23940, 24000, 24060, 24120, 24240, 24780]
        }
      ]
    }
  ],
  "routes": [
    {
      "route_id": "T1_UM",
      "agency_id": "ACTV",
      "agency_name": "ACTVs.p.a",
      "short_name": "T1",
      "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
      "route_type": 0,
      "mode": "tram",
      "color": "#E31E24",
      "text_color": "#FFFFFF"
    }
  ],
  "unknown_stop_ids": [],
  "realtime_version": 412
}
```

### 2.7 `POST /v1/trip-segments` (itinerary legs)

After each `/plan` search, the core batches the transit legs of selected itineraries and
their `alternatives` (3.3) by graph. It also requests segments for alternative departures
when `RefreshItinerary` requests `alternatives` (3.6). Each request may contain at most 200
segments. Larger requests return 413.

- `from_index` and `to_index` are 0-based indices into the trip's stop sequence (its
  pattern's `stop_ids`). The graph requires `from_index < to_index <= last` and returns 400
  otherwise. An unknown `trip_id` fails the entire request with 404.
- The response `segments` match the request in length and order.
- `stop_ids` lists stops from `from_index` to `to_index`, inclusive.
- `geometry` follows the GTFS shape between the two stops, beginning and ending at their
  coordinates. The graph uses `shape_dist_traveled` when available and otherwise projects
  the stops onto the shape. Without a shape it connects the stops with straight lines and
  returns `from_shape: false`.
- Supply the optional `service_date` from the pattern trip (2.6) to retrieve the trip
  instance's real-time status. The optional `realtime_version` selects a snapshot (2.11).
  Without a date, the graph uses the timetable.
- `realtime_state` is `scheduled`, `updated`, `canceled` (the trip instance skips either
  endpoint or is canceled altogether) or `added`.
- `scheduled_departure` at `from_index` and `scheduled_arrival` at `to_index` give scheduled
  times on the service-day clock of `service_date` only for an `updated` segment.
- `stop_states` contains one entry per element of `stop_ids`. The state is `canceled` at
  stops the trip instance does not serve.
- `alerts` (2.12) includes alerts active during the ride that apply to the trip, route,
  agency, boarding or alighting stop, either parent station or the entire feed.
- `bicycles` is `true` only if the feed explicitly permits unfolded bicycles. GTFS requires
  `bikes_allowed` 1. NeTEx requires a value beginning with `cyclesAllowed` in the
  `LuggageCarriageFacilityList` of the journey's `facilities` or, as a fallback, its line's
  facilities. The graph omits the field for a prohibition, missing information or a trip
  instance added solely through real-time data.

<!-- example: graph.trip_segments.request -->
```json
{
  "segments": [
    { "trip_id": "AUT_ACTV_798_2534", "service_date": "2026-11-30", "from_index": 13, "to_index": 22 }
  ],
  "realtime_version": 412
}
```

<!-- example: graph.trip_segments.response -->
```json
{
  "segments": [
    {
      "trip_id": "AUT_ACTV_798_2534",
      "from_index": 13,
      "to_index": 22,
      "stop_ids": ["6027", "6055", "6057", "6059", "6061", "6063", "6065", "6067", "6071", "6084"],
      "geometry": {
        "type": "LineString",
        "coordinates": [[12.245396, 45.49316], [12.24823, 45.492332], [12.257099, 45.485058], [12.265535, 45.478283], [12.268441, 45.473347], [12.31911, 45.437992]]
      },
      "from_shape": true,
      "realtime_state": "updated",
      "scheduled_departure": 22980,
      "scheduled_arrival": 24180,
      "stop_states": ["scheduled", "updated", "canceled", "updated", "updated", "updated", "updated", "updated", "updated", "updated"],
      "alerts": [
        {
          "alert_id": "alert-17",
          "header": "Fermata San Marco Centro sospesa",
          "description": "I tram non fermano fino alla fine dei lavori.",
          "url": null,
          "effect": "modified_service",
          "starts_at": 1795993200,
          "ends_at": null,
          "targets": [
            { "agency_name": null, "route_id": "T1_UM", "trip_id": null, "stop_id": null }
          ]
        }
      ]
    }
  ]
}
```

### 2.8 `GET /v1/trips`

This endpoint supplies one page of trips to the public mobility API.

| Query | Rule |
| --- | --- |
| `limit` | Required. Page size from 1 to 5000, inclusive. |
| `date` | Optional. Include only trips with active service on this date. |
| `route_id` | Optional. Restrict results to this route. An unknown route returns 404. |
| `direction_id` | Optional. Select direction `0` or `1`. |
| `after` | Optional. Resume after this `trip_id` in the sort order. |

By default, the graph sorts by `trip_id`. With `route_id`, it sorts by `start_time`, then
`trip_id`. To retrieve the next page, set `after` to the last `trip_id` and leave all other
parameters unchanged. Stop when a page contains fewer than `limit` trips. With `route_id`,
`after` must identify a trip on that route or the graph returns 400.

`start_time` is the departure from the first stop and `end_time` is the arrival at the last
stop, both on the trip's own service-day clock. `short_name` gives the train number under
the rules for `trip_short_name` in 2.10.

The graph excludes trips with fewer than two stop times, repeated `stop_sequence` values,
missing times at the first or last stop, or times that move backwards by more than 5
minutes.

`GET /v1/trips?date=2026-12-16&limit=2`

<!-- example: graph.trips.response -->
```json
{
  "trips": [
    {
      "trip_id": "AUT_ACTV_799_30613",
      "route_id": "2_UM",
      "headsign": "VENEZIA",
      "short_name": null,
      "direction_id": 1,
      "service_id": "AUT_799_6C0406_000",
      "start_time": 19800,
      "end_time": 20700
    },
    {
      "trip_id": "AUT_ACTV_799_30616",
      "route_id": "4_UM",
      "headsign": "VENEZIA",
      "short_name": null,
      "direction_id": 1,
      "service_id": "AUT_799_6C0406_000",
      "start_time": 22200,
      "end_time": 23340
    }
  ]
}
```

### 2.9 `GET /v1/trips/{trip_id}`

The graph returns a trip, its route, all stop times and the geometry from the first to the
last stop (2.7). Percent-encode IDs in paths. An unknown `trip_id` returns 404. The optional
`date=YYYY-MM-DD` selects a trip instance. If the trip has no service on that date, the
graph returns 404. Canceled instances remain available.

Supply `date` for real-time information (2.11).

- `realtime_state` describes the trip as a whole and each stop individually. At a stop,
  `canceled` means the trip instance does not serve that stop.
- `arrival` and `departure` give scheduled times for timetabled trips. `realtime_arrival`
  and `realtime_departure` give the best available times at `updated` or `added` stops and
  are `null` elsewhere.
- When the trip uses a different platform at the same station, `scheduled_stop_id`
  identifies the scheduled platform and `stop` identifies the actual platform. The graph
  omits the scheduled ID elsewhere.
- A trip added solely through real-time data requires its service date. Its `service_id` is
  empty and `arrival` and `departure` contain predictions.
- `alerts` (2.12) includes alerts for the trip, its route (including restrictions to a
  particular stop), its agency or the entire feed. The graph selects alerts active during
  the trip instance, or currently active alerts if the request omits `date`.

The rules for `bicycles` in 2.7 apply with or without `date`.

`GET /v1/trips/AUT_ACTV_799_33759?date=2026-12-16` (two stops shown)

<!-- example: graph.trip.response -->
```json
{
  "trip": {
    "trip_id": "AUT_ACTV_799_33759",
    "route_id": "T1_UM",
    "headsign": "MESTRE CENTRO A2",
    "short_name": null,
    "direction_id": 0,
    "service_id": "AUT_799_6C0406_000",
    "start_time": 21660,
    "end_time": 22860
  },
  "route": {
    "route_id": "T1_UM",
    "agency_id": "ACTV",
    "agency_name": "ACTVs.p.a",
    "short_name": "T1",
    "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
    "route_type": 0,
    "mode": "tram",
    "color": "#E31E24",
    "text_color": "#FFFFFF"
  },
  "stop_times": [
    {
      "stop": {
        "stop_id": "6001",
        "name": "Monte Celo Favaro",
        "lat": 45.505959,
        "lon": 12.290858,
        "code": "6001",
        "parent_station": null
      },
      "arrival": 21660,
      "departure": 21660,
      "realtime_arrival": null,
      "realtime_departure": null,
      "realtime_state": "scheduled"
    },
    {
      "stop": {
        "stop_id": "6003",
        "name": "Triestina Monte Cimon",
        "lat": 45.505257,
        "lon": 12.28606,
        "code": "6003",
        "parent_station": null
      },
      "arrival": 21780,
      "departure": 21800,
      "realtime_arrival": 21900,
      "realtime_departure": 21920,
      "realtime_state": "updated"
    }
  ],
  "geometry": {
    "type": "LineString",
    "coordinates": [[12.290858, 45.505959], [12.28606, 45.505257]]
  },
  "realtime_state": "updated",
  "alerts": []
}
```

### 2.10 `GET /v1/stops/{stop_id}`

The graph returns a boarding stop, the routes serving it and its departures on the required
service date (`date=YYYY-MM-DD`). An unknown `stop_id` or the ID of a station or entrance
returns 404.

- `routes` lists all routes with at least one trip at the stop on any date, sorted by
  `route_id`.
- `departures` covers only the service date `date`. It includes trips that allow boarding
  here and excludes trips terminating here, including those cut short by a real-time update.
  Times use the service-day clock of `date`. The graph sorts by `departure`, then `trip_id`.
  The list is empty on dates without service.
- Separate visits to the same stop produce separate departures. Consecutive entries at the
  same stop represent a single visit and produce one departure when the vehicle leaves.
- The graph lists duplicate departures once (2.6). For example, a departure listed at 04:36
  on `date` and 28:36 the previous day normally appears only on the previous day. If a DST
  transition puts those departures at different instants, the graph lists each on its own
  service date.
- `trip_short_name` gives the train number (`route_type` 2 or 100 to 199). For a name
  such as `RE_80 - 25528`, the graph keeps the text after the last space-hyphen-space
  separator. The field is
  `null` for added trips and other modes, including metro, where the feed may supply
  operator codes. Updated trips retain their train numbers.
- With real-time data (2.11), `arrival` and `departure` give the best available times.
  `scheduled_arrival` and `scheduled_departure` give scheduled times (`null` for added
  trips). Canceled trips and skipped stops appear at their scheduled times with
  `realtime_state` set to `canceled`.
- `alerts` (2.12) includes alerts active at any time on `date` for the stop (including
  route-specific alerts), its station, an agency serving the stop or the entire feed.

`GET /v1/stops/6027?date=2026-12-16` (two departures shown)

<!-- example: graph.stop.response -->
```json
{
  "stop": {
    "stop_id": "6027",
    "name": "MESTRE CENTRO A1",
    "lat": 45.49316,
    "lon": 12.245396,
    "code": "6027",
    "parent_station": null
  },
  "routes": [
    {
      "route_id": "T1_UM",
      "agency_id": "ACTV",
      "agency_name": "ACTVs.p.a",
      "short_name": "T1",
      "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
      "route_type": 0,
      "mode": "tram",
      "color": "#E31E24",
      "text_color": "#FFFFFF"
    }
  ],
  "departures": [
    {
      "trip_id": "AUT_ACTV_799_33759",
      "route_id": "T1_UM",
      "headsign": "MESTRE CENTRO A2",
      "trip_short_name": null,
      "arrival": 22890,
      "departure": 22890,
      "scheduled_arrival": 22800,
      "scheduled_departure": 22800,
      "realtime_state": "updated"
    },
    {
      "trip_id": "AUT_ACTV_799_33147",
      "route_id": "T1_UM",
      "headsign": "VENEZIA CORSIA C",
      "trip_short_name": null,
      "arrival": 22920,
      "departure": 22980,
      "scheduled_arrival": 22920,
      "scheduled_departure": 22980,
      "realtime_state": "scheduled"
    }
  ],
  "alerts": []
}
```

### 2.11 Real-time data

A graph started with `--realtime` polls one or more sources and overlays their updates on an
immutable timetable. Without a source, every endpoint uses only the timetable. The retention
rules below apply when sources omit an update or stop responding.

**Trip instances and patterns.** If the times or stops of a trip instance change, the graph
removes it from its scheduled pattern for that date and publishes the updated instance in a
separate pattern (2.6). Stop indices remain stable. Skipped stops remain in the sequence
with boarding and alighting prohibited through `no_pickup` and `no_drop_off`, subject to the
endpoint rules in 2.6. A GTFS Realtime platform reassignment within a station applies at the
specified `stop_sequence`, even when the trip visits that platform again.

Canceled instances appear in no pattern. The graph groups added and updated instances into
real-time patterns by route, direction, stops and restrictions, preserving the ordering
rules in 2.6. Their IDs include the snapshot version and are never reused for other instances.

**Matching updates to trips.**

- The graph matches a known `trip_id` and service date. Without a date, it selects the
  closest active instance on the current, previous or next service date, within 12 h of
  the current time. If the `trip_id` is missing or unknown, the route, service date, first
  departure time and direction (if supplied) must identify a unique trip. An update with
  a known `trip_id` takes precedence over an indirect match.
- Some sources report the calendar date for departures at or after 24:00. If the previous
  service day's instance is within an hour of the current time, the graph uses that
  instance. It ignores timing predictions for trips starting more than 12 h in the future.
  This cutoff does not exclude cancellations or updates identifying skipped stops. Neither
  date adjustment nor cutoff applies when a SIRI timetable establishes the exact service
  date.
- The graph ignores added instances more than 3 days from the current time.

**Predictions.** The graph propagates the most recent delay to stops without predictions. An
earlier prediction at a subsequent stop limits the derived times. Before the trip starts,
stops preceding the first prediction retain their scheduled times. A trip-wide delay applies
from the vehicle's current or next stop, or from the first stop whose time has not passed if
no position is available.

Arrival and departure times never decrease along the trip. The graph ignores a prediction
more than 12 h from the scheduled time. GTFS Realtime `NO_DATA` at the current or a
subsequent stop withdraws predictions from that stop up to the next prediction. It preserves
times at stops already passed.

**Missing and inconsistent updates.**

- After departure, stops preceding the first prediction retain their last known times from
  the previous snapshot containing the trip instance. A source may drop a prediction as soon
  as its time passes, even if the vehicle has yet to reach the stop.
- A source may continue to report the previous trip after the vehicle starts its next trip.
  The graph ignores a report placing the vehicle back at a stop more than one stop behind
  its recorded progress if both the scheduled and last known departures there were more than
  10 minutes ago.
- A ferry may be assigned to an adjacent trip, often about an hour away. If the predicted
  departure at the next stop (or the final stop if none remains) differs from the schedule
  by more than 30 minutes, the graph discards the update and the vehicle association and
  uses the timetable.

**Vehicle positions.** A position at most 3 minutes old constrains predictions. Without a
trip update, the graph uses a position only if it changes a boarding time. The trip instance
and affected stops become `updated`. The graph propagates delay at the next stop to
subsequent stops. A position alone is insufficient if the scheduled departure at the current
or next stop preceded the measurement by more than 20 minutes.

The graph resolves a vehicle's progress as follows.

- If several vehicles report the same trip instance, the graph uses the one furthest back
  among those already under way. It uses a vehicle at the first stop only if no other
  vehicle qualifies.
- A source may report the previous stop, the next stop, a stop already passed or no matching
  stop. The graph uses the coordinates to determine which stop the vehicle has left. A
  vehicle within 50 m of a stop is at that stop.
- For successive positions at most 3 minutes apart, the graph uses prior progress to avoid
  moving the vehicle backwards. It treats the stop the vehicle was approaching as passed if
  the vehicle has since left that stop or the straight segment between positions passes
  within 50 m of it.
- For repeated visits, a matching `stop_sequence` takes precedence. Otherwise the graph
  favours the visit closest to the previous position in the sequence, within 3 stops, then
  the visit closest in time.
- The graph ignores a position at or approaching a stop if its scheduled departure is more
  than 20 minutes after the measurement. A nearby stop may belong to a much later part of
  the trip.

**Timing constraints from positions.**

- Stops behind the vehicle have times no later than the measurement, even without earlier
  predictions. They no longer appear as future departures. The vehicle cannot leave its
  current stop or reach a subsequent stop before the measurement.
- At the first stop, or at any stop for a ferry, the earliest departure is one minute after
  the measurement. While the vehicle waits, the graph propagates the delay up to the next
  prediction.
- The graph estimates remaining travel time to the next stop from the scheduled travel time
  and the fraction of the distance remaining. It bounds the result between one minute and
  the straight-line travel time at 17 m/s. Either value may be the lower bound. For an
  approach to the first stop it uses the straight-line time only if the vehicle has moved
  at least 20 m closer since the previous measurement. The minimum dwell time on arrival
  is 15 seconds.
- With a qualifying position, a ferry may leave a stop at most one minute early, even if a
  fresh prediction indicates an earlier departure.
- Before the scheduled first departure, only a position indicating a later stop establishes
  that the vehicle has departed. Until then, the first departure cannot precede its
  scheduled time. The graph shifts early predictions at subsequent stops by the same delay,
  up to their scheduled times.

**Snapshot versions.** Each new snapshot has a `realtime_version`. The graph retains the two
most recent versions. To reuse a snapshot throughout a search, the core sends the version
from the first response in subsequent requests. If the version is absent or unknown, the
graph uses the current snapshot.

**Omitted trip instances.** A source may temporarily omit a trip instance. The graph retains
its predicted times and states for up to 10 minutes after the last response containing it.
Fresh positions constrain those times without extending the retention period.

- If the vehicle was waiting at its first stop, the graph keeps the departure at least one
  minute in the future for up to 20 minutes after scheduled departure and delays subsequent
  stops accordingly.
- New updates, including cancellations, take effect immediately. If the instance reappears
  up to 5 minutes after the trip ends, the graph retains times for stops already passed.
- A fresh response from the originating source that omits an added trip or cancellation
  immediately withdraws that addition or cancellation.

**Stale sources.** When a source stops responding or supplies stale data, the graph retains
its last valid snapshot for 5 minutes. An empty GTFS Realtime message older than 5 minutes
counts as silence. After this interval, the rules for omitted trip instances apply. If all
sources fall silent, affected scheduled trips revert to the timetable. Additions and
cancellations from a silent source remain valid until the trip ends. Skipped stops expire
with the predictions.

### 2.12 `GET /v1/alerts`

This endpoint takes no parameters and returns currently active alerts sorted by `alert_id`.

- For multilingual `header`, `description` and `url` values, the graph prefers Italian or
  English.
- `effect` is one of `no_service`, `reduced_service`, `significant_delays`, `detour`,
  `additional_service`, `modified_service`, `stop_moved` or `other`.
- `starts_at` and `ends_at` bound the current active period in Unix seconds. A `null` value
  indicates an unknown bound.
- `targets` lists the entities affected. All specified fields within a target must match. A
  route and a stop together restrict the alert to that route at that stop. `agency_name`
  matches the agency name on the route. An empty list applies to the whole feed.

<!-- example: graph.alerts.response -->
```json
{
  "alerts": [
    {
      "alert_id": "alert-17",
      "header": "Fermata San Marco Centro sospesa",
      "description": "I tram non fermano fino alla fine dei lavori.",
      "url": "https://example.org/avvisi/17",
      "effect": "modified_service",
      "starts_at": 1795993200,
      "ends_at": 1796079600,
      "targets": [
        { "agency_name": null, "route_id": "T1_UM", "trip_id": null, "stop_id": "6057" }
      ]
    }
  ]
}
```

### 2.13 `GET /v1/vehicles`

This endpoint takes no parameters and returns the latest known position of each vehicle,
sorted by `vehicle_id`.

- `route_id`, `trip_id` and `stop_id` identify entities within this graph. The graph can
  infer a route from a matched trip. It returns `null` for any ID it cannot resolve.
- `service_date` identifies the service date of the reported `trip_id`. It is `null` when
  the graph cannot match the vehicle to a trip instance.
- `stop_id` is the stop reported by the source. Depending on the source, this may be the
  next stop, the current stop or the last stop until the vehicle reaches the next one.
- `bearing` is in degrees clockwise from north. `measured_at` is a Unix timestamp.

<!-- example: graph.vehicles.response -->
```json
{
  "vehicles": [
    {
      "vehicle_id": "1204",
      "label": "1204",
      "lat": 45.485058,
      "lon": 12.257099,
      "bearing": 135.0,
      "route_id": "T1_UM",
      "trip_id": "AUT_ACTV_798_2534",
      "service_date": "2026-11-30",
      "stop_id": "6059",
      "measured_at": 1796018700
    }
  ]
}
```

### 2.14 `POST /v1/departures`

This endpoint returns departures from multiple stops in a single time window, across all
service dates that contribute departures.

| Field | Type | Rule |
| --- | --- | --- |
| `stop_ids` | string[] | Supply 1 to 200 IDs. An empty list returns 400 and a longer list returns 413. |
| `from`, `to` | int | Unix seconds, inclusive of `from` and exclusive of `to`. Both `to >= from` and `to - from <= 129600` (36 h) must hold, otherwise the graph returns 400. |
| `max_per_line` | int | Optional, at least 1. Limit the earliest departures in the window separately for each combination of stop, route and headsign. The graph includes canceled departures until the limit is reached but excludes them from the count. |

- `departures` contains one list per entry in `stop_ids`, in request order. Unknown stops,
  stations and entrances each produce an empty list.
- Entries follow the rules in 2.10 and include the trip instance's `service_date`. Times use
  that date's service-day clock. The window applies to the best available departure time, so
  delayed trips remain visible until departure and canceled trips appear at their scheduled
  times. The graph sorts each list by departure instant, then `trip_id`.
- For a train with a `trip_short_name`, `onward_stop_ids` lists all subsequent stops in
  order, including skipped stops. The graph omits this field for other departures. The core
  uses it to compare trains across feeds (3.6).
- `routes` lists each route in `departures` once, sorted by `route_id`.
- `alerts` (2.12) includes alerts active at any time in the window for any requested stop
  (including route-specific alerts), its station, a route in `routes`, its agency or the
  whole feed.

<!-- example: graph.departures.request -->
```json
{
  "stop_ids": ["6027", "6084"],
  "from": 1797373800,
  "to": 1797381000,
  "max_per_line": 3
}
```

This example shows two departures from the first stop in a window starting at 23:30.

<!-- example: graph.departures.response -->
```json
{
  "departures": [
    [
      {
        "service_date": "2026-12-15",
        "trip_id": "AUT_ACTV_799_33920",
        "route_id": "T1_UM",
        "headsign": "MESTRE CENTRO A2",
        "trip_short_name": null,
        "arrival": 87030,
        "departure": 87030,
        "scheduled_arrival": 86940,
        "scheduled_departure": 86940,
        "realtime_state": "updated"
      },
      {
        "service_date": "2026-12-16",
        "trip_id": "AUT_ACTV_799_33101",
        "route_id": "T1_UM",
        "headsign": "MESTRE CENTRO A2",
        "trip_short_name": null,
        "arrival": 1500,
        "departure": 1500,
        "scheduled_arrival": 1500,
        "scheduled_departure": 1500,
        "realtime_state": "scheduled"
      }
    ],
    []
  ],
  "routes": [
    {
      "route_id": "T1_UM",
      "agency_id": "ACTV",
      "agency_name": "ACTVs.p.a",
      "short_name": "T1",
      "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
      "route_type": 0,
      "mode": "tram",
      "color": "#E31E24",
      "text_color": "#FFFFFF"
    }
  ],
  "alerts": []
}
```

## 3. Core API (`core/`)

The JSON API of the core. The web app uses the gRPC API (3.6).

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/health` | Same shape as 2.1 with `"service": "core"`; `"loading"` until OSM is loaded, stops are linked and the graph has answered `/v1/feed` (with several graphs: every required graph; optional ones are waited for at most `TM_OPTIONAL_GRAPH_WAIT_S`). |
| GET | `/info` | Map extent, timezone, feeds (with per-graph coverage) and attribution lines for the UI. |
| GET | `/stops` | Transit stops of the loaded graphs inside a bbox, for the map. |
| POST | `/plan` | Plan a journey. |
| POST | `/admin/graphs` | A graph registers itself, or sends a heartbeat (3.5; not used by the web app). |
| GET | `/admin/graphs` | The core's graph registry (3.5). |
| DELETE | `/admin/graphs/{feed_id}` | Remove a registered graph (3.5). |

The same port serves the gRPC API (3.6).

### 3.1 `GET /health`

As 2.1, with `"service": "core"`. With registration on and an empty static
list, `"loading"` lasts until the first registered graph is built in.

### 3.2 `GET /info`

`bbox` is the street network extent (the clip bbox of the OSM extract).
`attributions` must be shown on the map: OSM, then one line per feed.
`timezone` is the first graph's.

There is one `feeds` entry per graph that answered at startup, in configuration
order (`feed_id` = graph id):

- `bbox`: coverage, the bbox of the graph's stops linked to the street
  network (`null` when none is).
- `stop_count`: those stops.
- `modes`: modes of the graph's routes, sorted (`walk` < `bus` < `tram` <
  `rail` < `ferry`).
- `connected_feeds`: graphs reachable by at least one interchange walk
  (adjacency used for graph selection).
- `bicycles: true`, left out when false: at least one trip of the graph takes a bicycle.

`own_vehicles` lists what `own_vehicle` can ask for in `/plan` (3.3) on this core: each
`mode` with its `uses`. Another one is no error, but finds nothing: a car without
parking places (`TM_PARKING_PATH`), a bicycle on board when no graph takes one.

`unavailable_graphs`: ids of static optional graphs that did not answer
before the startup deadline; they are added when they answer (3.5).

With registration (3.5) `feeds` lists the graphs of the planner serving
requests now (static graphs in configuration order, then registered ones in
first-registration order) and can change between two calls. A client that
meets a `feed_id` it does not know in `/plan` or `/stops` refetches `/info`
(attribution must cover every feed it shows).

<!-- example: core.info.response -->
```json
{
  "bbox": [11.862432, 45.024678, 12.404969, 45.681823],
  "timezone": "Europe/Rome",
  "feeds": [
    {
      "feed_id": "actv-aut",
      "name": "ACTV automobilistico (bus + tram)",
      "valid_from": "2026-11-16",
      "valid_to": "2027-01-15",
      "licence": {
        "name": "IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)",
        "url": "https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf",
        "attribution": "Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia"
      },
      "bbox": [11.882432, 45.044678, 12.384969, 45.661823],
      "stop_count": 2230,
      "modes": ["bus", "tram"],
      "connected_feeds": []
    }
  ],
  "attributions": [
    "© OpenStreetMap contributors (ODbL)",
    "Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia"
  ],
  "own_vehicles": [
    { "mode": "bicycle", "uses": ["whole_way", "park"] },
    { "mode": "scooter", "uses": ["whole_way", "park"] },
    { "mode": "car", "uses": ["park"] }
  ],
  "unavailable_graphs": []
}
```

### 3.3 `POST /plan`

**Request.**

| Field | Type | Rule |
| --- | --- | --- |
| `from`, `to` | `{lat, lon}` | Required. Outside coverage: 422 `outside_coverage`. `from` is not used with `on_board`, and can then be left out. |
| `from_place`, `to_place` | `{feed_id, stop_id}` | Optional. The end is the place that this stop belongs to, see below. `from_place` is not used with `on_board`. |
| `on_board` | object | Optional. The plan starts on a vehicle under way instead of at `from`, see below. Not with `arrive_by` or `own_vehicle` (400); `sharing_modes` has no effect. |
| `departure` | string | Optional, default now. RFC 3339 with offset, or a local wall-clock time without offset (`2026-11-30T06:15:00`) interpreted in the timezone of `/info`. Unparseable: 400. Local date without a timetable: 422 `date_out_of_range` (section 1). |
| `arrive_by` | bool | Optional, default false. True: `departure`, then required (else 400), is the latest arrival at `to` instead of the earliest departure from `from`. |
| `max_itineraries` | int | Optional, `3..=5`, default 3, else 400. An upper bound. |
| `search_window_s` | int | Optional, `1800..=43200` (30 min to 12 h), default 10800 (3 h), else 400 `invalid_request`. Itineraries leave in `[departure, departure + search_window_s]` and may arrive after it. With `arrive_by` they arrive in `[departure - search_window_s, departure]`. |
| `max_access_m` | int | Optional, `100..=5000`, default 1000, else 400 `invalid_request`. Longest walk, along the streets, from the origin to the first stop and from the last stop to the destination (each, not the sum). The stops of a `from_place` or `to_place` need none. |
| `sharing_modes` | array | Optional, default `[]`. Shared vehicles the journey may use: `bicycle`, `scooter` (kick scooter), `moped`, `car`, else 400 `invalid_request`. |
| `own_vehicle` | object | Optional. A vehicle of the traveller and what may be done with it, see below. |
| `max_transfers` | int | Optional. Most changes of vehicle, 0 for direct journeys only. The limit of the core (default 10) holds next to it. |
| `avoid_modes` | array | Optional, default `[]`. Public transport not to use: `bus`, `tram`, `rail`, `ferry`, else 400 `invalid_request`. |
| `walk_speed_mps` | number | Optional, `0.5..=2.0`, default 1.3, else 400 `invalid_request`. Every walk takes longer or shorter; the limits of a walk are distances and stay the same. The walks to and from a shared vehicle keep the default, and so do those with an own bicycle in hand. |
| `leg_alternatives` | bool | Optional, default false. True: every transit leg lists its `alternatives`. |
| `walk_steps` | bool | Optional, default false. True: every walk leg lists its `steps`, and so does every way on an own bicycle or kick scooter. |

<!-- example: core.plan.request -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.4365, "lon": 12.317 },
  "departure": "2026-11-30T06:15:00+01:00",
  "max_itineraries": 3,
  "search_window_s": 10800,
  "max_access_m": 1000,
  "max_transfers": 2,
  "avoid_modes": ["ferry"],
  "walk_speed_mps": 1.0,
  "walk_steps": true
}
```

Minimal request (departs now, 3 itineraries, default window and access walk):

<!-- example: core.plan.request_minimal -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.4365, "lon": 12.317 }
}
```

From or to a place (`from_place`, `to_place`): the traveller chose a station or a
stop. Any of its stops names it, best the first one of `StopPlace.stops`, and it has
all those that `GetPlaces` gives for that stop (3.6), of any feed. Each of them is the
end itself: a journey starts or ends there without a walk, however far it is from
the coordinates. These stay required, best those of the place: from them count the
walks to other stops, the direct walk and the shared vehicles. A stop that is not
known (any more), or that is part of no place, is not an error: then only the
coordinates count.

<!-- example: core.plan.request_to_place -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.438816, "lon": 12.319038 },
  "to_place": { "feed_id": "actv-nav", "stop_id": "5031" }
}
```

From on board (`on_board`): the traveller is on the trip `trip_id` of `feed_id`
that runs on `service_date`, and `next_index` is the 0-based position, at least 1,
of its next stop (2.7), or of the stop where it stands and one can still get off.
This holds at the time `departure`, by default now. An unknown `feed_id` or a
`next_index` that the trip does not have is 400, a trip that does not run on that
date 404 `not_found`, and a graph that does not answer 502. No position is asked
for.

<!-- example: core.plan.request_on_board -->
```json
{
  "to": { "lat": 45.4365, "lon": 12.317 },
  "on_board": {
    "feed_id": "actv-aut",
    "trip_id": "AUT_ACTV_798_2534",
    "service_date": "2026-11-30",
    "next_index": 14
  },
  "departure": "2026-11-30T06:24:10+01:00"
}
```

With their own vehicle (`own_vehicle`): the traveller has a bicycle, a kick scooter or a
car, and asks for one or more uses of it.

| Field | Type | Rule |
| --- | --- | --- |
| `mode` | string | Required. `bicycle`, `scooter` (kick scooter) or `car`, else 400. |
| `uses` | array | Required, at least one, else 400. `whole_way`: from door to door without public transport. `park`: it is left at a parking place near a stop, and the journey goes on by public transport. `on_board`: it is taken along on rides that take it (`bicycles` in the answer). A `car` has only `park`, and only a `bicycle` has `on_board`, else 400. |
| `parked_at` | `{lat, lon}` | Optional. Where the vehicle stands, for the way back. Without it the traveller has the vehicle with them at the origin. Not with `on_board` (400). |
| `parking_id` | string | Optional, only with `parked_at` (else 400). The `parking_id` of that place in an earlier answer, for what is known of it. One that the core does not know, or not any more, is no error. |
| `max_ride_s` | int | Optional, `300..=3600`, default 1200 for a bicycle, 900 for a kick scooter and 1800 for a car, with `parked_at` 3600 for each, else 400. Longest way on the vehicle to a stop, from one or between two, without the time to take it and to park it. `max_access_m` stays the limit of what is walked, also from the parking place to the stop. The whole way has a limit of the core (5). |

<!-- example: core.plan.request_own_vehicle -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.408, "lon": 11.8768 },
  "departure": "2026-11-30T07:30:00+01:00",
  "own_vehicle": { "mode": "bicycle", "uses": ["whole_way", "park", "on_board"] }
}
```

In the evening, with the bicycle at the station where it was left:

<!-- example: core.plan.request_way_back -->
```json
{
  "from": { "lat": 45.408, "lon": 11.8768 },
  "to": { "lat": 45.4915, "lon": 12.243 },
  "own_vehicle": {
    "mode": "bicycle",
    "uses": ["park"],
    "parked_at": { "lat": 45.4822, "lon": 12.2311 },
    "parking_id": "way/88291078"
  }
}
```

**Response.** HTTP 200 even when nothing is found (`itineraries: []`), unless that is
because no timetable covers the date (`date_out_of_range`).

- `itineraries`: at most `max_itineraries`, departing at or after the
  requested time, sorted by `arrival` then `transfers`. The core starts from the
  Pareto set over (arrival, transfers) of the journeys from the requested
  departure, each with the latest departure that still makes its arrival, and
  may fill remaining slots with later departures. The rules that follow leave some
  of them out. No transit itinerary
  is dominated by another one (departure no earlier, arrival no later, no more
  transfers), and one with more transfers than another saves at least 2
  minutes for each of them (later departure plus earlier arrival). Next to one
  with no more transfers it asks for at most 2 seconds more effort for every
  second that it saves. The effort is its duration plus its time on foot, so
  walking counts twice, save that between a parked vehicle and a stop; what its
  rides take longer does not count. One with
  fewer transfers than the fastest arrives at most 30 minutes later for each
  it spares. When nothing leaves in the search window and the direct walk is
  longer than 5 km, the itineraries are the next departures, up to 24 hours
  after the requested time. A walk-only
  itinerary (one `walk` leg, `transfers: 0`) is included when the direct walk
  is at most 2 km, or at most 5 km and arrives first; it counts toward the
  limit. The itineraries on shared vehicles below come on top of it.
- Two itineraries that differ only by the feed or the version of their trains are
  one: every ride is on the same trip, or on a train with the same
  `trip_short_name` that by the timetable leaves within 2 minutes, from and to stops
  at most 1 km apart. Two rides in a row on trains with the same number, the second
  from the station where the first one ends, count as one ride in this: nobody
  changes from a train to itself. The one with fewer transfers is listed, then the
  one with more rides in real time, then the one with less to walk, in steps of
  100 m, then the one with more headsigns, then the first by the `feed_id` and
  `trip_id` of its rides.
- With `arrive_by` the same rules hold with time running back from the
  requested arrival: the latest departures come first (sorted by `departure`,
  latest first, then `transfers`), each itinerary has the earliest arrival for
  its departure, and free slots go to earlier arrivals. The direct walk
  arrives at the requested time.
- Itinerary `departure` = first leg's departure, `arrival` = last leg's arrival,
  `duration_s = arrival - departure`, `transfers` = transit legs - 1 (min 0),
  `walk_distance_m` = sum of walk legs' `distance_m`.
- Legs are contiguous: leg `i + 1`'s `from` equals leg `i`'s `to`, and its
  `departure` is at or after leg `i`'s `arrival` (any gap is waiting). A
  transfer at the same stop has no walk leg between the two transit legs.
- An itinerary with a ride has a walk leg from the origin to the first stop and one
  from the last stop to the destination, unless a shared vehicle or `on_board` takes
  its place. At a stop that is the end itself, exactly at the coordinates or in the
  place of the request, it has 0 m, 0 s, and the stop at both of its points.
- No journey walks from the origin to a stop of `to_place` to take a vehicle there,
  or gets off at a stop of `from_place` to walk to the destination. When both are the
  same place, there is no public transport.
- Fields that are left out where they do not apply, or have nothing to say:
  `vehicle_use` of an itinerary; `trip_short_name`, `from_index`, `to_index`,
  `geometry_follows_line`, `rental`, `own_vehicle`, `bicycles`, `alternatives`,
  `tight_change` and `steps` of a leg; `trip_short_name` of an alternative;
  `name_source`, `crossed_street` and `traffic_lights` of a step; `station_id` and
  `parking` of a place. A flag that is missing is false. All others are always there.
- `from` / `to` places: request points are named `"Origin"` / `"Destination"`
  with `stop_id: null`, `feed_id: null` and the request coordinates, or those of the
  stop where the journey starts or ends in a `from_place` or `to_place`; stops
  carry `stop_id`, `feed_id` (the graph the id belongs to), the GTFS name
  and the stop coordinates. Intermediate stops (`StopCall`) belong to their
  leg's `feed_id`.
- Walk legs: `feed_id`, `route`, `trip_id`, `headsign` are `null`,
  `intermediate_stops` is `[]`, `geometry` is the OSM path, `distance_m` its
  length.
- Transit legs: `feed_id` = the graph of the trip; a walk leg between
  two transit legs of different feeds is an interchange.
  `service_date` is the one of the trip, `null` for walk legs: after midnight it
  can be the day before `departure`.
  `route.agency_name` is the operator (from the graph's `Route.agency_name`).
  `mode` is `rail` for GTFS `route_type` 1, 2, 12 and 100 to 199.
  `departure` = trip departure at the boarding stop, `arrival`
  = trip arrival at the alighting stop, `intermediate_stops` = stops strictly
  between them, `geometry` from `/v1/trip-segments`, `distance_m` = geometry
  length.
- Transit legs only, left out of the others: `from_index` and `to_index` are the
  0-based positions of `from` and `to` in the stops of the trip (2.7, 2.9). They
  name one call where a trip stops twice at the same place.
  `geometry_follows_line: true`, left out when false, says that `geometry` is the
  line of the vehicle (`from_shape` in 2.7) and not straight from stop to stop.
  `trip_short_name` is the number of the train (2.10), also in `alternatives`, and
  left out when there is none.
- Real time (2.11): the search uses the best known times, so a delayed trip is
  found at its new time and a canceled one is not. `realtime_state` of a
  transit leg is `scheduled`, `updated` or `added`; when `updated`,
  `scheduled_departure` and `scheduled_arrival` are the timetable. An
  intermediate stop has its own `realtime_state`: `canceled` when the trip passes
  without stopping. Each of the `alternatives` has the same three fields as the
  leg. `alerts` are those of 2.7, with the ids of the leg's `feed_id`.
- With `on_board` every itinerary begins with a transit leg on that trip, without
  a walk before it. Its `from` is the stop before the next one (`from_index` is
  `next_index - 1`), its `departure` the requested time or, when the vehicle still
  stands there, the time when it leaves; `to` is where the traveller gets off, at
  a change or to walk to the destination. A journey that stays on board to the end
  has only this ride. It counts as a ride in `transfers`, needs the time to change
  vehicles after it, and has no `alternatives`. The vehicle has its best known
  times, but reaches no stop before `departure`: when it should have left the next
  one already, it is that much late from there on. The traveller is right
  about the trip: one that is said not to run has the times of its timetable, and
  can be left at every stop, because its restrictions (2.6) are not known then.
  There are no later departures and no direct walk: the answer is the Pareto set
  over arrival and transfers, less what the rules above leave out.
- A train can go on after the end of the trip of `on_board`, as a trip of another
  feed or another version of it. Who gets off later than that has a first leg on
  that trip and no change: nobody leaves the train. Its `from` and `from_index` are
  those of the stop before the next one that both trips have, or of its first stop
  when it starts farther ahead: such a trip is not taken when another one arrives
  as early. Its `departure` is always that of a leg on the trip of `on_board`, and
  it is at least as late as that trip. Both have the same `trip_short_name`, leave a
  station (at most 1 km apart) within 2 minutes of each other, and one of them ends
  where the other calls. Of equally close visits to a station, the one nearest
  in time counts. The parts of a train that splits on the way stay two
  trains, with a change between them.
- With `leg_alternatives` a transit leg has `alternatives`, left out when there
  are none: other departures of any line of its feed between its two stops, or
  others of the same places (3.6), by `departure`. A vehicle that comes by the stop of
  the leg is there from that stop, else from the nearest one, and to the stop that
  brings the traveller on first. Those with
  `keeps_connections: true` fit between the legs around it, changes included;
  before the first leg the limit is the requested time, after the last one it is
  the requested arrival with `arrive_by`. At most 3 of them are listed, the
  nearest to the leg's own departure; for the last transit leg, only those that no
  other one beats at both ends. The best departure after the leg's own is always
  there, with `keeps_connections: false` when it is too late for the rest of the
  itinerary: it tells what a missed connection costs. `walk_before_s` are the
  seconds to its stop from where the ride before ends, or from the origin, and
  `walk_after_s` those from its arrival to the stop of the next ride, or to the
  destination: with another stop not those of the leg. The traveller catches it when
  it leaves at least `walk_before_s` after the arrival of the ride before; for the
  first ride, after they leave the origin. A departure is there once, and never when
  it is the one of the leg: two trips are one departure when they are of the same
  line (`route_id`) and at the same two stops at the same times, or when they are
  versions of one train, with the same `trip_short_name` and less than 2 minutes
  between them. All of
  them are trips that the search has looked at, at their best known times and
  without canceled ones, so a leg near the end of these can have no later
  departure, or only one that is slower than the next that runs.
- `tight_change: true`, left out when false, marks a transit leg after a change
  that is a risk: after the walk there is less time than a fifteenth of the time
  on vehicles (at least 2 minutes, at most 5), and as far as the search knows the
  next departure arrives more than 30 minutes later.
- With `walk_steps` a walk leg has `steps`, what to do along the way as data: the
  client writes the sentences. The first is `depart`, the last `arrive`, and
  their `distance_m` add up to that of the leg. `start_index` is the point of the
  leg's `geometry` where a step starts. Between the two there is a step where the
  traveller could go wrong:
  - `turn`: a turn with another way to take, a fork, or the corner of a street. A
    bend without a choice is none. Neither is a move of less than 10 m to one
    side, unless another way goes on straighter;
  - `continue`: nothing to do, a street with a name starts here and lasts for at
    least 40 m. It can have a `direction`: a client shows it, without an alert;
  - `cross`: over `crossed_street`, with `traffic_lights` or without. Left out
    when the walk goes straight on along the same street and only passes a side
    street, and when it only goes from the middle of a street to its side;
  - `roundabout`: over it into the street of the step;
  - `stairs`, `elevator`, `bridge` and `underpass`. The last two include the
    stairs at their ends, and a bridge is one for pedestrians. When a street with
    a name follows, its `continue` or `turn` is where they end.

  `direction` is the change of direction where the step starts: `straight`,
  `slight_left`, `left`, `sharp_left` and the same to the right. For `arrive` it is
  the side of the place. For `depart` it is `null`: a client takes the first
  heading from the line. `way` is the kind of way that the step takes: `street`,
  `pedestrian_street`, `square`, `footway` (sidewalks and crossings included),
  `cycleway`, `path` or `steps`. It is `null` for `arrive`, which leaves the
  streets, and for a `depart` that only leads to where the next step starts.
  `name` is what the way is called, `null` when that is not known. `name_source`
  tells where the name comes from: `way`, the way itself has it, or
  `street_alongside`, the way has none and it is that of the street next to it,
  as for most sidewalks. `maneuver` and `way` can get new values: a client that
  does not know one shows the `name` and goes on along the line.
- Shared vehicles: a ride has the `mode` of the vehicle, the fields of a walk leg
  and `rental`, which walk and transit legs do not have. `rental` tells what to
  take: `system_id`, `system_name`, `mode`, `vehicle_id` (`null` when it is taken
  at a station), `type_name`, `motorized`, `range_m`, the links `android_url`,
  `ios_url` and `web_url`, and `price` as the operator describes it; what the
  operator does not say is `null`. The leg begins when the traveller is at the
  vehicle and ends when it is given back, so its duration includes the time to
  take it and to return it. Its `from` and `to` have the name of the station and
  its `station_id`. In the street the `name` is empty, also in the walk to the
  vehicle or from it.
- With `sharing_modes` the answer has, for each mode, the fastest trip from door
  to door on a shared vehicle: a walk, a ride and a walk, without the walks of no
  length. It leaves at the requested time, or arrives then with `arrive_by`. A
  mode has none when the trip does not save at least 5 minutes next to the walk,
  is longer than people ride such a vehicle, or is mostly on foot (limits in 5).
- The answer also has the journeys by public transport that take such a trip to
  the first stop, from the last one, or both, instead of the walk;
  `max_access_m` does not limit it, and the ride may be short. They are the
  options from the requested time only, with the fastest vehicle among the
  modes. One is there when it saves at least 5 minutes, by later departure plus
  earlier arrival, next to every itinerary that walks instead (2 more for each
  transfer it has more), and is 5 minutes shorter than the direct walk. Next to
  the trip from door to door with the same mode, what it spares in travel time
  and in time on the vehicle is at least 10 minutes together.
- A vehicle is given back where its operator takes it: at a station with a free
  dock, or anywhere outside the zones where a ride cannot end. No ride passes a
  zone closed to it, or is longer than the range of the vehicle allows.
- Vehicles in the street, and the vehicles and free docks of the stations, are
  those of now. They count for a trip from door to door, or a way to or from a
  stop, that starts within 30 minutes; one that starts later goes from station to
  station, whatever these have now. A journey starts as late as its first
  departure allows, so with an hour to wait it takes a vehicle later.
- Own vehicle: the itineraries that use it have a `vehicle_use`, left out of the others.
  They come on top of `max_itineraries`, in the same order as all: one for `whole_way`,
  and at most `max_itineraries` each for `park` and `on_board`, found and filled up with
  later departures (earlier arrivals with `arrive_by`) by the rules above. The others are
  those of a request without `own_vehicle`. No itinerary uses an own and a shared
  vehicle, or the own one in two of the uses.
- A way on it is a leg with the `mode` of the vehicle, the fields of a walk leg and
  `own_vehicle`, which no other leg has; `rental` is left out. `take_s` and `leave_s` are
  the seconds in the leg before the vehicle moves and after it has stopped: to unlock it
  or to get into it, to park and to lock it, for a bicycle that goes on board to get off
  a platform and to one. `pushed` lists the stretches where a bicycle or a kick scooter
  is pushed, each as the indices of its first and last point in `geometry`. These legs do
  not count in `walk_distance_m`. All times are without traffic and without hills, as
  those of a shared vehicle.
- Where riding is not allowed a bicycle or a kick scooter, own or shared, is pushed, also with
  `bicycle=no`; on stairs only with `bicycle=dismount`. It is not even pushed where the map
  has `bicycle:pushing=no` and in the areas of `TM_NO_BICYCLES_FILE` (1.2). No journey starts
  or ends in such an area with an own one, but it can be on a ferry that calls there.
- `whole_way`: a leg from the origin to the destination, at the requested time. It is
  there when it is not longer than the limit (5) and saves at least 2 minutes next to the
  walk. With `parked_at` there is a walk of at most `max_access_m` to the vehicle first,
  and it is there also when it saves nothing.
- `park`: a leg on the vehicle from the origin to a parking place, a walk to a stop near
  it, and public transport. With `parked_at` the other way round: public transport to a
  stop at most `max_access_m` on foot from the vehicle, that walk, and a leg on it to the
  destination. These are not compared with the itineraries without the vehicle: who comes
  back for it does not leave it there to be home earlier. Who only fetches it asks with
  `from` and `to` at the same place. From an origin at most
  `max_access_m` on foot from the vehicle one more itinerary, for a car too, has no public
  transport: that walk, at the requested time, and the leg on it. It is left out when it is
  there as `whole_way`, and so is every one by public transport that takes as long or
  longer. Without `parked_at` one is there
  when it saves at least 5 minutes, by later departure plus earlier arrival, next to every
  itinerary of the answer without a vehicle, own or shared (2 more for each transfer it
  has more), and is 5 minutes shorter than the direct walk. A bicycle or a kick scooter
  must also spare at least 10 minutes, of travel time and time on the vehicle together,
  next to the whole way on it, whether that was asked for or not. When no journey that was
  found is worth it, there is a second search with ways of at most half of `max_ride_s`: a
  shorter way can be worth it where a longer one that arrives earlier is not. A car is left no nearer
  to the destination than a third of the distance between the two ends, and no farther
  from the origin than the destination, as the crow flies: without traffic it is so much
  faster than the rest that journeys into a town would drive to its middle, or past it,
  and take the metro for one stop.
- Parking places: where the vehicle is left the place has `parking`, with its `name` when
  it has one. `kind` is `bicycle_parking`; `park_and_ride`; `car_park`, a public car park
  beside a railway station that nobody marked as a park and ride; or `none_known`. A
  bicycle can be left at a `bicycle_parking` near any stop, and at a stop of trains, metros
  or ferries also where none is mapped near it: that is `none_known`, where the place is
  the stop, with its name and its ids, and the traveller has to find something to lock it
  to. A car can be left at a `park_and_ride` near any stop and at a `car_park`. Places that
  are private or for customers, except a `park_and_ride`, whose customers are the
  passengers, those along a street, and those that allow no more than some hours are not
  used. `covered`, `supervised`, `fee`, `capacity`
  (all places, not the free ones) and `opening_hours` (in the syntax of OpenStreetMap)
  are `null` when they are not known, which is not a no. `parking_id` is opaque, and
  `null` for `none_known`. With `parked_at` the place has `parking` when the core knows
  the `parking_id`; else its `name` is empty.
- `on_board`: every ride takes the bicycle, and so do its `alternatives`. The ways at both
  ends and between two rides are on it where that is faster, else it is walked with the
  bicycle in hand, in a walk leg that counts as walked. Between two rides it is ridden for
  at most 15 minutes, or `max_ride_s` when that is less. These itineraries are not compared
  with those without the bicycle, whose traveller arrives without it. One is there when it
  spares at least 10 minutes, as for `park`, next to the whole way on the bicycle.
- The next departures after the search window are listed for `park` and `on_board` only when
  no other itinerary is an answer, as for those without the vehicle.
- `bicycles: true` on a transit leg, whatever the request asks for: the timetable says
  that this ride takes a bicycle that is not folded. Left out when it says no, or nothing,
  as most do.
- `own_vehicle` with other fields: `max_transfers`, `avoid_modes`, `search_window_s` and
  `arrive_by` hold as for the other itineraries. The ways on the vehicle count from the
  coordinates, also from a `from_place` or to a `to_place`; the stops of these places need
  none. In the `alternatives` of a leg `walk_before_s` and `walk_after_s` are the seconds
  that the traveller needs with the vehicle, parking included.
- `timing.total_ms`: wall time of the whole request; `graph_ms`: summed wall
  time of graph calls made for this request; `graph_calls`: their count (cache
  hits are not counted).
- `timing` fields: `graph_wall_ms`, the wall time spent waiting on graphs
  (below `graph_ms` when calls to several graphs overlapped); `rounds`, RAPTOR
  rounds scanned; `graphs`, one entry per graph selected for the plan (graphs
  not listed were not called) with `role` (`endpoint`: has a stop within
  walking distance of the origin or destination, in its place, or in reach of a vehicle;
  `bridge`: in the corridor and
  connected to an endpoint graph), `status` (`used`, `no_service`,
  `out_of_range`, `failed`), and its `calls` and summed `ms`.
- `warnings`: non-fatal problems, `[]` normally. `code`
  `graph_unavailable` (a graph failed or timed out: the plan was made without
  it, or its legs got straight-line geometry if only `trip-segments` failed)
  or `graph_out_of_range` (the date is outside that graph's validity), with
  `graph_id` and a message.

<!-- example: core.plan.response -->
```json
{
  "itineraries": [
    {
      "departure": "2026-11-30T06:19:10+01:00",
      "arrival": "2026-11-30T06:46:00+01:00",
      "duration_s": 1610,
      "transfers": 0,
      "walk_distance_m": 494,
      "legs": [
        {
          "mode": "walk",
          "feed_id": null,
          "from": { "name": "Origin", "lat": 45.4915, "lon": 12.243, "stop_id": null, "feed_id": null },
          "to": { "name": "MESTRE CENTRO A1", "lat": 45.49316, "lon": 12.245396, "stop_id": "6027", "feed_id": "actv-aut" },
          "departure": "2026-11-30T06:19:10+01:00",
          "arrival": "2026-11-30T06:22:30+01:00",
          "duration_s": 200,
          "distance_m": 260,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": {
            "type": "LineString",
            "coordinates": [[12.243, 45.4915], [12.2441, 45.4921], [12.2453, 45.4932], [12.245396, 45.49316]]
          },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": [],
          "steps": [
            { "maneuver": "depart", "direction": null, "start_index": 0, "distance_m": 109, "way": "street", "name": "Via Mestrina", "name_source": "way" },
            { "maneuver": "cross", "direction": "slight_left", "start_index": 1, "distance_m": 142, "way": "footway", "name": "Corso del Popolo", "name_source": "street_alongside", "crossed_street": "Via Pio X", "traffic_lights": true },
            { "maneuver": "arrive", "direction": "right", "start_index": 2, "distance_m": 9, "way": null, "name": null }
          ]
        },
        {
          "mode": "tram",
          "feed_id": "actv-aut",
          "from": { "name": "MESTRE CENTRO A1", "lat": 45.49316, "lon": 12.245396, "stop_id": "6027", "feed_id": "actv-aut" },
          "to": { "name": "VENEZIA CORSIA C", "lat": 45.437992, "lon": 12.31911, "stop_id": "6084", "feed_id": "actv-aut" },
          "departure": "2026-11-30T06:23:00+01:00",
          "arrival": "2026-11-30T06:43:00+01:00",
          "duration_s": 1200,
          "distance_m": 8350,
          "route": {
            "route_id": "T1_UM",
            "agency_name": "ACTVs.p.a",
            "short_name": "T1",
            "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
            "color": "#E31E24",
            "text_color": "#FFFFFF"
          },
          "trip_id": "AUT_ACTV_798_2534",
          "service_date": "2026-11-30",
          "headsign": "VENEZIA CORSIA C",
          "from_index": 13,
          "to_index": 22,
          "intermediate_stops": [
            { "stop_id": "6055", "name": "San Marco Manuzio", "lat": 45.492332, "lon": 12.24823, "arrival": "2026-11-30T06:25:00+01:00", "departure": "2026-11-30T06:25:00+01:00", "realtime_state": "updated" },
            { "stop_id": "6057", "name": "San Marco Cattaneo", "lat": 45.490131, "lon": 12.251319, "arrival": "2026-11-30T06:26:00+01:00", "departure": "2026-11-30T06:26:00+01:00", "realtime_state": "canceled" },
            { "stop_id": "6059", "name": "San Marco Musatti", "lat": 45.487682, "lon": 12.254318, "arrival": "2026-11-30T06:27:00+01:00", "departure": "2026-11-30T06:27:00+01:00", "realtime_state": "updated" },
            { "stop_id": "6061", "name": "San Marco Sansovino", "lat": 45.485058, "lon": 12.257099, "arrival": "2026-11-30T06:29:00+01:00", "departure": "2026-11-30T06:29:00+01:00", "realtime_state": "updated" },
            { "stop_id": "6063", "name": "San Marco Molmenti", "lat": 45.482845, "lon": 12.259573, "arrival": "2026-11-30T06:30:00+01:00", "departure": "2026-11-30T06:30:00+01:00", "realtime_state": "updated" },
            { "stop_id": "6065", "name": "San Marco Boerio", "lat": 45.48098, "lon": 12.261805, "arrival": "2026-11-30T06:31:00+01:00", "departure": "2026-11-30T06:31:00+01:00", "realtime_state": "updated" },
            { "stop_id": "6067", "name": "San Marco Forte Marghera", "lat": 45.478283, "lon": 12.265535, "arrival": "2026-11-30T06:32:00+01:00", "departure": "2026-11-30T06:32:00+01:00", "realtime_state": "updated" },
            { "stop_id": "6071", "name": "Orlanda San Giuliano", "lat": 45.473347, "lon": 12.268441, "arrival": "2026-11-30T06:34:00+01:00", "departure": "2026-11-30T06:34:00+01:00", "realtime_state": "updated" }
          ],
          "geometry": {
            "type": "LineString",
            "coordinates": [[12.245396, 45.49316], [12.24823, 45.492332], [12.257099, 45.485058], [12.265535, 45.478283], [12.268441, 45.473347], [12.31911, 45.437992]]
          },
          "geometry_follows_line": true,
          "realtime_state": "updated",
          "scheduled_departure": "2026-11-30T06:23:00+01:00",
          "scheduled_arrival": "2026-11-30T06:41:00+01:00",
          "alerts": [
            {
              "alert_id": "alert-17",
              "header": "Fermata San Marco Centro sospesa",
              "description": "I tram non fermano fino alla fine dei lavori.",
              "url": null,
              "effect": "modified_service",
              "starts_at": 1795993200,
              "ends_at": null,
              "targets": [
                { "agency_name": null, "route_id": "T1_UM", "trip_id": null, "stop_id": null }
              ]
            }
          ],
          "alternatives": [
            {
              "mode": "tram",
              "feed_id": "actv-aut",
              "from": { "name": "MESTRE CENTRO A1", "lat": 45.49316, "lon": 12.245396, "stop_id": "6027", "feed_id": "actv-aut" },
              "to": { "name": "VENEZIA CORSIA C", "lat": 45.437992, "lon": 12.31911, "stop_id": "6084", "feed_id": "actv-aut" },
              "departure": "2026-11-30T06:33:00+01:00",
              "arrival": "2026-11-30T06:53:00+01:00",
              "route": {
                "route_id": "T1_UM",
                "agency_name": "ACTVs.p.a",
                "short_name": "T1",
                "long_name": "Monte Celo Favaro - VENEZIA CORSIA C",
                "color": "#E31E24",
                "text_color": "#FFFFFF"
              },
              "trip_id": "AUT_ACTV_798_2604",
              "service_date": "2026-11-30",
              "headsign": "VENEZIA CORSIA C",
              "realtime_state": "updated",
              "scheduled_departure": "2026-11-30T06:33:00+01:00",
              "scheduled_arrival": "2026-11-30T06:53:00+01:00",
              "from_index": 13,
              "to_index": 22,
              "walk_before_s": 200,
              "walk_after_s": 180,
              "keeps_connections": true
            }
          ]
        },
        {
          "mode": "walk",
          "feed_id": null,
          "from": { "name": "VENEZIA CORSIA C", "lat": 45.437992, "lon": 12.31911, "stop_id": "6084", "feed_id": "actv-aut" },
          "to": { "name": "Destination", "lat": 45.4365, "lon": 12.317, "stop_id": null, "feed_id": null },
          "departure": "2026-11-30T06:43:00+01:00",
          "arrival": "2026-11-30T06:46:00+01:00",
          "duration_s": 180,
          "distance_m": 234,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": {
            "type": "LineString",
            "coordinates": [[12.31911, 45.437992], [12.3182, 45.4372], [12.317, 45.4365]]
          },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": []
        }
      ]
    }
  ],
  "timing": {
    "total_ms": 84,
    "graph_ms": 31,
    "graph_calls": 6,
    "graph_wall_ms": 31,
    "rounds": 4,
    "graphs": [
      { "graph_id": "actv-aut", "role": "endpoint", "status": "used", "calls": 6, "ms": 31 }
    ]
  },
  "warnings": []
}
```

With `own_vehicle`, cut down to two itineraries and without `intermediate_stops`: the
bicycle left at the station, and taken along.

<!-- example: core.plan.response_own_vehicle -->
```json
{
  "itineraries": [
    {
      "departure": "2026-11-30T07:42:50+01:00",
      "arrival": "2026-11-30T08:15:15+01:00",
      "duration_s": 1945,
      "transfers": 0,
      "walk_distance_m": 0,
      "vehicle_use": "on_board",
      "legs": [
        {
          "mode": "bicycle",
          "feed_id": null,
          "from": { "name": "Origin", "lat": 45.4915, "lon": 12.243, "stop_id": null, "feed_id": null },
          "to": {
            "name": "Venezia Mestre",
            "lat": 45.48214,
            "lon": 12.23183,
            "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002589",
            "feed_id": "trenitalia-veneto"
          },
          "departure": "2026-11-30T07:42:50+01:00",
          "arrival": "2026-11-30T07:51:00+01:00",
          "duration_s": 490,
          "distance_m": 1700,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": {
            "type": "LineString",
            "coordinates": [[12.243, 45.4915], [12.2396, 45.4877], [12.2325, 45.4831], [12.2314, 45.482], [12.23183, 45.48214]]
          },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": [],
          "own_vehicle": { "take_s": 0, "leave_s": 60, "pushed": [[2, 4]] }
        },
        {
          "mode": "rail",
          "feed_id": "trenitalia-veneto",
          "from": {
            "name": "Venezia Mestre",
            "lat": 45.48214,
            "lon": 12.23183,
            "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002589",
            "feed_id": "trenitalia-veneto"
          },
          "to": { "name": "Padova", "lat": 45.41773, "lon": 11.88057, "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002581", "feed_id": "trenitalia-veneto" },
          "departure": "2026-11-30T07:52:00+01:00",
          "arrival": "2026-11-30T08:09:00+01:00",
          "duration_s": 1020,
          "distance_m": 26900,
          "route": {
            "route_id": "IT::Line:railTRENITALIA:0083_50083",
            "agency_name": "TRENITALIA",
            "short_name": "IC",
            "long_name": "Intercity",
            "color": null,
            "text_color": null
          },
          "trip_id": "IC-584",
          "service_date": "2026-11-30",
          "headsign": "Roma Termini",
          "intermediate_stops": [],
          "geometry": { "type": "LineString", "coordinates": [[12.23183, 45.48214], [12.0436, 45.4322], [11.88057, 45.41773]] },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": [],
          "trip_short_name": "584",
          "from_index": 1,
          "to_index": 2,
          "geometry_follows_line": true,
          "bicycles": true
        },
        {
          "mode": "bicycle",
          "feed_id": null,
          "from": { "name": "Padova", "lat": 45.41773, "lon": 11.88057, "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002581", "feed_id": "trenitalia-veneto" },
          "to": { "name": "Destination", "lat": 45.408, "lon": 11.8768, "stop_id": null, "feed_id": null },
          "departure": "2026-11-30T08:09:00+01:00",
          "arrival": "2026-11-30T08:15:15+01:00",
          "duration_s": 375,
          "distance_m": 1310,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": { "type": "LineString", "coordinates": [[11.88057, 45.41773], [11.8792, 45.4131], [11.8768, 45.408]] },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": [],
          "own_vehicle": { "take_s": 60, "leave_s": 0, "pushed": [] }
        }
      ]
    },
    {
      "departure": "2026-11-30T07:41:50+01:00",
      "arrival": "2026-11-30T08:24:30+01:00",
      "duration_s": 2560,
      "transfers": 0,
      "walk_distance_m": 1292,
      "vehicle_use": "park",
      "legs": [
        {
          "mode": "bicycle",
          "feed_id": null,
          "from": { "name": "Origin", "lat": 45.4915, "lon": 12.243, "stop_id": null, "feed_id": null },
          "to": {
            "name": "Bici Park Mestre",
            "lat": 45.4822,
            "lon": 12.2311,
            "stop_id": null,
            "feed_id": null,
            "parking": {
              "parking_id": "way/88291078",
              "kind": "bicycle_parking",
              "covered": true,
              "supervised": null,
              "fee": true,
              "capacity": 807,
              "opening_hours": "Mo-Sa 06:00-23:00"
            }
          },
          "departure": "2026-11-30T07:41:50+01:00",
          "arrival": "2026-11-30T07:49:50+01:00",
          "duration_s": 480,
          "distance_m": 1650,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": {
            "type": "LineString",
            "coordinates": [[12.243, 45.4915], [12.2396, 45.4877], [12.2325, 45.4831], [12.2311, 45.4822]]
          },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": [],
          "own_vehicle": { "take_s": 0, "leave_s": 60, "pushed": [] }
        },
        {
          "mode": "walk",
          "feed_id": null,
          "from": {
            "name": "Bici Park Mestre",
            "lat": 45.4822,
            "lon": 12.2311,
            "stop_id": null,
            "feed_id": null,
            "parking": {
              "parking_id": "way/88291078",
              "kind": "bicycle_parking",
              "covered": true,
              "supervised": null,
              "fee": true,
              "capacity": 807,
              "opening_hours": "Mo-Sa 06:00-23:00"
            }
          },
          "to": {
            "name": "Venezia Mestre",
            "lat": 45.48214,
            "lon": 12.23183,
            "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002589",
            "feed_id": "trenitalia-veneto"
          },
          "departure": "2026-11-30T07:49:50+01:00",
          "arrival": "2026-11-30T07:51:00+01:00",
          "duration_s": 70,
          "distance_m": 88,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": { "type": "LineString", "coordinates": [[12.2311, 45.4822], [12.2314, 45.482], [12.23183, 45.48214]] },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": []
        },
        {
          "mode": "rail",
          "feed_id": "trenitalia-veneto",
          "from": {
            "name": "Venezia Mestre",
            "lat": 45.48214,
            "lon": 12.23183,
            "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002589",
            "feed_id": "trenitalia-veneto"
          },
          "to": { "name": "Padova", "lat": 45.41773, "lon": 11.88057, "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002581", "feed_id": "trenitalia-veneto" },
          "departure": "2026-11-30T07:52:00+01:00",
          "arrival": "2026-11-30T08:09:00+01:00",
          "duration_s": 1020,
          "distance_m": 26900,
          "route": {
            "route_id": "IT::Line:railTRENITALIA:0083_50083",
            "agency_name": "TRENITALIA",
            "short_name": "IC",
            "long_name": "Intercity",
            "color": null,
            "text_color": null
          },
          "trip_id": "IC-584",
          "service_date": "2026-11-30",
          "headsign": "Roma Termini",
          "intermediate_stops": [],
          "geometry": { "type": "LineString", "coordinates": [[12.23183, 45.48214], [12.0436, 45.4322], [11.88057, 45.41773]] },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": [],
          "trip_short_name": "584",
          "from_index": 1,
          "to_index": 2,
          "geometry_follows_line": true,
          "bicycles": true
        },
        {
          "mode": "walk",
          "feed_id": null,
          "from": { "name": "Padova", "lat": 45.41773, "lon": 11.88057, "stop_id": "IT::ScheduledStopPoint:otherTRENITALIA:830002581", "feed_id": "trenitalia-veneto" },
          "to": { "name": "Destination", "lat": 45.408, "lon": 11.8768, "stop_id": null, "feed_id": null },
          "departure": "2026-11-30T08:09:00+01:00",
          "arrival": "2026-11-30T08:24:30+01:00",
          "duration_s": 930,
          "distance_m": 1204,
          "route": null,
          "trip_id": null,
          "service_date": null,
          "headsign": null,
          "intermediate_stops": [],
          "geometry": { "type": "LineString", "coordinates": [[11.88057, 45.41773], [11.8792, 45.4131], [11.8768, 45.408]] },
          "realtime_state": "scheduled",
          "scheduled_departure": null,
          "scheduled_arrival": null,
          "alerts": []
        }
      ]
    }
  ],
  "timing": {
    "total_ms": 61,
    "graph_ms": 34,
    "graph_calls": 14,
    "graph_wall_ms": 21,
    "rounds": 7,
    "graphs": [{"graph_id": "trenitalia-veneto", "role": "endpoint", "status": "used", "calls": 8, "ms": 20}]
  },
  "warnings": []
}
```

Error example (origin in the Adriatic):

<!-- example: core.plan.error -->
```json
{
  "error": {
    "code": "outside_coverage",
    "message": "origin is more than 500 m from the street network"
  }
}
```

### 3.4 `GET /stops`

Transit stops of the loaded graphs inside a bbox, for the map. Served from the
stops the core already holds in memory (no graph call).

Query:

- `bbox=min_lon,min_lat,max_lon,max_lat` (required; the core never dumps every
  stop of the region). The bounds are inclusive, as in 2.3.
- `graph_id` (optional): only the stops of that graph (`feeds[].feed_id` of
  `/info`).

Every loaded stop inside the bbox is returned, including stops that are not
linked to the street network. `feed_id` is the graph the stop belongs to.
Sorted by `feed_id`, then `stop_id`.

Errors: missing, malformed or inverted `bbox`, or an unknown `graph_id`: 400
`invalid_request`; while the core is loading: 503 `not_ready`.

`GET /stops?bbox=12.24,45.49,12.25,45.50`

<!-- example: core.stops.response -->
```json
{
  "stops": [
    {
      "stop_id": "6027",
      "name": "MESTRE CENTRO A1",
      "lat": 45.49316,
      "lon": 12.245396,
      "feed_id": "actv-aut"
    },
    {
      "stop_id": "6055",
      "name": "San Marco Manuzio",
      "lat": 45.492332,
      "lon": 12.24823,
      "feed_id": "actv-aut"
    }
  ]
}
```

### 3.5 Graph registration (`/admin/graphs`)

How it works inside: [Networks at run time](internals/hot-reload.md).
A graph started with `TM_REGISTER_URL` announces itself to the core; the core
pulls the graph's `/v1/feed`, `/v1/stops` and `/v1/routes`, rebuilds its
planner (stop linking, transfers, adjacency; the street network is shared)
next to the serving one and swaps it in atomically. A request runs entirely
on the planner it started with. The registry is in memory only: graphs repeat
the registration as a heartbeat, so a restarted core relearns them. For the
static graphs the core does the same by itself, with or without a token: every
10 s it reads their `/v1/feed`, so one restarted on another timetable is reloaded.

**Enabling and auth.** The three endpoints exist only when the core has
`TM_REGISTER_TOKEN`; without it they answer 404 `not_found` like any unknown
path. Every request must send `Authorization: Bearer <token>`, else 401
`unauthorized`. They answer while the core is loading (no 503): changes wait
for the street network and go into the first planner build.

**`POST /admin/graphs`.** Body (unknown fields ignored):

<!-- example: core.admin.register.request -->
```json
{
  "feed_id": "mom-treviso",
  "url": "http://127.0.0.1:8082",
  "feed_version": "a1b2c3d4e5f6"
}
```

Checks, in order:

1. Body shape; `feed_id` a slug (as graph ids in `TM_GRAPHS`); `url` an
   `http://` or `https://` base URL (a trailing `/` is dropped): else 400
   `invalid_request`.
2. The core calls `GET {url}/v1/feed` (graph timeout, 5 s). No answer or
   non-2xx: 502 `graph_unavailable`. `feed_id` or `feed_version` different
   from the body: 400 `invalid_request`.
3. By `feed_id` (the registry key):
   - unknown: new `registered` entry, `pending`, answer 202;
   - known, same `url` and `feed_version`, entry `active` or `pending`:
     heartbeat, `last_seen` updated, answer 200 with the entry's status;
   - known, same `url`, entry `failed` or `unavailable`: retried,
     `pending`, 202 (so a static optional graph that missed the startup
     deadline comes back by registering itself);
   - known, same `url`, new `feed_version` (the graph reloaded its GTFS):
     `pending`, 202;
   - known, other `url`: if `GET {old url}/v1/feed` still answers with the
     same `feed_id`, 409 `conflict`; otherwise the graph moved: the URL is
     replaced, `pending`, 202. This applies to static graphs too, whose
     entry keeps `source: "static"`.

The planner rebuild runs in the background after the answer. Several changes
within 500 ms are applied in one rebuild.

<!-- example: core.admin.register.response -->
```json
{
  "feed_id": "mom-treviso",
  "status": "pending",
  "graphs_version": 3
}
```

`status`: `pending` (a rebuild including the graph is queued or running:
202 when this request queued it, 200 on a heartbeat that arrives while it is
still pending) or `active` (200, the graph is in the serving planner with
this URL and version). `graphs_version` is the version of the serving planner: 0
before the first build, +1 at each swap. To wait for a graph, poll
`GET /admin/graphs` until its entry is `active`.

**`GET /admin/graphs`.** Every graph the core knows, in planner order
(static in configuration order, then registered in first-registration order):

<!-- example: core.admin.graphs.response -->
```json
{
  "graphs_version": 4,
  "graphs": [
    {
      "feed_id": "actv-aut",
      "url": "http://127.0.0.1:8081",
      "source": "static",
      "state": "active",
      "feed_version": "f38f3460291c",
      "registered_at": null,
      "last_seen": "2026-11-28T10:00:02Z",
      "error": null
    },
    {
      "feed_id": "mom-treviso",
      "url": "http://127.0.0.1:8082",
      "source": "registered",
      "state": "active",
      "feed_version": "a1b2c3d4e5f6",
      "registered_at": "2026-11-28T10:00:05Z",
      "last_seen": "2026-11-28T10:00:35Z",
      "error": null
    }
  ]
}
```

- `source`: `static` (configuration) or `registered`.
- `state`: `pending`, `active`, `failed` (the last snapshot fetch or build of
  this entry failed; `error` says why; the serving planner is unchanged and
  the next registration retries), `unavailable` (static optional graph that
  missed the startup deadline).
- `feed_version`: of the snapshot in use or being fetched, `null` before any
  answer. `registered_at`: first registration, `null` for static graphs.
  `last_seen`: last successful registration, heartbeat or snapshot fetch
  (RFC 3339, UTC).
- `error`: failure reason, or a warning on an `active` entry, such as
  `"no stop linked to the street network"` (the street network is fixed for
  the life of the core: a feed outside it is accepted but cannot be used).

**`DELETE /admin/graphs/{feed_id}`.** Removes a registered graph: 202 with a
`core.admin.register.response` body (`status` `pending`), then a rebuild
without it. Unknown `feed_id`: 404 `not_found`. Static graph: 409 `conflict`.
Removing the last graph leaves the core without a planner: `/health` is
`"loading"` and the other core endpoints answer 503 `not_ready` until a graph
registers (`graphs_version` still increases).
Sent by a graph on clean shutdown; a graph that dies without it stays in the
registry and is left out per plan with a `graph_unavailable` warning (3.3).

<!-- example: core.admin.error -->
```json
{
  "error": {
    "code": "conflict",
    "message": "graph mom-treviso is already served by http://127.0.0.1:8082"
  }
}
```

**Graph side** (`tm-graph`, all optional; without `TM_REGISTER_URL` the graph
does not register):

| Flag | Env | Default | Meaning |
| --- | --- | --- | --- |
| `--register-url URL[,URL..]` | `TM_REGISTER_URL` | unset | Core base URL(s) to register with. |
| `--advertise-url URL` | `TM_ADVERTISE_URL` | from the bind address | URL sent as `url`. Default `http://HOST:PORT` of the bind address, with `0.0.0.0` / `[::]` replaced by `127.0.0.1`. |
| `--register-interval-s N` | `TM_REGISTER_INTERVAL_S` | `30` | Heartbeat period (1..=3600). |
| | `TM_REGISTER_TOKEN` | unset | Bearer token (env only). |

The graph registers only once its feed is loaded, retries network errors and
5xx with backoff (1, 2, 4 s ... capped at the heartbeat period), logs 4xx as
errors and retries them at the heartbeat period (it never exits because of
registration), repeats the `POST` every period, and on SIGINT or SIGTERM
sends `DELETE /admin/graphs/{feed_id}` to each core that accepted the graph
unless it has since replied with a 4xx (best effort, 2 s). A timeout or 5xx
does not cancel an earlier acceptance.

### 3.6 gRPC API

The core serves the package `transitmesh.v1` on the port of its HTTP API. The
messages and their rules are in [`proto/transitmesh/v1/`](../proto/transitmesh/v1/),
which is normative for this API:

- [`planner.proto`](../proto/transitmesh/v1/planner.proto): `PlannerService`.
  `Plan` and `GetInfo` have the validation and the semantics of `POST /plan`
  (3.3) and `GET /info` (3.2). `RefreshItinerary` is described below.
- [`mobility.proto`](../proto/transitmesh/v1/mobility.proto): `MobilityService`,
  the timetable data of the feeds. The core answers the lists of stops and
  routes from memory; trips and the timetable of a stop are one or more calls to
  the graphs (2.8 to 2.10). `ListDepartures` is one call to each graph that has
  one of the stops (2.14), all in parallel. `SearchStops`, `ListPlacesInBbox` and `GetPlaces`
  find stations and stops by name, by area and by one of their stops, also from
  memory.
- [`sharing.proto`](../proto/transitmesh/v1/sharing.proto): `SharingService`,
  the shared vehicles of the systems in `TM_SHARING_FILE` (1.2). The core answers
  from memory, also while its planner is loading.
- [`realtime.proto`](../proto/transitmesh/v1/realtime.proto): `RealtimeService`,
  alerts and vehicle positions. The core asks the graphs (2.12, 2.13) when a
  client asks. It reuses an answer for up to 10 seconds while the graph URL,
  feed ID and timetable version stay the same.
- [`common.proto`](../proto/transitmesh/v1/common.proto): shared messages.

What differs from the JSON API: a graph id is always called `feed_id`, leg
geometry is an encoded polyline (precision 5), and a leg `route` also has its
`feed_id`, `mode` and `route_type`.

List calls walk the graphs by `feed_id` and fill each page across graphs. A
`page_token` is opaque; it stays valid when the core rebuilds its planner, and
while the feeds do not change no item is repeated or left out. Only
`ListRouteTrips` refuses a token with `INVALID_ARGUMENT` when a new version of
the feed no longer has the last trip of the page on that route: start again from
the first page. When a graph that the page needs does not answer, the call is
`UNAVAILABLE`: a page never skips a graph. The same request can be sent again
later. Only in `RealtimeService` a call for all feeds leaves out the graphs that
do not answer. An unknown stop, route or trip is `NOT_FOUND`, and so is an unknown
`feed_id` in `GetStop`, `GetTrip` and `ListRouteTrips`; in every other call it is
`INVALID_ARGUMENT`. An id that is empty or longer than 1024 bytes is
`INVALID_ARGUMENT`. Calls that take a list of stops do not fail for an
unknown feed or stop: a client can have saved it long ago. `ListDepartures` does
not fail when a graph does not answer either: like `Plan`, it has a `warnings`
entry for each feed that is missing, and for each feed whose timetable does not
cover the day of `from`. Such a feed is still asked: the last night goes on into
the next day. A stop that is repeated in its request has departures only at its
first place.

A departure that a feed has as two trips is listed once in `ListDepartures` and
`GetStop`, by the rules of 2.6.

**A train is listed once** in `ListDepartures`, also when several feeds have it, or
one feed has it in several versions. Two departures are one train when all of this
is true:

- both have a `trip_short_name` (so they are trains, and none is an added trip),
  and it is the same;
- they leave within 2 minutes of each other by the timetable, whatever their
  service dates and delays;
- their stops are at most 1 km apart;
- one of them ends where the other calls later, also at most 1 km apart. So a
  feed that ends at a border has the same train, but the parts of a train that
  splits on the way are both listed, each with its own destination;
- not just one of them is canceled, unless they are of two feeds and the other one
  is known only from the timetable. So a feed that cancels a version of a train and
  runs another has both listed, and so has a train that one feed cancels and
  another predicts.

The one that tells more is listed, at its own stop: first the one that real time
says something about (`REALTIME_STATE_UPDATED` or `_CANCELED`), then the one with
more stops ahead, then one with a `headsign`, then the first by `feed_id` and
`trip_id`. The other is left out, and its route if no departure has it any more;
its alerts stay. Only the stops and the window of the request are compared, and
`max_per_line` counts before: a train left out still counts for the line it has in
its feed.

Lists of shared vehicles work in the same way by `system_id`: an unknown one is
`INVALID_ARGUMENT`, and so is a mode that is not of a shared vehicle. Without a
`bbox` they cover every place. The data is live, so a vehicle that is rented or
returned between two pages can be missing from both, but none is repeated.
Vehicles that are reserved, disabled or in a zone where no ride starts are not
listed, and vehicles at a station
are only counted there. When a system does not answer, its last state is served
for ten minutes (three times the `ttl` of the document, if that is longer); then
it is listed without vehicles and stations.

`RefreshItinerary` says how a chosen journey stands now, without a search. The
client sends the rides that are left, each with the `feed_id`, `trip_id`,
`service_date`, `from_index` and `to_index` of its leg, and the seconds on foot
after it. It can send where the journey ends, but never where the traveller is: only
when they can be at the first stop (`ready_at`), or nothing when they are on board.
A traveller who is at the stop already keeps sending the time when they got there,
not the present one: with that a ride without real time would be lost a minute after
the departure of its timetable, while the bus may just be late. The call exists only
here: the JSON API has the three calls it had before the gRPC API, and no later one.

- **Rides.** The answer has one entry per ride, in the order of the request,
  whatever happens to them. A trip that the feed does not have on that date (2.9),
  or not with these stops, is `STATE_UNKNOWN`; a feed that does not answer, or
  that the core does not have now, is `STATE_UNAVAILABLE`. Neither fails the
  call. A ride has the same predictions and alerts as its leg in a new plan.
  A vehicle is shown only when its trip and service date both match the ride.
- **Real time** at one stop is enough for `STATE_LIVE`, while a leg is `updated`
  only with the first or the last one: some sources predict neither. `departure`
  and `arrival` are then those of the timetable, as the `realtime_state` of each
  stop tells.
- **Without real time** a ride is `STATE_SCHEDULED` and its timetable is taken
  as true: `STATE_SCHEDULED` says only that nothing else is known. A ride goes
  from `STATE_LIVE` back to `STATE_SCHEDULED` when the graph gives up what the
  source said (2.11), at the latest 10 minutes after the last answer with the
  trip, and its changes are then those of the timetable. The core keeps nothing
  between two calls, so on board a client should hold on to the last live times.
- **Another platform.** Where the vehicle calls at another platform than in the
  timetable, the stop has its `name` and its `code` next to the `stop_id`. The
  walks stay those of the request, also in `spare_s`.
- **Behind the vehicle.** The predictions for a stop usually end when the vehicle
  has left it. Its times are then the last ones predicted. While the vehicle may
  still be on its way there, they are not earlier than its position (2.11).
- **Changes.** `spare_s` is the departure of a ride minus the moment when the
  traveller is at its first stop: `ready_at`, or the arrival of the ride before
  plus the walk. Below 0 the change is `VERDICT_LOST`. It is `VERDICT_TIGHT` when
  less is left than the time to change vehicles (5), or when `tight_change` (3.3)
  would mark it, with the time on vehicles of the rides in the request. A change
  has no verdict when one of its rides is canceled, skips the stop or is not
  known.
- **Arrival.** The last arrival plus the last walk, only while every ride can be
  taken and no change is lost.
- **Alternatives.** The rules of 3.3 apply between the two places of the ride.
  The search starts when the traveller can be at the stop (`ready_at` or the
  best known arrival of the preceding ride plus the walk), or now if later.
  It ends two hours after the last ride for which the core looks for
  alternatives has arrived, or after the traveller can be at its stop if that
  is later. A canceled or missed ride can have alternatives.
  There are none if the traveller is already on board, this ride or the
  preceding one is not known, the preceding ride cannot be taken, or this ride
  leaves more than 24 hours before or after the traveller can be at its stop.
  After a lost connection, the next ride's alternatives assume the traveller
  still caught this ride. Ask again with the ride they actually took.
  If the next ride is not known or cannot be taken, none of the alternatives
  has `keeps_connections`.
- **Catching one.** `walk_before_s` counts from where the ride before ends, but for
  the first ride from the stop of that ride, where the traveller is at `ready_at`:
  the core does not know the origin. So one rule holds here and in a plan: the
  traveller catches a departure that leaves at least `walk_before_s` after they set
  out. That is at the `arrival` of the ride before; for the first ride when they
  leave the origin, here at `ready_at`; and now, when that is later. After a ride
  the list has only those that also leave the time to change vehicles (5), or what is
  left of it for who is at the stop already. When the arrival of the ride before is
  over, who is on board of it (`ready_at` is empty) gets off now at the earliest. Else
  the traveller is on the way to the stop of this ride or waits there: `walk_before_s`
  is then what is left of that way, and to another stop the walk on from there, or back
  to where the ride before ends and from there, whichever is shorter.
- **Destination.** `to` and `to_place` have the rules of 3.3 and are optional, each
  without the other too. With them the `walk_after_s` of an alternative to the last
  ride that ends at another stop is the walk from there to the destination, and 0 at a
  stop of the place. Without them, or when that walk is longer than 5 km, it goes by
  way of the stop of the ride; also when that is shorter, because the `walk_after_s` of
  the ride can be with a shared vehicle. The client says how long the walk after the
  ride itself is, and `arrival` counts with that.
- **Options.** `avoid_modes` and `walk_speed_mps` have the rules of 3.3 and are for
  the other departures: none is of these modes, and the walks to another stop
  take as long as at this speed. `walk_after_s` and the rides stay as they are.
  A change is tight by what is left without these modes, as in a plan.
- **Own vehicle.** `own_vehicle` has the rules of 3.3 with one use, the `vehicle_use` of
  the journey: `park` or `on_board`, else 400, because the whole way has no rides (nor has
  a way back on foot to a vehicle that is near: there is nothing to refresh). With
  `on_board` the other departures are rides that take the bicycle, and the ways between
  two stops and to `to` take as long as with it. With `park` and
  `parked_at` the `walk_after_s` of the other departures of the last ride is the walk to
  the vehicle and the way on it to `to`, also from a stop of `to_place`; without
  `parked_at` the vehicle stays behind and changes nothing. `walk_after_s` of the rides
  themselves is as the client sends it, also where the way is on a vehicle.
- **State.** Every ride is from one real-time state (2.11), the current one. The
  core does not log the rides or the destination.

`SearchStops`, `ListPlacesInBbox` and `GetPlaces` answer with places, not stops.
Stops become one place when they have the same `parent_station` in one feed, or,
in any feed:

- the same name, at most 300 m from the main stop of the place;
- or a name that contains the other, if both are stations: served by rail, or
  named so (`Stazione`, `F.S.`, `Ferrovia`, `Metro`, `M1`). Two stations can be
  400 m apart if one of them is served by rail;
- or two names of an airport (`Aeroporto`, `Airport`, `Flughafen`), at most 500 m
  apart, whatever else they say: `Aeroporto Marco Polo` and `Venezia Aeroporto`. A
  `Via Aeroporto`, `Bivio Aeroporto` or `Aeroporto Militare` is no airport;
- or two names of a bus station (`Autostazione`, `Terminal`, `Movicentro`,
  `Centro Intermodale`, `Bus Station`), at most 130 m apart, or one such name and
  one that it contains: `Arezzo Terminal` and `Arezzo`.

Names are compared without case, accents, the order of the words, the marks of a
station and a platform code at the end (`C4`, `"B"`).

The place has the name of its main stop. An airport or a bus station has that of
its railway station, or else the one that most of its stops have, and an English
one only if there is no other.

`locality` is the municipality (*comune*) that holds the main stop, with its name
in Italian. It is not set abroad, for a stop whose position is in the sea, in a
municipality that the OSM extract cuts at its edge, and when the core has no
boundaries (1.2). `SearchStops` finds a place by the words of its name and of its
town, the latter also in the other language of the place (`Bozen`). A word that is
only in the town counts less: `rovereto` gives the station of Rovereto and the
other places with that name, and only then the rest of the town. A whole name with
the town counts as a whole name, so `duomo milano` gives the `Duomo` of Milan
first. The whole name of a town gives first a place of that town, although other
towns have stops with that name: `bologna` gives Bologna Centrale, not the metro
station Bologna in Rome. That one comes first when `near` is in Rome: places less
than 10 km from `near` come before those far away, stations too. When the town is
farther than that, its largest station comes first, not the nearest. With a word
that is not typed to its end the large stations come first, wherever they are; a
last word of one or two letters counts as typed to its end.

`SearchStops` and `ListPlacesInBbox` also have the `unavailable_feeds` of `GetInfo`
(`unavailable_graphs` in 3.2): a place that is missing can be in one of them.

A place has no id, because its stops can change with the feeds. The first of its
`stops` is the main one, which gives the position; `GetPlaces` finds the place of
any of them again, and a plan takes it as an end (`from_place` and `to_place` in
3.3). `ListPlacesInBbox` does not go by `feed_id`: places served by
rail or metro come first, then the others, each group by number of routes, the
highest first, then by main stop. So the first page of a large area has the large
stations, and not only the bus stations with many lines. A `page_token` holds that
order, so it stays valid too, but a place that gets another number of routes, or
its first or last train, between two pages can come twice or be missing.

| Client | Protocol |
| --- | --- |
| Native | gRPC over HTTP/2 without TLS, with prior knowledge (h2c). Messages can be gzip-compressed. |
| Browser | gRPC-web over HTTP/1.1 or HTTP/2, from any origin (CORS). |

A request is a gRPC call when its `content-type` starts with
`application/grpc`. An unknown service or method answers `UNIMPLEMENTED`.
Server reflection (`grpc.reflection.v1`) is on.

One HTTP/2 connection carries at most 16 requests at a time
(`SETTINGS_MAX_CONCURRENT_STREAMS`); gRPC clients queue the others, and a client
that needs more in parallel opens more connections. The core closes a connection
when for 120 seconds the client accepts no bytes while the core writes, does not
answer an HTTP/2 PING, or does not complete the headers of its next request over
HTTP/1.1. An HTTP/2 client that answers PINGs but does not read keeps its
connection, and at most 16 answers in the memory of the core. Both limits hold
for the JSON API too.

A request message has at most 64 KiB, counted after decompression. A larger one
answers `OUT_OF_RANGE`, or `RESOURCE_EXHAUSTED` when it is compressed.

A call that is not finished within its `grpc-timeout` is stopped and answers
`DEADLINE_EXCEEDED`. A `Plan` has 30 seconds at most, whatever the client asks for.

Errors carry the `message` of the JSON API, and its `code` (1.1) in the
`tm-error-code` metadata:

| gRPC status | `tm-error-code` |
| --- | --- |
| `INVALID_ARGUMENT` | `invalid_request` |
| `NOT_FOUND` | `not_found` |
| `FAILED_PRECONDITION` | `outside_coverage`, `date_out_of_range` |
| `RESOURCE_EXHAUSTED` | `payload_too_large`, `too_many_requests` with the seconds to wait in the `retry-after` metadata |
| `DEADLINE_EXCEEDED` | `timeout` |
| `UNAVAILABLE` | `not_ready`, `graph_unavailable` |
| `INTERNAL` | `internal` |

An error of the gRPC layer itself, such as `UNIMPLEMENTED`, a `grpc-timeout` that is over or a message that is too
large or cannot be decoded, has no `tm-error-code`.

## 4. How the core uses the graph (non-normative)

With several graphs each step below happens per graph, in parallel:
startup fetches every graph; per plan, only the graphs selected for it are
called, with at most one `patterns-by-stops` per graph and round and one
`trip-segments` per graph. Details in [The search](internals/search.md).

Startup:

1. `GET /v1/feed` (timezone, validity, `feed_version`), `GET /v1/stops`
   (all), `GET /v1/routes`.
2. Load `data/osm/actv-walk.osm.pbf`, build the walk graph, snap every stop to
   it, precompute stop-to-stop walking transfers (core-side; the graph has no
   transfers).

Per `POST /plan` (departure resolved to local service date `D` and time `t`):

1. Walk from origin and destination over OSM to find access and egress stops
   (up to the request's `max_access_m`, default 1 000 m). Those of a `from_place` or
   `to_place` are among them, without a walk.
   With `on_board` there are only egress stops: one `GET /v1/trips/{trip_id}`
   tells the stops of the vehicle, and round 1 is the ride on it.
2. Round 1: `POST /v1/patterns-by-stops` with the access stops, `date = D`,
   and a window from `t` that covers a trip of this distance (3 h plus the
   distance at 30 km/h).
3. Round k > 1: one more `POST /v1/patterns-by-stops` with the stops marked in
   round k-1 whose patterns are not yet known in this search, passing the
   known ones as `exclude_pattern_ids`. Stop when nothing is marked or after
   the transfer limit. The searches for later departures do the same. Every
   call after the first answer of a graph has its `realtime_version` (2.11).
   When the best arrival is after the window, or there is none, one more call
   asks for the following hours of all these stops, without exclusions, and
   the search starts again from round 1.
   With `arrive_by` rounds go back from the egress stops, with `alighting`.
   Journeys with an own vehicle are another search at the same time, with patterns of its
   own, so that the others are those of a plan without it: from the stops near a parking
   place, or for a bicycle on board with `bicycles` in every call, only to the graphs with
   a route that has `bicycles`.
4. One `POST /v1/trip-segments` for all transit legs of the chosen
   itineraries, and with `leg_alternatives` for the other departures listed.

So `graph_calls` is about rounds + 1 (typically 4 to 7). Caching patterns
across requests is allowed (keyed by `feed_version`, `date`, window) but cache
hits must not be counted in `timing`.

Per `RefreshItinerary`: one `GET /v1/trips/{trip_id}` per ride, all at once,
next to the answers of `/v1/vehicles` and `/v1/alerts` that the core keeps for 10
seconds. Only when `alternatives` are asked for, or when a change has little time
to spare, one `POST /v1/patterns-by-stops` per graph with the stops where these
rides start; for the `alternatives` found, then one `POST /v1/trip-segments` per
graph.

## 5. Defaults (non-normative, core tunables)

| Setting | Default |
| --- | --- |
| Walking speed | 1.3 m/s, per request: `walk_speed_mps` (0.5 to 2 m/s), durations rounded up to a whole second |
| Max access / egress walk | 1 000 m each, per request: `max_access_m` (100 to 5 000 m) |
| Max walking transfer | 1 000 m within a graph and between graphs (the latter: `TM_CROSS_TRANSFER_M`) |
| Time to change vehicles | 60 s, plus the walk when the next one leaves from another stop |
| Max transfers | 10 (11 RAPTOR rounds), `TM_MAX_TRANSFERS`, fewer per request: `max_transfers` |
| Time an itinerary saves for each transfer it has more than another | 2 min |
| Effort it may ask for more than one with no more transfers | 2 s for every second that it saves |
| Optional graph wait at startup | 30 s |
| Graph selection corridor | `d(o,s) + d(s,d) <= 1.5 d(o,d) + 2 km` |
| Search window | 3 h after departure, per request: `search_window_s` (30 min to 12 h) |
| Later arrival of an itinerary for each transfer it has less than the fastest | at most 30 min |
| Other departures in a refresh | up to 2 h after the end of the last ride asked about |
| Next departure when nothing leaves in the search window | up to 24 h after the requested one |
| Longest direct walk | 5 km |
| Time to take and to return a shared vehicle | bicycle and kick scooter 60 s and 30 s, moped 90 s and 60 s, car 120 s and 240 s |
| Longest trip on a shared vehicle, walks included | bicycle and moped 45 min, kick scooter 30 min, car 60 min |
| Shortest ride on one from door to door | bicycle and kick scooter 4 min, moped 5 min, car 8 min |
| Longest walk to one, and from its station | 10 min, car 15 min |
| Longest way to the first stop or from the last one with one, everything included | 15 min |
| Longest way on an own vehicle to a stop, from one or between two | bicycle 20 min, kick scooter 15 min, car 30 min, and 60 min for each with `parked_at`; per request: `max_ride_s` (5 to 60 min) |
| Longest way on a bicycle from one ride to the next, when it goes on board | 15 min |
| Longest whole way on an own vehicle | bicycle 90 min, kick scooter 45 min |
| Time to park and lock an own vehicle | bicycle and kick scooter 60 s, 120 s where no place is known, car 180 s; none at the destination |
| Time to set off with one | bicycle and kick scooter 60 s with `parked_at`, else 0 s, car 120 s with `parked_at`, else 60 s |
| Time to get to a platform and off it with a bicycle | 60 s each, on top of the time to change vehicles |
| Longest walk between a parking place and the stop where the journey goes on | bicycle and kick scooter 200 m, to a stop of trains, metros or ferries 300 m, and 500 m to the other stops of the same station; car 500 m, from a car park that is not a park and ride 300 m |
| Where a car is left, as the crow flies | at least a third of the distance between the two ends before the destination, and no farther from the origin than the destination |
| Graph call timeout | 5 s |
| Searches of `/plan` at once | the number of processors, `TM_MAX_SEARCHES`, and four times as many in the queue. One that waits more than 20 ms for a graph does not count |
| Snap radius for origin/destination | 500 m |
| Farthest street of an own vehicle from where the way on it starts or ends, else there is no such way | 200 m, straight over and at walking speed, in the leg of the vehicle |

## 6. Out of scope

A car of one's own for the whole way, fares, accessibility, GTFS `transfers.txt`, auth
and deployment.

When the clocks change, `/plan` is an hour wrong about the trips of the service
day before or after the one it plans on: a graph takes every service day as
86 400 s long (2.6). On the night of 2026-10-25 the trips after midnight of the
day before are an hour late in a plan, and in spring an hour early, so they may be
missing. The rides of `RefreshItinerary`, but not their `alternatives`, and the
times of 2.9 and 2.10 are right.
