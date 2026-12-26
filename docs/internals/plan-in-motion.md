# Journey search in motion

The core holds the streets and the stops, but no timetable. Each graph serves one timetable as patterns, groups of trips that serve the same stops without overtaking. Follow the core as it requests the patterns it needs, round by round, until it has found the itineraries.

<!-- interactive: plan-in-motion -->

![Ten graphs surround the core. The selected itinerary leaves Bologna airport at 09:40 and arrives in Treviso at 12:32 after three transit legs.](../images/plan-in-motion.png)

[Play the recorded search on the documentation site](https://justcris654.github.io/TransitMesh/internals/plan-in-motion.html). Data from ACTV S.p.A. / Comune di Venezia, MOM Mobilità di Marca S.p.A., Trenitalia S.p.A. / CCISS MMTIS (GTFS by deryclem/trenitalia-gtfs), Trentino trasporti S.p.A., STA via Open Data Hub, TPER S.p.A. Walks © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors.

<!-- /interactive -->

The three recordings use ten feeds from the [Italian example deployment](../deploy.md#italian-example-deployments). Playback is slowed down. The searches took between 4 and 60 ms on 24 December 2026, before the optimisations in #75 and #77. [Search algorithm](search.md) explains each round.
