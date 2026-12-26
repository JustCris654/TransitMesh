# tm-graph

Each TransitMesh graph serves one timetable dataset (feed) in a separate Axum process on port 8081 by default. It loads GTFS or NeTEx and answers the queries in section 2 of the [API contract](../docs/contracts.md). The core handles street routing and journey search.

See [Timetables and real-time updates](../docs/internals/graphs.md) for the design, [the guide](../docs/index.md) for startup commands and [Configuration](../docs/configuration.md#graph-tm-graph) for flags and environment variables.

The graph binds its port before loading the feed. Until the timetable is ready, `/health` reports `loading` and `/v1/*` returns 503 `not_ready`. The graph detects the format from the contents. A load failure terminates the process with status 1.

## NeTEx

The importer accepts plain, gzipped and zipped XML files. It also reads directories recursively, resolving references across files as a single dataset. It skips non-XML files and logs a count. A directory containing `stops.txt` selects GTFS instead.

The Italian national access point publishes one file per dataset. Norwegian operator datasets omit stop coordinates, so include the national stop registry in the same directory.

```bash
mkdir ruter && cd ruter
curl -O https://storage.googleapis.com/marduk-production/outbound/netex/rb_rut-aggregated-netex.zip
curl -O https://storage.googleapis.com/marduk-production/tiamat/Current_latest.zip
cd .. && cargo run --release -p tm-graph -- --feed ruter --feed-id ruter
```

Both importers populate the same tables. The NeTEx importer preserves source IDs and maps objects to graph fields as follows.

| Graph field | NeTEx source |
| --- | --- |
| `trip_id` | `ServiceJourney` ID |
| `stop_id` | The `Quay` assigned to a `ScheduledStopPoint` by `PassengerStopAssignment`, otherwise the `StopPlace` or the `ScheduledStopPoint` itself. The importer loads only stops that journeys serve. |
| `parent_station` | The `StopPlace` containing the `Quay` |
| `route_id`, names and colours | The `Line` ID, `PublicCode` (falling back to `ShortName`), `Name` and `Presentation` |
| `route_type` | The `TransportMode` of the `Line` determines the code. Tram maps to 0, metro and urbanRail to 1, rail and intercityRail to 2, water and ferry to 4, cableway to 6, funicular to 7, trolleyBus to 11, coach to 200, air to 1100, taxi to 1500 and all other modes to 3. |
| Agency | The `AuthorityRef` of the `Line`, then the authority of its `Network`, then the line's `OperatorRef`. The graph uses the name of the organisation with the most lines as the publisher. |
| Time zone | The first `TimeZone` in a `FrameDefaults` element |
| Stop sequence | `StopPointInJourneyPattern` elements sorted by `order`. A false value for `ForBoarding` or `ForAlighting` prohibits boarding or alighting respectively. |
| Times | `TimetabledPassingTime` with day offsets. The importer matches calls to stops by `StopPointInJourneyPatternRef` and treats times as local even with a trailing `Z` or offset. Without day offsets, a backwards jump of more than 12 hours indicates the next day. |
| Service days | `DayTypeAssignment` records refer to an `OperatingPeriod` (using the `DaysOfWeek` of the `DayType`), a `UicOperatingPeriod` with `ValidDayBits`, an `OperatingDay` or a `Date`. See the precedence rules below. |
| `headsign` | The `DestinationDisplay` of the journey, the first stop in the pattern or the pattern itself, in that order. The final stop name is the fallback. |
| `short_name` for trains | The journey's `PublicCode`, otherwise a numeric `PrivateCode` or `Name` |
| `direction_id` | The `DirectionType` of the journey, pattern or `Route`, in that order. Outbound maps to 0 and inbound to 1. |
| Bicycles on board | The `LuggageCarriageFacilityList` of a `ServiceFacilitySet` in the journey's `facilities`, falling back to its `Line`. A `ServiceFacilitySetRef` can identify a separate set. Only `cyclesAllowed` or a value starting with that prefix grants permission. Both `noCycles` and missing information exclude bicycles. |
| Geometry | The `LineString` elements of the `ServiceLink` records between stops. Straight lines fill gaps. |

Single dates override periods. Among assignments of equal specificity, `isAvailable` set to false overrides true. Some publishers set `ToDate` to the day after the last service date. A trailing date without a corresponding bit therefore has no service. The importer limits a period of more than 10 years without `ValidDayBits` to 5 years either side of the load date.

The importer adds dates from the journey's `DatedServiceJourney` records and removes dates marked with `ServiceAlteration` of `cancellation` or `replaced` regardless of version. For repeated objects the highest `version` takes precedence. A cancellation in the latest version of a journey excludes that journey.

The importer skips the following records and logs counts under "skipped rows or objects of the feed".

- Journeys without a known pattern, line or service date
- A second, different journey with the same ID and version as an earlier one (the importer keeps the first)
- Stops without coordinates, projected geometries, day types without dates and invalid times

Malformed or truncated XML, a failed zip or gzip checksum, nesting deeper than 100 levels and UTF-16 input abort the import. The parser decodes other supported encodings from the XML declaration.

The importer cannot resolve `HolidayTypes` or calendar selectors such as `WeeksOfMonth`, `MonthOfYear`, `DayOfMonth`, `DayOfYear` and `Seasons`. It logs these day types and uses only explicitly assigned dates for them. An exception applies when `NotHoliday`, `WorkingDay` or `SchoolDay` accompanies `DaysOfWeek`. The specified weekdays apply even on holidays.

The importer ignores on-demand `FlexibleLine` services and counts skipped `TemplateServiceJourney` records in the log. It also ignores frame and object validity conditions, interchanges, fares and other facilities. The importer does not support `HeadwayJourneyGroup` or `Call` records. None of the datasets below uses them.

### Import measurements

The table reports median load times and peak memory over 5 runs on an Apple M4 Max running other builds. The results were published on 23 December 2026 and predate the import changes in #74 and #77. The build revision was not recorded. Each Norwegian dataset includes the national stop registry. This single 400 MB file accounts for most of the load time for the first two operators.

| Dataset | Trips | XML | NeTEx load, peak | GTFS load, peak |
| --- | --- | --- | --- | --- |
| Go-Ahead Norge (`goa`) | 403 | 0.4 GB | 0.70 s, 168 MB | 0.23 s, 36 MB |
| Brakar (`bra`) | 6 263 | 0.5 GB | 0.73 s, 194 MB | 0.08 s, 41 MB |
| Ruter, Oslo (`rut`) | 64 604 | 1.8 GB | 1.36 s, 474 MB | 0.76 s, 209 MB |
| Luxembourg, 725 files | 50 302 | 0.8 GB | 0.41 s, 229 MB | |
| Trenitalia | 16 936 | 0.3 GB | 0.74 s, 291 MB | |
| GTT, Torino | 37 857 | 0.6 GB | 1.30 s, 195 MB | |
| TPL FVG | 37 051 | 0.5 GB | 0.96 s, 196 MB | |
| AMT, Genova | 82 093 | 1.0 GB | 1.73 s, 203 MB | |

Entur generates the Norwegian GTFS feeds from the same NeTEx data. The comparison in `tests/netex_real.rs` checks stops, trips, times, restrictions, patterns and service days across the two formats.

## Real time

```bash
cargo run --release -p tm-graph -- --feed data/gtfs/actv_aut.zip --feed-id actv-aut \
  --realtime gtfs-rt=https://tpl.actv.it/aut/GTFSRT/tripUpdates \
  --realtime gtfs-rt=https://tpl.actv.it/aut/GTFSRT/vehiclePositions
```

Specify each source by type and URL. A `gtfs-rt` message can combine trip updates, vehicle positions and alerts. The `siri-et`, `siri-vm` and `siri-sx` types select [SIRI Lite](../docs/internals/siri.md). The graph polls at startup and at each configured interval, using conditional requests when the server supplies an `ETag` or `Last-Modified` header.

The graph logs the first failure in a sequence and retains the last valid snapshot for up to 5 minutes after receipt. Failures include requests that exceed 20 seconds and GTFS Realtime messages more than 5 minutes old containing trip updates or vehicle positions. The age check excludes alerts-only messages.

A trip instance is a trip on a specific service date. If a source omits an instance, the graph can retain its predicted times for up to 10 minutes from the last report. If all sources fall silent, the graph reverts to scheduled times. An added or canceled instance remains until its source stops reporting it or the trip ends.

Each source must correspond to the loaded feed. For an unknown trip ID, the graph can match a unique trip by route, date, first departure and direction if supplied (contract section 2.11). This accommodates sources that adopt new IDs before the static feed does. With `RUST_LOG=tm_graph=debug` the graph logs after each change the number of trip instances with real-time data (`runs`), updates that match no trip (`unmatched`) and vehicles associated with known trips (`vehicles_on_a_trip`).

Without sources, queries use only the static feed. In a release build with 1,432 ACTV bus and tram instances off schedule, median `patterns-by-stops` latency for 100 stops over 3 hours was 1.05 ms with updates and 0.93 ms without them. The results cover 200 interleaved requests and were published on 23 December 2026, before #76 and #77 changed these queries. The hardware was not recorded.

The feed catalogues list open sources under `realtime`. Both `scripts/dev.sh` and the Compose files pass these sources to the graph.

## Endpoints

- Health and monitoring use `GET /health` and `GET /metrics`. See the [Prometheus metrics](../docs/deploy.md#monitoring).
- Feed metadata and service dates use `GET /v1/feed`, `GET /v1/stops[?bbox=]`, `GET /v1/routes` and `GET /v1/calendar?from=[&to=]`.
- The planner calls `POST /v1/patterns-by-stops` and `POST /v1/trip-segments`.
- Mobility queries use `GET /v1/trips?limit=`, `GET /v1/trips/{trip_id}`, `GET /v1/stops/{stop_id}?date=` and `POST /v1/departures`.
- Real-time queries use `GET /v1/alerts` and `GET /v1/vehicles`.

Graph API errors use the contract's JSON error body. Unknown paths and unsupported methods both return 404 `not_found`.

The graph API defaults to JSON. Clients with the same rkyv schema can request binary responses and send binary requests (contract section 1.3). The `WireFormat` and `WireBody` extractors and the `WireResponse` type in `tm_contract::http` handle negotiation for the handlers in `src/api.rs`. The graph parses POST bodies as JSON unless `Content-Type` is `application/x-rkyv`.

## Implementation

### Import and indexing

- `src/gtfs.rs` streams CSV from a zip archive or directory. It identifies columns by name, tolerates a BOM and surrounding whitespace, and parses times, dates and colours.
- `src/netex.rs` discovers XML files and reads them in parallel, once per file. The streaming parser in `netex/xml.rs` builds no XML tree, so memory depends on the timetable and not on the size of the XML. `netex/records.rs` stores the relevant fields and reference IDs. `netex/tables.rs` resolves references after all files have loaded.
- `src/feed.rs` builds the tables. It loads GTFS shapes on a separate thread and takes the `agency_name` of a route from `agency.txt`. If `trip_headsign` is absent, the graph uses a consistent `stop_headsign` or falls back to the last stop. It sorts calls by `stop_sequence`, interpolates missing intermediate times and clamps backwards jumps of up to 5 minutes. The importer skips and counts trips with larger jumps.
- `src/calendar.rs` combines `calendar.txt` with `calendar_dates.txt` to index active services by date. Either file can be absent. MOM Treviso supplies only `calendar_dates.txt`. The first and last dates with an active service that has trips determine `valid_from` and `valid_to`. The graph ignores dates before `feed_start_date` because some feeds assign unused services to 1970.

### Patterns and queries

The graph groups trips by `(route_id, stop sequence, boarding and alighting restrictions)`. It greedily splits each group into patterns in which no trip overtakes another. It compares arrivals and departures at every stop, including shifts of ±24 h because a response can combine `date - 1`, `date` and `date + 1`.

Each scheduled `pattern_id` has the form `{route_id}:{n}`. The graph numbers them deterministically per route by direction, first departure and `trip_id`. It indexes patterns by stop, for boarding and for alighting, and stores times in row-major order per pattern. At load time `PatternRec::copies` groups rows with identical times modulo 24 h.

- `src/mobility.rs` serves trip lists, trip and stop details, and departures for multiple stops. First-in, first-out (FIFO) ordering permits two binary searches per pattern, stop position and service date for a departure window.
- `src/query.rs` handles planner queries. Two binary searches per pattern and service date bound the candidate rows by first departure `<= to` and running maximum of last arrival `>= from`. The graph then checks service availability.
- When two trip instances call at every stop at the same time, `is_copy` omits one of them from pattern queries and departure lists. It takes the calendar, train numbers and real-time updates into account (contract section 2.6). In bicycle queries an ineligible trip cannot suppress an eligible trip. In a Rome feed examined on 24 December 2026, duplicates accounted for a quarter of departures between 03:00 and 06:00.
- `src/geometry.rs` uses `shape_dist_traveled` if both stop times and shape points supply distances, the resulting cuts lie within 500 m of every stop on the requested segment and the segment spans at least half the sum of straight-line distances between consecutive stops. This check guards against incompatible units. Otherwise the graph projects stops onto the shape in sequence, choosing the earliest pass within 50 m of the closest. If a stop cannot be projected within 500 m or the shape is missing, the graph joins stops with straight lines and reports `from_shape: false`.

### Real-time processing

In `src/realtime/` the graph combines source snapshots (`Snapshot`) into an `Overlay` whenever the inputs change. It builds the overlay outside the request path and swaps an `Arc`, leaving the feed immutable.

- For a scheduled trip without a service date in the update, the graph selects the closest active instance within 12 h of the current time on the current, previous or next service date.
- For each affected service date, `patterns-by-stops` suppresses changed instances in scheduled patterns. Updated instances appear in separate FIFO patterns named `{route_id}:rt{version}.{n}`. Canceled instances remain hidden. An on-time instance with unchanged stops keeps its scheduled pattern and carries its real-time state.
- Vehicle coordinates help determine whether the vehicle has passed the reported stop or adjacent stops. This can override a prediction. A position alone produces an update only when a boarding time changes.
- `gtfs_rt.rs` decodes messages using types generated from the official `proto/gtfs-realtime.proto`. The HTTP client is in `fetch.rs`. The task in `poll.rs` polls all sources and builds the overlay. To add a format, define a `Kind` and a parser from bytes to `Snapshot`.
- `siri/` handles SIRI Estimated Timetable, Vehicle Monitoring and Situation Exchange ([`siri.md`](../docs/internals/siri.md)).
- `AppState` retains two overlays. Each request reads the `Arc` once. Subsequent requests in a search specify the first response's version. If that version has expired, the graph uses the current overlay.

## Tests

`cargo test -p tm-graph` runs the unit tests and the following integration tests.

- `tests/fixture.rs` exercises endpoints with the hand-written GTFS feed in `tests/fixtures/tiny` (see its README). `tests/netex.rs` checks equivalent responses for `tests/fixtures/tiny-netex`.
- `tests/actv_smoke.rs` uses `data/gtfs/actv_aut.zip` or `TM_GTFS_PATH` and skips the test if the file is absent. Loading ACTV took about 20 s in a debug build.

Two tests require real datasets and are ignored by default.

- `tests/regional_smoke.rs` loads MOM Treviso (`calendar_dates.txt` only, 4 358 stops, 1 185 patterns, 0.5 s) and clipped Trenitalia Veneto (150 stations, 379 patterns, 0.1 s). Run `cargo test --release -p tm-graph --test regional_smoke -- --ignored --nocapture`.
- `tests/netex_real.rs` compares Norwegian NeTEx feeds with the corresponding GTFS feeds. Its header lists the downloads.

The smoke test figures were published on 16 December 2026. The hardware and build revisions were not recorded. The Trenitalia figures apply to the feed clipped to the ACTV and MOM area.

## Performance (ACTV, `feed_version` e51d7f890eb9)

`cargo run --release -p tm-graph --example bench -- FEED` measures in-process queries without HTTP, then serialisation and deserialisation of each response in JSON and rkyv. The rkyv read measures validation. The table gives median times in milliseconds over 200 runs on an Apple M4 Max running other builds. The results were published on 23 December 2026 and predate #74, #76 and #77, which changed feed loading and queries. Queries used the stops nearest Mestre station for service on Monday 2026-12-07.

| Case | Patterns | Query | JSON write / read | JSON | rkyv write / read | rkyv |
| --- | --- | --- | --- | --- | --- | --- |
| 20 stops, 07:00 + 2 h | 43 | 0.04 | 0.07 / 0.19 | 100 kB | 0.01 / 0.006 | 70 kB |
| 50 stops, 07:00 + 2 h | 78 | 0.07 | 0.11 / 0.32 | 165 kB | 0.02 / 0.010 | 116 kB |
| 100 stops, 07:00 + 3 h | 81 | 0.09 | 0.14 / 0.39 | 208 kB | 0.02 / 0.010 | 144 kB |
| Round 2: 732 stops, 81 excluded, 3 h | 126 | 0.13 | 0.13 / 0.40 | 197 kB | 0.02 / 0.014 | 141 kB |
| All 2 255 stops, 3 h | 244 | 0.26 | 0.31 / 0.92 | 471 kB | 0.05 / 0.029 | 330 kB |
| `trip-segments`, 20 full-length trips | | 0.52 | 0.21 / 0.75 | 288 kB | 0.01 / 0.002 | 213 kB |

The feed loaded in 0.5 s and used 44 MB of heap after a peak of 140 MB. On Linux with glibc the graph calls `malloc_trim` to return freed buffers to the OS. The 77 792 trips formed 943 groups by route, stop sequence and restrictions, yielding 950 patterns.

`python3 graph/examples/bench_http.py 127.0.0.1:8081` measures both query types over HTTP against a running graph.

## Checks on the real feed

These checks used a release build with ACTV `feed_version` f38f3460291c. The results were published on 16 December 2026. The exact build revision was not recorded.

| Calendar date | Active service | Trips |
| --- | --- | ---: |
| Mon 2026-11-30 | AUT_798_6B1601_000 | 4,571 |
| Sun 2026-12-06 | AUT_798_6B1606_000 | 2,252 |
| Fri 2026-12-25 | AUT_798_6B1609_000 | 1,433 |

All three dates fell within the feed's validity period. Trip counts matched `trips.txt` for the active services. On Christmas Day `calendar_dates.txt` replaced the regular Friday service with the holiday service.

- At Mestre Centro and Venezia Corsia platforms, queries for Monday 24:00 to 25:00 and Tuesday 00:00 to 01:00 returned the same 23 Monday trips. Every arrival and departure shifted by exactly −86,400 seconds. For example, `AUT_ACTV_798_2052` ran from 23:55 to 24:09 in the source and from −300 to 540 on Tuesday's clock.
- At Mestre Centro B4 (stop 458), 12 patterns overlapped the Monday window from 07:00 to 09:00.
- T1 trip `AUT_ACTV_798_3262` (indices 1 to 13) returned 213 coordinates. Bus 12L trip `AUT_ACTV_798_926` (indices 1 to 10) returned 201. Each response contained the requested stops and exact segment endpoints. Interior coordinates followed the GTFS shape in order. Both responses reported `from_shape: true`.

Segment geometry uses GTFS shape vertices and stop coordinates. The `tm-graph` dependency tree contains no OSM reader or street-routing engine.
