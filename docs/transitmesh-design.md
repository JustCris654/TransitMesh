# TransitMesh: prototype idea

## The idea in one line

TransitMesh is a journey planner that finds the best route using any mode of transport and guides you along the way, even when you cross multiple regions.

## The problem

People who get around every day use several different modes: train, bus, bike, shared scooter, their own car, or a rental. Today's planners work well inside a single area, but when a trip crosses from one region to another, the results get worse or never come back at all. And once you pick a route, that's it: nothing follows you while you travel.

## What TransitMesh does

- **Plans across every mode.** Combines public transit, walking, micromobility, your own bike, a rental car, and your own car into one route.
- **Guides you along the trip.** Once you pick a route, it follows you in real time and gives turn-by-turn directions.
- **Adapts as you go.** If you move slower or faster than expected, or if traffic changes, it updates the route and times.

## The main idea: one search, no borders

At the centre is a single routing engine. Every search runs there, in one place.

### The core holds the big map

The core holds the entire street network from OpenStreetMap, even for all of Italy. From the map, we keep only what is needed to move around: roads, cycleways, footpaths, one-way streets, access rules, and speed limits. Buildings, land use, points of interest, and boundaries are discarded.

With the map kept locally, the core handles all street-level work on its own: walking, cycling, micromobility, driving, linking streets to stops, walk transfers between stops, and turn-by-turn navigation during the trip. Roads don't stop at regional borders because there is only one map.

Rough estimate, to be checked with a real import: the OSM extract for Italy is around 2 GB and, once filtered and compacted, should fit in a few GB of memory. One core instance is enough, and it can be replicated horizontally because the map is read-only and prepared once before startup.

### Regional graphs carry only public transit

Regions, such as Veneto, Lombardy, and Piedmont, are covered by regional graphs that attach to the core. Each graph carries only its region's public transit data, taken from GTFS or NeTEx: stops, routes, trips, and calendars, plus real-time updates later on.

A regional graph is not a full routing engine. It answers specific queries, and the core asks it for that information only when needed during a search. Adding a region means attaching its graph, without touching the core's map.

Because of this, regional borders disappear inside a search. The engine sees one continuous network and finds the best route even when it crosses three regions.

### To sum up

- **Core with the big map:** street network for the whole area, route search, navigation.
- **Attachable graphs:** public transit data only, one per region.

### Performance with RAPTOR

The assumption is that using RAPTOR for public transit won't lose much in performance: a single search needs very little data compared with the whole network, and the core fetches it from the right graph in a few milliseconds. RAPTOR runs in rounds, one per transfer, and a few rounds are usually enough, so requests to the graphs stay low if the core batches everything it needs for a round into a single request.

The thing to measure is long trips: for an interregional journey, RAPTOR can touch many routes and trips over a span of hours, and the data requested grows. If needed, the core can keep a cached copy of the day's timetables, which rarely change, and ask the graphs only for updates.

## Compared with OpenTripPlanner

In OpenTripPlanner, each router covers a single area and runs its own search. For a trip between two regions, you have to ask each router for a separate plan and then stitch the pieces together on the client side. At borders, the result can be worse than what is possible, and the work grows with each extra region.

In TransitMesh, an interregional trip is a single search, not a set of plans to stitch together.

## Why it matters

- Trips between regions become just as normal as trips inside a city.
- You can add a new region by attaching its graph, without rebuilding everything.
- Directions during the trip stay consistent even when you cross a border.

## What we want to verify with the prototype

1. Whether a single search across two regions gives routes as good as a single merged map.
2. Whether regional graphs can stay thin and independent, holding only public transit data.
3. Whether asking the graphs for data during a search costs only a few milliseconds, even for long trips.
4. How much memory the core really needs for the filtered Italian street map.
5. Whether following the user and recalculating the route is actually useful and not annoying.

## Open questions

- How many real trips cross regional borders?
- Which modes of transport are needed right from the first prototype?
- Should the prototype be able to use existing OpenTripPlanner routers?

## How it is prototyped

Each step becomes a draft to share: a draft PR with screenshots of the main routes, a short video, and Figma mocks or images if needed. Nothing is merged, published, or shared without Cristian's go-ahead.
