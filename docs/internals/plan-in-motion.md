# Journey search in motion

The core plans journeys using streets and stops. Each graph serves a timetable. Follow the requests and responses as the core finds patterns near the origin, checks transfers and selects itineraries.

<!-- interactive: plan-in-motion -->

![Ten graphs surround the core. The selected itinerary leaves Bologna airport at 09:40 and arrives in Treviso at 12:32 after three transit legs.](../images/plan-in-motion.png)

[Play the recorded search on the documentation site](https://justcris654.github.io/TransitMesh/internals/plan-in-motion.html). Data from ACTV S.p.A. / Comune di Venezia, MOM Mobilità di Marca S.p.A., Trenitalia S.p.A. / CCISS MMTIS (GTFS by deryclem/trenitalia-gtfs), Trentino trasporti S.p.A., STA via Open Data Hub, TPER S.p.A. Walks © [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors.

<!-- /interactive -->

The three recordings use ten feeds from the [Italian example deployment](../deploy.md#italian-example-deployments). Playback slows down searches that took milliseconds on 24 December 2026, before the optimisations in #75 and #77. The hardware and build revision were not recorded. [Search algorithm](search.md) explains each round.
