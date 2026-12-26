# Streets and vehicles

At startup the core builds a single street network from an OpenStreetMap (OSM) extract. The journey planner uses it for walking, transfers between stops, shared vehicles and the traveller's own vehicle. The [core README](../../core/README.md#street-network) documents the routing rules, limits and measurements.

## Street graph

OSM nodes describe bends as well as junctions. The core retains junctions, way endpoints and other routing features as vertices and stores intermediate points as edge geometry. This preserves the shape of the route while reducing the number of vertices a search must visit. For [north-east Italy](../../core/README.md#size-and-speed) it turns 15.7 million nodes into 2.3 million vertices and 3.0 million edges (December 2026).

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

The core issues an instruction only where the traveller could go wrong. It omits side roads that nobody would take by mistake. Otherwise a walk through a town would contain dozens of instructions. OSM often lacks names for pavements, so the core infers names from nearby parallel streets. It marks inferred names so clients can distinguish walking "along" a street from turning "into" it.

## Shared vehicles

Shared vehicles belong to the streets, not to a timetable, so the core polls public [GBFS](https://gbfs.org) systems itself. Each system has a polling task that publishes an updated snapshot. A separate task links the vehicles to the streets. A search uses the available snapshot without waiting for a poll.

A rental consists of a walk to pickup, a ride and a walk from the return point. Running a separate street search for every vehicle would repeat much of the work. Instead, the core starts a search from all reachable pickups in a group of interchangeable vehicles, each with the time spent walking there.

The search accounts for areas where riding or returning a vehicle is prohibited, dock availability and remaining range. When the operator specifies no return rule, a street pickup permits a street return within the service area, and a station pickup requires a station return.

## The traveller's own vehicle

The core reads bicycle stands, park-and-ride facilities and public car parks from a [separate OSM extract](../more-data.md#the-travellers-own-bicycle-or-car). Each planner generation links eligible facilities to nearby stops. Many stations lack mapped bicycle stands. The core can still suggest parking a bicycle at a rail or metro station or a ferry landing, but indicates that no facility is known.

Where riding is prohibited but pushing is permitted, the search uses walking speed and the itinerary identifies the sections where the traveller must push. A `bicycle:pushing=no` tag can prohibit pushing. A [configured exclusion area](../configuration.md#areas-without-bicycles) excludes both riding and pushing.

For each leg on the traveller's vehicle, the core must find a suitable street within 200 metres of each point where the traveller starts or stops riding. This limits the risk of inferring access across a canal or field.

## Routing limitations

- The model ignores elevation. Climbing costs as much as travelling the same distance on level ground.
- The model ignores turn restrictions, so car and moped routes can include forbidden turns.
- The core has no traffic or parking occupancy data and ignores time-dependent closures.

These limitations matter particularly for drivers. The model supports access to public transport and lacks the information needed for driving directions.
