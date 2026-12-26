# SIRI support

The timetable graph (`tm-graph`) reads three SIRI 2.0 / 2.1 services. Estimated Timetable (ET) provides journey updates, Vehicle Monitoring (VM) reports vehicle positions and Situation Exchange (SX) supplies alerts.

In `graph/src/realtime/siri/`, `document.rs` parses deliveries, `matching.rs` identifies stops, routes and trips in the static timetable (feed), and `mapping.rs` translates SIRI elements into updates. The source state in `mod.rs` supplies the format-independent `Snapshot` used by `graph/src/realtime/`.

## Configuration

```bash
cargo run --release -p tm-graph -- --gtfs data/gtfs/sta.zip --feed-id sta \
  --realtime siri-et=https://efa.sta.bz.it/siri-lite/estimated-timetable \
  --realtime siri-vm=https://efa.sta.bz.it/siri-lite/vehicle-monitoring \
  --realtime siri-sx=https://efa.sta.bz.it/siri-lite/situation-exchange
```

The document identifies the service, so the graph uses the same parser for all three source types. List `siri-et` first. VM and SX can refer to journeys that the graph can identify only after processing ET (see "Matching"). SIRI uses the same polling interval and failure handling as other real-time sources (`graph/README.md`).

## Requests

The graph polls SIRI Lite endpoints with HTTP GET and accepts XML or JSON. It does not support subscriptions, which would require the server to connect to the graph, or POST requests, which the public endpoints below do not require.

The URL determines how the graph interprets each delivery.

- **Full snapshot.** Without `requestorId`, the graph withdraws missing items. For items still present, it keeps the newer report even if the latest delivery contains older information. The graph rejects `MoreData` set to true because it cannot distinguish a partial snapshot from a complete replacement.
- **Incremental updates.** With `requestorId`, Entur returns changes since the previous request with that ID. The graph generates a fresh value for `requestorId=` so the first request retrieves a complete snapshot. After a lost response it changes the ID again to recover any missed updates.

In incremental mode, `MoreData` set to true indicates another part. The graph normally waits a second between parts and publishes the update after the last part arrives. It rejects deliveries requiring more than 5 parts. Set the largest page size the server permits (`maxSize` at Entur). Include all parts and all other requests to the same server when checking its rate limit.

Each HTTP request has a 20-second timeout. The graph polls sources in parallel and waits for the batch before processing responses. STA's uncompressed timetable can reach 14 MB, which requires about 6 Mbit/s to meet the timeout. A response at the graph's limit of 64 MiB requires 27 Mbit/s.

The graph rejects truncated or non-SIRI responses and deliveries with `Status` set to `false` or `0`. It also rejects an offset-qualified `ResponseTimestamp` more than 5 minutes old, even in an empty delivery. Such a failure leaves the previous state in use for up to 5 minutes after the last valid response.

Limit each source to the feed's operators. Vehicle numbers and public line numbers can coincide across operators, so select a single dataset on national endpoints (`datasetId` at Entur). The graph cannot supply custom headers such as a mandatory client name or API key.

## State

For each source the graph retains the latest report for each journey, vehicle and situation. It compares `RecordedAtTime` for journeys and vehicles, and `VersionedAtTime` or `CreationTime` for situations. It caps future timestamps at the time of receipt. Within a delivery, a missing timestamp also counts as the time of receipt. Across deliveries, the later delivery takes precedence if either report lacks a timestamp.

| Item | Expiry |
| --- | --- |
| Journey | 30 minutes after the latest scheduled or predicted call |
| Vehicle | At `ValidUntilTime`, otherwise 10 minutes after `RecordedAtTime` |
| Situation | At the end of the last `ValidityPeriod` or when `Progress` is `closed` |

## Matching

The graph tries an exact ID match first, then looks for a unique local ID after removing the authority, type and version. For example, `XY:Quay:A`, `XY:ScheduledStopPoint:A:3` and GTFS stop `A` can match, as can `IT:ITH10:ScheduledStopPoint:702:0:9445` and `it:22021:702:0:9445`. IDs with different explicit authorities never match. Both `LineRef` and `PublishedLineName` can identify routes by short name.

A trip instance is a trip on a particular service date. The graph starts with `DataFrameRef` and adjusts the date by a day if scheduled times indicate a closer match. It uses predicted times if scheduled times are absent. Without a service date, the graph derives the date from the times.

For a cancellation without times or a date, the graph uses the last instance associated with the ID, otherwise today's instance or the previous service day's instance if the trip starts at or after 24:00. For an undated vehicle report without call times, it selects the instance nearest to the current time. The graph omits scheduled journeys on dates when the trip does not operate.

Where several routes share a line number, the graph assigns an added trip to the route serving the most calls. It cannot infer a unique route from that number alone for a vehicle on an unknown journey.

For an unfamiliar journey ID (such as a `DatedServiceJourney` or control centre identifier), the graph compares scheduled calls on candidate routes. The best candidate must match more than half the calls and score higher than every other candidate. Each matching call must correspond to a stop on the trip with a scheduled time less than a minute from the reported schedule. Scheduled times distinguish repeated visits to a stop. The graph can reuse the association in later reports unless the scheduled times indicate a different instance.

VM and SX can refer to these journeys without call times. ET must establish the association first. Subsequent vehicle reports can then use it. Alerts can use it immediately because the graph retains the original situations. The graph omits unmatched items.

## SIRI field mapping

| SIRI | Graph interpretation |
| --- | --- |
| `Actual...Time`, otherwise `Expected...Time` | Use the reported time for the call. Scheduled times alone supply no prediction. |
| Call `Cancellation`, or `cancelled` in both `ArrivalStatus` and `DepartureStatus` (in the only one if the other is absent) | Skip the stop. |
| Journey `Cancellation` | Cancel the trip instance. |
| `ExtraJourney` | Add a trip if the feed recognises at least two of its stops. |
| `ExtraCall` | Ignore extra calls outside an `ExtraJourney` to preserve the scheduled stop sequence. |
| `StopPointRef` for another platform at the scheduled station | Use that platform unless the trip already serves it. |
| Times without an offset | Interpret the time in the feed's time zone. |
| `Occupancy`, VM `Delay`, `PredictionInaccurate` | Ignore these fields. |
| `Summary`, `Description` | Prefer Italian, then English, then the first text. Include texts from SIRI 2.1 `PublishingActions`. |
| `InfoLink` | Use the `Uri` and apply the same language preference to the `Label`. Discard a link if its `Uri` lacks an `http` or `https` URL. |
| `Affects` | Match operators and networks as agencies, lines, journeys, stop points and stop places with their platforms. Restrict a line or journey to its listed stops and omit the target if none match. A network listing lines targets those lines. Absent targets or `AllLines` without a named network cover the feed. Consequence targets take precedence because they may be more specific, such as a line at a stop instead of the entire stop. |
| First `Condition` in the consequences | Set the alert effect. If the condition is unknown, `Severity` of `severe` or `verySevere` indicates significant delays. |

An alert targeting a dated journey applies to that trip on every day in the validity period. Without a validity period it applies only on the specified date.

## Public endpoints

The following observations come from unauthenticated requests on 2026-12-23.

| Source | URL | Licence | Observations |
| --- | --- | --- | --- |
| Entur (Norway) | `https://api.entur.io/realtime/v1/rest/{et,vm,sx}` | [NLOD](https://developer.entur.no/terms-of-service) | XML, about 4 requests per minute. Entur's terms request an `ET-Client-Name` header. The graph omits it and received responses without it. Requests with `requestorId` returned incremental updates. |
| STA (South Tyrol) | `https://efa.sta.bz.it/siri-lite/{estimated-timetable,vehicle-monitoring,situation-exchange}` | not stated (the same operator's GTFS feed is CC0) | Full JSON snapshots |
| Piemonte (`sirap.bip.piemonte.it`) | | | HTTP 401 without credentials |

The matching test compared one ET delivery per dataset from the night of 2026-12-22 to 2026-12-23 with the corresponding operator's GTFS feed.

| Dataset | ET journeys | Matches |
| --- | ---: | ---: |
| Entur `FLT` (airport trains) | 219 | 219 by ID |
| Entur `SKY` (Bergen buses and trams) | 558 | 558 by ID |
| Entur `AKT` (Agder buses) | 97 | 97 by ID |
| Entur `VYG` (trains) | 914 | 914 by timetable. ET supplied only `DatedServiceJourney` IDs. |
| STA | 4 | 4 by timetable. The resulting associations also identified all 4 vehicles in VM. |

For all 914 VYG journeys, the train number matched the number in the GTFS trip ID. The national ET response for Norway (94 MB) exceeded the graph's 64 MiB limit.
