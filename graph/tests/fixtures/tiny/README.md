# Tiny GTFS fixture

Hand-written feed for `graph/tests`. Every row exists for a test:

- `STA` is a station (`location_type=1`, never returned), `A` is its child; `F` is served by no trip.
- `stops.txt` starts with a UTF-8 BOM; `routes.txt` is not sorted by `route_id`.
- `WK` runs Mon-Fri from Sun 2026-11-15 (so `valid_from` is Mon 2026-11-16) and is removed on Tue
  2026-12-08, when `HOL` (only in `calendar_dates.txt`) runs; `HOL` also runs on 2027-01-02,
  which makes that day `valid_to`.
- Route `R1`, A -> B -> C: `R1_0810_FAST` overtakes `R1_0805_SLOW` at B, so they land in
  different patterns. `R1_LATE` (24:30-25:00, Mon-Fri) is overtaken by the next day's
  `R1_0035_FAST` once shifted by one day, so they are split too.
- `R1_0900` has its stop times out of order and no time at B (interpolated to 09:10).
- `R1_0800` has `shape_dist_traveled` (cut by distance); the other `SH1` trips are projected.
- `R1_BACK_0830` runs C -> B -> A without a shape (straight-line geometry).
- Route `X9` runs only on Sun 2026-12-20 (service `XP`), A -> B -> C. `X9_0700` and `X9_0730` cannot
  be boarded at B and share a pattern: the restrictions of `X9_0700` at its first and last stop mean
  nothing. `X9_0800` has B on request (types 2 and 3, no restriction) and its `shape_dist_traveled`
  is in kilometres while `SH1` has metres, so its shape is cut by projection. Its `stop_headsign`
  changes along the way, so its headsign is its last stop. `X9_0830` cannot be left at B.
- `X9_0900` reaches C two minutes before it leaves B: C is moved to 09:12. Its headsign is only in
  `stop_times.txt`.
- `bikes_allowed` has every value: of `R1` some trips take a bicycle, some do not and of the
  others nobody says it.
- `X9_BROKEN` has a single stop time and `X9_GARBLED` goes back in time by a day: both are dropped at
  load.
