# Timetable import

One `tm-graph` process holds one feed. It reads the files once, keeps the result in memory unchanged and answers questions about it. The [README of the graph](../../graph/README.md) has the details; this page has the ideas.

## Reading a feed

The port opens first, and `/health` says `loading` while the files are read. Whether they are GTFS or NeTEx is seen from the content. Two readers (`gtfs.rs`, `netex.rs`) fill the same tables, and from there on the graph does not know which it was. Ids pass through unchanged, so what the publisher calls a trip is what the API calls it.

Real files have mistakes, and one bad trip must not take a network away. Missing times between two stops are interpolated, times that go back by up to 5 minutes are repaired, and trips beyond repair are left out and counted in the log. A NeTEx file that is not well-formed XML stops the load.

The `feed_version` is the start of the hash of the files. It tells the core when a timetable has changed.

## Patterns

RAPTOR follows a line once and trusts that the first trip to leave a stop is the first at every stop after it. Timetables do not promise that: an express can pass a slow train of the same line.

So the graph groups the trips by line, stops, and where boarding or alighting is forbidden, and then sorts each group into lanes: a trip goes into the first lane where it neither overtakes nor is overtaken, and if there is none it opens a new one. Each lane is a pattern. In the feed of a city with buses and trams this turns 943 groups into 950 patterns, so the price is small.

The times of a pattern are one block of numbers, trip by trip. Because trips are in order, the ones in a time window are found with two binary searches.

## Days and nights

A bus that leaves at 23:50 on Monday arrives on Tuesday, in the timetable at 24:20 of Monday. Rather than teach the search about midnight, the graph gives each answer on the clock of one day, *D*: trips of the day before come with 24 hours subtracted, trips of the next day with 24 hours added, all in one response. Times can be negative or beyond 24:00, and the core treats them as plain numbers. The lanes above are checked under the same shifts, because an answer mixes trips of three days.

A service day has 86,400 seconds here. When the clocks change, the trips of the day before or after are an hour off in a plan.

Networks can be in different time zones. The core shifts the times of each to its own clock, and shows every time with the offset at its stop.

## Real time

A graph with `--realtime` reads its sources again every 30 seconds. GTFS Realtime and [SIRI](siri.md) end up in the same form, and the rest of the graph does not know which one it was.

The loaded timetable stays as it is. What differs is an overlay on top of it:

- a trip that runs at other times or stops than planned is hidden from its pattern on that date and put into a pattern of its own, with the predicted times;
- a cancelled trip is hidden, an added one gets a pattern;
- a trip on time stays where it is.

A vehicle position can show that a bus has already left a stop, even when the source gives no trip update. The graph checks the departures next to the vehicle before copying a run. It keeps a run from a position alone only when a boarding time changes. The search, departure boards, trip details and refresh then use the same updated times.

Delays need no special case in the search this way: it reads patterns, and a late bus is simply in another one. Without that split a late bus could be overtaken inside its pattern, and the search would be wrong.

The overlay is built aside and swapped in one step. An answer names the version it was made with, the other calls of the same plan ask for that version, and the graph keeps the last two. So a plan sees one state of the world, unless two updates arrive while it runs.

Sources lose vehicles for minutes at a time. A trip that its source drops keeps its last predicted times for 10 minutes, because they are still nearer to the truth than the timetable, or until all sources are silent for some minutes. If its vehicle was waiting at the first stop it is taken to wait on: sources lose it there and have it again when it leaves. A cancellation does not get old: like an added trip it holds until its own source answers without it.

## Not read

`frequencies.txt`, `transfers.txt`, `levels.txt`, fares and demand-responsive services of GTFS; interchanges, fares and flexible lines of NeTEx, and [some of its calendar rules](../../graph/README.md#netex).
