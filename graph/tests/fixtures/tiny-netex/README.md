# Tiny NeTEx fixture

Hand-written dataset for `graph/tests/netex.rs`: the service of [`../tiny`](../tiny/README.md) in
NeTEx, with the same ids. The files differ in style on purpose, as the national profiles do:

- `stops.xml` is a stop registry with its own version numbers: a `StopPlace` with a `Quay` (`STA`,
  `A`), others that are served themselves, and `F`, which no journey serves.
- `shared.xml` has what the line files refer to, in frames nested in a `CompositeFrame`: operator,
  time zone, stop points with their assignments, links and calendar. `WK` is a weekday rule on a
  period minus one day, `SA` a `UicOperatingPeriod` with `ValidDayBits`, `HOL` two single days,
  one of them moved by a second version of its assignment, and the holidays of the period, which
  the file does not name.
  `D` and `E` are only stop points with a location. Line `R1` is here in an older version.
- `lines/R1.xml` follows the Nordic profile: default namespace, line and direction on the `Route`,
  `linksInSequence`, times without a reference to the point. The links of `R1:short` are only
  found by their two ends. `R1_0900` has no time at B and a pattern without links, because along a
  shape the missing time would follow the distance. `R1_WITHDRAWN` is cancelled in its version 2.
- `lines/X9-T1.xml` follows the Italian profile: prefixed names, line in a `RouteView` or
  `FlexibleLineView`, `OnwardServiceLinkRef` on the points, points and times in the order of their
  ids ("10" before "2"). `X9` runs on the days of its `DatedServiceJourney`s.
- What `bikes_allowed` says in the GTFS is in the `facilities` of the journeys, or of their line
  for `X9` and `T1` (`T1_SA_1000` has its own), some written there and some by reference to a
  set of `shared.xml`.
- `X9_CANCELLED` runs on no day, `X9_LOST` has an unknown pattern and the line `FLEX` is on demand:
  the loader leaves their journeys out, and `X9_BROKEN` and `X9_GARBLED` as in the GTFS.
