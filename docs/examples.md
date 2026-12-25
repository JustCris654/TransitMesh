# Journey planning examples

Follow the [setup guide](index.md) to start the core and the graphs that serve the Luxembourg and Longwy timetables. Define the [`plan` shell function](index.md#request-an-itinerary) before you start. The examples show actual responses from that setup. Newer timetables may produce different results.

The journey starts in Lexy, above Longwy, and ends at Luxembourg's central station.

## Earliest departure

Set `departure` to the earliest time you can leave. For each arrival time, the planner finds the latest possible departure.

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00"
}'
```

```text
08:02 to 09:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:30 to 10:10: walk 264 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:30 to 11:10: walk 267 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

By default, the search starts now. If the timestamp has no UTC offset, the core interprets it in the time zone listed by `GET /info`. If the planner finds no itinerary in the search window and no direct walk is available, the core looks for the next departures up to a day after the requested time.

## Latest arrival

To arrive by six in the evening, set `arrive_by` to `true` and `departure` to the arrival deadline. The itinerary with the latest departure appears first.

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T18:00:00+01:00",
  "arrive_by": true
}'
```

```text
16:36 to 17:57: walk 264 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
16:24 to 17:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
15:40 to 17:10: walk 264 m, bus E (longwy) to Place du 11 Novembre 1918, walk 22 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

## Transfers, modes and walking limits

Limit the journey to one transfer.

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "max_transfers": 1
}'
```

```text
08:02 to 09:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

You can adjust other search options independently.

- `"avoid_modes": ["rail"]` excludes rail services.
- `"max_access_m": 2000` increases the walking limit from one kilometre to two. The limit applies separately to the walk to the first stop and the walk from the last stop.
- `"walk_speed_mps": 1.6` sets a brisk walking pace.

## Walking directions

Enable `walk_steps` to get structured instructions for each walk. Your app can use the manoeuvre, direction, street name and distance to generate directions in the traveller's language. This example shows the walk to the first bus.

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "walk_steps": true
}' | jq -c '.itineraries[0].legs[0].steps[] | [.maneuver, .direction, .name, .distance_m]'
```

```json
["depart",null,"Rue des Marronniers",86]
["turn","left","Rue Albert Lebrun",131]
["continue","slight_left","Rue de l'Abbé d'Ollières",49]
["arrive","straight",null,1]
```

## Alternative departures

Enable `leg_alternatives` to list alternative departures for each transit leg. Alternatives can use any route in the same feed, including services from other stops at the same boarding or alighting station. Each alternative indicates whether the traveller can still make the connections in the itinerary. Here the next bus leaves at 09:34, too late to catch the train.

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "leg_alternatives": true
}' | jq -c '.itineraries[0].legs[] | select(.mode == "bus") |
  .departure[11:16], (.alternatives[] | [.departure[11:16], .route.short_name, .keeps_connections])'
```

```json
"08:06"
["09:34","E",false]
```

## Request timing and graph calls

Each planning response reports the elapsed time and the graphs the core queried.

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00"
}' | jq -c '.timing | [.total_ms, .graph_calls], (.graphs[] | [.graph_id, .status, .calls])'
```

The first row shows the total elapsed time in milliseconds and the number of graph calls. Each subsequent row gives the graph ID, status and call count.

This sample uses the Luxembourg and Longwy feeds. It was published on 25 December 2026, before the search and import optimisations. The hardware and build revision were not recorded.

```json
[6,17]
["luxembourg","used",10]
["longwy","used",7]
```

## Errors and empty results

Errors include a machine-readable code and a human-readable message in English. For example, Paris lies outside the map used in this guide.

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 48.8809, "lon": 2.3553},
  "to": {"lat": 49.5996, "lon": 6.1340}
}'
```

```json
{"error":{"code":"outside_coverage","message":"origin is more than 500 m from the street network"}}
```

A successful search can return an empty `itineraries` list. The core returns `date_out_of_range` if the date falls outside every feed's validity period. If the search finds no itinerary, the core also checks the origin and destination separately. It returns the same error if an endpoint has nearby feeds but none covers the date. See the [full list of error codes](contracts.md#11-errors).

## Stops and departures

Use the gRPC API for stop search and departure boards. The examples use [`grpcurl`](https://github.com/fullstorydev/grpcurl), which discovers methods through server reflection. Browsers can call the same methods over gRPC-web on the same port.

Search for a place by name. A **place** groups stops that represent the same station or stop, even across feeds. Here the two networks use different names and IDs for the same bus station.

```bash
grpcurl -plaintext -d '{"query": "longwy bas", "limit": 1}' \
  127.0.0.1:8080 transitmesh.v1.MobilityService/SearchStops |
  jq -c '.places[] | .name, (.stops[] | [.feedId, .stopId, .name])'
```

```json
"Longwy-Bas espace bus"
["longwy","99215A","Longwy-Bas espace bus"]
["luxembourg","LU::Quay:400003501_MMCdT::","Longwy, Bas/Espace Bus"]
["luxembourg","LU::Quay:400003502_MMCdT::","Longwy, Bas/Espace Bus"]
["longwy","99215R","Longwy-Bas espace bus"]
```

Request the next departures from two of these stops. The headsign is the destination text supplied by the operator. Longwy sometimes supplies a code.

```bash
grpcurl -plaintext -d '{
  "stops": [
    {"feedId": "longwy", "stopId": "99215A"},
    {"feedId": "luxembourg", "stopId": "LU::Quay:400003502_MMCdT::"}
  ],
  "from": "2027-01-12T08:10:00+01:00",
  "windowS": 1800
}' 127.0.0.1:8080 transitmesh.v1.MobilityService/ListDepartures |
  jq -c '.stops[] | .stop.feedId, (.departures[] | [.departure[11:16], .headsign])'
```

```json
"longwy"
["08:16","Place Darche Mercy-SCE1"]
["08:18","2050"]
["08:28","1090"]
"luxembourg"
["08:31","Rodange, Gare routière"]
```

## Refresh an itinerary

To track a journey, send the rides from the selected itinerary. A **ride** identifies a transit leg by feed, trip, service date and boarding and alighting indices. Include the time the traveller can reach the first stop and the walking time after each ride. The core returns updated times and the time available to board each vehicle. It runs no new journey search and stores no traveller data.

```bash
grpcurl -plaintext -d '{
  "readyAt": "2027-01-12T08:03:00+01:00",
  "rides": [
    {"feedId": "longwy", "tripId": "ebc39ad1-bce6-43aa-bea3-f6c05ef5827b", "serviceDate": "2027-01-12",
     "fromIndex": 20, "toIndex": 34, "walkAfterS": 82},
    {"feedId": "luxembourg", "tripId": "LU::ServiceJourney:24990427_0::", "serviceDate": "2027-01-12",
     "fromIndex": 0, "toIndex": 7}
  ]
}' 127.0.0.1:8080 transitmesh.v1.PlannerService/RefreshItinerary |
  jq -c '.rides[] | [.state, .departure[11:16], .arrival[11:16], .change.spareS, .change.verdict]'
```

```json
["STATE_SCHEDULED","08:06","08:25",180,"VERDICT_TIGHT"]
["STATE_SCHEDULED","08:50","09:27",1418,"VERDICT_SAFE"]
```

The traveller has three minutes to catch the first bus. The core flags this as a tight connection because missing the bus would mean waiting about an hour and a half for the next departure. `STATE_SCHEDULED` means the ride uses scheduled times. If [real-time data](more-data.md#delays-and-alerts) updates or adds a stop time anywhere along the ride, the core reports `STATE_LIVE`.
