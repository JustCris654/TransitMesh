# JSON API

Four calls over plain HTTP, on the port of the gRPC API, and three more for the networks of the server. The [contract](contracts.md#3-core-api-core) has every field and rule.

## Plan a journey

`POST /plan`

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "max_transfers": 2
}' | jq -c '.itineraries[] | [.departure, .arrival, .transfers, .walk_distance_m, [.legs[].mode]]'
```

```json
["2027-01-12T08:02:34+01:00","2027-01-12T09:27:40+01:00",1,425,["walk","bus","walk","rail","walk"]]
["2027-01-12T08:30:36+01:00","2027-01-12T10:10:40+01:00",2,357,["walk","bus","walk","bus","walk","rail","walk"]]
["2027-01-12T09:30:34+01:00","2027-01-12T11:10:40+01:00",2,364,["walk","bus","walk","bus","walk","rail","walk"]]
```

The body has the fields of [`PlanRequest`](https://justcris654.github.io/TransitMesh/api/plan.html#PlanRequest), with the same names and limits. `to` is required, and `from` too, unless the plan starts [on board](contracts.md#33-post-plan) of a vehicle. The answer has the fields of [`PlanResponse`](https://justcris654.github.io/TransitMesh/api/plan.html#PlanResponse), with these differences:

- Values of an enum are short and in lower case: `rail`, `whole_way`, `bicycle_parking`.
- `geometry` is a GeoJSON `LineString`.
- `timing` and `warnings` call a network `graph_id`.
- The `route` of a leg has no `feed_id`, `mode` and `route_type`. The first two are in the leg.
- What is not known is `null`. What does not apply is left out: a leg without other departures has no `alternatives`, a place that is no parking place has no `parking`, and a missing `bicycles` or `tight_change` means `false`. The [contract](contracts.md#33-post-plan) names all these fields.

[Ask for journeys](examples.md) has more requests with their answers.

## Stops in an area

`GET /stops?bbox=min_lon,min_lat,max_lon,max_lat`

```bash
curl -s 'http://127.0.0.1:8080/stops?bbox=5.7680,49.5135,5.7690,49.5140' | jq -c '.stops[]'
```

```json
{"stop_id":"99215A","name":"Longwy-Bas espace bus","lat":49.51363,"lon":5.76876,"feed_id":"longwy"}
{"stop_id":"99215R","name":"Longwy-Bas espace bus","lat":49.513771,"lon":5.768419,"feed_id":"longwy"}
{"stop_id":"LU::Quay:400003501_MMCdT::","name":"Longwy, Bas/Espace Bus","lat":49.513663,"lon":5.768826,"feed_id":"luxembourg"}
{"stop_id":"LU::Quay:400003502_MMCdT::","name":"Longwy, Bas/Espace Bus","lat":49.513837,"lon":5.768262,"feed_id":"luxembourg"}
{"stop_id":"LU::Quay:400007602_MMCdT::","name":"Longwy, Gare routière","lat":49.513644,"lon":5.768786,"feed_id":"luxembourg"}
```

`graph_id=longwy` in the query gives only the stops of that network. The area is required.

## What the server has

`GET /info`

```bash
curl -s http://127.0.0.1:8080/info |
  jq '{bbox, timezone, attributions, own_vehicles, longwy: (.feeds[] | select(.feed_id == "longwy"))}'
```

```json
{
  "bbox": [
    5.5749071,
    49.3820489,
    6.5340087,
    50.1852719
  ],
  "timezone": "Europe/Berlin",
  "attributions": [
    "© OpenStreetMap contributors (ODbL)",
    "Administration des transports publics, Luxembourg",
    "TGL, réseau de transport du Grand Longwy"
  ],
  "own_vehicles": [
    {
      "mode": "bicycle",
      "uses": [
        "whole_way",
        "park"
      ]
    },
    {
      "mode": "scooter",
      "uses": [
        "whole_way",
        "park"
      ]
    }
  ],
  "longwy": {
    "feed_id": "longwy",
    "name": "TGL Longwy",
    "valid_from": "2026-06-29",
    "valid_to": "2027-07-03",
    "licence": {
      "name": "Licence Ouverte 2.0",
      "url": "https://www.etalab.gouv.fr/licence-ouverte-open-licence/",
      "attribution": "TGL, réseau de transport du Grand Longwy"
    },
    "bbox": [
      5.647135,
      49.40398,
      5.9379,
      49.551195
    ],
    "stop_count": 410,
    "modes": [
      "bus"
    ],
    "connected_feeds": [
      "luxembourg"
    ]
  }
}
```

- `bbox` is the area of the street map: a journey can only start and end there. Each network in `feeds` has a `bbox` of its own, around its stops.
- `attributions` are the credits to show.
- `own_vehicles` is what a plan can do with a vehicle of the traveller. A car is there too when the core has a [file with parking places](more-data.md#the-travellers-own-bicycle-or-car).
- `unavailable_graphs` has the networks of the configuration that have not answered since the start.

## Is it ready

`GET /health`

```bash
curl -s http://127.0.0.1:8080/health
```

```json
{"status":"ok","service":"core","version":"0.1.0"}
```

The answer is `200` from the first moment, and `status` is `loading` until the core can plan.

## Registered networks

Graphs use three calls to join and leave. They exist only when the core has a `TM_REGISTER_TOKEN`, and want it in a header. A person needs them to look, or to remove a network whose graph will not come back:

```bash
curl -s -H 'Authorization: Bearer a-long-secret' http://127.0.0.1:8080/admin/graphs |
  jq -c '.graphs[] | [.feed_id, .state, .url]'
```

```json
["luxembourg","active","http://127.0.0.1:8081"]
["longwy","active","http://127.0.0.1:8082"]
```

- `POST /admin/graphs` adds a network. `tm-graph --register-url` sends it by itself.
- `GET /admin/graphs` lists the networks with their state: `pending`, `active`, `failed` with the reason, or `unavailable`.
- `DELETE /admin/graphs/{feed_id}` removes one.

[Networks at run time](internals/hot-reload.md) says what happens inside.

## When it fails

Every answer other than `2xx` has a code for programs and a message for people:

```json
{"error": {"code": "outside_coverage", "message": "origin is more than 500 m from the street network"}}
```

The [contract](contracts.md#11-errors) lists the codes with their HTTP status.
