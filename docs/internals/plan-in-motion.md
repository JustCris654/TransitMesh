# A plan in motion

This is what happens between a question and its answer. The large circle is the core with the stops of all networks; the small ones are the graphs, each with the stops of its own network and nothing else. Press play and watch what they say to each other.

<!-- interactive: plan-in-motion -->

![The core in the middle and ten graphs around it, in the third round of a plan from Bologna airport to Treviso](../images/plan-in-motion.png)

[Play it on the documentation site](https://justcris654.github.io/TransitMesh/internals/plan-in-motion.html).

<!-- /interactive -->

## What to look at

**Most of the map stays dark.** On the short trip across the lagoon eight of the ten graphs are never asked. Even on the longest one the core gets only the lines that stop somewhere it has reached.

**Every round goes further, and then it ends.** The first asks about a handful of stops. On the two long trips the third or fourth asks about thousands, because by then the search has reached the railway. Then it dries up: once a way to the destination is known, whatever arrives much later is not followed any more.

**The graphs never speak to each other.** All links end at the core. A graph is asked about its own stops, in its own words, and does not learn why. That a bus stop in Cavalese has anything to do with a ferry in Chioggia is known only in the middle, where the streets are.

**The questions of a round leave together.** Eight networks are asked in about the time that the slowest one needs.

## How the recordings were made

These are three real plans, slowed down. Nothing in them is invented, but the pauses are: the real plans took between 4 and 60 milliseconds.

On 24 December 2026 a core with the streets of north-east Italy planned over the ten graphs of `actv-aut`, `mom-treviso`, `trenitalia`, `actv-nav`, `tt-urbano`, `tt-extra`, `sta`, `tper-bo`, `tper-fe` and `tper-mx`, for Tuesday 29 December at 09:00. Every call went through a small proxy that wrote it down, and a build of the core with extra output wrote down the rounds. Each plan was the first of a fresh core, so it also shows the calendar calls, which later plans of the same day do not need. The sizes are those of the binary answers. The times under "in reality" are the medians that a core without the proxy reported for 101 repeated requests, on an Apple M4 Max with other work going on.

Stops closer than about 450 metres are drawn as one dot. A line with several sets of stops counts once for each, because that is what a graph sends: a [pattern](graphs.md#patterns). The credits of the data are in [Data and licences](../data-licences.md#data-in-this-documentation).
