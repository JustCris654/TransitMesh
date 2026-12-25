# SIRI real time

`tm-graph` reads three SIRI 2.0 / 2.1 services: Estimated Timetable (ET),
Vehicle Monitoring (VM) and Situation Exchange (SX). The code is in
`graph/src/realtime/siri/`: `document.rs` reads the documents, `matching.rs`
finds the stops, routes and trips of the static feed, `mapping.rs` says what an
element means for them, and `mod.rs` keeps the state and gives it out as the
format-independent `Snapshot` of `graph/src/realtime/`.

## Configuration

```bash
cargo run --release -p tm-graph -- --gtfs data/gtfs/sta.zip --feed-id sta \
  --realtime siri-et=https://efa.sta.bz.it/siri-lite/estimated-timetable \
  --realtime siri-vm=https://efa.sta.bz.it/siri-lite/vehicle-monitoring \
  --realtime siri-sx=https://efa.sta.bz.it/siri-lite/situation-exchange
```

The three kinds are read alike: the document says which service it delivers. Put
`siri-et` first, because VM and SX can name a journey that only ET explains (see
"Matching"). The interval, and what happens when a source fails, are those of all
real-time sources (`graph/README.md`).

## Requests

Only SIRI Lite over HTTP GET is supported, in XML or in JSON. There are no
subscriptions (the server would have to reach the graph) and no SIRI request by
POST: the public endpoints below do not need it.

An answer is one of these:

- **The whole state** (the URL has no `requestorId`). A missing item is
  withdrawn. For an item still present the graph keeps the newer report, as
  it does with changes. `MoreData` true is an error here, because a part
  cannot be told from the whole.
- **Only what changed** since the last request with the same `requestorId`
  (Entur): it is added to the state. `MoreData` true means that the next part can
  be asked for at once. The graph puts a value of its own after `requestorId=`,
  because a value that was used before gives only the changes since then. When an
  answer is lost it takes a new value, and the next answer is the whole state.
  The parts of one answer are asked for a second apart and count when the last
  one is there. An answer in more than 5 parts is an error, so ask for as much per
  part as the server allows (`maxSize` at Entur). All the parts, and the requests
  of the other sources on the same server, must fit its rate limit.

A whole answer must arrive within 20 seconds, else it counts as lost. The other
sources of the same graph wait for it. The timetable of STA has up to 14 MB and is
not compressed, so its graph needs about 6 Mbit/s; the largest answer that the graph
accepts, 64 MiB, needs 27 Mbit/s.

An answer that is not SIRI, is cut off or has `Status` set to `false` or `0`
leaves the state as it was. A `ResponseTimestamp` with an offset more than
5 minutes in the past counts as a failed delivery, even for an empty answer.

One answer must be about the operators of the feed. Ask a national
endpoint for one data set (`datasetId` at Entur), because vehicle numbers and
plain line numbers are not unique across operators. The requests have no header
of their own, so a server that demands a client name or a key in a header cannot
be used.

## State

The graph keeps the last report on each journey, vehicle and situation. When
both reports have a time, the newer one wins by `RecordedAtTime` (for a
situation, `VersionedAtTime` or `CreationTime`). A time in the future counts
as the time of receipt. Within one answer, a missing time also counts as the
time of receipt. Between answers, if either time is missing the later answer wins.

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

The service day is `DataFrameRef`, corrected by a day when the planned times, or
the predicted ones when there are no others, say so. Without it these times
decide. A cancellation without any time and day is about the run that its id had
last, else about the one of today, or the one that left after midnight of the day
before. A vehicle has no times: without a day it is on the run nearest to now. A
journey on a day without that trip is left out.

When several routes have the number of a line, an added run gets the one that
serves most of its stops, and a vehicle on an unknown journey gets none.

A journey whose id the feed does not have (a `DatedServiceJourney`, a number of
the control centre) is matched by its timetable: the only run of its line with
more than half of its calls at the same stop and planned minute. The id then
stands for that run until it comes with other planned times. VM and SX name
journeys without times, so they find such a run only once ET has explained it: a
vehicle in the answers after that, an alert at once, because situations are kept
as they came.

What does not match anything is left out.

## Meaning

| SIRI | Here |
| --- | --- |
| `Actual...Time`, else `Expected...Time` | predicted time of the call; a call with only planned times says nothing |
| `Cancellation` of a call, or `ArrivalStatus` and `DepartureStatus` `cancelled` | the stop is skipped |
| `Cancellation` of a journey | the run is cancelled |
| `ExtraJourney` | an added run, at the stops that the feed has, if they are at least two |
| `ExtraCall` | ignored, except in an `ExtraJourney`: the run keeps the stops of the timetable |
| `StopPointRef` of another platform of the planned station | the run calls there |
| Times without an offset | local time of the feed |
| `Occupancy`, `Delay` of VM, `PredictionInaccurate` | ignored |
| `Summary`, `Description` | in Italian, else English, else the first one; also from the SIRI 2.1 `PublishingActions` |
| `InfoLink` | the link in its `Uri`, by the language of its `Label` as for the texts; one whose `Uri` has no `http` or `https` link is left out |
| `Affects` | operators and networks (as agencies), lines, journeys, stop points, stop places with their platforms. A line or a journey that lists stops is meant at those stops only, and left out when the feed has none of them. A network with lines means those lines. None, or `AllLines` of no named network: the whole feed. Those of the consequences count before that of the situation, which can be wider: a stop instead of a line at that stop |
| First `Condition` of the consequences | effect of the alert; without a known one, `Severity` `severe` or `verySevere` gives significant delays |

An alert on a dated journey is about that trip on every day of the validity
period, or on its own day when there is none.

## Public endpoints

Checked on 2026-12-23, without credentials.

| Source | URL | Licence | Notes |
| --- | --- | --- | --- |
| Entur (Norway) | `https://api.entur.io/realtime/v1/rest/{et,vm,sx}` | [NLOD](https://developer.entur.no/terms-of-service) | XML, about 4 requests per minute. Its terms ask for an `ET-Client-Name` header, which the graph does not send; it answers without it. With a `requestorId` it sends only what changed |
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

All of the 914 have the train number that is in the id of the trip. The ET answer
for all of Norway (94 MB) is larger than the 64 MiB that the graph accepts.
