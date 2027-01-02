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
| Mode | The basic modes are `walk`, `bus`, `tram`, `rail` and `ferry`. The graph maps GTFS `route_type` values to modes with `Mode::from_gtfs_route_type`. Values `0, 5, 900-999` map to tram, `1, 2, 7, 12, 100-199, 400-499, 1400-1499` to rail, `4, 1000-1299` to ferry and all others to bus. A leg of `/plan` can also have the mode `bicycle`, `scooter`, `moped` or `car`, for a shared vehicle or the traveller's own. Graphs never return these modes. |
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
| `date_out_of_range` | 422 | core | No feed covers the requested date within its inclusive `valid_from..=valid_to` range. The error also applies if the search finds no itinerary and the origin or the destination has feeds with nearby stops, none of which covers the date. The `message` lists the validity periods of the feeds concerned (`2026-11-16..2027-01-15, ...`). If both the origin and the destination are affected, it lists only those of the one whose last timetable expires first. In all other cases the core excludes an out-of-range graph with a warning. |
| `too_many_requests` | 429 | core | All `/plan` search slots are in use and the queue is full. `Retry-After` specifies how many seconds to wait before retrying. Only `/plan` returns this error. |
| `not_ready` | 503 | both | The graph is loading its feed, or the core has no active planner (during startup or while waiting for a graph). |
| `graph_unavailable` | 502 | core | A graph request failed, timed out or returned a non-2xx status. For a plan, this error applies when all graphs queried by the standard search fail, including during segment retrieval, or when a graph failure prevents the core from loading the traveller's current trip. Otherwise the core reports failures in `warnings` (3.3). |
| `timeout` | 504 | core | A `/plan` request exceeded the deadline of 30 seconds, including time in the queue. |
| `internal` | 500 | both | Any other server error. |

### 1.2 Processes and configuration

| Service | Default listen address | Environment variables |
| --- | --- | --- |
| Graph (`tm-graph`) | `0.0.0.0:8081` | `TM_GRAPH_ADDR`, `TM_FEED_PATH` (or `TM_GTFS_PATH`, required), `TM_FEED_ID` (required), `TM_FEED_NAME`, `TM_FEED_LICENCE_NAME`, `TM_FEED_LICENCE_URL`, `TM_FEED_ATTRIBUTION`. Real-time data (2.11) uses `TM_REALTIME` and `TM_REALTIME_INTERVAL_S`. Registration (3.5) uses `TM_REGISTER_URL`, `TM_ADVERTISE_URL`, `TM_REGISTER_INTERVAL_S` and `TM_REGISTER_TOKEN`. |
| Core (`tm-core`) | `0.0.0.0:8080` | `TM_CORE_ADDR`, `TM_GRAPH_URL` (default `http://127.0.0.1:8081`), `TM_OSM_PATH` (required), `TM_BOUNDARIES_PATH`, `TM_PARKING_PATH` and `TM_NO_BICYCLES_FILE` (below). Multi-graph configuration uses `TM_GRAPHS`, `TM_GRAPHS_FILE`, `TM_MAX_TRANSFERS`, `TM_CROSS_TRANSFER_M` and `TM_OPTIONAL_GRAPH_WAIT_S`. `TM_MAX_SEARCHES` limits concurrent searches (section 5). `TM_METRICS_ADDR` enables [metrics](deploy.md#monitoring), `TM_REGISTER_TOKEN` enables registration (3.5) and `TM_SHARING_FILE` configures shared vehicles. |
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
logs the condition and offers no car parking. Bicycles and kick scooters can then be parked
only at rail, metro and ferry stops, the fallback for missing parking data (3.3).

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
  `"not stated"`, `licence.url` is empty and `licence.attribution`, the text that clients
  display, is the `publisher_name`. The graph derives the other fields from the feed.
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
core then cannot find the stops of that graph by name (3.6).

`stop_timezones` lists the stops whose time zone differs from the feed's (2.2). Each entry
names an IANA `timezone` and gives the ascending indices of its stops in the `stops` list
above. The example uses a fictitious override. The graph omits the field if no stop
qualifies. It uses the stop's `stop_timezone`, falling back to the parent station's time
zone, and treats invalid IANA names as missing. Graph times remain on the feed's service-day
clock. The core uses these overrides to format local UTC offsets (section 1).

### 2.4 `GET /v1/routes`

The graph returns all routes sorted by `route_id`. The core may fetch this list once at
startup. For the ACTV dataset described in 2.3, the graph returned 96 routes.

`agency_name` is the `agency_name` of the route's agency in `agency.txt`. If `agency_id` is
empty or unknown and the feed has a single agency, the graph uses that one. Older graphs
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
  the stops onto the shape. Without a usable shape it connects the stops with straight lines
  and returns `from_shape: false`.
- Supply the optional `service_date` from the pattern trip (2.6) to retrieve the trip
  instance's real-time status. The optional `realtime_version` selects a snapshot (2.11).
  Without a date, the graph uses the timetable and returns no alerts.
- `realtime_state` is `scheduled`, `updated`, `canceled` (the trip instance skips the boarding
  or alighting stop or is canceled altogether) or `added`.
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
  separator. The field is `null` for added trips and for all other route types, including
  metro, where the feed may supply operator codes. Updated trips retain their train numbers.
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
with boarding and alighting prohibited through `no_pickup` and `no_drop_off`, except where
2.6 rules out a restriction at the first or last stop. A GTFS Realtime platform reassignment
within a station applies at the specified `stop_sequence`, even when the trip visits that
platform again.

Canceled instances appear in no pattern. The graph groups added and updated instances into
real-time patterns by route, direction, stops and restrictions. These patterns follow every
rule in 2.6, and the graph never reuses their `pattern_id` values for other trip instances.

**Matching updates to trips.**

- The graph matches a known `trip_id` and service date. Without a date, it selects the
  closest active instance on the current, previous or next service date, within 12 h of
  the current time. If the `trip_id` is missing or unknown, the route, service date, first
  departure time and direction (if supplied) must identify a unique trip. An update with
  a known `trip_id` takes precedence over an indirect match.
- Some sources report the calendar date instead of the service date for trips that start at
  or after 24:00. For such a trip, the graph uses the previous service day's instance if it
  is under way or within an hour of the current time.
- The graph ignores timing predictions for trips starting more than 12 h in the future.
  This cutoff does not exclude cancellations or updates identifying skipped stops. Neither
  the date adjustment nor the cutoff applies when a SIRI timetable establishes the exact
  service date.
- The graph ignores added instances more than 3 days from the current time.

**Predictions.** A stop without a prediction takes the delay of the closest preceding stop
that has one. A derived time that falls after the next prediction is reduced to that
prediction. Before the trip starts, stops preceding the first prediction retain their
scheduled times. A trip-wide delay applies from the vehicle's current or next stop, or from
the first stop whose time has not passed if no position is available.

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
  10 minutes ago. The trip instance keeps its previous state.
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
- The vehicle reaches the next stop no earlier than the measurement plus an estimated
  remaining travel time, even if a prediction indicates an earlier arrival. The estimate is
  the scheduled travel time multiplied by the fraction of the distance that remains, bounded
  between one minute and the straight-line travel time at 17 m/s. Either value may be the
  lower bound. For an approach to the first stop, the estimate is the straight-line travel
  time, and the constraint applies only if the vehicle has moved at least 20 m closer since
  the previous measurement. The vehicle departs at least 15 seconds after this earliest
  arrival.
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
  minute in the future and delays subsequent stops accordingly. This applies during the
  retention period and at most 20 minutes after the scheduled departure.
- New updates, including cancellations, take effect immediately. If the instance reappears
  up to 5 minutes after the trip ends, the graph retains times for stops already passed.
- A fresh response from the originating source that omits an added trip or cancellation
  immediately withdraws that addition or cancellation.

**Stale sources.** When a source stops responding or supplies stale data, the graph uses the
last valid data from that source for 5 more minutes. After this interval, the rules for
omitted trip instances apply. An empty GTFS Realtime message older than 5 minutes counts as
silence. If all sources fall silent, affected scheduled trips revert to the timetable.
Additions and cancellations from a silent source remain valid until the trip ends. Skipped
stops expire with the predictions.

### 2.12 `GET /v1/alerts`

This endpoint takes no parameters and returns currently active alerts sorted by `alert_id`.

- For multilingual `header`, `description` and `url` values, the graph uses the Italian
  version, else the English version, else the first in the source.
- `effect` is one of `no_service`, `reduced_service`, `significant_delays`, `detour`,
  `additional_service`, `modified_service`, `stop_moved` or `other`.
- `starts_at` and `ends_at` bound the current active period in Unix seconds. A `null` value
  indicates an unknown bound.
- `targets` lists the entities affected. The alert applies to whatever matches at least one
  target. All specified fields within a target must match. A route and a stop together
  restrict the alert to that route at that stop. `agency_name` matches the agency name on
  the route. An empty list applies to the whole feed.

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
| `max_per_line` | int | Optional, at least 1. Maximum number of departures, earliest first, for each combination of stop, route and headsign. The graph includes canceled departures until the limit is reached but excludes them from the count. |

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

The following endpoints form the core's JSON API. The web app uses gRPC-web (3.6).

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/health` | Readiness. Returns the structure in 2.1 with `"service": "core"`. The status remains `"loading"` until the core loads the OSM data, receives `/v1/feed` from each required graph and links the stops. The core waits at most `TM_OPTIONAL_GRAPH_WAIT_S` for optional graphs. |
| GET | `/info` | Map extent, time zone, feeds, coverage by graph and attribution text for clients. |
| GET | `/stops` | Stops within a map bounding box across the loaded graphs. |
| POST | `/plan` | Plan a journey. |
| POST | `/admin/graphs` | Register a graph or send a heartbeat (3.5). The web app does not call this endpoint. |
| GET | `/admin/graphs` | List entries in the graph registry (3.5). |
| DELETE | `/admin/graphs/{feed_id}` | Remove a registered graph (3.5). |

The core serves gRPC on the same port (3.6).

### 3.1 `GET /health`

The response follows 2.1 with `"service": "core"`. The core reports `"loading"` whenever it
has no active planner. With registration enabled and an empty static list, the core needs
at least one registered graph to build the first planner. Removing the last graph also
leaves the core without a planner (3.5).

### 3.2 `GET /info`

`bbox` gives the extent of the street network (the clipping bounds of the OSM extract).
Clients must display all `attributions` on the map. The list starts with the OSM line,
followed by the attribution lines of the feeds. Feeds with an identical line share one entry,
so entries do not correspond to `feeds` by position. The first graph supplies the planning
`timezone`.

The `feeds` list contains one entry per graph in the active planner. Initially, it lists the
graphs that responded at startup in configuration order. Each `feed_id` identifies a graph.

- `bbox` encloses the graph's stops linked to the street network. It is `null` if no stops
  are linked.
- `stop_count` counts linked stops.
- `modes` lists route modes in ascending order (`walk` < `bus` < `tram` < `rail` < `ferry`).
- `connected_feeds` lists adjacent graphs reachable by at least one walking transfer. The
  core uses these links for graph selection.
- `bicycles: true` indicates that at least one trip permits bicycles. The core omits the
  field otherwise.

`own_vehicles` lists each `mode` and the `uses` available through `own_vehicle` in `/plan`
(3.3). A valid but unavailable combination yields no matching itinerary. Examples include
parking a car without parking data (`TM_PARKING_PATH`) and carrying a bicycle when no graph
permits it.

`unavailable_graphs` lists optional static graphs that missed the startup deadline. The core
incorporates them when they respond (3.5).

With registration (3.5), `feeds` may change between calls. Static graphs appear in
configuration order, followed by registered graphs in order of first registration. Clients
that encounter an unfamiliar `feed_id` in `/plan` or `/stops` must refresh `/info` to
display attribution for every feed they show.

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
| `from`, `to` | `{lat, lon}` | The destination is required. The origin is also required unless the request includes `on_board`, in which case the core ignores `from`. A point outside coverage returns 422 `outside_coverage`. |
| `from_place`, `to_place` | `{feed_id, stop_id}` | Optional. Use the place containing the specified stop as the origin or destination. The core ignores `from_place` with `on_board`. |
| `on_board` | object | Optional. Start aboard a vehicle already in service instead of at `from`. Combining this field with `arrive_by` or `own_vehicle` returns 400. The core validates `sharing_modes` but offers no shared vehicles. |
| `departure` | string | Optional, defaults to now. Supply an RFC 3339 timestamp with offset or a local time without offset (`2026-11-30T06:15:00`) in the time zone from `/info`. An invalid time returns 400. A local date without timetable coverage returns 422 `date_out_of_range` (section 1). |
| `arrive_by` | bool | Optional, defaults to false. When true, `departure` is required (otherwise 400) and specifies the latest arrival at `to` instead of the earliest departure from `from`. |
| `max_itineraries` | int | Optional. Upper bound on standard itineraries, `3..=5`, default 3. Other values return 400. |
| `search_window_s` | int | Optional, `1800..=43200` (30 min to 12 h), default 10800 (3 h). Other values return 400 `invalid_request`. The normal departure window is `[departure, departure + search_window_s]`. Itineraries may arrive later. With `arrive_by` the arrival window is `[departure - search_window_s, departure]`. Both windows include both bounds. See the fallback below. |
| `max_access_m` | int | Optional, `100..=5000`, default 1000. Other values return 400 `invalid_request`. This street distance limit applies separately to the walk from the origin to the first stop and from the last stop to the destination. Stops in `from_place` or `to_place` require no walk. |
| `sharing_modes` | array | Optional, defaults to `[]`. Permitted shared vehicle modes are `bicycle`, `scooter` (kick scooter), `moped` and `car`. Other values return 400 `invalid_request`. |
| `own_vehicle` | object | Optional. Specify the traveller's own vehicle and its permitted uses below. |
| `max_transfers` | int | Optional. Maximum number of transfers. Use 0 for direct itineraries only. The core applies the lower of this value and its configured limit (default 10). |
| `avoid_modes` | array | Optional, defaults to `[]`. Exclude public transport modes from the search. Allowed values are `bus`, `tram`, `rail` and `ferry`. Other values return 400 `invalid_request`. |
| `walk_speed_mps` | number | Optional, `0.5..=2.0`, default 1.3. Other values return 400 `invalid_request`. Walking speed affects durations only. Distance limits stay fixed. Walks to and from shared vehicles and walks pushing the traveller's own bicycle use the default speed. |
| `leg_alternatives` | bool | Optional, defaults to false. Set to true to request `alternatives` for transit legs. |
| `walk_steps` | bool | Optional, defaults to false. Set to true to request `steps` for walking legs and legs on the traveller's own bicycle or kick scooter. |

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

The minimal request uses the current time, a limit of 3 standard itineraries and the default
search window and walking distance.

<!-- example: core.plan.request_minimal -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.4365, "lon": 12.317 }
}
```

**Origin and destination places.** Use `from_place` or `to_place` when the traveller selects
a station or stop. Identify the place by any member stop, preferably the first in
`StopPlace.stops`. All stops returned by `GetPlaces` for that stop (3.6) qualify, including
stops in other feeds. The journey may start or end at any of them without a walk, regardless
of distance from the supplied coordinates.

Coordinates remain required for these endpoints. Use the place coordinates where possible.
The core uses them for walks to other stops, the direct walk and shared vehicle access. If
the stop is unknown, has disappeared or belongs to no place, the core uses only the
coordinates.

<!-- example: core.plan.request_to_place -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.438816, "lon": 12.319038 },
  "to_place": { "feed_id": "actv-nav", "stop_id": "5031" }
}
```

**Starting on board.** Set `on_board` to identify the traveller's current trip by `trip_id`,
`feed_id` and `service_date`. At the requested `departure` time (default now), `next_index`
gives the 0-based index of the next stop (2.7), or the current stop if the traveller can
still alight. The minimum index is 1. No vehicle position is required.

An unknown `feed_id` or an invalid `next_index` returns 400. If the trip is unknown or has
no service on the specified date, the core returns 404 `not_found`. A graph failure returns
502.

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

**The traveller's own vehicle.** In `own_vehicle`, specify a bicycle, kick scooter or car
and at least one permitted use.

| Field | Type | Rule |
| --- | --- | --- |
| `mode` | string | Required. Choose `bicycle`, `scooter` (kick scooter) or `car`. Other values return 400. |
| `uses` | array | Required. Supply at least one use or the core returns 400. Use `whole_way` for door-to-door travel without public transport, `park` to park near a stop and continue by public transport, or `on_board` to carry a bicycle on rides that allow it (`bicycles` in the response). A `car` supports only `park`. Only a `bicycle` supports `on_board`. Invalid combinations return 400. |
| `parked_at` | `{lat, lon}` | Optional. Supply the parked vehicle's location for the return journey. Otherwise the core assumes the traveller has the vehicle at the origin. Combining this field with the use `on_board` returns 400. |
| `parking_id` | string | Optional. Requires `parked_at` (otherwise 400). Supply the `parking_id` from a previous response to retrieve parking details. The core accepts unknown or obsolete IDs but returns no details for them. |
| `max_ride_s` | int | Optional, `300..=3600`. Defaults to 1200 for bicycles, 900 for kick scooters and 1800 for cars. With `parked_at` the default is 3600 for all modes. Out-of-range values return 400. This limit applies separately to travel by vehicle to, from or between stops, excluding pickup and parking time. `max_access_m` still limits walks, including the walk from parking to a stop. The core sets a separate limit for door-to-door travel (section 5). |

<!-- example: core.plan.request_own_vehicle -->
```json
{
  "from": { "lat": 45.4915, "lon": 12.243 },
  "to": { "lat": 45.408, "lon": 11.8768 },
  "departure": "2026-11-30T07:30:00+01:00",
  "own_vehicle": { "mode": "bicycle", "uses": ["whole_way", "park", "on_board"] }
}
```

For the return journey, supply the location of the bicycle parked at the station.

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

**Response.** A successful search returns HTTP 200, even if the core finds no itinerary
(`itineraries: []`). Missing timetable coverage can instead produce `date_out_of_range`
(1.1).

**Itinerary selection.** The `itineraries` list contains at most `max_itineraries` standard
results. The core adds shared vehicle itineraries and itineraries using the traveller's own
vehicle separately, as described below.

1. For a departure search, itineraries leave at or after the requested time. The core starts
   with the Pareto set for arrival time and transfer count. For each arrival, it finds the
   latest departure that still achieves that arrival. It may fill remaining slots with later
   departures. Results are sorted by `arrival`, then `transfers`.
2. The core excludes dominated transit itineraries. An itinerary dominates another if it
   departs no earlier, arrives no later and requires no more transfers. Of itineraries equal
   in all three criteria, the core returns only one.
3. Each additional transfer must save at least 2 minutes. Time saved is the sum of any gain
   from departing later and any gain from arriving earlier.
4. Compared with an itinerary with the same number of transfers or fewer, each second saved
   may cost at most 2 seconds of additional effort. Effort is total duration plus walking
   time, so walking counts twice except between a parked vehicle and a stop. The core ignores
   any increase in time on public transport.
5. An itinerary with fewer transfers than the fastest option may arrive at most 30 minutes
   later per transfer avoided.

If no itinerary departs within the search window and no direct walk of at most 5 km is
available, the core looks for the next departures up to 24 hours after the requested time.
A walking itinerary (one `walk` leg, `transfers: 0`) counts towards the limit. It qualifies
if the walk is at most 2 km, or at most 5 km and arrives no later than the earliest transit
option.

**Duplicate trains.** The core merges itineraries that differ only in which feed or
timetable version supplies a train. Each corresponding ride must use the same trip segment
or a train with the same `trip_short_name`, scheduled departures at most 2 minutes apart and
corresponding boarding and alighting stops at most 1 km apart. For this comparison,
consecutive legs on trains with the same number count as one ride if the second starts at
the station where the first ends.

The core prefers fewer transfers, then more rides with real-time data, then less walking (in
100 m bands), then more headsigns. The final tie-breaker is the sequence of `feed_id` and
`trip_id` pairs in ascending order.

**Arrival searches.** With `arrive_by` the core applies the same rules backwards from the
requested arrival time. It sorts by `departure`, latest first, then `transfers`. Each
itinerary has the earliest arrival for its departure. Earlier arrivals may fill remaining
slots. A direct walk ends at the requested time.

**Itinerary fields and legs.**

- `departure` is the first leg's departure and `arrival` is the last leg's arrival. The core
  computes `duration_s = arrival - departure`. The `transfers` count is the number of
  transit legs minus 1, with a minimum of 0. The `walk_distance_m` total is the sum of
  `distance_m` over walking legs.
- Legs are contiguous. The `from` of leg `i + 1` equals the `to` of leg `i`. Its `departure`
  is at or after the `arrival` of leg `i`. Any gap represents waiting time. Transfers at the
  same stop have no intervening walking leg.
- A transit itinerary normally includes a walk from the origin to the first stop and another
  from the last stop to the destination. Vehicle access or egress can replace a walk.
  Starting with `on_board` eliminates the initial walk. If the stop coincides with the
  supplied coordinates or belongs to the requested place, the walk has 0 m distance and 0 s
  duration, and its `from` and `to` have the stop's coordinates. The origin or destination
  keeps its name and `null` IDs (see below).
- No itinerary walks from the origin to board in `to_place`, or alights in `from_place` to
  walk to the destination. If both places are identical, the core excludes public transport.
  The exception is `park` with `parked_at`. The journey then leads to the vehicle first, so
  the traveller may board in `to_place`, even if both places are identical.

**Omitted fields.** The core omits the following fields when empty or inapplicable. An
absent flag means false. All other fields are present.

- An itinerary may omit `vehicle_use`.
- Leg fields subject to omission are `trip_short_name`, `from_index`, `to_index`,
  `geometry_follows_line`, `rental`, `own_vehicle`, `bicycles`, `alternatives`,
  `tight_change` and `steps`.
- An alternative may omit `trip_short_name`.
- A step may omit `name_source`, `crossed_street` and `traffic_lights`.
- A location may omit `station_id` and `parking`.

**Locations and leg types.**

- The `from` and `to` locations for request points use the names `"Origin"` and
  `"Destination"`, with `stop_id: null`, `feed_id: null` and the supplied coordinates. If
  the journey starts or ends at a stop within `from_place` or `to_place`, the core uses that
  stop's coordinates. Stops carry `stop_id`, `feed_id` (the graph that owns the ID), the
  feed's stop name and the stop coordinates. Intermediate stops (`StopCall`) belong to the
  leg's `feed_id`.
- On walking legs, `feed_id`, `route`, `trip_id` and `headsign` are `null` and
  `intermediate_stops` is `[]`. The `geometry` follows the OSM path and `distance_m` gives
  its length.
- On transit legs, `feed_id` identifies the graph serving the trip. A walking transfer
  between transit legs in different feeds is an interchange. The trip's `service_date` may
  precede the calendar date of `departure` after midnight. It is `null` on walking legs.
- `route.agency_name` identifies the operator (the graph's `Route.agency_name`). The `mode`
  follows the mapping in section 1. In particular, `rail` includes GTFS `route_type` values
  1, 2, 12 and 100 to 199.
- `departure` and `arrival` are the times at the boarding and alighting stops respectively.
  Only stops strictly between them appear in `intermediate_stops`. The core obtains
  `geometry` from `/v1/trip-segments` and computes its length in `distance_m`.
- Only transit legs include `from_index` and `to_index`, the 0-based indices of `from` and
  `to` in the trip's stop sequence (2.7, 2.9). These indices distinguish repeated visits to
  the same stop.
- `geometry_follows_line: true` indicates that `geometry` follows the vehicle's route shape
  (`from_shape` in 2.7). The core omits the flag for straight segments between stops.
- `trip_short_name` gives the train number (2.10) on the leg and in `alternatives`. The core
  omits it when unavailable.

**Real-time data (2.11).** The search uses the best available times. Delayed trips appear at
their predicted times and the search excludes canceled trips. A transit leg's
`realtime_state` is `scheduled`, `updated` or `added`. For an `updated` leg,
`scheduled_departure` and `scheduled_arrival` give the original timetable times.
Intermediate stops have their own `realtime_state`, set to `canceled` for skipped stops.
Each entry in `alternatives` has the same three timing and status fields as the leg. The
`alerts` follow 2.7 and use IDs from the leg's `feed_id`. In JSON, the bounds of alert
periods remain Unix timestamps as in 2.12.

**Itineraries starting on board.** With `on_board`, the first leg is a transit leg on the
specified vehicle. No walk precedes it.

- The `from` stop immediately precedes the next stop (`from_index` equals `next_index - 1`).
  The `departure` is the requested time or, if the vehicle is still waiting there, its later
  departure time. The `to` stop is where the traveller alights to transfer or walk to the
  destination.
- If the traveller stays aboard until the destination stop, the itinerary has only one ride.
  The initial ride counts towards `transfers`, requires the usual minimum transfer time
  before another ride and has no `alternatives`.
- The core uses the best available times but never schedules an arrival before `departure`. If
  the next stop's departure time has passed, the core delays the remaining trip accordingly.
  The traveller's report takes precedence over a cancellation. The core uses scheduled times
  for a canceled trip and allows alighting at every stop because it lacks the pattern
  restrictions (2.6).
- The core returns the Pareto set for arrival and transfer count subject to the filters
  above. It offers neither later departures nor a direct walk.

**Through trains.** A train may continue beyond the end of the trip in `on_board` under
another feed or trip version. If the traveller alights beyond that point, the core
represents the first leg using the continuing trip, without a transfer.

- The leg's `from` and `from_index` refer to the stop preceding the next common stop, or to
  the continuing trip's first stop if it starts further along the route. In the latter case
  the core prefers another option arriving just as early.
- The `departure` remains the departure the core would report on the original `on_board`
  trip. The continuing trip inherits at least the original trip's delay.
- Both trips must have the same `trip_short_name` and a common station where the stops are
  at most 1 km apart and departures are at most 2 minutes apart. One trip must terminate at
  a station served by the other. When two visits are equally close geographically, the core
  selects the closest in time. Sections of a train that divide en route remain separate
  trains and require a transfer.

**Alternative departures.** With `leg_alternatives` enabled, a transit leg may include
`alternatives` sorted by `departure`. The core omits an empty list. It considers any route
in the same feed between the leg's stops or reachable stops in the same places (3.6). For
each vehicle it prefers the original boarding stop if possible, otherwise the nearest
eligible stop. It chooses the alighting stop that lets the traveller continue soonest.

- Alternatives marked `keeps_connections: true` fit between surrounding rides, including
  walking and minimum transfer times. The requested departure constrains the first ride in a
  departure search. The requested arrival constrains the last ride with `arrive_by`.
- The core selects up to 3 fitting departures closest to the original departure. For the
  last transit leg it excludes options if another departs no earlier and reaches the
  destination no later.
- It also includes the later departure that allows the earliest onward travel, if available
  and not already listed. This extra entry may bring the total above three. If it misses
  a connection or the arrival deadline, `keeps_connections: false` shows the consequence
  of missing the original departure.
- `walk_before_s` gives the time from the previous ride's alighting stop or the origin to
  the alternative's boarding stop. `walk_after_s` gives the time from its alighting stop to
  the next boarding stop or the destination. These durations reflect the alternative's
  stops and exclude the minimum transfer time. The traveller catches the alternative if it
  departs at least `walk_before_s` after the arrival of the previous ride or, for the first
  ride, after leaving the origin. The core lists only alternatives that also leave the
  minimum transfer time after a previous ride.
- Each departure appears once. The original departure never appears. The core matches the
  same trip instance, or the same route (`route_id`), stops, times and train number if
  present. It also matches versions of a train with the same `trip_short_name` and
  departures at most 2 minutes apart at the same station (1 km tolerance).

The core uses only trips examined during the search, with the best available times and
excluding canceled trips. Near the end of the available schedule window the list may omit
later departures or include a slower service than the next available one.

**Tight connections.** The core sets `tight_change: true` on the transit leg after a risky
transfer and omits the flag otherwise. Both conditions must hold.

- After the transfer walk, the remaining time is less than one fifteenth of total time on
  public transport. The core rounds the threshold down to whole seconds and limits it to
  between 2 and 5 minutes.
- The earliest onward arrival using a later departure would be more than 30 minutes later. If
  the core has found no later departure, the condition holds when its schedule window extends
  more than 30 minutes beyond the onward arrival of this ride.

**Navigation steps.** Set `walk_steps` to request structured `steps` for walking legs and
legs on the traveller's own bicycle or kick scooter. The client supplies the wording.
The first step is `depart` and the last is `arrive`. The sum of
the step distances (`distance_m`) equals the leg distance. Each `start_index` identifies the
point in the leg's `geometry` where the step begins.

The core inserts intermediate steps at decision points and features along the route.

- `turn` indicates a turn with another available path, a fork or a street corner. The core
  ignores bends without a choice and lateral shifts of less than 10 m unless another path
  continues more directly ahead.
- `continue` marks the start of a named street that the route follows for at least 40 m.
  Clients display the optional `direction` without prompting the traveller to turn.
- `cross` indicates a crossing of `crossed_street`, with `traffic_lights` where applicable.
  The core omits this step when the route continues straight along the same street past a
  side street or merely moves from the centre of a street to its edge.
- `roundabout` directs the traveller through a roundabout onto the street identified by the
  step.
- `stairs`, `elevator`, `bridge` and `underpass` identify features on the route. Pedestrian
  bridges and underpasses include stairs at either end. If a named street follows, its
  `continue` or `turn` step begins at the exit.

The `direction` describes the turn at the start of the step. Values include `straight`,
`slight_left`, `left`, `sharp_left` and the corresponding right turns. For `arrive` it
indicates which side the destination is on. For `depart` it is `null`. Derive the initial
heading from the geometry.

The `way` field classifies the path as `street`, `pedestrian_street`, `square`, `footway`
(including pavements and crossings), `cycleway`, `path` or `steps`. It is `null` for
`arrive` and for a `depart` step that only connects the origin to the next step.

The `name` is the path name or `null` if unknown. The `name_source` value `way` indicates
the path's own name. The value `street_alongside` indicates a name taken from an adjacent
street, as for most unnamed pavements. Future versions may extend `maneuver` and `way`. For
an unfamiliar value, display the `name` and continue along the geometry.

**Shared vehicle legs.** A shared vehicle ride uses the vehicle's `mode` and the fields of a
walking leg. Only a shared vehicle leg includes `rental`. The `rental` object identifies the
system and vehicle through `system_id`, `system_name`, `mode` and `vehicle_id` (`null` for
station pickups). It also includes `type_name`, `motorized`, `range_m`, the links
`android_url`, `ios_url` and `web_url`, and the operator's description of the `price`.
Unspecified details are `null`.

The leg begins when the traveller reaches the vehicle and ends on return, including pickup
and return time. At stations, `from` and `to` include the station name and `station_id`. For
on-street locations the `name` is empty, including on adjacent walking legs.

**Shared vehicle selection.**

- For each requested mode in `sharing_modes`, the core offers the fastest eligible
  door-to-door option. This consists of a walk, a ride and a walk, omitting zero-length
  walks. It leaves at the requested time or arrives then with `arrive_by`. It must save at
  least 5 minutes over walking, meet the mode's duration limits (section 5) and cover at least half
  the distance by vehicle.
- A transit itinerary may replace the access walk, egress walk or both with a shared vehicle
  trip. The `max_access_m` limit and minimum door-to-door ride duration do not apply. The
  core uses the fastest vehicle across the requested modes. It searches for these itineraries
  only from the requested time and adds no later departures (earlier arrivals with
  `arrive_by`).
- Compared with every transit option using walks instead, the combined itinerary must save
  at least 5 minutes through later departure and earlier arrival, plus 2 minutes per
  additional transfer. It must also be at least 5 minutes shorter than the direct walk.
  Compared with door-to-door travel by the same mode, the sum of total travel time and
  riding time must decrease by at least 10 minutes.
- The traveller must return the vehicle at a station with a free dock or, where the operator
  permits on-street returns, outside restricted return zones. A ride cannot cross a
  prohibited area or exceed the vehicle's range.
- When direct, access or egress travel starts within 30 minutes of the current time, the
  core uses current on-street vehicles, station vehicle counts and free dock counts. For
  trips outside this interval it considers only pickups at stations, regardless of current
  availability. The return rule of the vehicle type still applies. The journey starts as
  late as the first transit departure allows, so a long wait may defer vehicle pickup.

**Itineraries using the traveller's own vehicle.** Only these itineraries include
`vehicle_use`. They are additional to the standard `max_itineraries` limit and follow the
same sort order. The core can return one `whole_way` itinerary and up to `max_itineraries`
transit itineraries each for `park` and `on_board`. It uses the same rules to fill remaining
slots with later departures (earlier arrivals with `arrive_by`). Other results remain those
of a request without `own_vehicle`. An itinerary cannot combine a shared vehicle with the
traveller's vehicle or combine two uses of the latter.

A leg on the traveller's own vehicle uses the vehicle's `mode` and the fields of a walking
leg. Only these legs include `own_vehicle`. They omit `rental`.

- `take_s` and `leave_s` give the seconds before and after movement, respectively. They
  cover unlocking or entering the vehicle, parking and locking it, or leaving and accessing
  platforms with a bicycle.
- `pushed` lists sections where the traveller pushes a bicycle or kick scooter. Each section
  gives the indices of its first and last points in `geometry`.
- Vehicle legs contribute nothing to `walk_distance_m`. As with shared vehicles, travel
  times exclude traffic and gradients.

**Dismounting.** Travellers must push bicycles and kick scooters, whether shared or their
own, where riding is prohibited, including on ways tagged `bicycle=no`. Stairs permit
pushing only with `bicycle=dismount`. Pushing is prohibited on ways tagged
`bicycle:pushing=no` and in areas defined by `TM_NO_BICYCLES_FILE` (1.2). Travellers cannot
start or end a journey in such an area with their own bicycle or kick scooter. They may take
one on a ferry that calls there.

**Direct travel (`whole_way`).** The vehicle leg connects origin and destination at the
requested time. It must meet the duration limit (section 5) and save at least 2 minutes over
walking. With `parked_at`, the traveller first walks at most `max_access_m` to the vehicle.
The time saving requirement then does not apply.

**Parking and retrieval (`park`).** On an outbound journey, the traveller rides or drives
from the origin to a parking facility, walks to a nearby stop and continues by public
transport.

With `parked_at` the order reverses. The traveller takes public transport to a stop within
`max_access_m` walking distance of the vehicle, walks to it and continues by vehicle to the
destination. The core does not compare these results with itineraries that leave the vehicle
behind. To plan a trip solely to retrieve a vehicle, specify the same location for `from`
and `to`.

If the origin is within `max_access_m` walking distance of the vehicle, the core can offer
one additional itinerary without public transport, including for a car. The traveller walks
to the vehicle at the requested time and continues by vehicle. The core omits this option if
`whole_way` already covers it. It also excludes transit options that take as long or longer.
With a bicycle or kick scooter, a transit option must be at least 10 minutes shorter than
this walk and ride, unless the ride exceeds the limit for door-to-door travel (section 5).

Without `parked_at`, the following selection rules apply.

- Compared with each itinerary without a shared vehicle or the traveller's own vehicle,
  parking must save at least 5 minutes through later departure and earlier arrival, plus 2
  minutes per extra transfer. The itinerary must also be at least 5 minutes shorter than the
  direct walk.
- For bicycles and kick scooters, the sum of total travel time and riding time must decrease
  by at least 10 minutes compared with riding the entire route, even if the request omits
  that option.
- If the first parking search finds itineraries but none qualifies, the core retries with
  access durations limited to half of `max_ride_s`. A shorter ride may qualify even when a
  longer ride with an earlier arrival does not.
- A car park must be at least one third of the straight-line origin-to-destination distance
  from the destination and no further from the origin than the destination is. These bounds
  prevent traffic-free driving estimates from favouring a drive into or beyond the city
  centre followed by a single metro stop.

**Parking facilities.** The parking location includes `parking` and a `name` if available.
The `kind` determines where a traveller may park.

- `bicycle_parking` is mapped bicycle parking near any stop.
- `park_and_ride` is a designated park and ride facility near any stop.
- `car_park` is a public car park beside a rail or metro station without a park and ride
  designation.
- `none_known` indicates a rail, metro or ferry stop without nearby mapped bicycle parking.
  The core still allows bicycle parking there and uses the stop's name, IDs and coordinates.
  The traveller must find a suitable place to lock the bicycle.

Bicycles and kick scooters may use `bicycle_parking` or the `none_known` fallback. Cars may use
`park_and_ride` or `car_park`. The core excludes private parking, on-street parking and
parking with a maximum stay shorter than a day. It excludes customer-only parking except at
`park_and_ride` facilities, where passengers are the customers.

Unknown values of `covered`, `supervised`, `fee`, `capacity` and `opening_hours` are `null`.
This indicates missing information. Capacity counts all spaces, including occupied spaces.
Opening hours use OpenStreetMap syntax. Treat `parking_id` as opaque. It is `null` for
`none_known`. With `parked_at`, the core includes `parking` if it recognises the
`parking_id`. Otherwise the location has an empty `name`.

**Bicycle carriage (`on_board`).** Every transit ride and all its `alternatives` must permit
bicycles. For access, egress and transfers, the traveller cycles when faster or pushes the
bicycle on a walking leg that counts towards the walking total. Between rides, the cycling
limit is the lower of 15 minutes and `max_ride_s`. The core does not compare these
itineraries with those that leave the bicycle behind. They must save at least 10 minutes in
combined travel and riding time compared with cycling the whole route, as for `park`.

**Interactions with other options.**

- The core offers departures beyond the search window for `park` and `on_board` only when no
  other itinerary qualifies, as for standard itineraries.
- Regardless of the request, `bicycles: true` on a transit leg indicates explicit timetable
  permission for an unfolded bicycle. The core omits the flag for a prohibition or missing
  information.
- With `own_vehicle`, the usual rules for `max_transfers`, `avoid_modes`, `search_window_s`
  and `arrive_by` apply. The core computes vehicle routes from the supplied coordinates even
  with `from_place` or `to_place`. Member stops require no access or egress leg by vehicle.
  For `alternatives`, `walk_before_s` and `walk_after_s` include travel by vehicle and
  parking time.

**Timing and warnings.**

- `timing.total_ms` measures elapsed planning time, excluding the initial queue wait.
  `graph_ms` sums elapsed times for all graph calls and `graph_calls` counts those calls.
  Cache hits do not count.
- Within `timing`, `graph_wall_ms` measures time waiting for graphs. For concurrent searches,
  the core reports the largest of their individual wait totals. Overlapping calls can make
  this value smaller than `graph_ms`. The `rounds` field counts RAPTOR rounds
  scanned.
- `graphs` includes one entry per graph selected for the plan. The core does not query
  unlisted graphs. Each entry gives the graph's `role`, `status`, call count (`calls`) and
  cumulative time (`ms`).
- An `endpoint` graph has a stop within walking or vehicle range of the origin or
  destination, or in one of the requested places. A `bridge` graph lies in the corridor and
  connects to an endpoint graph. Possible statuses are `used`, `no_service`, `out_of_range`
  and `failed`.
- `warnings` lists non-fatal problems and is normally `[]`. Each entry includes a
  `code`, `graph_id` and message. A `graph_unavailable` warning indicates a failure or
  timeout. If only `trip-segments` fails, the core keeps the graph's legs with straight
  lines between stops and no real-time details. Other failures exclude the graph. If all
  graphs queried by the standard search fail, including during segment retrieval, the core
  returns 502 (1.1). A failure confined to an additional parking or bicycle carriage search
  can remove those options without failing the standard search. A `graph_out_of_range`
  warning indicates that the requested date falls outside the graph's validity period.

The timing values in the next two examples illustrate the response format. The ACTV
example was published on 16 December 2026 in commit 892bf70d and the Trenitalia Veneto
example on 24 December 2026 in commit b3efe2cf. Neither records the hardware or build
used for the timings.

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

This `own_vehicle` example shows two itineraries, the first with the bicycle on board and the
second with the bicycle parked at the station. The example leaves the `intermediate_stops`
lists empty.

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

The following error response uses an origin in the Adriatic.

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

The core returns transit stops within a map bounding box from its in-memory index, without
querying any graph.

- `bbox=min_lon,min_lat,max_lon,max_lat` is required. Bounds are inclusive, as in 2.3.
- The optional `graph_id` restricts the result to one graph (`feeds[].feed_id` in `/info`).

The response includes all matching stops, even those without a link to the street network.
Each stop's `feed_id` identifies its graph. The core sorts by `feed_id`, then `stop_id`.

A missing, malformed or inverted `bbox` or an unknown `graph_id` returns 400
`invalid_request`. Without an active planner the core returns 503 `not_ready`.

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

A graph configured with `TM_REGISTER_URL` registers with the core. The core retrieves
`/v1/feed`, `/v1/stops` and `/v1/routes` from the graph and builds a new planner alongside
the active one. It reuses the street network, links stops, computes transfers and builds
graph adjacency lists. The core switches planners atomically. Each request uses the planner
it started with. See [Planner generations and hot reload](internals/hot-reload.md).

The registry exists only in memory. Graphs repeat registration as a heartbeat, so the core
rediscovers them after a restart. Regardless of token configuration, the core polls
`/v1/feed` on each static graph every 10 s and reloads any graph whose timetable version
changes.

**Authentication and availability.** The three admin endpoints require a non-empty
`TM_REGISTER_TOKEN` on the core. Otherwise they return 404 `not_found` like unknown paths.
Every request must include `Authorization: Bearer <token>` or the core returns 401
`unauthorized`. These endpoints remain available during startup without returning 503. The
core applies queued changes to the first planner once the street network is available.

**`POST /admin/graphs`.** The core ignores unknown fields in the request body.

<!-- example: core.admin.register.request -->
```json
{
  "feed_id": "mom-treviso",
  "url": "http://127.0.0.1:8082",
  "feed_version": "a1b2c3d4e5f6"
}
```

The core validates a registration in the following order.

1. Check the body structure. The `feed_id` must be a slug as in `TM_GRAPHS`. The `url` must
   be an `http://` or `https://` base URL. The core strips a trailing `/`. Validation
   failures return 400 `invalid_request`.
2. Call `GET {url}/v1/feed` with the graph timeout (5 s). No response or a non-2xx response
   returns 502 `graph_unavailable`. A `feed_id` or `feed_version` that differs from the
   request body returns 400 `invalid_request`.
3. Look up the registry entry by `feed_id`.

The registry determines the response as follows.

- For an unknown ID, create a `registered` entry in the `pending` state and return 202.
- For the same `url` and `feed_version` on an `active` or `pending` entry, record a
  heartbeat, update `last_seen` and return 200 with the current status.
- For the same `url` on a `failed` or `unavailable` entry, retry the load, set the state to
  `pending` and return 202. This allows an optional static graph to register after missing
  the startup deadline.
- For the same `url` with a new `feed_version`, queue a reload, set the state to `pending`
  and return 202.
- For a different `url`, call `GET {old url}/v1/feed`. If the previous URL still serves the
  same `feed_id`, return 409 `conflict`. Otherwise, replace the URL, set the state to
  `pending` and return 202. Static entries retain `source: "static"`.

The core rebuilds the planner in the background and batches changes received within 500 ms
into one rebuild.

<!-- example: core.admin.register.response -->
```json
{
  "feed_id": "mom-treviso",
  "status": "pending",
  "graphs_version": 3
}
```

The response `status` is `pending` while a rebuild is queued or running. The registration
that queued the rebuild returns 202. A subsequent heartbeat during the rebuild returns 200.
An `active` response (200) indicates that the active planner includes the graph at the
requested URL and version.

`graphs_version` identifies the active planner generation. It starts at 0 before the first
build and increases by +1 at each swap. To wait for a graph, poll `GET /admin/graphs` until
its entry is `active`.

**`GET /admin/graphs`.** The core lists all known graphs in planner order, first static
graphs in configuration order and then registered graphs in order of first registration.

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

- `source` is `static` for configured graphs or `registered` for dynamic registrations.
- `state` is `pending`, `active`, `failed` or `unavailable`. If the last snapshot retrieval
  or build failed, `error` explains why. The active planner remains unchanged and the next
  registration retries the operation. An optional static graph that missed the startup
  deadline is unavailable.
- `feed_version` identifies the snapshot in use or being fetched. It is `null` before the
  first response. `registered_at` records the first registration and is `null` for static
  graphs. `last_seen` records the last successful registration, heartbeat or snapshot
  retrieval (RFC 3339, UTC).
- `error` gives the reason for a failure or a warning for an `active` entry, such as
  `"no stop linked to the street network"`. The core accepts a feed outside the street
  network but cannot route through its stops. The network remains fixed for the lifetime of
  the core.

**`DELETE /admin/graphs/{feed_id}`.** The core removes a registered graph, returns 202 with
a `core.admin.register.response` body (`status` set to `pending`) and rebuilds the planner
without the graph. An unknown `feed_id` returns 404 `not_found`. Removing a static graph
returns 409 `conflict`.

Removing the last graph leaves the core without a planner. The `/health` status returns to
`"loading"` and planner-dependent endpoints return 503 `not_ready` until the core
incorporates a new graph. The `graphs_version` counter still increases.

Graphs unregister on clean shutdown. A graph that terminates without unregistering remains
in the registry. The core excludes it from affected searches with a `graph_unavailable`
warning (3.3).

<!-- example: core.admin.error -->
```json
{
  "error": {
    "code": "conflict",
    "message": "graph mom-treviso is already served by http://127.0.0.1:8082"
  }
}
```

**Graph configuration.** Registration is optional for `tm-graph`. Without a
registration URL (`TM_REGISTER_URL` or the corresponding flag), the graph does not register.

| Flag | Environment variable | Default | Meaning |
| --- | --- | --- | --- |
| `--register-url URL[,URL..]` | `TM_REGISTER_URL` | unset | Base URLs of the cores to register with. |
| `--advertise-url URL` | `TM_ADVERTISE_URL` | Listen address | Base URL sent as `url`. Defaults to `http://HOST:PORT` from the listen address, substituting `127.0.0.1` for `0.0.0.0` or `[::]`. |
| `--register-interval-s N` | `TM_REGISTER_INTERVAL_S` | `30` | Heartbeat interval in seconds (1..=3600). |
| | `TM_REGISTER_TOKEN` | unset | Bearer token, available only through the environment. |

The graph registers after loading its feed and repeats the `POST` at each heartbeat
interval. Network errors and 5xx responses trigger exponential backoff (1, 2, 4 s and so on,
capped at the heartbeat interval). The graph logs 4xx responses as errors and retries at the
heartbeat interval. Registration failures never stop the graph.

On SIGINT or SIGTERM, the graph attempts `DELETE /admin/graphs/{feed_id}` with a 2 s timeout
for each core that accepted registration. A subsequent 4xx response revokes that acceptance.
A timeout or 5xx response preserves it.

### 3.6 gRPC API

The core serves the `transitmesh.v1` package on the same port as its HTTP API. The
definitions and comments in [`proto/transitmesh/v1/`](../proto/transitmesh/v1/) are
normative for this API.

- [`planner.proto`](../proto/transitmesh/v1/planner.proto) defines `PlannerService`. The
  validation rules and behaviour of `Plan` and `GetInfo` match `POST /plan` (3.3) and
  `GET /info` (3.2). This section also specifies `PlanRoundTrip` and `RefreshItinerary`.
- [`mobility.proto`](../proto/transitmesh/v1/mobility.proto) defines `MobilityService` for
  timetable queries. The core serves stop and route lists from memory. It queries graphs for
  trips and stop timetables (2.8 to 2.10). For `ListDepartures`, it queries each relevant
  graph once, in parallel (2.14). The in-memory place index supports `SearchStops` by name,
  `ListPlacesInBbox` by area and `GetPlaces` by member stop.
- [`sharing.proto`](../proto/transitmesh/v1/sharing.proto) defines `SharingService` for the
  systems in `TM_SHARING_FILE` (1.2). The core serves these requests from memory even while
  the planner loads.
- [`realtime.proto`](../proto/transitmesh/v1/realtime.proto) defines `RealtimeService` for
  alerts and vehicle positions. The core queries graphs on demand (2.12, 2.13). It reuses
  responses for up to 10 seconds while the graph URL, feed ID and timetable version remain
  unchanged.
- [`common.proto`](../proto/transitmesh/v1/common.proto) defines shared messages.

Unlike the JSON API, gRPC consistently uses `feed_id` for the graph ID. Leg geometry is an
encoded polyline with precision 5. The leg's `route` also includes `feed_id`, `mode` and
`route_type`.

**Pagination.** Lists spanning several feeds normally visit graphs in `feed_id` order and
fill pages across graphs. Treat `page_token` as opaque. Tokens remain valid across planner
rebuilds. With unchanged feeds, pagination neither repeats nor omits items. If an updated
feed no longer lists the previous page's last trip on the requested route, `ListRouteTrips`
rejects the token with `INVALID_ARGUMENT`. Restart at the first page.

If a graph needed to fill a page fails, the call returns `UNAVAILABLE`. Clients may retry
the same request later. The exception is an all-feed query to `RealtimeService`, which omits
unresponsive graphs.

**Identifiers and partial results.**

- An unknown stop, route or trip normally returns `NOT_FOUND`. An unknown `feed_id` also
  returns that status for `GetStop`, `GetTrip` and `ListRouteTrips`. Other feed filters
  return `INVALID_ARGUMENT` for an unknown feed. A required feed, stop, route or trip ID that
  is empty or longer than 1024 bytes also returns `INVALID_ARGUMENT`. This includes the
  `trip_id` of a ride in `RefreshItinerary` and of `on_board` in `Plan`.
- Methods accepting lists of stops tolerate unknown feeds and stops so clients can reuse
  saved references.
- `ListDepartures` tolerates graph failures. Like `Plan`, it includes `warnings` for
  unavailable feeds and feeds whose timetables exclude the date of `from`. The core still
  queries out-of-range feeds because service from the previous night may extend into that
  day. If a stop occurs more than once in the request, only its first occurrence receives
  departures.

**Duplicate departures.** Both `ListDepartures` and `GetStop` apply the duplicate rules in
2.6 within a feed.

**Duplicate trains.** In `ListDepartures`, the core also compares different trips
representing the same train, within or across feeds. All of the following conditions must
hold.

- Both trips have the same `trip_short_name`. This excludes added trips and modes other than
  trains.
- Scheduled departures are at most 2 minutes apart, regardless of service dates and delays.
- The departure stops are at most 1 km apart.
- One trip terminates within 1 km of a subsequent stop of the other trip. A feed may
  therefore describe only the section up to a border. Portions of a train that divide en
  route remain separate when they serve different destinations.
- Either both departures have the same cancellation status, or they come from different
  feeds and the other feed has only scheduled data for the non-canceled departure. The core
  lists both versions if one feed cancels one trip and operates another, or one feed reports
  a cancellation and another supplies a prediction.

The core retains the preferred departure at its own stop. In order of precedence, it prefers
real-time data (`REALTIME_STATE_UPDATED` or `REALTIME_STATE_CANCELED`), more remaining
stops, a `headsign` and finally the lowest `feed_id` and `trip_id` in sort order. It drops
a duplicate's route if no other listed departure uses it, but retains its alerts. The
comparison covers only the requested stops and time window. Each graph applies
`max_per_line` before the comparison, so a suppressed departure still counts towards that
feed's limit.

**Shared vehicle lists.** Pagination follows `system_id` order. An unknown system or a mode
other than a shared vehicle mode returns `INVALID_ARGUMENT`. Without a `bbox`, queries cover
all locations. Rentals and returns between pages can cause omissions but never duplicates.

The core excludes reserved or disabled vehicles and vehicles in zones that prohibit pickup.
It counts docked vehicles only at their station. If a system stops responding, the core
retains its last snapshot for ten minutes or three times the document's `ttl`, whichever is
longer. After that, the system remains listed without vehicles or stations.

**Round trips.** The gRPC-only `PlanRoundTrip` method takes a required `outbound`
(`PlanRequest`) and a positive `minimum_stay_s`. The traveller starts at the origin
with any private vehicle. The core rejects `on_board` and `own_vehicle.parked_at`
with `INVALID_ARGUMENT`. The departure time or arrival deadline applies to the outbound
journey. For the return, the core swaps the coordinates and places and searches forward
with the same travel preferences, including the transfer limit for each direction.

The earliest return departure is the outbound itinerary's arrival plus the minimum stay
in elapsed seconds. Both times include the walks at the destination. For example, an
arrival at 17:30 and a stay of 9,000 seconds allow the traveller to leave at 20:00.
If the walk to the stop takes six minutes, the first usable bus departs at 20:06.
Compare timestamps as instants, including across midnight and changes in UTC offset.
Each return search window starts when the minimum stay ends. The next-departure rule
in 3.3 applies when the window contains no option.

The core ranks [complete round trips](internals/search.md#round-trips). Each group
contains one outbound journey and at least one compatible return. The first return
is the recommendation for that group. `max_itineraries` limits the number of groups
and, separately, the number of returns in each group, including vehicle options.
An outbound journey without a private vehicle can only have returns without it.
If the traveller parks, each return retrieves the vehicle at the same coordinates
and uses the same `parking_id` when available. A vehicle taken to the destination
can travel back the whole way or on board, subject to the requested uses.

With empty `groups`, `outbound_found` distinguishes a search that found no compatible
return from one that found no outbound journey. Check `warnings` before concluding
that there is no service. They cover both directions and can indicate incomplete
results. If a return search fails with `graph_unavailable` or `date_out_of_range`,
the core keeps complete groups from other searches and reports the failure as a
warning without a `feed_id`. If no complete group remains, the call returns the error.

To replan just the return after an outbound delay, use `Plan` with the reversed
endpoints and the revised earliest departure. For a parked vehicle, copy the parking
location from the end of the outbound vehicle leg. Keep only results that bring back
the vehicle used on the outbound journey. The core retains no round-trip state.

**Refreshing an itinerary.** The gRPC-only `RefreshItinerary` method updates a selected
itinerary without a new journey search. Send the remaining rides in order, copying each
leg's `feed_id`, `trip_id`, `service_date`, `from_index` and `to_index`. Include the travel
time in seconds after each ride.

The client may send the destination. It never sends the traveller's current position. Supply
`ready_at` as the time the traveller can reach the first boarding stop. Omit it if the
traveller is already on board. Once the traveller reaches the stop, keep sending the actual
arrival time there. Replacing it with the current time could mark a delayed bus without
real-time data as missed once its scheduled departure passes.

**Ride status.** The response contains one entry per ride in request order, including
failures.

- If the trip has no service on the given date (2.9) or its stop sequence no longer matches
  the specified calls, the ride is `STATE_UNKNOWN`. If the graph is unavailable or absent
  from the current planner, the ride is `STATE_UNAVAILABLE`. Neither condition fails the
  call.
- Ride updates include predictions and alerts as in a new plan. A vehicle appears only if
  both its trip and service date match.
- A prediction at any stop on the ride suffices for `STATE_LIVE`. A planned leg is `updated`
  only for an update at the boarding or alighting stop. If only intermediate stops have
  predictions, `departure` and `arrival` remain scheduled. Check each stop's
  `realtime_state`.
- When no real-time information is available, the core uses the timetable. The
  `STATE_SCHEDULED` value does not confirm that the vehicle is on time. A ride may revert
  from `STATE_LIVE` to `STATE_SCHEDULED` when predictions expire (2.11), at most 10 minutes
  after the last response containing those predictions. Transfer calculations then use
  scheduled times for a ride in `STATE_SCHEDULED`. The core retains no itinerary state
  between calls. A client tracking a traveller on board should retain the last live times.
- If the platform changes, the stop includes the new platform's `name` and, if available,
  its `code` alongside its `stop_id`. The core still uses the travel times from the request,
  including in `spare_s`.
- Predictions often stop after a vehicle passes a stop. The graph retains the last
  predictions for that stop. If the vehicle is still approaching, its arrival cannot precede
  the relevant position measurement (2.11).

**Transfer assessment.** The core subtracts the time the traveller reaches the boarding stop
from the ride's departure to obtain `spare_s`. For the first ride it uses `ready_at`. For
subsequent rides it adds the supplied travel time to the preceding ride's arrival.

- A value below 0 yields `VERDICT_LOST`.
- A non-negative value yields `VERDICT_TIGHT` if it falls below the minimum transfer time
  (section 5) or meets the `tight_change` criteria (3.3), using total time on the requested rides.
- A ride is **unusable** if it is `STATE_UNKNOWN`, `STATE_UNAVAILABLE` or `STATE_CANCELED`, or
  if the vehicle skips the boarding or alighting stop. A skipped boarding stop does not
  invalidate the first ride if the traveller is already on board.
- The core omits `change` if the ride or the preceding ride is unusable. It also omits
  `change` for the first ride if the traveller is already on board.
- The core returns the destination arrival only when all rides are usable and no connection
  is lost. It adds the final travel time to the last ride's arrival.

**Alternative departures on refresh.** Section 3.3 governs selection between the ride's
boarding and alighting places. A canceled or missed ride may have alternatives.

- The traveller must be able to reach the boarding stop. The core uses `ready_at` or the
  best available arrival of the preceding ride plus the transfer walk. It excludes
  departures that have already passed.
- The combined schedule window extends two hours beyond the latest arrival or boarding
  readiness time among rides considered for alternatives, subject to the 36 h graph window
  limit (2.6).
- The core returns no alternatives for a ride already in progress, a ride in `STATE_UNKNOWN`
  or `STATE_UNAVAILABLE`, a ride following an unusable ride, or a ride departing more than 24
  hours before or after the traveller can reach its boarding stop.
- After a missed connection, alternatives for the following ride assume the traveller still
  caught the missed ride. Refresh again with the ride actually taken. If the next ride is
  unusable, no alternative preserves the connection (`keeps_connections`).

**Reaching an alternative.** For the first ride, `walk_before_s` starts at the original
boarding stop at `ready_at` because the core lacks the origin. For later rides, it starts at
the previous alighting stop. Allow at least `walk_before_s` from the previous `arrival`,
from `ready_at` for the first ride or from the current time if later.

After a ride the core also reserves the minimum transfer time (section 5), or the remaining part of
that time if the traveller has reached the stop. If the traveller is still aboard the
preceding ride (`ready_at` absent) after its predicted arrival, the earliest possible
alighting time is now. Otherwise the core assumes the traveller is walking to the boarding
stop or waiting there. In that case `walk_before_s` covers the remaining walk. For another
boarding stop, the core compares continuing via the planned boarding stop with backtracking
via the previous alighting stop and takes the shorter route.

**Destination.** The optional `to` and `to_place` follow 3.3. Clients may supply either
independently. For a final alternative alighting at another stop, `walk_after_s` covers the
walk to the destination. It is 0 for a stop in the destination place unless the traveller
must retrieve a vehicle. If no destination is specified or the walk exceeds 5 km, the core
routes via the original alighting stop. It also uses that route if faster, since the
original `walk_after_s` may include shared vehicle travel.
The reported `arrival` always uses the client's travel time after the original ride.

**Options.** The rules in 3.3 for `avoid_modes` and `walk_speed_mps` apply to alternatives.
The core excludes the specified modes and uses the requested speed for walks to other stops.
These options leave the requested rides and their `walk_after_s` values unchanged. The tight
connection check considers only permitted modes.

**The traveller's own vehicle.** Apply the rules in 3.3 to `own_vehicle` with exactly one
use matching the itinerary's `vehicle_use`. Only `park` and `on_board` are valid. Other
combinations return `INVALID_ARGUMENT` (the equivalent of HTTP 400). A journey without a
transit leg, including a walk to retrieve a nearby vehicle followed by a drive home, has
no rides to refresh.

- With `on_board`, alternatives must allow bicycles. Travel times between stops and to `to`
  account for the bicycle.
- With `park` and `parked_at`, `walk_after_s` for an alternative to the last ride includes
  the walk to the parked vehicle and the vehicle leg to `to`, even from a stop in
  `to_place`. Without `parked_at`, the vehicle remains parked and has no effect on the
  refresh.
- The core always preserves the supplied `walk_after_s` for the original rides, including
  any travel by vehicle.

**Snapshot and privacy.** Each ride uses the current real-time snapshot for its trip query
(2.11). The core logs neither rides nor the destination.

**Place membership.** `SearchStops`, `ListPlacesInBbox` and `GetPlaces` return places. Stops
sharing a `parent_station` within a feed belong to the same place. Across or within feeds,
the core also groups stops under the following rules.

- Matching names qualify within 300 m of the main stop.
- If both stops are stations, one name may contain all the words of the other. Rail service
  or a station marker (`Stazione`, `F.S.`, `Ferrovia`, `Metro`, `M1`) identifies a station.
  The distance limit rises to 400 m if either station has rail service.
- Airport names (`Aeroporto`, `Airport`, `Flughafen`) qualify within 500 m regardless of
  other words, as in `Aeroporto Marco Polo` and `Venezia Aeroporto`. Names such as
  `Via Aeroporto`, `Bivio Aeroporto` and `Aeroporto Militare` do not identify airports.
- Bus station names (`Autostazione`, `Terminal`, `Movicentro`, `Centro Intermodale`,
  `Bus Station`) qualify within 130 m. The same limit applies if a bus station name contains
  the other name, as in `Arezzo Terminal` and `Arezzo`.

Name comparisons ignore case, accents, word order, station markers and trailing platform
codes (`C4`, `"B"`).

A place normally takes its main stop's name. Airports and bus stations use the railway
station name when available, otherwise the most common name among member stops. An English
name is a fallback only.

**Locality and search ranking.** The `locality` field gives the Italian name of the
municipality (*comune*) containing the main stop. The core omits it outside Italy, at sea,
in municipalities cut by the OSM extract boundary and when municipal boundaries are
unavailable (1.2).

`SearchStops` matches words in place and municipality names, including localised
municipality names such as `Bozen`.

- Words found only in the municipality name rank lower. For `rovereto`, the station and
  other places named Rovereto precede the remaining places in the municipality.
- A complete place name combined with its municipality counts as an exact match. For
  example, `duomo milano` ranks Milan's `Duomo` first.
- An exact municipality name normally ranks a place in that municipality first. For example,
  `bologna` ranks Bologna Centrale ahead of the Bologna metro station in Rome. With `near` in
  Rome the metro station ranks first. For complete query words, places less than 10 km from
  `near` take precedence over otherwise comparable distant matches, including stations.
- For a more distant municipality, the largest station outranks the nearest. Incomplete
  words favour large stations regardless of location. The core treats a final word of one or
  two letters as complete.

Both `SearchStops` and `ListPlacesInBbox` return the `unavailable_feeds` list from `GetInfo`
(`unavailable_graphs` in 3.2). A missing place may belong to one of these feeds.

**Place references and pagination.** A place has no permanent ID because feed updates may
change membership. The first entry in `stops` is the main stop and supplies the coordinates.
Use `GetPlaces` with any member stop to resolve the place again. A plan may use that stop as
`from_place` or `to_place` (3.3).

`ListPlacesInBbox` orders places independently of `feed_id`. Rail and metro stations precede
other places. Within each group, the core sorts by descending route count and then by main
stop. This places major railway stations on the first page even in areas with large bus
interchanges. The `page_token` preserves the sort key across rebuilds. A place may appear
twice or disappear between pages if its route count changes or it gains or loses rail
service.

**Transport and limits.**

| Client | Protocol |
| --- | --- |
| Native | gRPC over cleartext HTTP/2 with prior knowledge (h2c). Messages may use gzip compression. |
| Browser | gRPC-web over HTTP/1.1 or HTTP/2 from any origin (CORS). |

The core treats requests whose `content-type` begins with `application/grpc` as gRPC calls.
An unknown service or method returns `UNIMPLEMENTED`. Server reflection
(`grpc.reflection.v1`) is enabled.

Each HTTP/2 connection supports at most 16 concurrent requests
(`SETTINGS_MAX_CONCURRENT_STREAMS`). Clients queue excess requests or open additional
connections for greater concurrency.

The core closes a connection if the client accepts no bytes during a write for 120 seconds
or fails to complete the next HTTP/1.1 request headers within that period. If an HTTP/2
client sends nothing for 60 seconds, the core sends a PING and closes the connection unless
the client answers within another 60 seconds. An HTTP/2 client that answers PINGs while
leaving responses unread retains its connection. The core holds at most 16 responses in
memory for that connection. The concurrency limit and these timeouts also apply to the JSON
API.

The request message limit is 64 KiB after decompression. Oversized messages return
`OUT_OF_RANGE` if uncompressed or `RESOURCE_EXHAUSTED` if compressed.

The core stops a call when its `grpc-timeout` expires and returns `DEADLINE_EXCEEDED`. A
`Plan` call has a maximum duration of 30 seconds even if the client specifies a longer
deadline.

**Errors.** Application errors carry the first 500 characters of the JSON API's `message` and
report its `code` (1.1) in the `tm-error-code` metadata.

| gRPC status | `tm-error-code` |
| --- | --- |
| `INVALID_ARGUMENT` | `invalid_request` |
| `NOT_FOUND` | `not_found` |
| `FAILED_PRECONDITION` | `outside_coverage`, `date_out_of_range` |
| `RESOURCE_EXHAUSTED` | `payload_too_large` or `too_many_requests`. The latter includes the delay in seconds in `retry-after` metadata. |
| `DEADLINE_EXCEEDED` | `timeout` |
| `UNAVAILABLE` | `not_ready`, `graph_unavailable` |
| `INTERNAL` | `internal` |

Errors from the gRPC layer itself carry no `tm-error-code`. Examples include
`UNIMPLEMENTED`, an expired `grpc-timeout` and oversized or undecodable messages.

## 4. How the core queries graphs (non-normative)

The core queries graphs in parallel at each stage. At startup it contacts all configured
graphs. For a plan it contacts only the selected graphs. The usual search requires at most
one `patterns-by-stops` call per graph per round, followed by one `trip-segments` batch per
graph. See [Journey search](internals/search.md) for details.

**Startup.** The core loads the street network and graph snapshots in parallel.

- Fetch `GET /v1/feed` for the time zone, validity period and `feed_version`,
  `GET /v1/stops` for the full stop list and `GET /v1/routes` for route metadata.
- Load the configured OSM extract (for example, `data/osm/actv-walk.osm.pbf`) and build the
  walking network. The core links stops to streets and precomputes walking transfers
  between stops. Graphs store no transfers.

**Journey planning.** For `POST /plan`, the core resolves the departure to a local service
date `D` and time `t`.

1. Find access and egress stops by walking the street network from the origin and
   destination up to `max_access_m` (default 1 000 m). Include stops in `from_place` or
   `to_place` without a walk. With `on_board`, find only egress stops. One
   `GET /v1/trips/{trip_id}` request supplies the vehicle's stop sequence. Round 1 starts
   with the ride on that vehicle.
2. Select the relevant graphs and check their service calendars with `GET /v1/calendar`,
   reusing cached dates.
3. For a standard departure search, send `POST /v1/patterns-by-stops` in round 1 with the
   access stops, `date = D` and an initial schedule window starting at `t`. The core
   estimates the window length as 3 h plus the time to cover the straight-line distance at
   30 km/h.
4. In each round k > 1, send `POST /v1/patterns-by-stops` for stops marked in round k-1
   whose patterns the search has yet to fetch. Pass previously retrieved pattern IDs in
   `exclude_pattern_ids`. Stop when no stops are marked or the search reaches its transfer
   limit. Repeat this process for later departures. After the first response from each
   graph, reuse its `realtime_version` (2.11). If the best arrival falls outside the
   available window or the search finds no arrival, fetch the additional interval for the
   known stops without exclusions and restart at round 1, subject to the search horizon.
5. Batch `POST /v1/trip-segments` requests by graph for all transit legs in the selected
   itineraries and, with `leg_alternatives`, for the listed alternative departures. Split
   large batches at the request limit in 2.7.

With `arrive_by`, the search runs backwards from egress stops with `alighting` enabled.
Parking and bicycle carriage use separate, concurrent searches with their own pattern
stores, preserving the results of a request without the traveller's vehicle. Parking
searches use stops near parking facilities. Bicycle carriage searches set `bicycles` in each
pattern request and query only graphs with at least one route flagged for `bicycles`.

For a single graph, a rough estimate of `graph_calls` is the number of rounds + 1. The
estimate of 4 to 7 calls published on 16 December 2026 in commit 892bf70d has no recorded
dataset, hardware or measured build. The core may cache patterns across requests using
`feed_version`, `date` and the schedule window as keys. Cache hits must never contribute to
`timing` call counts.

**Itinerary refresh.** For `RefreshItinerary`, the core sends one `GET /v1/trips/{trip_id}`
request per ride whose graph is available. These calls run in parallel with requests for
`/v1/vehicles` and `/v1/alerts`, whose responses the core caches for up to 10 seconds.
If the client requests `alternatives` or the core needs to assess a potentially tight
connection, the core sends `POST /v1/patterns-by-stops` to each relevant graph for the
boarding stops. For the selected `alternatives` it then batches
`POST /v1/trip-segments` requests by graph.

## 5. Core defaults and configuration limits (non-normative)

| Setting | Default |
| --- | --- |
| Walking speed | 1.3 m/s. Set `walk_speed_mps` per request (0.5 to 2 m/s). The core rounds durations up to whole seconds. |
| Maximum access and egress walks | 1 000 m each. Set `max_access_m` per request (100 to 5 000 m). |
| Maximum walking transfer | 1 000 m within and between graphs. `TM_CROSS_TRANSFER_M` controls the limit between graphs. |
| Minimum transfer time | 60 s plus walking time if the next vehicle departs from another stop |
| Maximum transfers | 10 (11 RAPTOR rounds). Configure `TM_MAX_TRANSFERS` or set a lower limit per request with `max_transfers`. |
| Minimum time saved per additional transfer | 2 min |
| Maximum additional effort compared with an itinerary with the same or fewer transfers | 2 s per second saved |
| Startup wait for optional graphs | 30 s |
| Graph selection corridor | `d(o,s) + d(s,d) <= 1.5 d(o,d) + 30 km` |
| Search window | 3 h from the requested time in the search direction. Set `search_window_s` per request (30 min to 12 h). |
| Maximum arrival delay relative to the fastest itinerary | 30 min per transfer avoided |
| Alternative departures on refresh | Up to 2 h after the latest arrival among the rides concerned or, if later, the time at which the traveller reaches a boarding stop (3.6) |
| Next departure if none falls within the search window | Up to 24 h after the requested departure |
| Maximum direct walk | 5 km |
| Shared vehicle pickup and return times, respectively | Bicycle and kick scooter 60 s and 30 s, moped 90 s and 60 s, car 120 s and 240 s |
| Maximum door-to-door duration by shared vehicle, including walks | Bicycle and moped 45 min, kick scooter 30 min, car 60 min |
| Minimum riding time for door-to-door shared vehicle travel | Bicycle and kick scooter 4 min, moped 5 min, car 8 min |
| Maximum walk to a shared vehicle or from its return station | 10 min for each walk, 15 min for a car |
| Maximum total shared vehicle access or egress time | 15 min each, including walking, pickup and return |
| Maximum travel time by the traveller's own vehicle to, from or between stops | Bicycle 20 min, kick scooter 15 min, car 30 min. With `parked_at`, all modes default to 60 min. Set `max_ride_s` per request (5 to 60 min). |
| Maximum cycling time between transit rides with a bicycle on board | 15 min |
| Maximum door-to-door riding time on the traveller's own vehicle | Bicycle 90 min, kick scooter 45 min |
| Time to park and secure the traveller's own vehicle | Bicycle and kick scooter 60 s or 120 s without mapped parking, car 180 s. No parking time at the destination. |
| Time to set off in the traveller's own vehicle | Bicycle and kick scooter 60 s with `parked_at` and 0 s otherwise. Car 120 s with `parked_at` and 60 s otherwise. |
| Platform access and exit with a bicycle | 60 s each in addition to the minimum transfer time |
| Maximum walk from parking to a transit stop | Bicycle and kick scooter 200 m, extended to 300 m for rail, metro or ferry stops and 500 m for other stops at the same station. Car 500 m from a park and ride facility or 300 m from another qualifying car park. |
| Car park location | At least one third of the straight-line origin-to-destination distance from the destination and no further from the origin than the destination is |
| Graph call timeout | 5 s |
| Concurrent `/plan` searches | The number of available processors, configurable with `TM_MAX_SEARCHES`. The queue holds four times that number. A search waiting longer than 20 ms for a graph releases its slot while it waits. |
| Origin and destination snap radius | 500 m |
| Maximum distance to a suitable street at either endpoint of a leg by the traveller's own vehicle | 200 m. The leg includes the straight-line connection at walking speed. Beyond this limit the leg is unavailable. |

## 6. Scope and limitations

The contract excludes door-to-door driving in the traveller's own car, fares, accessibility,
GTFS `transfers.txt`, general client authentication and deployment. Section 3.5 specifies
authentication for graph registration.

**Daylight saving time transitions.** For `/plan`, graphs shift adjacent service dates by a
fixed 86 400 s (2.6). When a DST transition changes the interval between service-day clocks,
this shifts trips from the preceding or following service day by an hour.

For example, on the night of 2026-10-25, the planner places the previous service day's
departures after midnight one hour late. At the spring transition it places them one hour
early and may therefore omit them. The ride times returned by `RefreshItinerary` and the
times in 2.9 and 2.10 use the correct service-day clocks. The limitation still applies to
`alternatives` in a refresh.
