# tm-graph

The graph of TransitMesh (Axum, port 8081): loads one GTFS or NeTEx feed and
answers questions about it, section 2 of the [contract](../docs/contracts.md). No
street data, no search.

These notes are for whoever changes the code, and for the details of a format. The
ideas are in [The timetables](../docs/internals/graphs.md), how to run a graph is in
[Use TransitMesh](../docs/index.md), its options and variables are in
[Configuration](../docs/configuration.md#graph-tm-graph).

The port is bound before loading, so `/health` says `loading` (and `/v1/*` answers
503 `not_ready`) until the feed is in memory. A feed that fails to load exits the
process with status 1. The format is detected from the content, not from the name.
Several graphs are several processes, one feed each.

## NeTEx

A NeTEx dataset is an XML file, plain, gzipped or in a zip, or a directory with
any number of these, also in subdirectories. All files of a directory are one
dataset and refer to each other's objects; files that are not XML are left out
and counted in the log. A directory with a `stops.txt` is GTFS. The Italian
national access point publishes one file per dataset. The Norwegian datasets of
an operator have no stop coordinates: they need the national stop registry next
to them.

```bash
mkdir ruter && cd ruter
curl -O https://storage.googleapis.com/marduk-production/outbound/netex/rb_rut-aggregated-netex.zip
curl -O https://storage.googleapis.com/marduk-production/tiamat/Current_latest.zip
cd .. && cargo run --release -p tm-graph -- --feed ruter --feed-id ruter
```

The reader fills the tables that the GTFS reader fills, and the feed is the same
from there on. Ids pass through unchanged:

| Graph | NeTEx |
| --- | --- |
| `trip_id` | `ServiceJourney` |
| `stop_id` | the `Quay` that a `PassengerStopAssignment` gives the `ScheduledStopPoint`, else the `StopPlace`, else the `ScheduledStopPoint` itself. Only stops that a journey calls at are loaded |
| `parent_station` | the `StopPlace` of the `Quay` |
| `route_id`, names, colours | `Line` with `PublicCode` (or `ShortName`), `Name` and `Presentation` |
| `route_type` | `TransportMode` of the `Line`: tram 0, metro and urbanRail 1, rail and intercityRail 2, water and ferry 4, cableway 6, funicular 7, trolleyBus 11, coach 200, air 1100, taxi 1500, any other 3 |
| agency | `AuthorityRef` of the `Line`, else of its `Network`, else its `OperatorRef`. The organisation with most lines is the publisher |
| time zone | the first `TimeZone` in a `FrameDefaults` |
| stop sequence | `StopPointInJourneyPattern` in the order of `order`; `ForBoarding` and `ForAlighting` false forbid boarding and alighting |
| times | `TimetabledPassingTime` with its day offsets, matched to the stops by `StopPointInJourneyPatternRef`. They are local times, also when they end in `Z` or an offset. In files without day offsets, a time that goes back by more than 12 hours is on the next day |
| service days | `DayTypeAssignment`s to an `OperatingPeriod` (on the `DaysOfWeek` of the `DayType`), a `UicOperatingPeriod` (`ValidDayBits`), an `OperatingDay` or a `Date`; a single day overrides a period and `isAvailable` false overrides true. Plus the `DatedServiceJourney`s of the journey, minus those with `ServiceAlteration` `cancellation` or `replaced`, whatever their version. A period of more than 10 years is cut to 5 years before and after the day of the load |
| `headsign` | `DestinationDisplay` of the journey, of the first stop of the pattern or of the pattern, else the name of the last stop |
| `short_name` (trains) | `PublicCode` of the journey, else a numeric `PrivateCode` or `Name` |
| `direction_id` | `DirectionType` of the journey, pattern or `Route`: outbound 0, inbound 1 |
| bicycles on board | `LuggageCarriageFacilityList` of a `ServiceFacilitySet` in the `facilities` of the journey, else of its `Line`; the set can be elsewhere (`ServiceFacilitySetRef`). `cyclesAllowed` and the values that begin with it are a yes, `noCycles` is a no |
| shape | the `LineString`s of the `ServiceLink`s between the stops, straight lines where one has none |

Of an object that comes more than once, the highest `version` counts; a journey
whose highest version is cancelled does not run. Journeys without a known
pattern, line or running day, stops without coordinates, geometries in projected
coordinates, day types without dates, invalid times and a second, different
journey with the same id and version are left out and counted in the log
("skipped rows or objects of the feed").

A file that is not well-formed XML stops the load, and so does one that is
truncated, damaged (a zip or gzip checksum), nested more than 100 levels deep or
in UTF-16. The other encodings that an XML declaration can name are decoded.

Holidays (`HolidayTypes`) and days of a month or year (`WeeksOfMonth`,
`MonthOfYear`, `DayOfMonth`, `DayOfYear`, `Seasons`) are not resolved: such a day
type runs on no day of its periods, only on the single days it is assigned to
(`NotHoliday`, `WorkingDay` and `SchoolDay` next to `DaysOfWeek` leave those
weekdays, holidays included), and is counted in the log.

Not read: `FlexibleLine`s (on demand, no fixed times), `TemplateServiceJourney`
(counted in the log), `HeadwayJourneyGroup` and `Call`s (none of the datasets
below has them), validity conditions of frames and objects, interchanges, fares
and the other facilities. The datasets of Go-Ahead, Brakar and Luxembourg say nothing of
bicycles.

Medians of 5 runs on an Apple M4 Max that was also running other builds. The XML
of the Norwegian operators includes the stop registry, 400 MB in one file, which
takes most of the time of the first two:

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

The GTFS of the Norwegian operators is what Entur makes from the same NeTEx:
stops, trips, times, restrictions, patterns and running days are the same in both
(`tests/netex_real.rs`).

## Real time

```bash
cargo run --release -p tm-graph -- \
  --realtime gtfs-rt=https://tpl.actv.it/aut/GTFSRT/tripUpdates \
  --realtime gtfs-rt=https://tpl.actv.it/aut/GTFSRT/vehiclePositions
```

Each source is a URL with its kind. `gtfs-rt` is a GTFS Realtime message with
any mix of trip updates, vehicle positions and alerts; `siri-et`, `siri-vm` and
`siri-sx` are SIRI Lite services ([`siri.md`](../docs/internals/siri.md)). All sources
are read at start and then every interval, with a conditional request when the
server sends an `ETag` or a `Last-Modified`. A source that fails, takes more than
20 seconds for an answer, or whose GTFS Realtime message is older than 5 minutes,
is logged once; its last state counts for 5 more minutes. A run with predictions that
the sources do not have any more keeps its times for 10 minutes, unless all of them are
silent; then its trip has the timetable again.

A source must be of the feed that is loaded. A trip whose id the feed does not
have is still found when its route, direction, date and first departure name one
trip (contract 2.11), as when the source is ahead of the static feed.
`RUST_LOG=tm_graph=debug` logs after every change how many updates matched a run
and how many vehicles are on a known trip.

Without a source nothing gets slower. With 1,432 runs off their timetable (ACTV
bus and tram, release build, medians of 200 interleaved requests)
`patterns-by-stops` for 100 stops and 3 hours takes 1.05 ms instead of 0.93 ms.

The feed catalogs have the open sources of their feeds (`realtime`), which
`scripts/dev.sh` and the compose files pass on.

## Bicycles on board

A trip takes a bicycle, takes none, or nobody says it. Few feeds do, and some are wrong, so
the rules of the operator in `--bicycles` or `TM_BICYCLES` ([contract](../docs/contracts.md)
1.2) come first; `bikes_allowed` of GTFS and the facilities of NeTEx count for the routes
without a rule. A rule is about whole routes and is resolved once, at load: every trip
carries its state, every route its rule. A run that real time added has only the rule.

The core reads the routes when it starts or when the `feed_version` changes: after a change
of the rules restart it as well.

## Endpoints

`GET /health`, `GET /v1/feed`, `GET /v1/stops[?bbox=]`, `GET /v1/routes`,
`GET /v1/calendar?from=[&to=]`, `POST /v1/patterns-by-stops`,
`POST /v1/trip-segments`, `GET /v1/trips?limit=`, `GET /v1/trips/{trip_id}`,
`GET /v1/stops/{stop_id}?date=`, `GET /v1/alerts`, `GET /v1/vehicles`,
`POST /v1/departures`. Every error, including unknown paths and wrong
methods (404 `not_found`), has the contract's JSON error body.

Bodies are JSON by default. A client with the same rkyv schema can ask for
binary answers and send binary requests (contract 1.3): the `WireFormat` and
`WireBody` extractors and the `WireResponse` answer of `tm_contract::http` do
the negotiation for every handler in `src/api.rs`. A POST body is parsed as
JSON unless its `Content-Type` is `application/x-rkyv`.

## How it works

- `src/gtfs.rs`: zip or directory source, streaming CSV with named columns
  (BOM and whitespace tolerant), time/date/colour parsing.
- `src/netex.rs`: finds the XML files of a dataset and reads them in parallel,
  one pass per file. `netex/xml.rs` pulls the elements one by one without
  building a tree, so memory follows the timetable and not the XML;
  `netex/records.rs` keeps what a feed needs of each object, with references as
  ids; `netex/tables.rs` resolves them once all files are read.
- `src/feed.rs`: loads the tables (shapes on a second thread), names a trip
  without `trip_headsign` after its `stop_headsign` when that is the same along
  the whole trip, else after its last stop, resolves each
  trip's stop times (sorted by `stop_sequence`, missing times interpolated,
  times that go back by up to 5 minutes clamped, trips that go back further
  dropped), groups trips by `(route_id, stop sequence, boarding and alighting
  restrictions)` and splits each group into the fewest greedy lanes in which
  no trip overtakes another. Lanes compare arrivals and departures at every
  stop, and also compare each trip with the others shifted by ±24 h, because
  a response mixes trips of `date - 1`, `date` and `date + 1`. Times are stored
  row-major per pattern; patterns are indexed by the stops where they can be
  boarded.
- `src/bicycles.rs`: the rules of the operator for bicycles on board.
- `src/calendar.rs`: active services per date from `calendar.txt` plus
  `calendar_dates.txt` (either may be missing; MOM Treviso has only
  `calendar_dates.txt`). `valid_from`/`valid_to` are the first and last dates
  on which a service with at least one trip runs; dates before the feed's
  `feed_start_date` do not count (some feeds park unused services in 1970).
- `src/mobility.rs`: the endpoints behind the public mobility API (trips, one
  trip, one stop, the next departures of several stops). Those of a time window
  come from two binary searches per pattern, stop position and service date, as
  no trip of a pattern overtakes another at any stop.
- `src/query.rs`: one function per endpoint of the planner. Per pattern and service date,
  trip rows are cut with two binary searches (first departure `<= to`,
  running max of last arrival `>= from`), then filtered by active service. Of
  two trips that are at every stop at the same moment `is_copy` leaves one out
  (contract 2.6), here and in the lists of departures: in Rome that is a quarter of
  those between 3 and 6 in the morning. The trips that a request with a bicycle does not
  want are left out before that, so the one that takes it never gives way to one that
  does not.
- `src/geometry.rs`: cuts the shape by `shape_dist_traveled` when the trip's
  stop times and the shape both have it and it leads within 500 m of every stop
  of the trip (in some feeds the two are in different units), else projects the
  stops onto the shape in order (earliest pass within 50 m of the closest). A
  ride with a stop more than 500 m from the shape, or no shape, gives straight
  lines and `from_shape: false`.
- `pattern_id` is `{route_id}:{n}`, numbered per route in a deterministic
  order (direction, first departure, `trip_id`).
- `src/realtime/`: the feed in memory never changes. What the real-time sources
  say (`Snapshot`) is laid over it as an `Overlay`, built once per change, off
  the request path, and swapped as an `Arc`:
  - Each update is matched with one run, a trip on one service date. Without a
    date it is the run nearest to now, at most 12 h away.
  - Runs with other times or stops than the timetable are flagged per service
    date, and `patterns-by-stops` leaves them out of their pattern. They come
    back grouped in patterns of their own, `{route_id}:rt{version}.{n}`, in
    which again no run overtakes another. Canceled ones do not come back.
  - A run on time stays in its pattern; only its state is kept.
  - The coordinates of a vehicle tell which stops of its run it has left: of the
    stop that its position names and the ones next to it. The times agree with that,
    whatever the source predicts.
  - `gtfs_rt.rs` reads the messages (types generated from the official
    `proto/gtfs-realtime.proto`), `fetch.rs` is the HTTP client, `poll.rs` the
    task that asks all sources and builds the overlay. A new format is a new
    `Kind` there with a function from bytes to `Snapshot`.
  - `siri/` reads SIRI Estimated Timetable, Vehicle Monitoring and Situation
    Exchange ([`siri.md`](../docs/internals/siri.md)).
  - `AppState` holds the last two overlays. A request reads the `Arc` once; the
    calls of one search name the version of the first answer.

## Tests

`cargo test -p tm-graph` runs unit tests, the endpoint tests in
`tests/fixture.rs` against the hand-written feed in `tests/fixtures/tiny`
(see its README), `tests/netex.rs`, which wants the same answers from
`tests/fixtures/tiny-netex`, and `tests/actv_smoke.rs` against `data/gtfs/actv_aut.zip`
(or `TM_GTFS_PATH`), which is skipped when the file is absent. The smoke test
also checks the contract's ACTV examples when the zip is the one they came
from. In a debug build it spends about 20 s loading the real feed.
`tests/regional_smoke.rs` (ignored) loads the real MOM Treviso feed
(`calendar_dates.txt` only; 4 358 stops, 1 185 patterns, 0.5 s) and the
clipped Trenitalia Veneto feed (150 stations, 379 patterns, 0.1 s):
`cargo test --release -p tm-graph --test regional_smoke -- --ignored --nocapture`.
`tests/netex_real.rs` (ignored) compares Norwegian NeTEx datasets with the GTFS
of the same operators; its header has the downloads.
Routes carry `agency_name` from `agency.txt`.

## Performance (ACTV, `feed_version` e51d7f890eb9)

`cargo run --release -p tm-graph --example bench` measures in process, without
HTTP: the query, then its answer written and read as JSON and as rkyv (reading
rkyv is its validation). Median ms of 200 runs on an Apple M4 Max that was
also running other builds, Monday 2026-12-07, stops nearest to Mestre station:

| Case | Patterns | Query | JSON write / read | JSON | rkyv write / read | rkyv |
| --- | --- | --- | --- | --- | --- | --- |
| 20 stops, 07:00 + 2 h | 43 | 0.04 | 0.07 / 0.19 | 100 kB | 0.01 / 0.006 | 70 kB |
| 50 stops, 07:00 + 2 h | 78 | 0.07 | 0.11 / 0.32 | 165 kB | 0.02 / 0.010 | 116 kB |
| 100 stops, 07:00 + 3 h | 81 | 0.09 | 0.14 / 0.39 | 208 kB | 0.02 / 0.010 | 144 kB |
| Round 2: 732 stops, 81 excluded, 3 h | 126 | 0.13 | 0.13 / 0.40 | 197 kB | 0.02 / 0.014 | 141 kB |
| All 2 255 stops, 3 h | 244 | 0.26 | 0.31 / 0.92 | 471 kB | 0.05 / 0.029 | 330 kB |
| `trip-segments`, 20 full-length trips | | 0.52 | 0.21 / 0.75 | 288 kB | 0.01 / 0.002 | 213 kB |

The feed loads in 0.5 s and then holds 44 MB of heap (peak 140 MB while
loading; on Linux with glibc the freed load buffers are returned to the OS with
`malloc_trim`). Its 77 792 trips in 943 distinct groups of route, stop sequence
and restrictions become 950 patterns.

`python3 graph/examples/bench_http.py 127.0.0.1:8081` times the same two calls
over HTTP, against a running graph.

## Checks on the real feed

ACTV `feed_version` f38f3460291c:

| Calendar date | Active service | Trips |
| --- | --- | ---: |
| Mon 2026-11-30 | AUT_798_6B1601_000 | 4,571 |
| Sun 2026-12-06 | AUT_798_6B1606_000 | 2,252 |
| Fri 2026-12-25 | AUT_798_6B1609_000 | 1,433 |

All three dates were in range. The counts match `trips.txt` for the active
services. Christmas removes the usual Friday service and adds the holiday
service in `calendar_dates.txt`.

- At Mestre Centro and Venezia Corsia platforms, Monday 24:00–25:00 and
  Tuesday 00:00–01:00 returned the same 23 Monday trips. Every arrival and
  departure shifted by exactly −86,400 seconds. For example,
  `AUT_ACTV_798_2052` runs 23:55–24:09 in the source and spans −300 to 540
  on Tuesday's clock.
- Mestre Centro B4 (stop 458) served 12 patterns intersecting Monday 07:00–09:00.
- T1 trip `AUT_ACTV_798_3262` (indices 1–13) returned 213 coordinates and
  bus 12L trip `AUT_ACTV_798_926` (indices 1–10) returned 201. Both returned
  the requested stop slice and exact stop endpoints. Every interior coordinate
  occurred in order on the trip's GTFS shape, and both reported `from_shape: true`.
- Segment geometry comes from GTFS shape
  vertices and stop coordinates. The `tm-graph` dependency tree contains no
  OSM reader or street-routing engine.
