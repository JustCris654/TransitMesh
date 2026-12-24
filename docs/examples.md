# Ask for journeys

The requests of this page went to the core of [the guide](index.md), with the networks of Luxembourg and Longwy, and the answers are the ones that came back. They use the shell function `plan` [from there](index.md#ask-for-a-journey). With later timetables the trips will differ.

The plans go from the village of Lexy, above Longwy, to the station of Luxembourg.

## Leave after a time

`departure` is the earliest time to leave. Each journey then leaves as late as it can for its arrival:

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

Without `departure` the plan starts now. A time without an offset is taken in the time zone that `GET /info` names. When nothing leaves in the next hours, the answer has the next journey within a day.

## Arrive by a time

To be there by six in the evening. The latest departure comes first:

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

## Fewer changes, other modes, longer walks

One change at most:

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

Three more fields change what is allowed. `"avoid_modes": ["rail"]` leaves out the trains, `"max_access_m": 2000` allows a walk of two kilometres at both ends instead of one, and `"walk_speed_mps": 1.6` is a brisk pace.

## Directions for a walk

With `walk_steps` every walk has its instructions, as data: an app writes the sentences in the language of its users. The way to the first bus:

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

## Other departures of the same ride

With `leg_alternatives` every ride lists other departures between its two stops, and says whether the rest of the journey still works with them. The next bus is at 09:34, too late for this train:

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

## What an answer costs

Every plan says how long it took and which graphs it asked:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00"
}' | jq -c '.timing | [.total_ms, .graph_calls], (.graphs[] | [.graph_id, .status, .calls])'
```

Milliseconds and calls in all, then for each graph:

```json
[4,17]
["luxembourg","used",10]
["longwy","used",7]
```

## When there is no answer

An error has a code for programs and a message for people. Paris is not on this map:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 48.8809, "lon": 2.3553},
  "to": {"lat": 49.5996, "lon": 6.1340}
}'
```

```json
{"error":{"code":"outside_coverage","message":"origin is more than 500 m from the street network"}}
```

A journey that cannot be found is no error: `itineraries` is then empty. If no timetable near one of the two ends covers the date, the error is `date_out_of_range`. [All codes](contracts.md#11-errors).

## Stops and departures

Everything beyond plans is in the gRPC API. These examples use [`grpcurl`](https://github.com/fullstorydev/grpcurl), which reads the methods from the core itself. A browser calls the same methods with gRPC-web, on the same port.

A place by its name. Both networks stop here, each with a name and ids of its own, and the core has put the stops together:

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

The next departures of two of these stops. The text is what the operator writes on the vehicle, and that of Longwy is sometimes a code:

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

## How a chosen journey stands now

An app that follows a journey sends its rides, as the plan named them. It gets back the present times and what is to spare at each change. Nothing is searched, and the core keeps nothing about the traveller:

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

The first change is tight, with three minutes to spare, because the next bus would come an hour and a half later. `STATE_SCHEDULED` says that only the timetable is known. With [real time](more-data.md#delays-and-alerts) it is `STATE_LIVE`.
