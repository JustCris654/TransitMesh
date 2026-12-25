# Search algorithm

What the core does between a request and its answer. The code is in `core/src/planner.rs` (the order of things), `graphs.rs` (the choice of the networks), `raptor.rs` (the search) and `plan.rs` (the rules for the answer).

## The ends of a journey

The origin and the destination are points. Each is projected onto the nearest street within 500 m; if there is none, the answer is the error `outside_coverage`. From there a search over the streets finds every stop within `max_access_m`, 1 km unless the request says otherwise. A second one, straight to the destination, gives the direct walk, up to 5 km.

An end can also be a place, such as a station (`from_place`, `to_place`). Then each of its stops is the end itself, with a walk of 0 m.

A stop whose walk alone is as long as the walk to the destination is dropped, because nobody would take a bus from there.

## Which networks are asked

A plan inside one town should not wait for the buses of another. The core chooses the networks of each plan from what it has in memory, without a call:

1. **Endpoint networks** have a stop near the origin or the destination.
2. **The corridor** is an ellipse around the two places: a stop `s` is in it when `d(origin, s) + d(s, destination)` is at most 1.5 times the distance between them, plus 2 km.
3. **Bridge networks** have at least two stops in the corridor and can be reached from an endpoint network by way of networks that touch: two touch when there is a walk of up to 1 km between a stop of the one and a stop of the other.

A network whose timetable does not cover the date is left out with a warning. If those are the only ones near one end and nothing is found, the error `date_out_of_range` names the dates that they have.

The corridor is a heuristic. A network that helps only by way of a longer detour is not asked, unless it has a stop near one of the ends.

## The rounds

The search is [RAPTOR](https://www.microsoft.com/en-us/research/publication/round-based-public-transit-routing/) (Delling, Pajor and Werneck), changed in one respect: the timetable is not there at the start. It arrives while the search runs, and only the part that the search touches.

Round *k* finds the earliest arrival at every stop with at most *k* rides:

1. **Ask.** The stops that the round before reached and that nobody has asked about yet are split by network. Each network gets one `POST /v1/patterns-by-stops`, all at the same time, with its own stops, the hours of interest and the lines that the core already has. The answer has every other line that can be boarded there, with all its trips in those hours.
2. **Ride.** Every line at a newly reached stop is followed once from its first such stop, always on the earliest trip that can be caught.
3. **Walk.** From the stops reached by a ride the core adds the walks to other stops, which it computed when it linked them. A change takes 60 seconds on top of its walk.

The search ends when a round reaches nothing new or after 11 rounds (10 changes). What arrives more than 20 minutes after the best arrival so far is not followed any further, so the rounds get smaller again. (Why not at once is told [below](#from-arrivals-to-departures).)

A line, in the timetable of a graph, is a *pattern*: trips with the same stops, in which none overtakes another. That is why the first trip to leave a stop is always the right one to take. [The graph](graphs.md#patterns) takes care of it.

### Why the calls stay few

- One question per network and round, whatever the number of stops, up to 10,000.
- The answer depends on the line and the hours, not on the stop that was asked about. A line that came in round 1 is complete for all rounds that follow.
- No line is sent twice and no stop is asked about twice, unless the hours grow.

### How many hours to load

A search starts with the timetable of the next 3 hours, plus the length of the trip at 30 km/h. If the best arrival is later than that, or there is none, something faster could be missing. An option with fewer changes may arrive later than the best one, so 30 minutes for each of its changes count too. The core then asks for the missing hours and at least two more, one call per network for all the stops so far, and searches again. A trip of any length gets its real best arrival this way, and short ones do not pay for it.

## From arrivals to departures

The first search says: leave now, be there at 12:32. It does not say that leaving twenty minutes later is just as good. So for each arrival the same rounds run backward, from the destination at that time, and find the **latest departure**. Two trips that use the same train differ only in how long you wait, and this takes the one without the wait. The backward search looks only at stops that the forward one reached in time, so it needs no line that is not there.

**Later departures** come from the same pair of searches, started 2 minutes after the departure of the fastest option, until there is one option more than was asked for or the search window is over (3 hours by default). The one too many shows whether the last one is [worth its effort](#what-is-offered). The first search goes on past its best arrival for them: most stops that a later departure needs are then part of its own rounds, and need no more calls.

Between two cities a search reaches most stops of a region, and one for each departure would do so again and again. But the first one has seen every journey that arrives until it stopped. So the core runs one search back from that moment, which tells for each stop the latest time to be there and still arrive. The searches for the departures that follow keep to the stops where they are in time: some hundreds instead of a hundred thousand. When the next departure arrives later than that moment, the core searches in full again.

**Arrive by** swaps the two directions. The rounds that ask the graphs run back from the destination, and the forward ones give the earliest arrival for each departure.

## What is offered

Every option of a search is best for its number of changes. Not all of them are worth showing:

- an option has to save at least 2 minutes for every change that it has more than another one, counting both a later departure and an earlier arrival;
- next to an option with no more changes, the time that it saves has to be worth its effort: at most two minutes more of it for every minute saved. Effort is time on the way, and walking counts twice. A longer ride does not count, since a slow train can be the cheaper one. Without this rule the first answer can be one minute on a bus and then three kilometres on foot, because that arrives before the next direct bus. A later departure can take an earlier one out in this way. The search only knows the first arrival, so what is left out may have hidden a journey that arrives a little later with less to walk: the core then searches once more from the same time, only with stops that are nearer to the two ends;
- an option with fewer changes than the fastest may arrive up to 30 minutes later for each change it spares;
- a journey that walks as far as the direct walk is left out;
- the direct walk itself is shown when it is at most 2 km or gets there first.

If nothing leaves in the search window and there is no walk either, the answer is the next departure within 24 hours.

A change is marked as tight when a small delay breaks it and the next departure costs more than 30 minutes.

## With shared vehicles

With `sharing_modes` the core also looks for the stops that a shared bicycle, kick scooter, moped or car brings within 15 minutes. They join the ones in walking distance for a search of their own, which runs first; the others then find its lines already there. It takes up to four searches, because what is free depends on when somebody gets there. A journey with a vehicle is offered on top of the others when it saves at least 5 minutes. The fastest trip from door to door on each kind of vehicle needs no timetable at all. [Streets and vehicles](streets.md#shared-vehicles) has the rules.

What is free now may be gone soon: vehicles found on the street count for the next 30 minutes, after that only stations do.

## With the traveller's own vehicle

`own_vehicle` asks for a bicycle, a kick scooter or a car of the traveller. What it may be used for makes a search of its own each, at the same time as the usual one, so the journeys without it stay exactly those of a request that does not ask:

- **The whole way** needs no timetable. It is one search over the streets.
- **Left near a stop.** The core finds all parking places within reach of the vehicle, and from each the stops within a short walk. A station counts as a whole, so a place on one side serves the platforms of the other. These stops, with the time that the ride takes, are the beginning of a usual search. For a vehicle that waits somewhere, `parked_at`, the same runs at the other end.
- **On board.** The search asks the graphs only for trips that take a bicycle, and may also ride between two stops, up to 15 minutes.

Without traffic a car beats everything else, so a plan would drive into the middle of the city and take the metro for one stop. Two rules keep it a way to a train: the car stays at least a third of the way from the destination, and it is not driven past it.

A journey that leaves the vehicle near a stop has to be worth it: it must save time against the journeys on foot in the same answer. When none does, the core searches once more with rides half as long, because a long ride that arrives a little earlier can hide a short one that is the better offer. The way back is never dropped for being slow, since the traveller has to fetch the vehicle anyway.

## From on board

With `on_board` the request names a trip instead of an origin. That one run becomes a line of its own, which begins at a stop that exists only for this search. Staying on, getting off and changing are then rides like any others, and the search needs no special case. If the vehicle should already have left its next stop, it is taken to be that much late from there on.

## When a network does not answer

A call has 5 seconds. A network that fails is not asked again in this plan, and `warnings` names it. The lines that it sent before stay in the search. If only the last call fails, the one for the shapes, the rides stay and are drawn as straight lines, as long as another network has answered. When none of the networks answered the error is `graph_unavailable`. The next plan asks again, because nothing is remembered.

## The same train twice

Networks overlap. A train can be in the feed of its region and in the national one, sometimes with other times. TransitMesh merges nothing in advance. It compares when an answer is put together, and takes two departures for one train only when they have the same number, leave at most 2 minutes and 1 km apart and go the same way, because hiding a train is worse than showing it twice. The rules are in the [contract](../contracts.md#36-grpc-api), how they are applied is in the [README of the core](../../core/README.md#one-train-in-several-feeds).

## Watching it work

`timing` in every answer has the total time, the time spent waiting for the graphs, the number of rounds and calls, and per network its role (`endpoint` or `bridge`), calls and milliseconds. `graph_ms` adds up all the calls, `graph_wall_ms` is the time actually waited, which is less because calls overlap. The core logs the same for every plan, with the time of each call.

`rounds` counts those of every search that can ask the graphs, the ones for later departures too. The searches back are not in it. A plan with 26 rounds is not a journey with 26 rides.

## How it is tested

`core/tests/plan_oracle.rs` compares the planner with an exhaustive search on random networks: every journey can be travelled, none is missed and none is beaten by another. It does so for leaving after, arriving by and from on board. `core/tests/plan_multi_graph.rs` runs three networks whose ids collide on purpose, with one of them slow, down or missing.
