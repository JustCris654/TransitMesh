# SIRI real time

`tm-graph` reads three SIRI 2.0 / 2.1 services: Estimated Timetable (ET),
Vehicle Monitoring (VM) and Situation Exchange (SX). The code is in
`graph/src/realtime/siri/`: `document.rs` reads the documents, `matching.rs`
finds the stops, routes and trips of the static feed, `mapping.rs` says what an
element means for them, and `mod.rs` keeps the state and gives it out as the
format-independent `Snapshot` of `graph/src/realtime/`.

## Requests

Only SIRI Lite over HTTP GET is supported, in XML or in JSON. There are no
subscriptions (the server would have to reach the graph) and no SIRI request by
POST: the public endpoints below do not need it.

An answer is one of these:

- **The whole state** (the URL has no `requestorId`): it replaces what the graph
  knew about the services it delivers. `MoreData` true is an error here, because
  a part cannot be told from the whole.
- **Only what changed** since the last request with the same `requestorId`
  (Entur): it is added to the state. `MoreData` true means that the next part can
  be asked for at once. The graph puts a value of its own after `requestorId=`,
  because a value that was used before gives only the changes since then. When an
  answer is lost it takes a new value, and the next answer is the whole state.

An answer that is not SIRI, is cut off or has `Status` false leaves the state as
it was. One answer must be about the operators of the feed: ask a national
endpoint for one data set (`datasetId` at Entur), because vehicle numbers and
plain line numbers are not unique across operators.

## State

The last word on each journey, vehicle and situation is kept. A document with an
older `RecordedAtTime` (`VersionedAtTime` for a situation) does not replace it.

| | Forgotten |
| --- | --- |
| Journey | 30 minutes after its last call, planned or predicted |
| Vehicle | at `ValidUntilTime`, or 10 minutes after `RecordedAtTime` |
| Situation | at the end of its last `ValidityPeriod`, or with `Progress` `closed` |

## Matching

An id is looked up as it is, then without its authority, type and version:
`XY:Quay:A`, `XY:ScheduledStopPoint:A:3` and the GTFS stop `A` are the same, and
so are `IT:ITH10:ScheduledStopPoint:702:0:9445` and `it:22021:702:0:9445`. Two
different authorities never match. A `LineRef` can also be the short name of the
routes, like `PublishedLineName`.

The service day is `DataFrameRef`, corrected by a day when the planned times say
so. Without it the planned times decide.

A journey whose id the feed does not have (a `DatedServiceJourney`, a number of
the control centre) is matched by its timetable: the only run of its line with
more than half of its calls at the same stop and planned minute. VM and SX name
journeys without times, so they find such a run only after ET has read it.

What does not match anything is left out.

## Meaning

| SIRI | Here |
| --- | --- |
| `Actual...Time`, else `Expected...Time` | predicted time of the call; a call with only planned times says nothing |
| `Cancellation` of a call, or `ArrivalStatus` and `DepartureStatus` `cancelled` | the stop is skipped |
| `Cancellation` of a journey | the run is cancelled |
| `ExtraJourney` | an added run, at the stops that the feed has, if they are at least two |
| `ExtraCall` | ignored: the run keeps the stops of the timetable |
| Times without an offset | local time of the feed |
| `Occupancy`, `Delay` of VM, `PredictionInaccurate` | ignored |
| `Summary`, `Description` | in Italian, else English, else the first one; also from the SIRI 2.1 `PublishingActions` |
| `Affects` | operators and networks (as agencies), lines, journeys, stop points, stop places with their platforms. A line or a journey that lists stops is meant at those stops only. A network with lines means those lines. None, or `AllLines` of no named network: the whole feed. Those of the consequences count before that of the situation, which can be wider: a stop instead of a line at that stop |
| First `Condition` of the consequences | effect of the alert; without a known one, `Severity` `severe` or `verySevere` gives significant delays |

An alert on a dated journey is about that trip on every day of the validity
period, or on its own day when there is none.

## Public endpoints

Checked on 2026-12-23, without credentials.

| Source | URL | Licence | Notes |
| --- | --- | --- | --- |
| Entur (Norway) | `https://api.entur.io/realtime/v1/rest/{et,vm,sx}` | [NLOD](https://developer.entur.no/terms-of-service) | XML, wants an `ET-Client-Name` header, about 4 requests per minute. With `datasetId`, ET answers in full even with a `requestorId` |
| STA (South Tyrol) | `https://efa.sta.bz.it/siri-lite/{estimated-timetable,vehicle-monitoring,situation-exchange}` | not stated (the GTFS of the same operator is CC0) | JSON, always in full |
| Piemonte (`sirap.bip.piemonte.it`) | | | answers 401: not public |

Match rate, one answer of the night between 2026-12-22 and 2026-12-23 against
the GTFS of the same operator:

| Data set | Journeys in ET | Matched |
| --- | ---: | ---: |
| Entur `FLT` (airport trains) | 219 | 219, by id |
| Entur `SKY` (Bergen buses and trams) | 558 | 558, by id |
| Entur `AKT` (Agder buses) | 97 | 97, by id |
| Entur `VYG` (trains) | 914 | 914, by timetable: ET has only `DatedServiceJourney` ids |
| STA | 4 | 4, by timetable, and the 4 vehicles in VM through them |

All of the 914 have the train number that is in the id of the trip. The national
ET answer (28 MB, 3 483 journeys) is read in about 0.14 s on an Apple M4 Max that
was also running other builds.
