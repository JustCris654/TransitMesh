# Examples

Every request on this page went to the core and the graph of [Plan over a GTFS timetable](index.md#plan-over-a-gtfs-timetable), and the answers are the ones that came back. Start those two and you can repeat them. With a later timetable the trips will differ.

Most examples print one line per itinerary with this shell function:

```bash
plan() {
  curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d "$1" |
    jq -r '.itineraries[] | "\(.departure[11:16]) to \(.arrival[11:16]): " +
      ([.legs[] | select(.duration_s > 0) |
        if .mode == "walk" then "walk \(.distance_m) m"
        else "\(.mode) \(.route.short_name) to \(.to.name)" end] | join(", "))'
}
```

## Leave after a time

From Luxembourg airport to Esch-sur-Alzette, not before nine in the morning:

```bash
plan '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.4940, "lon": 5.9860},
  "departure": "2027-01-12T09:00:00+01:00"
}'
```

```text
09:07 to 10:00: walk 163 m, bus 302 to Howald, PE Howald gare routière, walk 124 m, rail RB to Esch-sur-Alzette, Gare, walk 88 m
09:14 to 10:09: walk 163 m, bus 223 to Luxembourg, Gare Rocade, walk 453 m, bus 603 to Esch-sur-Alzette, Auberge de Jeunesse, walk 183 m
09:37 to 10:30: walk 163 m, bus 302 to Howald, PE Howald gare routière, walk 124 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
```

Each option leaves as late as it can for its arrival. Without `departure` the plan starts now. Without an offset the time is taken in the timezone of the first network, the one that `GET /info` names.

## Arrive by a time

The same way, but there by noon. The options come latest first:

```bash
plan '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.4940, "lon": 5.9860},
  "departure": "2027-01-12T12:00:00+01:00",
  "arrive_by": true
}'
```

```text
10:46 to 11:46: walk 163 m, bus 29 to Luxembourg, Gare Centrale routière, walk 176 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
10:42 to 11:30: walk 163 m, bus 223 to Luxembourg, Gare Rocade, walk 338 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
10:16 to 11:16: walk 163 m, bus 29 to Luxembourg, Gare Centrale routière, walk 176 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
```

## Limit the changes and choose the modes

One change at most, no buses, a walk of up to 2 km to the first stop and from the last one, at a brisk pace:

```bash
plan '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.4940, "lon": 5.9860},
  "departure": "2027-01-12T09:00:00+01:00",
  "max_transfers": 1,
  "avoid_modes": ["bus"],
  "max_access_m": 2000,
  "walk_speed_mps": 1.6
}'
```

```text
09:07 to 10:15: walk 202 m, tram T1 to Howald, Gare (Tram), walk 83 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
09:23 to 10:29: walk 202 m, tram T1 to Luxembourg, Gare Centrale (Tram), walk 101 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
09:39 to 10:45: walk 202 m, tram T1 to Howald, Gare (Tram), walk 83 m, rail RE to Esch-sur-Alzette, Gare, walk 88 m
```

## Directions for a walk

With `walk_steps` every walk lists its instructions. This is the last walk of the journey to the castle of Vianden:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.9340, "lon": 6.2050},
  "departure": "2027-01-12T09:00:00+01:00",
  "walk_steps": true
}' | jq -c '.itineraries[0].legs[-1].steps[] | [.maneuver, .direction, .name, .distance_m]'
```

```json
["depart",null,"Rue du Vieux Marché",17]
["turn","right","Grand-Rue",224]
["stairs","right",null,90]
["turn","slight_left","Promenade B",20]
["arrive","straight",null,2]
```

## Other departures of the same ride

With `leg_alternatives` every ride lists the other departures between its two stops, and says whether the rest of the journey still works with them:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.4940, "lon": 5.9860},
  "departure": "2027-01-12T09:00:00+01:00",
  "leg_alternatives": true
}' | jq -c '.itineraries[0].legs[] | select(.mode == "rail") |
  .departure[11:16], (.alternatives[] | [.departure[11:16], .route.short_name, .keeps_connections])'
```

```json
"09:37"
["09:54","RE",true]
["10:07","RE",true]
["10:25","RE",true]
```

## What an answer costs

Every plan says how long it took and which graphs it asked:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.6343, "lon": 6.2170},
  "to": {"lat": 49.4940, "lon": 5.9860},
  "departure": "2027-01-12T09:00:00+01:00"
}' | jq '.timing'
```

```json
{
  "total_ms": 6,
  "graph_ms": 3,
  "graph_calls": 11,
  "graph_wall_ms": 4,
  "rounds": 25,
  "graphs": [
    {
      "graph_id": "luxembourg",
      "role": "endpoint",
      "status": "used",
      "calls": 11,
      "ms": 3
    }
  ]
}
```

## When there is no answer

An error has a code for programs and a message for people. Paris is not on the street map of Luxembourg:

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 48.8809, "lon": 2.3553},
  "to": {"lat": 49.4940, "lon": 5.9860}
}' | jq -c .
```

```json
{"error":{"code":"outside_coverage","message":"origin is more than 500 m from the street network"}}
```

The [API contract](contracts.md#11-errors) lists all the codes. A journey that cannot be found is no error, and `itineraries` is then empty, unless no timetable near one of the ends covers the date: that is `date_out_of_range`.

## gRPC

The gRPC API has everything of the JSON one and more: the search of stops, departures, live vehicles, shared vehicles. These examples use [`grpcurl`](https://github.com/fullstorydev/grpcurl), which reads the methods from the core itself:

```bash
grpcurl -plaintext 127.0.0.1:8080 list
```

```text
grpc.reflection.v1.ServerReflection
transitmesh.v1.MobilityService
transitmesh.v1.PlannerService
transitmesh.v1.RealtimeService
transitmesh.v1.SharingService
```

A browser uses the same methods with gRPC-web, on the same port. The [proto files](../proto/transitmesh/v1/) describe every field, and so does the page that the core shows at <http://127.0.0.1:8080/>.

### Find a stop by its name

```bash
grpcurl -plaintext -d '{"query": "esch gare", "limit": 1}' \
  127.0.0.1:8080 transitmesh.v1.MobilityService/SearchStops
```

```json
{
  "places": [
    {
      "name": "Esch-sur-Alzette, Gare",
      "position": {
        "lat": 49.493911,
        "lon": 5.985087
      },
      "modes": [
        "MODE_RAIL"
      ],
      "stops": [
        {
          "feedId": "luxembourg",
          "stopId": "000220402046",
          "name": "Esch-sur-Alzette, Gare",
          "lat": 49.493911,
          "lon": 5.985087
        }
      ],
      "routeCount": 2
    }
  ]
}
```

### The next departures

```bash
grpcurl -plaintext -d '{
  "stops": [{"feedId": "luxembourg", "stopId": "000220402046"}],
  "from": "2027-01-12T09:00:00+01:00",
  "windowS": 1800
}' 127.0.0.1:8080 transitmesh.v1.MobilityService/ListDepartures |
  jq -c '.stops[].departures[] | [.departure[11:16], .headsign]'
```

```json
["09:01","Pétange, Gare"]
["09:02","Luxembourg, Gare Centrale"]
["09:05","Audun-le-Tiche, Gare"]
["09:15","Troisvierges, Gare"]
["09:17","Rodange, Gare"]
```

### How a chosen journey stands now

An app that follows a journey sends its rides, as the plan named them, and gets their present state and the time to spare at each change. Nothing is searched, and the core keeps nothing about the traveller:

```bash
grpcurl -plaintext -d '{
  "readyAt": "2027-01-12T09:07:00+01:00",
  "rides": [
    {"feedId": "luxembourg", "tripId": "24913983", "serviceDate": "2027-01-12",
     "fromIndex": 8, "toIndex": 13, "walkAfterS": 96},
    {"feedId": "luxembourg", "tripId": "24988571", "serviceDate": "2027-01-12",
     "fromIndex": 1, "toIndex": 6}
  ]
}' 127.0.0.1:8080 transitmesh.v1.PlannerService/RefreshItinerary |
  jq -c '.rides[] | [.state, .departure[11:16], .arrival[11:16], .change.spareS, .change.verdict]'
```

```json
["STATE_SCHEDULED","09:09","09:30",170,"VERDICT_SAFE"]
["STATE_SCHEDULED","09:37","09:59",324,"VERDICT_SAFE"]
```

`STATE_SCHEDULED` says that only the timetable is known. With a real-time source it is `STATE_LIVE`.
