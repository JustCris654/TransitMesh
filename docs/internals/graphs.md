# Timetables and real-time updates

Each `tm-graph` process serves one timetable dataset (feed). The graph builds an immutable in-memory timetable at startup. It answers queries from the core, the service that plans journeys, and applies real-time updates in a separate overlay. The [graph README](../../graph/README.md) describes the file formats and implementation.

## Feed import

The graph opens its port before loading the feed so that `/health` can report `loading` during import. It detects GTFS or NeTEx from the contents. Both importers (`gtfs.rs` and `netex.rs`) populate the same tables and preserve the publisher's IDs. The query code works with either format.

A single invalid trip need not make a whole network unavailable. The graph interpolates missing intermediate times and corrects times that go backwards by up to 5 minutes. It skips trips it cannot repair and logs a count. Malformed NeTEx XML, however, prevents the graph from loading the dataset.

The graph uses the first part of the input data hash as `feed_version`. The core uses this version to detect timetable changes.

## Patterns

A pattern groups trips that follow the same stop sequence without overtaking. RAPTOR scans a pattern once per round and tracks the earliest feasible trip as it passes each stop. This works only if that trip reaches every subsequent stop no later than any trip behind it. An express that overtakes a local service violates this first-in, first-out (FIFO) property.

The graph first groups trips by route, stop sequence and boarding and alighting restrictions. In order of first departure, it assigns each trip to the first pattern in its group that preserves FIFO, creating a pattern if necessary. This adds few patterns. The 943 groups of the [ACTV feed](../../graph/README.md#performance-actv-feed_version-e51d7f890eb9), which covers the buses and trams of Venice, produce 950 patterns.

The graph stores each pattern's times in contiguous rows, one per trip. Two binary searches bound the rows that can overlap a query window. At import time the graph also groups rows whose times at every stop are identical or differ by a constant whole-day offset. Queries can then check for duplicate departures among these candidates without scanning the entire pattern. The service calendar, train number, bicycle filter and real-time data determine which copies a query can omit.

## Service days and time zones

A bus that leaves at 23:50 on Monday and arrives at 00:20 on Tuesday has a scheduled arrival of 24:20 on Monday's service-day clock. For a reference date *D*, the graph returns trips from three service dates on the same clock. It subtracts 24 hours from the previous day's times and adds 24 hours to the next day's. The graph checks FIFO under the same shifts when it builds patterns, because one response combines trips from the three dates.

The search therefore needs no special case for midnight. It compares integer times, including negative values and times after 24:00. The fixed interval of 86,400 seconds between service days has a cost. Across a daylight saving time transition, times from an adjacent service day can be an hour out.

For feeds in different time zones, the core converts times to the planning clock for the search. It returns timestamps with the local UTC offset at each stop.

## Real time

With `--realtime`, the graph polls its sources every 30 seconds by default. The GTFS Realtime and [SIRI](siri.md) parsers produce snapshots in a common format. The graph combines them into an overlay that changes which trip instances (trips on specific service dates) the search sees.

- If times or stops change, the graph hides the instance from its scheduled pattern for that date. It groups updated instances into separate FIFO patterns using predicted times.
- The graph hides canceled instances and includes added trips in overlay patterns.
- An on-time instance with unchanged stops stays in its scheduled pattern.

A delay can allow another vehicle to overtake. Keeping updated instances separate preserves FIFO without requiring the search to handle delays explicitly.

Even without a trip update, a recent vehicle position can show that a bus has left a stop or is still approaching it. The graph checks nearby departures before copying a trip instance. A position alone produces an update only if it changes a boarding time. The graph assumes that the vehicle cannot reach the next stop before the measurement time plus the estimated remaining travel time. The search, departure boards, trip details and itinerary refreshes then use the same corrected times.

The graph builds each overlay outside the request path and swaps it in atomically. On subsequent calls to the same graph during a search, the core requests the version from the first response. The graph retains the two latest versions. All requests of a search thus see the same real-time state unless two updates arrive while it runs. If the requested version has expired, the graph uses the current version.

Sources often lose a vehicle for some minutes. Its last predictions are then still closer to reality than the timetable, so the graph retains them for up to 10 minutes from the last report, provided at least one source remains active. Fresh positions can constrain those times without restarting the retention period. A vehicle that disappears while waiting at its first stop usually reappears when it departs. The graph therefore keeps its predicted departure at least a minute in the future and shifts subsequent times accordingly. This rule expires with the predictions or 20 minutes after the scheduled departure, whichever comes first. Cancellations and added trips follow a different rule. If their source falls silent, the graph retains them until the trip ends. A valid response from that source that omits the trip withdraws the cancellation or addition.

## Unsupported data

The graph ignores GTFS `frequencies.txt`, `transfers.txt`, `levels.txt`, fares and demand-responsive services. It also omits NeTEx interchanges, fares, flexible lines and [some calendar rules](../../graph/README.md#netex).
