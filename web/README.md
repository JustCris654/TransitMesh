# TransitMesh web

React + TypeScript (Vite) app of TransitMesh, in Italian: a full-screen MapLibre
map on OSM raster tiles. It calls the core with gRPC-web (binary format,
`proto/transitmesh/v1/`): `PlannerService.GetInfo`,
`PlannerService.Plan`, `MobilityService.ListStopsInBbox`, `SearchStops`,
`GetStop`, `ListDepartures`, `GetTrip` and `ListRoutes`, all
of `SharingService`, and `RealtimeService.ListVehiclePositions`. The sharing
and real-time services are optional: without them (`UNIMPLEMENTED`, or no
data) the app says nothing about shared vehicles and live positions.
Addresses come from a Pelias geocoder that runs apart, also optional: see
"Addresses and places".

`npm ci && npm run dev` starts it on http://localhost:5173 and passes the gRPC-web
calls on to a core on :8080. [Use TransitMesh](../docs/index.md) says how to run one,
and `scripts/dev.sh` starts everything together ([Deploy](../docs/deploy.md)).
The UI follows `GetInfo`: the map opens on the area of all networks, and the panel
names them.

Other scripts:

```bash
npm test        # vitest: helpers, networks, API client and errors, mock contract invariants
npm run lint    # oxlint
npm run build   # tsc -b && vite build
npm run generate   # src/api/gen/ from ../proto, see "API client"
VITE_TM_MOCK=true npm run dev   # offline: no Rust services, see "Mock"
TM_GEOCODER_URL=http://127.0.0.1:4000 npm run dev   # with addresses, see "Addresses and places"
```

## Click path

1. Type the name of a station or a stop, also with its town ("duomo milano"), in
   the origin (A) and destination (B) fields (`SearchStops`; arrows, Enter and
   Escape work, and of places alike the nearest to the centre of the map comes
   first, unless the map shows more than about 100 km), or click the map for the
   origin, then the destination, or pick one of the "Esempi": ready-made trips
   across Italy (`src/lib/sample-trips.ts`: Milano → Brindisi, Trento → Napoli,
   Campione d'Italia → Firenze, Genova → Napoli, ...) that set origin,
   destination, date and time, search window and access walk at once, then
   "Cerca". Only trips with both ends inside the `GetInfo` bbox show; a
   Veneto-only stack or the mock gets Mestre → Treviso instead. Pins can be
   dragged; a third click opens the point menu. A right click (a long press on
   touch screens) opens a small menu at that point, "Parti da qui" / "Arriva
   qui", which sets exactly that slot and leaves the other one as it is (on a
   network stop it opens the stop's popup, with the same two buttons). A stop or
   station, found by name or chosen in its popup, goes into the request with its
   coordinates and as a place (`from_place`, `to_place`): the journey starts or ends
   at any of its stops, without a walk. An address, a point of the map, a dragged
   pin and the ends of an example are only coordinates.
   "La mia posizione" asks for one fix to set A. The position is never used for
   reverse geocoding.
2. "Parti alle" takes "Adesso" (the core's clock) or a date and time in the
   feed time zone; "Arriva entro" makes it the latest arrival. Below it, "Finestra di ricerca" sets `search_window_s` (3, 6 or
   12 hours, default 3 h) and "A piedi da e verso le fermate" sets
   `max_access_m` (500 m to 5 km, default 1 km). "Cerca" sends `Plan`
   with `max_itineraries: 5` (the contract's maximum) and both values, so 3 to
   5 itineraries come back when they exist. "Cambi" limits the changes
   (`max_transfers`), "Passo" sets the walking speed (`walk_speed_mps`, left out
   for the normal one), and a mode switched off under "Mezzi pubblici" goes into
   `avoid_modes`; the row lists what the feeds run. "Mezzi condivisi" lets the journey
   use bicycles, kick scooters, mopeds or cars (`sharing_modes`): only what a
   sharing system of the core rents is offered, nothing is chosen at first, and
   the browser remembers the choice. "Il tuo mezzo" does the same for a bicycle, a
   kick scooter or a car of the traveller: see "Own vehicle".
3. Each card shows departure and arrival, total time, changes (and how many
   switch network: `2 cambi (1 di rete)`), walking distance and one chip per
   leg: walk minutes, or mode icon, operator (ACTV / MOM / Trenitalia) and
   line name on the line colour. A walk of 0 m, at a stop where the journey starts
   or ends, is not shown. A walk between two networks is a dashed amber
   "⇄ Cambio rete" chip. `+1` marks a time on the day after the
   searched date, `−1` one on the day before.
   A line with real-time data carries the live mark and its delay in words:
   `+4 min`, `in orario`, `2 min in anticipo`, `corsa aggiunta`;
   the times are then the predicted ones. `⚠ 2 avvisi` counts the service
   alerts of the journey.
   "Prima" and "Dopo" under the cards add itineraries on either side: the same
   request with `arrive_by` one second before the first arrival, or with a
   departure one second after the last one (`src/lib/more-itineraries.ts`).
   A journey that leaves before that last departure and did not fit in the
   five itineraries stays out of the list.
4. The first itinerary is selected as soon as it arrives. The map fits the
   whole selected itinerary and draws its legs (walks dashed, rail with contrasting
   sleepers, lines in their GTFS colour or the operator's,
   stops as circles with names on hover, a "⇄" marker at each network change).
   Clicking a card selects it and lists its steps: boarding and alighting
   stops, operator, intermediate stops, waits, changes of stop and the
   "Cambio rete A → B" box with the transfer's walking distance and time.
   "Altre partenze" lists the other departures between the two stops of a ride,
   or others of the same places (`leg_alternatives`), the delay of those that are
   live, and which of them arrives too late for the rest of the journey. "Cambio
   stretto" warns of a change that a small delay can break (`tight_change`) and
   names the next departure. Both say when it leaves from another stop: another
   platform for a train is none.
   A ride on a shared vehicle is a magenta dotted line that starts at a round
   marker. Its step names the operator, the vehicle and the stations of pick-up
   and return, the range left and the price when the operator gives them, and
   links to the rental: the operator's app on Android and iOS, else its site.
   Under a predicted time the timetable's is struck through, and the alerts of
   a line open on their full text, period and link.
5. Under the results: the core's `timing` (total ms, graph ms, graph calls)
   and, with several graphs, calls and ms per graph. The plan's `warnings` (a
   network without a timetable on that date, or not answering) show above it.

Networks on the map: the coverage of each graph (`feeds[].bbox` of `GetInfo`)
is a light dashed rectangle in the operator colour; the legend (top right,
top left on phones) names them with their modes and has the "Aree delle reti"
switch. With several graphs the map opens on the union of the coverages.

"Tabellone" at a place found by name asks `ListDepartures` for all its stops
together, so the core can list a train only once across feeds. The board shows
the next departures within 24 hours, with the network on each row when several
serve the place. An older core falls back to the main stop.

A click on a map stop opens its popup with network, stop id, "Parti da qui" /
"Arriva qui" and, from `GetStop`, the next departures (5, on a phone 3) with
their delays, the canceled trips (`soppressa`) and the alerts of the stop, read
again every 30 s while the popup is open. `src/lib/next-departures.ts` joins the service days around midnight.
Without `GetStop` the popup has no departures. On the focused map, move with
the arrow keys and press Enter to inspect the point under the ring.

Live layers, each with its switch in the legend (the switch shows only when
the core has such data):

| Layer | From zoom | Refresh | What |
| --- | --- | --- | --- |
| "Mezzi in tempo reale" | 11 | 15 s | Buses, trams and trains in the colour of their line, an arrow for the heading, the line name from zoom 13. A click names operator, vehicle and age of the position. |
| "Mezzi condivisi" | 14 | 60 s | Vehicles (round) and stations (square, with the number of free vehicles; grey when there is none). A click names operator, type, range, price, free docks and links to the rental. Close vehicles are clustered up to zoom 16; a click on a cluster zooms in. |

`src/lib/area-poller.ts` asks only for the visible box: after a move, then at
the interval, one request at a time, never while the tab is hidden or the map
is too far out. A core that answers `UNIMPLEMENTED` is not asked again.

Attribution: the map always shows that of OpenStreetMap, unfolded, as the policy
of its tiles wants. The panel footer credits every source in use, each with a
link to its licence, built from the `GetInfo` feeds and the licences of the
sharing systems (`getCredits` in `src/lib/networks.ts`). If a
plan or a stop list mentions a `feed_id` not yet in `GetInfo` (for example a
graph registered after startup), the app calls `GetInfo` again once and
updates credits, legend and timetable validity.

Dates: `Plan` refuses a date outside every feed, or outside all those at one end
of a journey that it does not find; any other feed without a timetable is left out,
and the form says which ("Per questa data mancano gli orari di MOM").

Errors are shown in Italian with a hint and, where a retry can help, a
"Riprova" button; the raw server message stays under "Dettagli tecnici".
`date_out_of_range` names the dates that have a timetable (from the message),
`outside_coverage` says which end is off the street network. While `GetInfo`
does not answer (core still starting) the app retries it every 5 s.

## Own vehicle

"Il tuo mezzo" shows only what `own_vehicles` of `GetInfo` lists, and asks for it with
`own_vehicle` (`src/lib/own-vehicle-choice.ts`). All uses of a vehicle are chosen at
first, and one always stays. Their itineraries come in the same list, next to those
without the vehicle.

- An own bicycle has the `mode` of a shared one: only `own_vehicle` of the leg tells
  them apart (`isSharedLeg` in `src/lib/legs.ts`). It has its own colour. On the map it
  is a full line, dashed where the vehicle is pushed.
- The step says how long the vehicle stands still in that time and how far it is
  pushed. With a car, card and step say "tempi senza traffico".
- A parking place is a "P" on the map, or a "?" where none for bicycles is known. The
  step lists what is known of it; the rest is left out, and never shown as a no.
- A ride that takes bicycles says "Bici ammessa", in every itinerary. The others say
  nothing: a "no" can also mean that the feed does not tell.
- An itinerary with the bicycle on board says "bici a bordo": its line chips can be those
  of one that leaves it at the station.
- "Torna a riprenderla", where an itinerary leaves the vehicle, swaps the two ends and
  asks for the way back from that place. "Dove l'ho lasciato" is then chosen in the form,
  with the place, its stop and the time, and the longest time on the vehicle is not asked:
  there is one way home. At a visit on a later day "Con me" is chosen, because the vehicle
  is at home by then, and the place is the other choice.
- The place is only in the `localStorage` of the browser and goes to the core with the
  search. A line in the form says so, whatever vehicle is chosen, and "Cancellalo" deletes
  it.
- When no itinerary uses the chosen vehicle a line above the list says so.
- The answer is a list without the vehicle and one per use of it, and each ends where it
  is full: many trains at the station, one bus an hour at home. "Prima" and "Dopo" ask
  for each list from its own end, with up to three searches at once.

## Live guidance

"Avvia" in the steps of an itinerary guides the traveller through it: on foot to
the stop, while waiting, on board, at the stop to get off at and to the
destination. It works while the page is open and the screen is on, and the page
keeps the screen on, or says that it cannot. The position needs HTTPS or
`localhost`. Journeys with a shared vehicle or the own one, or that start in more
than 12 hours, have no "Avvia".

- One instruction at a time, large, over a map that follows the traveller: close
  and turned to the walking direction on foot, else north up with what is to
  come. A move by hand stops it, "Centra su di me" brings it back. The way
  already covered is grey, and so is the mark when there is no signal.
- On foot the instruction is the next turn, with its distance and an arrow, and
  its corner is on the map; below it stand the goal and the time to spare. The
  steps come from the core (`walk_steps`), the words from
  `src/guidance/turns.ts`. A turn is told once, early enough for the pace, with
  those that follow within 20 m; `CONTINUE` is not told, and of a manoeuvre that
  the app does not know only the name of the street shows. A new walk that begins
  behind the traveller starts with "Torna indietro". After three new walks in ten
  minutes the turns are only shown. The first turns after a ride are told with the
  stop, because they are over before it is sure that the traveller got off.
- A plan that starts at a stop has no walk to it: when to leave counts from where
  the traveller is, up to 2 km away. When it ends at a stop, whoever gets off there
  has arrived, wherever they go next.
- The chosen itinerary is the truth about the ride: whoever moves along the line
  of the planned ride is on it. The position of the phone says where the
  traveller is, the best known times say when the vehicles come. A trip without
  real-time data has the timetable, and only the live mark is missing.
- The alert to get off follows the position on the line, not the clock: it comes
  when the vehicle leaves the stop before, or one stop earlier when the last hop
  is short, and then once more at the last one. Sound and vibration come with few
  messages (`src/guidance/messages.ts`). On an iPhone only the tones of an alert
  ignore the silent switch, because what ignores it stops the music. A turn has
  one soft tone there, over the music.
- For a train the whole platform is the station, 300 m from its point. Where a
  feed only sketches a railway with a few points, the line goes straight from
  stop to stop, and nobody can leave it.
- A ride that is missed, canceled or still not there 5 minutes after its time
  gives way to the next departure of the same line. The app proposes other
  journeys when nothing else leaves, when one arrives 5 minutes earlier, when
  the stop was missed or when the traveller asks. After a missed stop it names
  the next one where there is still time to press the button.
- On board, a change that gets tight is told once, in the last ten minutes before
  it. One that is lost, or whose ride is canceled, gives way to the next
  departure, or to other journeys. These start from the vehicle (`on_board`), and
  the ride goes on when one is chosen. The destination stays the place of the first
  search, while the origin is where the traveller is. Two answers in a row must say
  so, and then it stays said until the traveller is off: whether they are in time
  after all shows on the way to the stop. A journey that was found disappears once
  its first vehicle has left.
- A train can go on as a trip of another feed or version, with the same number.
  Two such rides in a row are one ride: nobody is told to get off (`goesOn` in
  `src/guidance/state.ts`). A journey found from on board can begin on that other
  trip too: the traveller is still on the same train.
- The warning that the ride could be missed comes when there is a minute less to
  spare than there was, or when the pace does not make it, not because the plan
  is tight.
- Without a signal the clock goes on: the alert says "dovrebbe essere", and comes
  again, sure, once the position is back. No ride is given up then, nor in the
  first seconds after a pause: the traveller can be on board, so the app asks.
  Where the clock alone placed the traveller, the first position looks again.
- The boats of the Grand Canal are little faster than a walker: "Sei a bordo"
  comes after a minute on the way, or at the stop to get off at when it is there
  sooner, and before their time only at a speed that nobody walks.
- "Sono alla fermata", "Sono a bordo" and "Sono sceso" correct the app, and work
  alone when the position is refused.
- The journey is kept in `localStorage` until it ends (12 hours at most), so a
  page loaded again goes on with it and finds out where the traveller is. What
  cannot be read or started is deleted, and the planner opens as always. When the
  shape of what is saved changes, raise `VERSION` in `src/lib/guided-journey.ts`.

The engine (`src/guidance/engine.ts`) is a pure function: a state and an event
give the next state and the messages. All its thresholds are starting values and
are in `src/guidance/settings.ts`. `src/guidance/session.ts` connects it to the
phone (`src/device/`) and to the core: `RefreshItinerary` for all rides to come
every 20 to 60 s, and `GetTrip` once for each, because only it has the line
before and after the ride. A refresh sends where the journey ends and since when
the traveller is at the stop, but not where they are. Nothing is asked while the
page is hidden, nor from half an hour after the end of the journey on. On a core
without `RefreshItinerary`, `GetTrip` and `ListVehiclePositions` do the same, and
other journeys start from the next stop. The tests of the engine move simulated
travellers (`src/guidance/simulation.ts`), whose phone can give a position every 1
to 10 seconds, with errors and pauses.

"Registra il percorso per i test", before leaving, keeps every event with its
positions in the IndexedDB of the browser. Nothing is sent: only the traveller
can export the track as a file or delete it, at the end of a journey or before
the next one. `replay` (`src/guidance/replay.ts`) plays such a file again:

```ts
replay(JSON.parse(readFileSync('traccia.json', 'utf8'))) // where the phase changed or something was said
```

A track shows where somebody was: do not commit a real one.

## Addresses and places

With a [Pelias](https://pelias.io) geocoder the two fields also find addresses,
places and towns. The app calls it on its own (`src/api/geocoder.ts`); the core
knows nothing of it. Without one the fields find only stops, and the app does
not mention addresses.

- The list has two sections, "Fermate e stazioni" and "Indirizzi e luoghi", with
  five rows each and up to ten with "Mostra altri". Only the text decides which
  comes first: the addresses when it starts with a kind of street ("via r",
  "p.zza g") or has a house number after a word ("rosmini 12"), else the stops
  (`looksLikeAddress` in `src/lib/place-search.ts`).
- Each section fills when its source answers. A source that fails, or needs more
  than 5 s, says so in its own section. A feature without a name or a position is
  skipped, and so are whole regions and countries.
- "senza numero civico" marks a street found in the place of a house number that
  the geocoder does not know. A distance, from the centre of the map, shows only
  on rows that say the same.
- A point chosen on the map takes the name of the nearest address, when there is
  one within 50 m. The point does not move, and a search under way goes on.
- Only the `GetInfo` bbox is searched: elsewhere no journey can be planned.
- The calls are `/v1/autocomplete`, with the centre of the map rounded to two
  decimals, and `/v1/reverse`, which needs the point itself. The app neither logs
  nor stores them, and keeps them out of the cache of the browser.

The dev server needs only `TM_GEOCODER_URL`. A build gets
`VITE_TM_GEOCODER_URL=/geocoder`, and the server that publishes it must pass
`/geocoder/` on to the geocoder without that prefix, also when the app itself is
below another path (`vite build --base /app/`). A server that logs the address of
every request logs what people type: switch that off for `/geocoder/`.

"Dati e licenze" credits the sources that the geocoder declares at its
`/attribution`: OpenStreetMap, ANNCSU, three regions, Who's On First and GeoNames.
Another instance can have other sources: whoever runs one must check
`ADDRESS_SOURCES` in `src/components/credits.tsx`.

## API client

`src/api/client.ts` is the only module that knows the wire format. It converts
the messages generated in `src/api/gen/` to the types of `src/api/contract.ts`
(enums to strings, unset fields to `null`, encoded polylines to GeoJSON), and
follows `next_page_token` to read all stops of the visible area.

A failed call becomes an `ApiError`. Its code is the `tm-error-code` trailer of
the core. Without that trailer it is `network` when the core cannot be reached
(no connection, or HTTP 429 or 502 to 504 from a proxy), `internal` for another
HTTP 5xx, `not_found` when nothing serves the call at that address, else
`bad_response`.

`src/api/gen/` is committed, because `Dockerfile.web` copies only `web/`. After
a change in `proto/`, run `npm run generate` (`buf.gen.yaml`) and commit the
result.

## Configuration

Vite env vars, defaults in `.env` (override in `.env.local` or on the command
line, e.g. `VITE_TM_MOCK=true npm run dev`):

| Variable | Default | Meaning |
| --- | --- | --- |
| `VITE_TM_MOCK` | `false` | `true`: answer every call from the fixture in `src/api/mock/` instead of the core. |
| `VITE_TM_CORE_BASE_URL` | empty | Core base URL. Empty = same origin, i.e. the dev proxy below. The core sends CORS headers, so a full URL such as `http://127.0.0.1:8080` also works (e.g. for `vite preview` or a static build). |
| `VITE_TM_MOCK_LATENCY_MS` | `450` | Simulated latency of mocked calls. |
| `VITE_TM_TILE_URL` | OSM standard tiles | Raster tile URL template. |
| `VITE_TM_REGION` | empty | Name of the area before the networks in the panel subtitle, for example `Italia`. |
| `VITE_TM_GEOCODER_URL` | empty | Pelias geocoder of the addresses, for example `/geocoder`. Empty = the fields find only stops. |
| `TM_CORE_URL` | `http://127.0.0.1:8080` | Dev-server proxy target for the gRPC-web calls (read by `vite.config.ts`). |
| `TM_GEOCODER_URL` | unset | Dev-server proxy target for `/geocoder/`. It also sets `VITE_TM_GEOCODER_URL` to `/geocoder`, unless that has a value on the command line. |

## Mock

Off by default; `VITE_TM_MOCK=true` turns it on (a "mock" badge appears next
to the title) for demos and work without the Rust services.
`src/api/mock/mock-network.ts` holds a small slice of the three networks:
ACTV (bus 2, bus 7, tram T1 and T2, real Mestre coordinates; T1 stops and
running times from the contract examples), two Trenitalia regional lines
(Venezia S. Lucia - Mestre - Padova, Mestre - Treviso) and MOM line 1 in
Treviso, with the real feeds' stop ids, names and coordinates, and the
three-graph `GetInfo` of the real stack. `mock-core.ts` plans over it for any
origin/destination with the contract's rules: contiguous legs, delayed first
walk, rides on the invented shared vehicles of `mock-sharing.ts`, one itinerary for
each use of an own vehicle where a train alone does the rest (with the parking places of
`mock-parking.ts`; only the train to Padova takes bicycles),
delays, a canceled, an added trip and alerts for the lines near the current
time (press "Adesso"; MOM has no real-time data), the search by name and the
departures of every stop, live positions of the trips
under way (in service hours), the limits on changes and modes, the walking
speed, the ends that are places, the other departures of a ride, `transfers`, `feed_id` / `agency_name`, per-graph
`timing`, a walk-only
option up to 2 km, a `graph_out_of_range` warning, and the
`outside_coverage`, `date_out_of_range` and `invalid_request` errors.
`mock-geocoder.ts` has a few addresses, places and towns around the network
("via piave 12", "via piave 99" for a number that is not known, "via" for "Mostra
altri").
The interregional fixture: "Mestre centro" → "Treviso centro" gives bus ACTV
→ train → bus MOM (two network changes); "Venezia" → "Padova stazione" the
train alone. Points far from every stop
give `itineraries: []`. The mock is loaded with a dynamic import, so it is a
separate chunk that is never fetched when `VITE_TM_MOCK` is off.

## Layout

| Path | What |
| --- | --- |
| `src/api/` | App types, config, gRPC-web client (errors → `ApiError`), geocoder client, generated messages, Italian error texts, mock. |
| `src/lib/` | Pure helpers: time zones, formatting, legs/colours/network changes, shared and own vehicles, real-time delays and alerts, networks (operators, coverage, credits), geometry, map features, the poller of the live layers, endpoints, the sections of the search list, search options, feed validity. |
| `src/guidance/` | Live guidance: engine, lines and progress on them, messages, what the screen says, session, recorder and replay, simulated travellers for the tests. |
| `src/device/` | Position, screen kept on, sound and vibration. |
| `src/hooks/` | `useInfo` (retried until the core answers, refetched on unknown `feed_id`), `usePlan` (abortable request state), `useSharingSystems`, `usePlaceSearch` (stops and addresses, each on its own), `useAddressNames` (of the points of the map), `useGuidedJourney`, `useGuidance`, `useGuidanceMap`. |
| `src/components/` | Map and its layers, popups, coverage legend, planner form, search field, itinerary list/detail, leg chips; the screen of the guidance in `guidance/`, a chunk of its own. |
