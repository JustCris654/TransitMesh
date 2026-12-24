# Design decisions, December 2026

The choices behind the binary graph API, the gRPC API, the search, real time and shared vehicles: what was
possible, what was chosen and why. Numbers are medians on an Apple M4 Max with the ten north-east Italy feeds.

## Graph API: rkyv

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| How the core reads pattern answers | decode to owned types; read the archive in place | in place, after one validation | the core drops most of an answer after one scan, so building it costs more than reading it |
| How two versions agree | a version in the path; a schema header next to the media type | `x-tm-rkyv-schema`, JSON when it differs | a rolling restart must never read an archive of another layout |
| JSON | drop it; keep it as the default | default for every client that does not ask for rkyv | `curl` and mixed versions keep working |
| rkyv version | latest; `=0.8.15` | `=0.8.15` | later ones need Rust 1.85; the project states 1.83. The advisories fixed after it are about hash tables, B-trees and shared pointers, which the graph types do not use |
| HTTP/2 between core and graphs | yes; no | no | the issue leaves it out, and there is one call per graph per round |

## Search

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Algorithm | contraction or transfer patterns with long preparation; RAPTOR | RAPTOR, forward and back | a graph can be reloaded at any time; the preparation of the others would start again |
| Later departures | one search per departure (range RAPTOR); a search back from every arrival | search back, then again after the departure found | the second search reads only stops the first one reached and calls no graph |
| Hours of timetable to load | a fixed window; one that grows | starts with 1.5 h plus the length of the trip, grows until the arrival is certain | a fixed one either misses long trips or loads too much for short ones |
| Change time | 60 s at one stop and only the walk between two; the longer of walk and 60 s; walk plus 60 s | walk plus 60 s | the first one, used before, allowed changes in 21 s; the second leaves nothing to spare after a walk of a minute |
| Extra changes | every option on the Pareto front; a price | an extra change must save 2 minutes; one with fewer changes may arrive 30 minutes later per change | the plain front offered changes that save seconds |
| The same train in two feeds | match by train number; hide by time | later departures leave at least 2 minutes after the fastest option | train numbers differ between feeds |
| A departure that a feed has as two trips | list both; leave out one when the feed is loaded; leave out one in every answer | in every answer, by service date and real-time state | which one runs depends on the date, and only real time tells which one counts: Rome has every run after midnight twice and predicts that of the evening before |
| Nothing in the window | an empty answer; the next departure | the next departure within 24 h | "nothing found" is wrong when a bus leaves at six |
| Longest direct walk | 20 km; 5 km | 5 km | nobody walks 13 km instead of a bus in the morning |
| Stops where boarding or alighting is forbidden | the graph hides the stop; the graph says it and the core checks | the graph sends two short lists, the core checks | a stop where nobody may board can still be one to get off at, so it cannot be left out; most patterns have no list |

## Public API: gRPC

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Where it listens | its own port; the HTTP port | the HTTP port, gRPC and gRPC-web side by side | one address to publish, and browsers need no proxy |
| JSON API | remove it; keep it | kept (`/plan`, `/info`, `/stops`) | the benchmark and `curl` use it. Removing it is an open proposal |
| Documentation page | grpcui; Swagger through a REST gateway; own page | own page at `/`, built in the browser from the descriptor set | no second process, no REST mapping to keep; a new method appears by itself |
| Times | `Timestamp`; RFC 3339 text with offset | text with offset | the clock at the stop is part of the answer: a client shows it as it is written |
| Geometry | arrays of doubles; encoded polyline | encoded polyline | compact, and what OTP and most clients already use |
| Trips | loaded in the core; asked from the graphs | asked from the graphs | the core holds no timetable; stops and routes it already has |
| Pages | offset; keyset token | keyset (feed, last id) | survives a reload of a graph and does not depend on the order of graphs |
| Errors | status code only; code plus `tm-error-code` | both | a client can tell "outside coverage" from a wrong field |
| protoc | needed on the machine; `protox` | `protox` | `cargo build` stays the only command |

## Steps of a walk

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| What a step is | a sentence; data | data: manoeuvre, direction, way, name, point of the line | two clients, more languages later, and one can speak while the other draws |
| When there is one | at every change of street or bend; where the traveller can go wrong | where the traveller can go wrong | a town has a side street every 50 m, and a list of forty steps is not read |
| Two turns close together | one step with the sum of both; both | one step only when they go to the same side | the sum of a turn to the right and one to the left is "straight", and that is what a traveller hears where the path turns |
| Where a bridge ends | its length in a new field; the next step | the next step: a `continue` with the street after it | one field less, and the street gets its name. The lists of Venice grow by 3 % |
| Names of sidewalks | none; from the street next to them, on request; the same at load | at load, marked as such in the API | most sidewalks have no name of their own. At load it costs a tenth of a second for the north-east and nothing per request |
| Reach for such a name | 25 m; 20 m | 20 m | above 15 m only two names in three are right |
| Where kind and name are kept | in the edge; next to the edges | next to the edges, 4 bytes each | the searches read the edges and never these |
| In every answer | always; on request | on request | an answer grows by almost a third, and not every client guides |

## Shared vehicles: GBFS

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Which process reads GBFS | the graphs; a new service; the core | the core | the rides need its street network, and vehicles do not belong to a timetable |
| How live data reaches a request | locks on shared state; an immutable snapshot | one `Arc<Snapshot>`, swapped after each poll | a request sees one state from start to end; the planner is not rebuilt |
| Which systems | every public feed; only named open licences | named open licences (five systems) | the repository is public. Verona Bike and BikeMi are public but name no licence: they work with a local file in `TM_SHARING_FILE` |
| A vehicle without a return rule | leave it anywhere; back to a station | as it was found: on the street anywhere, at a station to a station | what MOTIS does; no Italian feed says it |
| Zones where every ride is allowed | only permissions, as the specification says; the service area | the service area: a ride cannot end outside | that is how operators draw them, and OTP does the same |
| TLS | the system's OpenSSL; `rustls` with built-in roots | `rustls` with `ring` | the container image has no certificates |

## Stop search

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Engine | a search service; a full-text crate; own index | own in-memory index | 15,000 places, a typical query takes 1 to 15 µs, no new dependency |
| What a result is | a stop; a place | a place that groups stops of all feeds | Venezia S. Lucia is in several feeds and has many platforms |
| Ranking | text score only; weights; fixed order | whole words, rail, exact name, routes, distance | predictable, and "santa lucia" gives the station first |

## Timetables: NeTEx

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Where NeTEx is read | convert to GTFS before; a loader next to the GTFS one | a loader in `tm-graph` that fills the same in-memory feed | nothing after the loader changes, and there is no second tool to run |
| Profile | one national profile; the common subset | the common subset, checked on Norwegian, Italian and Luxembourg files | the Italian and Nordic profiles differ mostly in what they leave out |
| Bad data | refuse the dataset; skip and count | skip the journey and count it; stop at malformed XML | one bad journey must not take a feed away |
| Feeds in the catalog | add the Italian access point; add none | none | its files carry no licence |

## Real time: GTFS-RT and SIRI

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Which process reads it | the core; each graph | each graph, for its own feed | ids and times belong to the timetable, and the core holds none |
| How it reaches the search | corrections applied by the core; patterns that already hold the predicted times | patterns with the predicted times | the search stays the same, and pays nothing when there is no real time |
| Consistency inside a plan | none; a version of the state in every answer | a version: all calls of a plan read the same state | half a plan on old times would be wrong without a sign |
| Trips that overtake because of a delay | accept it; split the pattern | split the pattern | the search takes the first departure as the best one |
| Trips with an unknown id | drop them; match by line and planned times (GTFS-RT: direction and first departure; SIRI: the times at the stops) | match when exactly one trip fits | ACTV and STA publish ids that are not in their GTFS |
| SIRI | its own model; the model of GTFS-RT | the same model | the API and the search do not know which standard a feed speaks |
| SIRI transport | subscriptions; SIRI Lite over HTTP | SIRI Lite, whole answers or changes | no public endpoint needed on our side |
| Stop that a source no longer predicts | it was passed; it was passed when the vehicle is beyond it | the position decides | sources also leave out a stop whose predicted time has gone by: of those after the next stop of the vehicle a quarter was still to come in Rome, and half at ACTV |
| Time of such a stop while the vehicle is on its way there | the timetable; its last prediction; not before now; not before the last position | its last prediction, not before the last position | with the timetable a late bus arrives minutes too early and a lost change looks safe. A position can be a minute old: with the moment of the answer, stops passed since then would be too late |
| Source that stops answering | keep the last state; drop it at once; drop it after a while | drop its vehicles and alerts after five minutes and its runs after ten; all after five when no other source answers | for ten minutes the last times are nearer to the vehicle than the timetable, while a position is out of date long before |

## Street network for vehicles

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Network | one per vehicle; one with attributes | one, with who may use an edge and how fast in the word of its length | a network 3.5 % larger instead of several |
| Trip on a shared vehicle | search from every vehicle; one search with the vehicle as part of the state | one search over walking, riding and walking again | with 50 times the vehicles a trip takes about a fifth longer, and the way to the stops 2 to 8 times as long, not 50 |
| Direct trip | Dijkstra; A*; contraction hierarchies | A* | 0.8 to 1.7 ms for 5 km with 1,000 free vehicles in town. Hierarchies need one preparation per vehicle type and per set of zones |
| Access and egress | A* per stop; Dijkstra from the point | Dijkstra with a time limit | every stop in reach is needed, so there is no single target to aim at |
| Turn restrictions, hills, traffic | read them; leave them out | left out, and documented | the extracts drop the relations; heights and traffic need data the project does not have |

## Journeys on shared vehicles

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Where a vehicle can be used | only from door to door; also to and from public transport | both, at one end or at both | reaching the station is the main use of a shared bicycle |
| When it is shown next to public transport | always; when it saves time | when it saves at least 5 minutes over every journey on foot, or there is none, and spares enough next to riding all the way | otherwise the list fills with options that differ by seconds |
| Vehicles for a later departure | those of now; none; stations only | free ones within 30 minutes from now, then only stations | a free vehicle is gone soon, a station refills |
| Several modes at once | one search per mode; one with the fastest vehicle | one kind of search for public transport, with the fastest vehicle at each stop (four runs at most); one per mode from door to door | keeps the plan within twice the time of one without vehicles, on average |
| Operators without a service area | return anywhere; nowhere | within the area of their vehicles plus 1 km | they do not say it, and a bicycle left in another town is a fine |
| Linking vehicles to streets | inside each request; with the planner; a task of its own | a task of its own, per system that changed | requests do not pay for it and the planner is not rebuilt |

## Options of a plan

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| Walking speed | compute the walks again; scale the stored ones | scale the time, keep the limits as distances | no street search between stops per request |
| Avoided modes | filter the answers; keep the patterns out of the search | out of the search | a filter would leave an empty list where another line exists |
| Other departures of a ride | ask the graphs again; use the patterns the search holds | the patterns held | no graph call, and they are already at their real-time times |
| Risk of missing a change | a probability from past delays; a rule; nothing | a rule: little to spare and more than 30 minutes lost | there are no past delays to learn from |

## A journey while it runs

| Question | Options | Choice | Why |
| --- | --- | --- | --- |
| How a client names its journey | an opaque id; the rides | the rides, with their positions in the trip | the core keeps no state and an id would have to hold the same; a trip can call at a stop twice |
| Which API has the refresh | gRPC and JSON; gRPC only | gRPC only | the JSON API has the calls it had before the gRPC API, and no later one |
| A ride that is gone, a feed that is down | an error; a state of that ride | a state | the other rides are still worth an answer |
| Whether a change still works | seconds only; a verdict of its own; the rule of the plan | seconds and a verdict with the rule of the plan | a change must not be safe in one call and tight in the other |
| Age of the real-time data | when the graph read the source; when a vehicle last sent its position | the newest position of the feed | no change to the graphs. A source of predictions that stops is seen only when the graph drops its runs, after ten minutes, or five when no other source answers |
| A trip that its source drops for some minutes | the core remembers it; the client does; the graph does | the graph, for 10 minutes | it has the last state at hand, and plans, boards and every client get the same. For so long the last times are nearer to the vehicle than the timetable |
| A plan from on board | from the next stop, as a point; a first ride that is under way | a ride, from the stop before the next one | staying on board needs no change of vehicle, and the answer has the same form as the others |
| Where the walk to another departure starts, for the first ride of a refresh | the origin; the stop of the ride | the stop of the ride, where the traveller is at `ready_at` | the request has no position of the traveller, and the rule for what can be caught is that of a plan |
| A vehicle that should be further on | believe the timetable; believe the traveller | the traveller: it is late by the difference | they are on it |

## Taken from other planners, and left out

Read in the sources of OpenTripPlanner and MOTIS (with its engine, nigiri).

| Idea | From | State |
| --- | --- | --- |
| Search back from every arrival for the latest departure | nigiri | taken, over the patterns already fetched |
| Search by name, earlier and later journeys, other departures per ride | MOTIS | taken |
| Refresh a chosen journey without a new search | MOTIS | taken, with the rides instead of an id |
| How much time makes a change safe | OpenTripPlanner | taken, with a lower ceiling (5 minutes instead of 40) |
| Vehicles left as they were found; the service area as a limit | MOTIS; OpenTripPlanner | taken |
| Price on walking and changes (several criteria) | nigiri | left out until travellers miss it: it multiplies the work of a search |
| Reachability map | MOTIS | left for later |
| Lower bounds from the destination | nigiri | left for later: speed only, and every graph would have to export its least times |
| Transfer patterns, ULTRA | research papers | left out: minutes to hours of preparation, started again at every reload |
| Wheelchair filter, fares, on-demand transport | OpenTripPlanner | left out: hardly any Italian feed has the data |
