# TransitMesh web

React + TypeScript (Vite) planner for the Venezia / Padova / Treviso area: a
full-screen MapLibre map on OSM raster tiles. It calls the core with gRPC-web
(binary format, `proto/transitmesh/v1/`): `PlannerService.GetInfo`,
`PlannerService.Plan`, `MobilityService.ListStopsInBbox`, `SearchStops`,
`GetStop` and `ListRoutes`, all
of `SharingService`, and `RealtimeService.ListVehiclePositions`. The sharing
and real-time services are optional: without them (`UNIMPLEMENTED`, or no
data) the app says nothing about shared vehicles and live positions.

By default the app talks to the real core (`tm-core`), which plans across the
regional graphs (`tm-graph`, one per GTFS feed: `actv-aut`, `mom-treviso`,
`trenitalia-veneto`; `docs/interregional.md`). From the repo root:

```bash
scripts/fetch-data.sh    # once: data/gtfs, data/osm
scripts/dev.sh           # builds, starts the 3 graphs, the core and the web on :5173
TM_SINGLE=1 scripts/dev.sh   # the single-graph MVP stack (ACTV only)
```

or, with the services already running, `cd web && npm ci && npm run dev`
(http://localhost:5173, proxies the gRPC-web calls to :8080).
The UI follows `GetInfo`: with one graph it is the Mestre/Venezia planner, with
several it opens on the whole region and shows the networks.

Other scripts:

```bash
npm test        # vitest: helpers, networks, API client and errors, mock contract invariants
npm run lint    # oxlint
npm run build   # tsc -b && vite build
npm run generate   # src/api/gen/ from ../proto, see "API client"
VITE_TM_MOCK=true npm run dev   # offline: no Rust services, see "Mock"
```

## Click path

1. Type the name of a station or a stop, also with its town ("duomo milano"), in
   the origin (A) and destination (B) fields (`SearchStops`; arrows, Enter and
   Escape work, and of places alike the nearest to the centre of the map comes
   first), or click the map for the origin, then the destination, or pick one of
   the "Esempi": ready-made trips across Italy (`src/lib/sample-trips.ts`:
   Milano → Brindisi, Trento → Napoli, Campione d'Italia → Firenze, Genova →
   Napoli, ...) that set origin, destination, date and time, search window and
   access walk at once, then "Cerca". Only trips with both ends inside the
   `GetInfo` bbox show; a Veneto-only stack or the mock gets Mestre → Treviso
   instead. Pins can be dragged; a third click starts a new pair. A right click (a long press on touch
   screens) opens a small menu at that point, "Parti da qui" / "Arriva qui",
   which sets exactly that slot and leaves the other one as it is (on a
   network stop it opens the stop's popup, with the same two buttons).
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
   the browser remembers the choice.
3. Each card shows departure and arrival, total time, changes (and how many
   switch network: `2 cambi (1 di rete)`), walking distance and one chip per
   leg: walk minutes, or mode icon, operator (ACTV / MOM / Trenitalia) and
   line name on the line colour. A walk between two networks is a dashed
   amber "⇄ Cambio rete" chip. `+1` marks a time on the day after the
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
   whole selected itinerary and draws its legs (walks dashed, rail in purple
   with white sleepers, other lines in their GTFS colour or the operator's,
   stops as circles with names on hover, a "⇄" marker at each network change).
   Clicking a card selects it and lists its steps: boarding and alighting
   stops, operator, intermediate stops, waits, changes of stop and the
   "Cambio rete A → B" box with the transfer's walking distance and time.
   "Altre partenze" lists the other departures between the two stops of a ride
   (`leg_alternatives`), and which of them arrives too late for the rest of the
   journey. "Cambio stretto" warns of a change that a small delay can break
   (`tight_change`) and names the next departure between the same stops.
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

A click on a stop opens its popup: network, stop id, "Parti da qui" /
"Arriva qui" and, from `GetStop`, the next departures (5, on a phone 3) with
their delays, the canceled trips (`soppressa`) and the alerts of the stop, read
again every 30 s while the popup is open. `src/lib/next-departures.ts` joins the service days around midnight.
Without `GetStop` the popup has no departures.

Live layers, each with its switch in the legend (the switch shows only when
the core has such data):

| Layer | From zoom | Refresh | What |
| --- | --- | --- | --- |
| "Mezzi in tempo reale" | 11 | 15 s | Buses, trams and trains in the colour of their line, an arrow for the heading, the line name from zoom 13. A click names operator, vehicle and age of the position. |
| "Mezzi condivisi" | 14 | 60 s | Vehicles (round) and stations (square, with the number of free vehicles; grey when there is none). A click names operator, type, range, price, free docks and links to the rental. Close vehicles are clustered up to zoom 16; a click on a cluster zooms in. |

`src/lib/area-poller.ts` asks only for the visible box: after a move, then at
the interval, one request at a time, never while the tab is hidden or the map
is too far out. A core that answers `UNIMPLEMENTED` is not asked again.

Attribution: the map control and the panel footer credit every source in
use, built from the `GetInfo` feeds and the licences of the sharing systems
(`src/lib/networks.ts`): "Dati: ACTV S.p.A.
/ Comune di Venezia (CC BY), MOM Mobilità di Marca (CC BY 4.0), Trenitalia
via deryclem/trenitalia-gtfs (CC BY 4.0), © OpenStreetMap contributors". If a
plan or a stop list mentions a `feed_id` not yet in `GetInfo` (for example a
graph registered after startup), the app calls `GetInfo` again once and
updates credits, legend and timetable validity.

Dates: `Plan` only refuses a date outside every feed; inside that span a
feed without a timetable is left out, and the form says which ("Per questa
data mancano gli orari di MOM").

Errors are shown in Italian with a hint and, where a retry can help, a
"Riprova" button; the raw server message stays under "Dettagli tecnici".
`date_out_of_range` names the dates that have a timetable (from `GetInfo`),
`outside_coverage` says which end is off the street network. While `GetInfo`
does not answer (core still starting) the app retries it every 5 s.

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
| `VITE_TM_REGION` | `Nord-est` | Region name in the panel subtitle when there are more than three networks (`docker-compose.italy.yml` sets `Italia`). |
| `TM_CORE_URL` | `http://127.0.0.1:8080` | Dev-server proxy target for the gRPC-web calls (read by `vite.config.ts`). |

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
walk, rides on the invented shared vehicles of `mock-sharing.ts`,
delays, a canceled, an added trip and alerts for the lines near the current
time (press "Adesso"; MOM has no real-time data), the search by name and the
departures of every stop, live positions of the trips
under way (in service hours), the limits on changes and modes, the walking
speed, the other departures of a ride, `transfers`, `feed_id` / `agency_name`, per-graph
`timing`, a walk-only
option up to 2 km, a `graph_out_of_range` warning, and the
`outside_coverage`, `date_out_of_range` and `invalid_request` errors.
The interregional fixture: "Mestre centro" → "Treviso centro" gives bus ACTV
→ train → bus MOM (two network changes); "Venezia" → "Padova stazione" the
train alone. Points far from every stop
give `itineraries: []`. The mock is loaded with a dynamic import, so it is a
separate chunk that is never fetched when `VITE_TM_MOCK` is off.

## Layout

| Path | What |
| --- | --- |
| `src/api/` | App types, config, gRPC-web client (errors → `ApiError`), generated messages, Italian error texts, mock. |
| `src/lib/` | Pure helpers: time zones, formatting, legs/colours/network changes, shared vehicles, real-time delays and alerts, networks (operators, coverage, credits), geometry, map features, the poller of the live layers, endpoints, search options, feed validity. |
| `src/hooks/` | `useInfo` (retried until the core answers, refetched on unknown `feed_id`), `usePlan` (abortable request state), `useSharingSystems`, `useStopSearch`. |
| `src/components/` | Map and its layers, popups, coverage legend, planner form, stop search field, itinerary list/detail, leg chips. |
