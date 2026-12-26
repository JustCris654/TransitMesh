# TransitMesh web app

The Italian-language TransitMesh client uses React, TypeScript and Vite. Its full-screen MapLibre map displays OpenStreetMap (OSM) raster tiles. The app calls the core, the journey planning service, over binary gRPC-web (`proto/transitmesh/v1/`).

- The app uses `PlannerService.GetInfo` for network metadata, `PlannerService.Plan` for journey planning and `RefreshItinerary` for live guidance.
- The app uses `MobilityService.ListStopsInBbox`, `SearchStops`, `GetStop`, `ListDepartures`, `GetTrip` and `ListRoutes` for stops, departure boards and trip details.
- The app calls every method of `SharingService`. It also calls `RealtimeService.ListVehiclePositions`. It hides the corresponding layers when a service is unavailable (`UNIMPLEMENTED`) or has no data.
- An optional Pelias geocoder provides address search. See "Addresses and places".

Run `npm ci && npm run dev` to start the development server at http://localhost:5173. It proxies gRPC-web requests to the core on port 8080. The [guide](../docs/index.md) explains how to start a core. For the [example deployment](../docs/deploy.md), `scripts/dev.sh` starts the whole stack. The app uses `GetInfo` to set the initial map extent and list the available networks in the side panel.

Use these commands for development and testing.

```bash
npm test        # vitest: helpers, networks, API client and errors, mock contract invariants
npm run lint    # oxlint
npm run build   # tsc -b && vite build
npm run generate   # src/api/gen/ from ../proto, see "API client"
VITE_TM_MOCK=true npm run dev   # offline: no Rust services, see "Mock"
TM_GEOCODER_URL=http://127.0.0.1:4000 npm run dev   # with addresses, see "Addresses and places"
```

## Journey planning

### Origin and destination

Enter a station or stop name in the origin (A) or destination (B) field. Include the municipality to narrow the results, as in "duomo milano". The fields support arrow keys, Enter and Escape. For similar matches, `SearchStops` favours locations near the map centre unless the map is zoomed out beyond roughly 100 km across a phone screen.

A **place** groups stops that represent the same station or stop. Selecting a stop or station by name or in a popup sends both coordinates and a place reference (`from_place` or `to_place`). A journey can start or end at any stop in that place without a walk. For addresses, map points, dragged pins and examples, the app sends only coordinates.

- Click the map to set the origin and then the destination. Drag either pin to move it. Once both fields are set, another click opens a menu to choose which to replace.
- Right-click or long-press for "Parti da qui" or "Arriva qui". Each action changes only the corresponding field. A stop popup offers the same two actions.
- "La mia posizione" requests a single position fix for A. The app never sends that fix for reverse geocoding.
- "Esempi" sets the origin and destination, departure date and time, search window and access distance. Examples in `src/lib/sample-trips.ts` include Milano → Brindisi, Trento → Napoli, Como → Firenze and Genova → Bari. When `GetInfo` supplies a bounding box, both locations must lie inside it. If no national example fits, the app offers Mestre → Treviso where coverage permits, including in the mock. Select "Cerca" to search.

### Search options

"Parti alle" accepts "Adesso" (the core's current time) or a date and time in the planning time zone. "Arriva entro" sets an arrival deadline.

- "Finestra di ricerca" sets `search_window_s` to 3, 6 or 12 hours (default 3 h). "A piedi da e verso le fermate" sets `max_access_m` from 500 m to 5 km (default 1 km).
- "Cerca" sends both values in `Plan` with `max_itineraries: 5`. The contract accepts limits from 3 to 5. The limit caps the standard results and does not guarantee a minimum number of itineraries.
- "Cambi" sets the transfer limit (`max_transfers`). "Passo" sets `walk_speed_mps`. The app omits the field at the normal pace.
- "Mezzi pubblici" lists modes available in the timetables (feeds). Deselected modes populate `avoid_modes`.
- "Mezzi condivisi" offers only the bicycles, kick scooters, mopeds and cars available from configured sharing systems (`sharing_modes`). The initial selection is empty. The browser remembers subsequent choices.
- "Il tuo mezzo" covers the traveller's own bicycle, kick scooter or car. See "The traveller's own vehicle".

### Itinerary cards

Each card shows departure and arrival times, duration, transfers with the number between networks (`2 cambi (1 di rete)`) and walking distance. Leg chips show walking minutes or the transit mode, operator (ACTV / MOM / Trenitalia) and route name in the route colour. The app hides walks of 0 m at the origin and destination. A dashed amber "⇄ Cambio rete" chip marks a walk between networks. The day indicators `+1` and `−1` refer to the day after and before the requested date respectively.

For a transit leg (ride) with real-time data, the card displays predicted times, a live indicator and a status such as `+4 min`, `in orario`, `2 min in anticipo` or `corsa aggiunta`. The alert count covers the itinerary (`⚠ 2 avvisi`).

"Prima" and "Dopo" extend the list. The earlier request enables `arrive_by` and sets the arrival deadline one second before the earliest arrival. The later request starts one second after the latest departure (`src/lib/more-itineraries.ts`). A departure omitted from the first five results can remain absent if it precedes the latest departure already shown.

### Selected itinerary

The app initially selects the first itinerary and fits the map to its entire route. Select another card to change the route and expand the directions. Dashed lines represent walks and contrasting sleepers identify rail lines. Transit legs use GTFS colours with operator colours as a fallback. Stop circles show names on hover. Each transfer between networks has a "⇄" marker.

The directions list boarding and alighting stops, operators, intermediate stops, waits and walks between stops. The "Cambio rete A → B" box gives the walking distance and transfer time.

- "Altre partenze" lists alternative departures between the same stops or other stops in the same places (`leg_alternatives`). It shows live delays and flags alternatives that miss a subsequent connection.
- "Cambio stretto" warns that a small delay could break a connection (`tight_change`) and identifies the next departure if available. Both displays flag a different departure stop, except for a platform change at the same railway station.
- A shared vehicle ride appears as a dotted magenta line beginning at a circular marker. The step identifies the operator, vehicle and pickup and return stations. It includes remaining range and price when available and links to the operator's Android or iOS app or website.
- The scheduled time appears struck through below a prediction. Expand a service alert to read its full text, validity period and link.

Below the results, `timing` reports total and graph time in milliseconds and the graph call count. With multiple graphs it also reports calls and milliseconds per graph. The app displays `warnings` about unavailable graphs or missing timetable coverage above the timing information.

## Map and departures

The legend lists networks and modes at the top right on desktop and top left on phones. "Aree delle reti" toggles dashed rectangles in operator colours for each graph's coverage (`feeds[].bbox` from `GetInfo`). The map opens on the union of the coverage areas.

"Tabellone" requests `ListDepartures` for the stops of a place selected by name. Grouping stops allows the core to identify duplicate trains across feeds. The board covers the next 24 hours and identifies each departure's network when several serve the place. If the method is unavailable the app falls back to the main stop.

Select a map stop to open a popup with its network, stop ID, "Parti da qui" and "Arriva qui". When `GetStop` is available, the popup lists upcoming departures (5 on desktop, 3 on phones), delays, canceled trips (`soppressa`) and stop alerts. It refreshes every 30 s while open and visible. `src/lib/next-departures.ts` combines adjacent service days around midnight. Without `GetStop` the stop popup omits departures. With keyboard focus on the map, use the arrow keys to pan and Enter to inspect the point under the ring.

The legend offers switches for live layers when the core has corresponding data.

| Layer | Minimum zoom | Refresh | Display and interaction |
| --- | --- | --- | --- |
| "Mezzi in tempo reale" | 11 | 15 s | Vehicles use route colours and a heading arrow. Route names appear from zoom 13. Select a vehicle for its operator, identifier and position age. |
| "Mezzi condivisi" | 14 | 60 s | Circles mark vehicles. Squares show station availability and turn grey when empty. Select a marker for operator, type, range, pricing, free docks and rental links. Nearby vehicles form clusters up to zoom 16. Select a cluster to zoom in. |

`src/lib/area-poller.ts` requests the visible area after a map movement and then at the configured interval. Each poller allows one outstanding request and pauses while the tab is hidden or the map is below the zoom threshold. A response of `UNIMPLEMENTED` disables further polling for that operation.

### Attribution and errors

OSM attribution remains visible on the map as required by the tile policy. The side panel footer credits the sources in use and links to available licences. `getCredits` in `src/lib/networks.ts` combines feeds from `GetInfo` with sharing system licences. If a plan or stop list includes a `feed_id` absent from `GetInfo`, the app requests `GetInfo` again once to update credits, legend and timetable validity.

`Plan` rejects dates outside every feed's validity. If it finds no itinerary, it also rejects dates outside all feeds near the origin or all feeds near the destination. For partial coverage the app identifies missing timetables ("Per questa data mancano gli orari di MOM").

The app shows errors in Italian with a hint and a "Riprova" button for retryable failures. "Dettagli tecnici" preserves the server message. For `date_out_of_range` the app extracts validity dates from the message. For `outside_coverage` it indicates whether the origin or destination lies outside street coverage. The app retries a failed `GetInfo` every 5 s during startup.

## The traveller's own vehicle

"Il tuo mezzo" offers the modes and uses listed in `own_vehicles` by `GetInfo`. The form initially selects all available uses and keeps at least one selected. `src/lib/own-vehicle-choice.ts` builds the `own_vehicle` request. The results list includes itineraries with and without the vehicle.

- Shared and personal bicycles have the same `mode`. Use the leg's `own_vehicle` field to distinguish them (`isSharedLeg` in `src/lib/legs.ts`). The traveller's vehicle has a distinct colour and a solid line on the map, dashed where the traveller pushes it.
- Each step shows stationary time and pushing distance. For cars, both card and step display "tempi senza traffico".
- A "P" marks parking on the map. A "?" indicates that no bicycle facility is known. The step shows available details and leaves unknown attributes unspecified.
- "Bici ammessa" appears on any ride that explicitly accepts bicycles. The app omits the label otherwise because a negative value can mean that the feed provides no information.
- "bici a bordo" distinguishes carriage from parking when both itineraries have identical route chips.
- "Torna a riprenderla" on an itinerary with parking swaps the origin and destination and sets up the return search via the parked vehicle. The form selects "Dove l'ho lasciato" and shows the location, stop and time. It omits the maximum ride time because there is only one way home from the vehicle. On a later day the form defaults to "Con me", assuming that the vehicle is back home, and keeps the parking location available.
- The app stores the parking location only in the `localStorage` of the browser and sends it to the core only as part of a search. While a location is saved, the form states this for any selected vehicle. "Cancellalo" deletes the location.
- If no itinerary uses the selected vehicle, a message appears above the list.
- Standard results and each transit use can cover different time ranges. "Prima" and "Dopo" continue from each list's own boundary with up to three concurrent searches. Direct vehicle travel needs no separate pagination.

## Live guidance

"Avvia" starts guidance for the selected itinerary. It covers walking to the stop, waiting, travelling on board, alighting and reaching the destination. Guidance requires an open page and an active screen. The app tells the traveller if it cannot keep the screen awake. Geolocation requires HTTPS or `localhost`. The app hides "Avvia" for itineraries using shared vehicles or the traveller's own vehicle, departures at least 12 hours away and itineraries whose arrival time has passed.

The screen shows one prominent instruction at a time over a map that follows the traveller. On foot the map zooms in and rotates to the walking direction. Otherwise it faces north and shows what lies ahead, such as the rest of the ride or the approaching vehicle. After the traveller moves the map, it stops following until they select "Centra su di me". The completed route appears grey, as does the position marker when the signal is lost.

### Walking and boarding

The walking display shows the next turn, distance, direction arrow and corresponding map location, followed by the destination and time margin. The core supplies `walk_steps` and `src/guidance/turns.ts` supplies the wording.

- The app announces a turn once, adjusting the lead time to walking pace and grouping nearby turns within 20 m. It omits `CONTINUE` from announcements. For an unknown manoeuvre the display retains only the street name.
- A recalculated walk that starts behind the traveller begins with "Torna indietro". After three recalculations in ten minutes, the app continues to display turns without alerts. It announces the first turns after a ride with the alighting stop because the traveller may pass them before the app detects alighting.
- For an itinerary starting at a stop, the app estimates when to leave from the traveller's actual position up to 2 km away. When the destination is a stop, alighting there completes the journey.
- The app infers boarding from movement along the selected ride's route. The phone supplies position. The best available predictions supply vehicle times. Without real-time data, guidance uses scheduled times and omits the live indicator.
- For trains the app treats the platform area within 300 m of the station point as part of the station. With sparse rail geometry it uses straight segments between stops and disables route deviation detection.
- The app warns of a possible missed departure when the margin has fallen by a minute or the current pace is insufficient. A tight initial schedule alone does not trigger a warning.
- Slow ferries on the Grand Canal are difficult to distinguish from pedestrians. The app confirms boarding with "Sei a bordo" after a minute of travel or at the alighting stop if reached sooner. Before departure time it requires a speed inconsistent with walking.

### Alighting and disruptions

The alighting alert follows progress along the route. It normally sounds when the vehicle leaves the preceding stop. If the final section is short, it sounds one stop earlier and again when the vehicle leaves the preceding stop. A separate message follows at the alighting stop. Every message vibrates, but only the most urgent ones play a tone (`SIGNALS` in `src/guidance/messages.ts`). Where the phone cannot vibrate, as on iOS, turns, missed rides and the message at the alighting stop also play a tone. On iPhone, only alert tones override silent mode because doing so interrupts music. Turns use a soft tone that can play over music.

If the traveller misses a ride, the operator cancels it or the vehicle is still absent 5 minutes after departure with no indication that it is approaching, the app looks for a later departure on the same line from the same stop that preserves onward connections. It proposes other itineraries if none is available, a different itinerary arrives 5 minutes earlier, the traveller misses the alighting stop or the traveller requests alternatives. After a missed stop the app identifies the next stop where the traveller still has time to press the stop button.

While the traveller is on board, two consecutive updates must identify the same problem with the same connection. The app warns once about a tight connection during the final ten minutes before the transfer. Once it reports a lost connection, it retains that assessment until the traveller alights. It then reassesses the connection on the walk to the stop. A missed connection or canceled onward ride triggers a search for the next departure or another itinerary.

Replanning uses the current vehicle (`on_board`) where possible. Selecting an alternative continues guidance from the traveller's current position and retains the original destination place. Proposals expire when their first vehicle departs.

A train can continue under a different trip ID in another feed or version. The app checks the train number, scheduled times, station proximity and onward calls (`goesOn` in `src/guidance/state.ts`). It treats matching consecutive legs as a single ride and suppresses the intervening alighting alert. An itinerary planned from on board can also start on the other version of the train.

### Signal loss and session recovery

Without a position signal, guidance estimates progress by time. It qualifies an alert with "dovrebbe essere" and can confirm it when positioning resumes. During signal loss and immediately after a pause, the app avoids treating a ride as missed because the traveller may already be on board. It can ask the traveller to confirm. A new position prompts reassessment of estimates based solely on time.

"Sono alla fermata", "Sono a bordo" and "Sono sceso" let travellers correct the inferred state or use guidance without granting location access.

The browser keeps the itinerary in `localStorage` until guidance ends. If the saved record is less than 12 hours old, a reloaded page resumes guidance and works out where the traveller is. If it cannot read or resume a saved journey, it deletes the record and opens the planner. Increment `VERSION` in `src/lib/guided-journey.ts` when changing the stored format.

### Engine and polling

The pure function in `src/guidance/engine.ts` takes the current state and an event and returns the next state and messages. The provisional thresholds are in `src/guidance/settings.ts`. The session in `src/guidance/session.ts` connects the engine to device services (`src/device/`) and the core.

The session normally calls `RefreshItinerary` for remaining rides every 20 to 60 s and uses `GetTrip` once per ride to obtain the route geometry before and after the selected segment. A refresh includes the destination and, before boarding, the time at which the traveller reached or will reach the stop. It never includes the phone's current position. Requests pause while the page is hidden and stop half an hour after the journey ends. If the core lacks `RefreshItinerary`, the app uses `GetTrip` and `ListVehiclePositions` and replans from the next stop.

Engine tests use simulated travellers (`src/guidance/simulation.ts`) with position fixes every 1 to 5 seconds, including errors and interruptions.

### Recording and replay

Before departure, "Registra il percorso per i test" enables local recording of events and positions in IndexedDB. The app never uploads the recording. The traveller can export or delete it at the end of the journey or before starting another. Use `replay` in `src/guidance/replay.ts` to reproduce a session.

```ts
replay(JSON.parse(readFileSync('traccia.json', 'utf8'))) // where the phase changed or something was said
```

A real track reveals a person's movements. Never commit one.

## Addresses and places

With [Pelias](https://pelias.io) configured, the origin and destination fields also search for addresses, landmarks and towns. Only `src/api/geocoder.ts` calls the geocoder. The core handles stop search independently. Without Pelias, the app searches only for stops and omits references to addresses.

- "Fermate e stazioni" and "Indirizzi e luoghi" initially show five results each. "Mostra altri" expands a section to ten. The query text alone determines the order. Addresses come first for a street prefix ("via r", "p.zza g") or a word followed by a house number ("rosmini 12"). Otherwise stops come first (`looksLikeAddress` in `src/lib/place-search.ts`).
- Each section displays results or errors independently. Geocoder requests time out after 5 s. The app excludes features without names or coordinates and omits entire regions and countries.
- "senza numero civico" identifies a street match when the requested house number is unavailable. Distance from the map centre distinguishes otherwise identical rows.
- A selected map point takes the nearest address within 50 m as its label. The coordinates remain fixed and any active search continues.
- Address search covers only the `GetInfo` bounding box, when available, because the core plans no journeys outside it. Requests to `/v1/autocomplete` round the map centre to two decimal places. Requests to `/v1/reverse` require the exact point. The app neither logs nor persists these requests and disables browser caching.

Set `TM_GEOCODER_URL` for the development server. For production, build with `VITE_TM_GEOCODER_URL=/geocoder` and proxy `/geocoder/` to Pelias with the prefix removed. This path remains relative to the origin even when the app uses a base path such as `vite build --base /app/`. Disable request URL logging for `/geocoder/` because the URLs contain search text or coordinates.

"Dati e licenze" credits sources declared by the example geocoder at `/attribution`, including OpenStreetMap, ANNCSU, three regions, Who's On First and GeoNames. Operators using another instance must check `ADDRESS_SOURCES` in `src/components/credits.tsx` against its sources.

## API client

Keep wire format handling in `src/api/client.ts`. The client converts generated messages in `src/api/gen/` to the types in `src/api/contract.ts`. It maps enums to strings, absent optional values to `null` and encoded polylines to GeoJSON. It follows `next_page_token` to retrieve all stops in the visible area.

A failed request produces an `ApiError`. The client uses a recognised `tm-error-code` trailer from the core when available. Otherwise it applies these rules in order.

- Connection failures, a gRPC unavailable status and proxy HTTP 404, 429 or 502 to 504 responses map to `network`.
- Other HTTP 5xx responses map to `internal`.
- An unimplemented method maps to `not_found`. Remaining failures map to `bad_response`.

Commit `src/api/gen/` because `Dockerfile.web` copies only `web/`. After changing `proto/`, run `npm run generate` with the configuration in `buf.gen.yaml` and commit the generated files.

## Configuration

Vite reads defaults from `.env`. Override them in `.env.local` or on the command line, for example `VITE_TM_MOCK=true npm run dev`.

| Variable | Default | Behaviour |
| --- | --- | --- |
| `VITE_TM_MOCK` | `false` | Set to `true` to serve requests from `src/api/mock/`. |
| `VITE_TM_CORE_BASE_URL` | empty | An empty value selects the current origin and the development proxy. The core sends CORS headers, so a full URL such as `http://127.0.0.1:8080` also works with `vite preview` or a static build. |
| `VITE_TM_MOCK_LATENCY_MS` | `450` | Sets simulated latency for mock requests. |
| `VITE_TM_TILE_URL` | OSM standard tiles | Specifies the raster tile URL template. |
| `VITE_TM_REGION` | empty | Prefixes the network list in the panel subtitle with a region name such as `Italia`. |
| `VITE_TM_GEOCODER_URL` | empty | Sets the Pelias base URL, for example `/geocoder`. An empty value enables stop search only. |
| `TM_CORE_URL` | `http://127.0.0.1:8080` | Sets the gRPC-web development proxy target in `vite.config.ts`. |
| `TM_GEOCODER_URL` | unset | Sets the development proxy target for `/geocoder/` and defaults `VITE_TM_GEOCODER_URL` to `/geocoder` unless overridden on the command line. |

## Mock

Set `VITE_TM_MOCK=true` to run the app without Rust services. A "mock" badge appears beside the title. The app loads the mock through a dynamic import, so the browser never fetches that chunk when `VITE_TM_MOCK` is off.

`src/api/mock/mock-network.ts` contains a subset of three networks and a corresponding three-graph `GetInfo` response. The Trenitalia and MOM stops have the IDs, names and coordinates of the real feeds. The stop IDs of ACTV lines 2, 7 and T2 are invented.

- ACTV includes buses 2 and 7 and trams T1 and T2 around Mestre. T1 uses stops and travel times from the contract examples.
- Trenitalia covers Venezia S. Lucia via Mestre to Padova and Mestre to Treviso.
- MOM supplies line 1 in Treviso.

`mock-core.ts` plans between arbitrary coordinates on this fixture. It produces contiguous legs, delays the initial walk to avoid unnecessary waiting, accepts places as origins and destinations and applies transfer, mode and walking speed settings. Responses include alternative departures, `transfers`, `feed_id`, `agency_name` and per-graph `timing`. It offers a direct walk of up to 2 km.

The mock supports stop search, departure boards and vehicle positions. Select "Adesso" for delays, a canceled trip, an added trip and alerts near the current time. MOM has no real-time data. The mock uses synthetic shared vehicles from `mock-sharing.ts` and parking locations from `mock-parking.ts`. For each use of the traveller's own vehicle it returns one itinerary, provided that a single train covers any transit section. Only the Padova train accepts bicycles.

The fixture also exercises `graph_out_of_range` warnings and `outside_coverage`, `date_out_of_range` and `invalid_request` errors. The geocoder in `mock-geocoder.ts` supplies local addresses, landmarks and towns. Try "via piave 12" for a known house number, "via piave 99" for an unknown number and "via" for "Mostra altri".

"Mestre centro" → "Treviso centro" combines an ACTV bus, a train and a MOM bus with two network transfers. "Venezia" → "Padova stazione" uses only the train. Points far from any stop can return `itineraries: []`.

## Layout

| Path | Responsibility |
| --- | --- |
| `src/api/` | Defines app types and configuration, implements the gRPC-web and geocoder clients, maps failures to `ApiError` and contains generated messages, Italian error text and mocks. |
| `src/lib/` | Provides helpers for time zones, formatting, legs, colours, network transfers, vehicles, delays, alerts, operators, coverage, credits, geometry, map features, live polling, origin and destination selection, search sections, options and timetable validity. |
| `src/guidance/` | Implements the engine, route tracking, messages, display state, session management, recording, replay and simulated travellers. |
| `src/device/` | Handles positioning, screen wake locks, sound and vibration. |
| `src/hooks/` | `useInfo` retries startup requests and refreshes unknown `feed_id` values. `usePlan` aborts an outstanding request on reset or when another search begins. `useSharingSystems` loads sharing systems. `usePlaceSearch` queries stops and addresses independently. `useAddressNames` labels map points. `useGuidedJourney`, `useGuidance` and `useGuidanceMap` connect guidance to React. |
| `src/components/` | Renders the map, layers, popups, legend, planner form, search field, itinerary list, details and leg chips. The guidance screen in `guidance/` loads as a separate chunk. |
