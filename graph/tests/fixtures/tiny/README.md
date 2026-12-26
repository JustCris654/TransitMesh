# Tiny GTFS fixture

This hand-written feed exercises the importer and query handlers in `graph/tests`. Every row exists for a test.

- **Stops.** The graph returns `A`, a child of station `STA`, but omits the station itself (`location_type=1`). No trip serves `F`.
- **File parsing.** `stops.txt` starts with a UTF-8 BOM. The rows in `routes.txt` are out of `route_id` order.
- **Calendar.** The weekday service `WK` starts its validity period on Sunday 2026-11-15, so `valid_from` is Monday 2026-11-16. On Tuesday 2026-12-08, `HOL` replaces the weekday service. Only `calendar_dates.txt` defines `HOL`. Its second service date, 2027-01-02, determines `valid_to`.
- **Overtaking.** On route `R1` from A via B to C, `R1_0810_FAST` overtakes `R1_0805_SLOW` at B. The graph assigns the trips to separate patterns. On weekdays `R1_LATE` runs from 24:30 to 25:00. The following service day's `R1_0035_FAST` can overtake it after the date shift, so those trips also need separate patterns.
- **Interpolation.** The stop times for `R1_0900` appear out of sequence. After sorting them, the graph interpolates the missing time at B as 09:10.
- **Geometry.** The graph uses `shape_dist_traveled` to extract segments of `R1_0800` and projects stops onto the shape for the other `SH1` trips. The return trip `R1_BACK_0830` runs from C via B to A without a shape, so the graph joins stops with straight lines.
- **Boarding and alighting.** Route `X9` runs from A via B to C only on Sunday 2026-12-20 (service `XP`). Both `X9_0700` and `X9_0730` prohibit boarding at B. They share a pattern because the restrictions on alighting at the first stop and boarding at the last stop of `X9_0700` have no effect. Passengers cannot alight from `X9_0830` at B.
- **Request stops and units.** On `X9_0800`, B is a request stop. The graph treats types 2 and 3 as unrestricted. The trip reports `shape_dist_traveled` in kilometres while `SH1` uses metres, so the graph falls back to projection. The `stop_headsign` varies by stop, so the graph uses the final stop name as the trip headsign.
- **Time correction.** On `X9_0900` the arrival at C precedes departure from B by two minutes. The graph moves the arrival to 09:12. Only `stop_times.txt` supplies the headsign.
- **Bicycles.** The fixture covers all values of `bikes_allowed`. Only 1 permits bicycles on board.
- **Invalid trips.** The importer skips `X9_BROKEN` because it has only one stop time and `X9_GARBLED` because its times go backwards by almost a day.
