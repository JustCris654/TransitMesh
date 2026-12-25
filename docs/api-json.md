# JSON API

The core, TransitMesh's journey planning service, exposes four public HTTP endpoints on the same port as the gRPC API. Three additional endpoints manage the graphs that serve individual timetable feeds. The [API contract](contracts.md#3-core-api-core) specifies the fields and behaviour of each endpoint.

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

Use the field names and limits in [`PlanRequest`](https://justcris654.github.io/TransitMesh/api/plan.html#PlanRequest). Always supply `to`. Supply `from` unless the traveller starts [on board a vehicle](contracts.md#33-post-plan).

The response corresponds to [`PlanResponse`](https://justcris654.github.io/TransitMesh/api/plan.html#PlanResponse). Account for these differences when working with JSON.

- JSON uses short, lower-case enum values such as `rail`, `whole_way` and `bicycle_parking`.
- Each leg's `geometry` is a GeoJSON `LineString`.
- In `timing` and `warnings`, the feed identifier is called `graph_id`.
- A leg's `route` object omits `feed_id`, `mode` and `route_type`. Read the feed ID and mode from the leg itself.
- Some unknown values appear as `null`. The core omits `alternatives` when a leg has no alternative departures and `parking` when a location has no parking information. Treat an absent `bicycles` or `tight_change` flag as `false`. See the [field definitions](contracts.md#33-post-plan) for the rules that apply to each field.

See [Journey planning examples](examples.md) for more requests and responses.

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

Supply a bounding box in every request. The response includes stops on the boundary and stops with no link to the street network. Add `graph_id=longwy` to restrict the results to the Longwy feed.

## Coverage and available feeds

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

- The top-level `bbox` describes the extent of the street network. The core must also be able to link the journey coordinates to a street. Each entry in `feeds` has a separate `bbox` covering only stops linked to the street network. This value is null if the feed has no linked stops.
- Display the credits in `attributions`.
- `own_vehicles` lists supported modes and uses for the traveller's own vehicle. Car parking appears when the core has linked [eligible car parks](more-data.md#the-travellers-own-bicycle-or-car) to stops.
- `unavailable_graphs` lists optional static graphs that missed the startup deadline and have yet to join the active planner.

## Service readiness

`GET /health`

```bash
curl -s http://127.0.0.1:8080/health
```

```json
{"status":"ok","service":"core","version":"0.1.0"}
```

The core returns HTTP `200` as soon as it starts listening. The `status` field remains `loading` until the planner is ready.

## Registered networks

The core exposes the registration endpoints only when `TM_REGISTER_TOKEN` is non-empty. Use bearer authentication as shown below. Use these endpoints to inspect the registry or remove a graph that has stopped permanently.

```bash
curl -s -H 'Authorization: Bearer a-long-secret' http://127.0.0.1:8080/admin/graphs |
  jq -c '.graphs[] | [.feed_id, .state, .url]'
```

```json
["luxembourg","active","http://127.0.0.1:8081"]
["longwy","active","http://127.0.0.1:8082"]
```

- `POST /admin/graphs` registers a graph or renews its registration. A graph started with `tm-graph --register-url` sends these requests automatically.
- `GET /admin/graphs` lists the graphs and their states. A graph can be `pending`, `active`, `failed` (with a reason) or `unavailable`.
- `DELETE /admin/graphs/{feed_id}` removes a dynamically registered graph. To remove a static graph, edit the configuration and restart the core.

See [Graph registration and hot reload](internals/hot-reload.md) for details of the rebuild process.

## Error responses

API errors have an HTTP status outside the `2xx` range. The response body contains a machine-readable code and a human-readable message in English. A request with the wrong HTTP method is an exception and returns `405` with an empty body.

```json
{"error": {"code": "outside_coverage", "message": "origin is more than 500 m from the street network"}}
```

The [error reference](contracts.md#11-errors) maps each code to its HTTP status.
