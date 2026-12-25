# Streets and vehicles

At startup the core builds a single street network from an OpenStreetMap (OSM) extract. The journey planner uses it for walking, transfers between stops, shared vehicles and the traveller's own vehicle. The [core README](../../core/README.md#street-network) documents the routing rules, limits and measurements.

## Street graph

OSM nodes describe bends as well as junctions. The core retains junctions, way endpoints and other routing features as vertices and stores intermediate points as edge geometry. This preserves the shape of the route while reducing the number of vertices a search must visit. The north-east Italy benchmark on an Apple M4 Max used an extract with 15.7 million nodes. The resulting graph contained 2.3 million vertices and 3.0 million edges. These figures were published on 23 December 2026. The build revision was not recorded.

Each edge encodes permissions, directions and speed classes in 10 bits alongside the length in a single 32-bit word. Walking, cycling and driving searches apply different rules to the same data. The core stores street names and features such as stairs, crossings and bridges separately so that only the walking directions code needs to read them.

## Walking routes and transfers

The core chooses the algorithm according to how many destinations a search must reach.

- **Access and egress.** Bounded Dijkstra searches from the origin and destination find all stops within walking distance.
- **Transfers.** When building a planner, the core runs bounded searches from stops to precompute walks to nearby stops, up to 1 km by default.
- **Point-to-point routes.** A* finds the direct walk and reconstructs the geometry of individual walking legs.

Walking distance is symmetric. The default walking speed is 1.3 m/s unless the request specifies another speed.

When snapping a point to the network, the core prefers nearby streets in large connected components. It falls back to smaller components, such as isolated courtyards or platforms, if necessary. This reduces the risk of starting a route on an isolated path.

## Walking directions

With `walk_steps` the core returns structured manoeuvres, headings, way types, names and locations along the path. Clients can render instructions in the traveller's language.

The core prioritises decision points. A minor side road that offers no plausible alternative need not interrupt guidance. OSM often lacks names for pavements, so the core infers names from nearby parallel streets. It marks inferred names so clients can distinguish walking "along" a street from turning "into" it.

## Shared vehicles

The core polls public [GBFS](https://gbfs.org) systems independently of timetables. Each system has a polling task that publishes an updated snapshot. A separate task links vehicles to streets and publishes the resulting fleets. A search uses the available snapshot without waiting for a poll.

A rental consists of a walk to pickup, a ride and a walk from the return point. Running a separate street search for every vehicle would repeat much of the work. Instead, the core starts a search from all reachable pickups in a group of interchangeable vehicles, each with the time spent walking there.

The search accounts for areas where riding or returning a vehicle is prohibited, dock availability and remaining range. Unless the operator specifies otherwise, a vehicle picked up on the street may be returned on the street within the service area. A vehicle picked up at a station must be returned to a station.

## The traveller's own vehicle

The core reads bicycle stands, park-and-ride facilities and public car parks from a [separate OSM extract](../more-data.md#the-travellers-own-bicycle-or-car). Each planner generation links eligible facilities to nearby stops. Many stations lack mapped bicycle stands. The core can still suggest parking a bicycle at a rail or metro station or a ferry landing, but indicates that no facility is known.

Where riding is prohibited but pushing is permitted, the search uses walking speed and the itinerary identifies the sections where the traveller must push. A `bicycle:pushing=no` tag can prohibit pushing. A [configured exclusion area](../configuration.md#areas-without-bicycles) excludes both riding and pushing.

The core requires a suitable street within 200 metres of both the pickup and drop-off points for the traveller’s vehicle. This limits the risk of inferring access across a canal or field.

## Routing limitations

- The model ignores elevation. Climbing costs as much as travelling the same distance on level ground.
- The model ignores turn restrictions, so car and moped routes can include forbidden turns.
- The core has no traffic or parking occupancy data and ignores time-dependent closures.

These limitations matter particularly for drivers. The model supports access to public transport and lacks the information needed for driving directions.
