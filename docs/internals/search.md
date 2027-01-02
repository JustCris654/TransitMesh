# Search algorithm

The core plans journeys across timetable datasets (feeds). Each graph serves one feed. The core selects graphs and requests only the patterns it needs as the search progresses. In `core/src/planner.rs` the planner coordinates graph selection (`graphs.rs`), the search (`raptor.rs`) and itinerary selection (`plan.rs`).

## Access and egress

The core snaps the origin and destination to suitable streets within 500 m. If either point lacks a suitable street within that range, the core returns `outside_coverage`. A bounded street search from each point finds access and egress stops within `max_access_m`, 1 km by default. A separate search finds the direct walk up to 5 km.

A **place** groups stops that represent the same station or stop. With `from_place` or `to_place`, all stops in the specified place qualify for access or egress with a walk of 0 m. The core excludes boarding at the destination place and alighting at the origin place. Within a single place the standard search considers only the direct walk.

A standard transit itinerary that requires as much walking as the direct walk cannot qualify. The core therefore excludes stops whose access or egress walk alone reaches that distance. This prevents an ineligible itinerary from suppressing a useful one during the search.

## Graph selection

The core uses its local stop index and graph adjacency list to limit the number of graphs a request depends on.

1. **Endpoint graphs** serve access or egress stops.
2. **The corridor** bounds the detour between origin and destination. A stop `s` lies inside if `d(origin, s) + d(s, destination)` is at most 1.5 times the direct distance plus 30 km. These are great-circle distances. The fixed margin matters most on short trips, where a railway may have fewer than two stations close to the direct line.
3. **Bridge graphs** have at least two street-linked stops in the corridor. A breadth-first search from the endpoint graphs follows links through eligible bridge graphs. Two graphs are adjacent when a walking transfer connects their stops, up to 1 km by default.

The corridor is a heuristic. The core can miss a detour through a network that fails the corridor test and serves neither access nor egress stops. When the traveller takes a bicycle on board, cycling can connect graphs beyond walking range. That search treats all eligible graphs as adjacent and retains the corridor test.

The core excludes selected feeds outside their validity period and reports a warning. It checks service calendars in parallel and caches the results by graph and date. If no feed covers the date, the core returns `date_out_of_range` with the relevant validity dates. If a search finds no itinerary, the same error applies when all feeds near the origin exclude the date or all feeds near the destination exclude it.

## RAPTOR rounds

The search adapts [RAPTOR](https://www.microsoft.com/en-us/research/publication/round-based-public-transit-routing/) (Delling, Pajor and Werneck) to retrieve timetables on demand. A **pattern** groups trips that serve the same stops in the same order without overtaking. The [graph enforces this property](graphs.md#patterns) so the earliest feasible departure reaches each subsequent stop no later than any trip behind it.

In a forward search, round *k* improves arrival times using at most *k* transit legs. Access stops provide the initial set of marked stops.

1. **Fetch patterns.** The core groups unqueried marked stops by graph. It sends `POST /v1/patterns-by-stops` requests in parallel, specifying the stops, schedule window and any patterns to exclude. A forward search requests patterns that allow boarding at a listed stop. A backward search uses alighting stops instead.
2. **Scan patterns.** The core scans each relevant pattern once from its first marked stop. At each boarding opportunity it checks whether the traveller can catch an earlier trip.
3. **Apply transfers.** From stops reached by transit, the core follows precomputed walking transfers. A transfer requires 60 seconds in addition to the walk. Improved boarding times mark stops for the next round.

The search stops when no marked stops remain or it reaches the transfer limit, at most 11 rounds for 10 transfers. The first search can continue up to 20 minutes beyond the best arrival to collect patterns for [later departures](#later-departures).

### Request batching

The core normally sends one pattern request per graph per round. It splits longer lists into batches of up to 10,000 stop IDs each. A pattern response covers the full stop sequence for trips in the requested interval, even if the request names only one stop. Within a search the core can reuse each pattern at other stops and across rounds. It need not query the same stops again unless it extends the schedule window.

### Schedule window

The initial schedule window spans 3 hours plus the time to cover the direct distance at 30 km/h, subject to the search horizon. If the fastest arrival falls after the end of the window, or the search finds none, a trip that is not loaded yet could be faster. An itinerary with fewer transfers may also arrive later and still qualify.

The window must therefore cover the fastest arrival plus an allowance of 30 minutes per transfer on the fastest itinerary, or 2 minutes per transfer in the searches for later departures. If no arrival is available, the core targets twice the current span. When the window falls short, the core extends it to cover the required interval, adding at least two hours unless it reaches the horizon. It fetches the additional interval for all previously queried stops in a single batch per relevant graph, subject to the same stop limit, and repeats the search. Long journeys thus get their true earliest arrival, and short ones load only the initial window.

The horizon depends on whether the direct walk provides an alternative. With a walk, the search can load an initial span beyond the departure window. Without a walk it can look for the next departure up to 24 hours from the requested time.

## Latest departure for each arrival

An earliest arrival of 12:32 need not require an immediate departure. A later bus might connect to the same train and save twenty minutes of waiting. For each qualifying arrival, the core runs the rounds backwards from the destination to find the **latest departure** that still achieves that arrival with the allowed number of transit legs. It considers only stops reached in time by the forward search and uses the patterns already available.

## Later departures

The next pair of searches starts 2 minutes after the departure of the fastest option. The core continues until the next start falls outside the departure window, 3 hours by default, or until it holds one option more than the result has room for. The surplus option shows whether a later departure displaces the last one because of excessive walking or as a duplicate train. The core limits the number of searches for departure times and shorter access or egress walks to eight per requested itinerary.

A long-distance search can reach most stops in a region. Repeating that work for each later departure would be expensive. A completed search, however, has already seen every journey that arrives before the time at which it stopped. If it recorded at least 50,000 labels (improved times at stops) without a limit on access or egress, the core uses this interval for the departures that follow.

1. A single backward scan from the end of the interval computes the latest time at each stop that still permits arrival within the interval.
2. The next forward searches prune the stops they cannot reach by those times. They visit some hundreds of stops instead of a hundred thousand and use only stored patterns, without querying graphs.
3. If the interval does not cover the required arrivals, the core runs a full search again and fetches missing patterns as needed.

With `arrive_by`, the directions reverse. The core queries graphs during a backward search from the arrival deadline and scans forwards to find the earliest arrival for each departure.

## Itinerary selection

The first search yields one option for each number of transfers that improves the arrival time. Later searches add at most one option each. The core applies the following rules to the standard transit options.

- Against an option with no more transfers, a candidate must save time. The saving is the sum of any later departure and any earlier arrival. Each extra transfer requires at least 2 minutes of savings.
- Each minute saved justifies at most two additional minutes of effort compared with an option with no more transfers. Effort is travel time with walking counted twice. Additional time on public transport does not count, because a slower train might be cheaper.
- In the initial search an option with fewer transfers than the fastest may arrive up to 30 minutes later per transfer avoided.
- The total walk must be shorter than the direct walk. The direct walk itself qualifies if it is at most 2 km or arrives at least as early as the fastest transit option.

A short bus trip followed by a three-kilometre walk might beat the next direct bus by only a minute. The effort rule can eliminate that itinerary once the later departure is known. Because the earliest arrival can mask a slower option with less walking, the core can repeat the search from the same time with tighter limits on access and egress duration.

If the departure window contains no option and no direct walk is available, the core can return the next departure within 24 hours. The core flags a tight connection only if the margin after walking falls below the threshold for that itinerary and a missed connection would delay onward arrival by more than 30 minutes. If no later departure is known, the loaded window must extend more than 30 minutes beyond the planned onward arrival.

## Round trips

[`PlanRoundTrip`](../contracts.md#36-grpc-api) holds one search slot, planner generation
and fleet snapshot for the entire request. The core searches for up to twice the
requested number of standard outbound itineraries and the same number per transit
search with a private vehicle. It keeps earlier arrivals that a later, easier journey
would otherwise displace. Even one minute can determine whether a return is possible.
The search compares a private vehicle with other options after it knows how the
traveller can bring it home.

With an arrival deadline, closely spaced departures or a full set of candidates
can hide an earlier journey that makes the last connection home. The core checks
each vehicle location separately. When no outbound transit journey has a scheduled
return within its window, the core looks for an earlier return, even if walking or
cycling home is possible. It bisects the interval between the earliest possible
return start and the first start already checked, splitting at midnight if needed.
The latest departure found sets a tighter arrival deadline. The core retries
each outbound transit search at most once, keeping the original lower bound on
arrival. The standard, parking and bicycle carriage searches use independent deadlines.

The core groups return starts by planning date, shared vehicle availability and
private vehicle location. Each group spans at most 12 hours so the graph's 36-hour
limit leaves a full day to find the last start's next departure. The core computes
street routes once per group. It runs the searches for distinct times in order,
reusing the RAPTOR labels' storage, timetable and time bounds. It fetches segments
for the combined set of rides. Different parking locations or bicycle permissions
require separate searches. The core processes the groups in sequence to limit memory use.
When feeds list the same train at slightly different times, the core chooses a
copy for each outbound journey after checking which departures allow the full stay.

The score favours an early arrival home. For a departure search the core counts time
from the requested departure until arrival home and adds half the initial wait. For
an arrival deadline it counts time away from home and adds half the interval between
leaving home and the deadline. In both cases the score also includes walking time,
time on a private vehicle including parking and pickup, two minutes per transfer,
half the waits between legs and a quarter of the stay beyond
the minimum. Lower scores rank first. The best return determines each outbound
journey's rank. The search compares a bounded set of candidates, so it can miss
combinations outside that set.

## Shared vehicles

With `sharing_modes`, the core includes stops reachable in 15 minutes by shared bicycle, kick scooter, moped or car. A separate search combines them with stops within walking distance. It runs first so the standard search can reuse its patterns. The core also computes the fastest direct ride for each requested mode without consulting timetables.

Availability depends on when access or egress starts. Within 30 minutes of the current time, the core uses current vehicle and dock availability. Outside that interval it considers only pickups at stations, according to the modes that each station offers and irrespective of current stock. Up to four searches cover the combinations at the origin and destination.

A transit itinerary using a shared vehicle must save at least 5 minutes over the direct walk and each transit alternative with walking access and egress, plus the allowance for extra transfers. The core also compares effort with direct rides. See [Shared vehicles](streets.md#shared-vehicles).

## The traveller's own vehicle

With `own_vehicle` the core considers the requested uses of the traveller's bicycle, kick scooter or car. Separate transit searches run alongside the standard search so its results stay independent of vehicle-specific filters.

- **Direct travel.** A bicycle or kick scooter route to the destination requires only a street search.
- **Parking near a stop.** The core finds parking within range and nearby stops within walking distance. A parking location can serve all platforms of a station. The access times include the vehicle trip. With `parked_at` the core instead plans egress via the parked vehicle.
- **Bicycle on board.** The core requests only trips that explicitly permit bicycles. The traveller can cycle between transit legs for up to 15 minutes.

Without traffic data, driving almost to the destination and taking the metro for a single stop can appear unrealistically fast. The core therefore limits car parking to locations at least a third of the direct journey distance from the destination and no farther from the origin than the destination is.

An outbound itinerary with parking must save time over the direct walk and transit with walking access and egress. If the search finds candidates but rejects them all, it retries with access durations limited to half the ride allowance. A long drive or cycle can otherwise mask a shorter one. A return journey must retrieve the vehicle, so arriving sooner without it does not disqualify that journey. The core can still prefer walking to the vehicle over taking transit to it.

## Starting on board

With `on_board` the traveller identifies a trip instance (a trip on a specific service date) in place of the origin. The core moves that instance to a separate pattern starting at a synthetic stop reserved for this search. The normal scan can then represent staying on board, alighting and transferring. If the vehicle should have departed from its next stop before the requested planning time, the core delays that departure to the planning time and shifts subsequent times by the same amount.

## Graph failures

A graph call times out after 5 seconds. If a calendar or pattern request fails, the search stops querying that graph and records the failure in `warnings`. Patterns already received remain usable. If only a segment request fails, the core keeps the itineraries, joins that graph's stops with straight lines and omits real-time details for the affected legs. If every queried graph fails, including during segment retrieval, the core returns `graph_unavailable`. An on-board request also depends on the initial lookup of the current trip. If that graph call fails, the core cannot start the search. A failure does not exclude the graph from future plans.

## Duplicate trains

Regional and national feeds can list the same train at slightly different times. TransitMesh does not merge feeds in advance. It compares trains when it assembles a response and applies strict criteria, because hiding a train is worse than showing it twice. For departure lists, the core checks train numbers, scheduled departures within 2 minutes of each other, stations within 1 km and compatible onward calls. For itineraries, it compares corresponding legs, including their boarding and alighting stops. The [contract](../contracts.md#36-grpc-api) defines the rules for departure lists. The [core README](../../core/README.md#one-train-in-several-feeds) describes the implementation.

## Timing and diagnostics

The `timing` field reports total time, graph wait time, calls and rounds. For each graph it gives the role (`endpoint` or `bridge`), call count and time in milliseconds. `graph_ms` sums individual call durations. Concurrent calls overlap, so `graph_wall_ms` can be lower. The core also logs plan totals and per-call durations.

`rounds` counts rounds in the primary search direction across departures, retries and vehicle searches, including scans that reuse patterns. It excludes scans in the opposite direction. A plan with 26 rounds does not contain an itinerary with 26 transit legs.

## Tests

`core/tests/plan_oracle.rs` compares the planner with an independent exhaustive search on small random networks. It checks feasibility, missed options and dominance for departure, arrival deadline and on-board requests. `core/tests/plan_multi_graph.rs` exercises three networks with deliberately overlapping IDs, including cases with a slow, failed or missing graph.
