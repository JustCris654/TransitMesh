# Architecture

Most journey planners merge the streets and all timetables into one large graph, and answer from that. For one region this works well. With every new network the graph grows, and with every new timetable it has to be built again. One planner for each region avoids that, but then the best journey is often one that crosses the border between two of them.

TransitMesh keeps things apart until somebody asks. One process, the core, has the streets and runs the search. Each timetable is in a small process of its own, a graph. The core knows where the stops of all networks are, but not when anything runs. It asks for that while it searches.

![The core links stops from all feeds to the street network, computes walking transfers and searches across networks. Each graph serves one timetable and its real-time updates.](../images/architecture.svg)

The rest of this page is about the few decisions that everything else follows from: what each one gives, and what it costs.

## One core, many graphs

A timetable changes every few weeks, a street map a few times a year, and every operator publishes in its own rhythm. So the parts that change together live together. A graph has the timetable of one operator, its calendar, the shapes of its lines and its real time. It does not know that other graphs exist, and two of them do not have to agree on anything, not even on ids: a stop is always meant together with its network.

This makes a network cheap to add and safe to lose. A town network loads in milliseconds and takes 10 MB of memory. When a graph crashes or needs more than 5 seconds, the plan goes on without it and says so in its `warnings`. There is an error only when no network is left. And graphs can run where their data is, on several machines, shared by several cores.

The price is a call over the network where others read memory. A plan makes some tens of calls, so core and graphs belong in the same data centre, and the calls had to be made few and small: see [below](#the-timetable-comes-during-the-search). There are also more processes to look after, one for each network.

## Streets and search in the core

What joins two networks is the street between their stops. That is why the core has the streets, and why it alone can search across networks. When it builds its picture of the networks it links every stop to the nearest street and finds all walks between stops up to 1 km apart, inside a network and between two. From then on a change from a bus of one operator to a train of another is like any other change.

The core never opens a timetable. It keeps for each stop its name, its place on the map and little more. Even for 44 networks that is small next to the streets, which take most of its memory, and it does not grow with the number of trips.

The cost is in the streets. They are loaded once, at the start, and one core has to hold them all: 4.2 GB for a country with 67.6 million nodes. To change the map, the core restarts.

[Streets and vehicles](streets.md) and [The timetables](graphs.md) describe the two halves.

## The timetable comes during the search

The search is RAPTOR, which works in rounds. After the first round it knows every stop that one ride can reach, after the second those that need two, and so on. That fits a timetable that is somewhere else: before each round the core asks the graphs which lines stop, in these hours, at the stops that it has just reached. Each graph gets one question for each round, all graphs at the same time, and a line that has once arrived is not asked for again.

![The core queries the bus graph in round one, both graphs in round two and the rail graph in round three. A walk connects the village bus to the train into the city. No further transfer improves the arrival time.](../images/rounds.svg)

So a plan loads the small part of the timetables that it needs, and most networks hear nothing of it. Over ten networks a plan takes about 5 ms in the median of the [benchmark](../../bench/results/results.md). Only small things are worked out in advance: a graph sorts its trips into lines while it reads the file, and the core finds the walks between the stops. Both take from milliseconds to a few seconds. No journey is computed before somebody asks, so a new timetable is ready almost as soon as it is read.

There are faster algorithms. They prepare shortcuts for minutes or hours, and every change of a timetable makes that work old. A network that would help only through a long detour is another cost: to keep the questions few, the core asks the networks near the two ends and those between them, and not the others.

[The search](search.md) has the rounds in detail, and [A plan in motion](plan-in-motion.md) shows one.

## Networks that come and go

A graph that starts tells the core its name and its address. The core fetches the stops, links them and plans with them. When the graph stops, it says goodbye. When it comes back with another file, the core sees another version and fetches it again. The networks of a deployment are therefore whatever runs at the moment: nothing lists them in one place, and a core that restarts learns them again from the graphs, which repeat their message every 30 seconds.

In return somebody has to be trusted. Whoever has the secret of the core can add a network to all its plans. A graph that dies without a word stays in the list, since the core cannot tell a crash from a short trouble of the network. Plans go on without it until it is back or somebody removes it.

## Pictures that never change

Everything that a plan needs to know about the networks is in one object, the planner: the stops in one numbering, the walks, which networks touch. Once it is built it never changes. When a network comes, goes or has a new timetable, the core builds the next planner next to the one in use, and then swaps the two.

![The core serves requests with planner 1 while building planner 2. Requests already in progress finish on planner 1. New requests use planner 2 after the swap.](../images/generations.svg)

No request ever sees half of a change. All the building happens outside the lock that guards the planner in use, which is held only for the moment of the swap, and a request takes it only to pick up the planner. A plan under way ends on the one that it began with. The same idea returns in all live data: the state of the shared vehicles and the real time of a graph are pictures too, swapped as a whole.

It costs the memory of two planners for a moment, and a short delay: a new network is in use about half a second after it has announced itself, most of which is a wait for others that may start at the same time. The streets do not take part, because all planners share them. [Networks at run time](hot-reload.md) goes through the cases.

## Real time as a layer

Delays do not change the timetable in a graph. The graph keeps the file as it was published and lays over it what the sources say now. A bus that is late disappears from the lines of the timetable, and stands in a line of its own with the times that are expected.

![Buses are scheduled for 8:10, 8:20 and 8:30. The 8:10 bus is delayed until 8:24. The search uses the updated departure order of 8:20, 8:24 and 8:30.](../images/realtime.svg)

The search needs no special case for this: what it gets are lines and times, as always. When a source falls silent, the layer goes and the timetable is there, untouched. All questions of one plan get the same layer, so half a plan cannot be made with old times.

The layer is only as good as its source. If one uses ids that the timetable does not have, the graph matches a trip only when exactly one fits, and leaves out the rest. [The timetables](graphs.md#real-time) has the rules.

## Nothing kept about travellers

A request holds everything that the core needs to answer it, and the core forgets it when the answer is out. There are no accounts and no sessions. An app that follows a journey sends the journey with every question. The logs have times and numbers of calls, but no trip, stop, place or position.

That makes several cores behind a load balancer simple, because any of them can answer anything. It also means that some things have to be done by the app: it keeps the chosen journey and the place where a bicycle was left, and it asks again when it wants to know whether a train is late. The core sends no notifications.

## In the repository

- `core/`: the core, with its street network, search and APIs. [README](../../core/README.md)
- `graph/`: the graph, with the readers of GTFS, NeTEx, GTFS Realtime and SIRI. [README](../../graph/README.md)
- `contract/`: the types of the calls between the two, and of the JSON API. The [contract](../contracts.md) describes them.
- `proto/`: the [gRPC API](../api.md) for apps
- `web/`: the web app. [README](../../web/README.md)
- `bench/`: the benchmark and its results. [README](../../bench/README.md)
- `feeds/`, `scripts/`: the example with many networks. [README](../../feeds/README.md)
- `docs/`, `site/`: these pages, and the program that makes the site from them

To change something, start with [`AGENTS.md`](../../AGENTS.md). It has the commands for building and testing, and the changes that touch several places at once.
