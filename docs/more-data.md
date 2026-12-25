# Real-time data and vehicles

You can plan journeys with just a street map and timetables. This page shows how to add optional data sources to the Luxembourg and Longwy networks in the [setup guide](index.md).

## Delays and alerts

Configure each graph to read real-time updates for its own feed. Add one `--realtime KIND=URL` option per source. Longwy publishes trip updates and vehicle positions without requiring an API key. Stop the Longwy graph and restart it with both sources.

```bash
TM_REGISTER_TOKEN=a-long-secret \
  target/release/tm-graph --addr 127.0.0.1:8082 \
  --feed data/border/longwy.zip --feed-id longwy --name "TGL Longwy" \
  --licence-name "Licence Ouverte 2.0" --licence-url https://www.etalab.gouv.fr/licence-ouverte-open-licence/ \
  --attribution "TGL, réseau de transport du Grand Longwy" \
  --register-url http://127.0.0.1:8080 \
  --realtime gtfs-rt=https://proxy.transport.data.gouv.fr/resource/tgl-longwy-gtfs-rt-trip-update \
  --realtime gtfs-rt=https://proxy.transport.data.gouv.fr/resource/tgl-longwy-gtfs-rt-vehicle-position
```

By default, the graph polls each source every 30 seconds and overlays updates on the timetable. The planner uses predicted times and excludes canceled trips. Even without a trip update, the graph can use a recent vehicle position to correct a departure time at a boarding stop. Updates apply to specific service dates, so a delay today won't affect the same trip next week. Overnight, a source may return no updates.

Set `KIND` to `gtfs-rt` for GTFS Realtime messages. For [SIRI Lite](internals/siri.md), use `siri-et`, `siri-vm` or `siri-sx`. Choose sources whose identifiers match the loaded timetable. Use public endpoints that require no custom authentication headers.

## Shared bicycles, scooters and cars

The core reads [GBFS](https://gbfs.org) data for station-based and free-floating vehicle sharing systems. List the systems in a JSON file. For this example, save the following as `data/border/sharing.json`.

```json
{
  "systems": [
    {
      "id": "vertuose",
      "name": "Vertuose",
      "url": "https://api.gbfs.v3.0.ecovelo.mobi/vertuose/gbfs.json",
      "licence_name": "Licence Ouverte 2.0",
      "licence_url": "https://www.etalab.gouv.fr/licence-ouverte-open-licence/",
      "attribution": "Vertuose, Grand Longwy"
    }
  ]
}
```

Set `url` to the GBFS discovery document, which lists the system's feeds. The core must be able to fetch the document directly, without authentication or redirects.

Restart the core with `TM_SHARING_FILE=data/border/sharing.json`. Specify the vehicle types to consider in each request. This example includes shared bicycles.

```bash
plan '{
  "from": {"lat": 49.5005, "lon": 5.7318},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T09:00:00+01:00",
  "sharing_modes": ["bicycle"]
}'
```

```text
09:06 to 10:40: walk 4 m, bicycle 2279 m, walk 35 m, bus A (longwy) to Cabinet médical Kinépolis, walk 1 m, bus 731 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:30 to 11:10: walk 296 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
10:15 to 12:10: walk 299 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
11:22 to 13:10: walk 296 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

For shared rides starting within 30 minutes of the current time, the core uses the latest reports of vehicle and dock availability. For later rides, the core considers only station pickups. It uses the modes each station offers, regardless of current stock. It cannot predict availability. `sharing_modes` accepts `bicycle`, `scooter`, `moped` and `car`.

## The traveller's own bicycle or car

To include parking in a journey, extract bicycle parking facilities and car parks from the same OpenStreetMap data you used for the street network.

```bash
osmium tags-filter data/border/streets.osm.pbf nwr/amenity=bicycle_parking,parking -o data/border/parking-raw.osm.pbf
osmium add-locations-to-ways data/border/parking-raw.osm.pbf -f pbf,add_metadata=false -o data/border/parking.osm.pbf
```

Restart the core with `TM_PARKING_PATH=data/border/parking.osm.pbf`. Without a parking extract, the planner cannot suggest a car park. For bicycles and kick scooters, it can still suggest parking at rail, metro and ferry stops, with an explicit indication that no facility is known.

In `own_vehicle`, specify the mode (`bicycle`, `scooter` or `car`) and the permitted uses.

- `whole_way` covers the entire journey by bicycle or kick scooter.
- `park` combines a bicycle, kick scooter or car with public transport. The traveller parks near a stop and walks to board.
- `on_board` lets the traveller take a bicycle on transit services that explicitly permit it.

### Cycle to the station

In this example, cycling to the train gets you to Luxembourg half an hour earlier than taking the bus to the station. The response still includes the itineraries available without a bicycle.

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "own_vehicle": {"mode": "bicycle", "uses": ["park"]}
}'
```

```text
08:00 to 08:57: bicycle 4061 m, walk 67 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:30 to 09:27: bicycle 4061 m, walk 67 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:02 to 09:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:30 to 10:10: walk 264 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:14 to 10:40: bicycle 4061 m, walk 99 m, bus B (longwy) to Longwy-Bas espace bus, walk 469 m, bus 731 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:30 to 11:10: walk 267 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

Inspect the destination of the first leg to find the bicycle parking facility.

```bash
curl -s http://127.0.0.1:8080/plan -H 'content-type: application/json' -d '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "own_vehicle": {"mode": "bicycle", "uses": ["park"]}
}' | jq '.itineraries[0].legs[0].to'
```

```json
{
  "name": "",
  "lat": 49.5128605,
  "lon": 5.7698065,
  "stop_id": null,
  "feed_id": null,
  "parking": {
    "parking_id": "way/1109011313",
    "kind": "bicycle_parking",
    "covered": true,
    "supervised": null,
    "fee": null,
    "capacity": 20,
    "opening_hours": null
  }
}
```

### Collect a parked vehicle

For the return journey, send the coordinates and `parking_id` of the facility where you parked. The planner can then route you back to the bicycle for the ride home.

```bash
plan '{
  "from": {"lat": 49.5996, "lon": 6.1340},
  "to": {"lat": 49.4990, "lon": 5.7340},
  "departure": "2027-01-12T17:30:00+01:00",
  "own_vehicle": {
    "mode": "bicycle",
    "uses": ["park"],
    "parked_at": {"lat": 49.5128605, "lon": 5.7698065},
    "parking_id": "way/1109011313"
  }
}'
```

```text
17:33 to 18:28: walk 52 m, rail RE (luxembourg) to Longwy, Gare, walk 67 m, bicycle 4071 m
18:03 to 18:58: walk 52 m, rail RE (luxembourg) to Longwy, Gare, walk 67 m, bicycle 4071 m
18:33 to 19:28: walk 52 m, rail RE (luxembourg) to Longwy, Gare, walk 67 m, bicycle 4071 m
06:33 to 08:09: walk 52 m, rail RE (luxembourg) to Longwy, Gare, walk 208 m, bus LMZ7 (longwy) to Parking Lycée Mézières, walk 147 m, bus E (longwy) to Abbé D'ollières, walk 267 m
07:33 to 08:37: walk 52 m, rail RE (luxembourg) to Longwy, Gare, walk 120 m, bus E (longwy) to Abbé D'ollières, walk 264 m
```

The last two itineraries are the first departures the following morning without the bicycle. No evening bus in these feeds serves Lexy on the return journey.

### Drive to the station

Use the car option to find a station with a suitable car park.

```bash
plan '{
  "from": {"lat": 49.4990, "lon": 5.7340},
  "to": {"lat": 49.5996, "lon": 6.1340},
  "departure": "2027-01-12T08:00:00+01:00",
  "own_vehicle": {"mode": "car", "uses": ["park"]}
}'
```

```text
08:07 to 08:57: car 21240 m, walk 145 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:17 to 09:10: car 16293 m, walk 282 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:37 to 09:27: car 21240 m, walk 145 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:02 to 09:27: walk 267 m, bus E (longwy) to PEM Gare, walk 106 m, rail RE (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
08:30 to 10:10: walk 264 m, bus E (longwy) to Longwy-Haut Place Darche (Mercy), walk 11 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
09:30 to 11:10: walk 267 m, bus E (longwy) to Home City, walk 15 m, bus 732 (luxembourg) to Rodange, Gare routière, walk 30 m, rail RB (luxembourg) to Luxembourg, Gare Centrale, walk 52 m
```

### Take a bicycle on board

Include `on_board` in the list of bicycle uses to find itineraries where every transit leg explicitly permits bicycles. The graph reads `bikes_allowed` in GTFS and, in NeTEx, the bicycle facilities of a service journey or, if it states none, of its line. Neither example feed specifies permission, so the planner offers no bicycle carriage on these networks. Check `own_vehicles` in `GET /info` for the modes and uses available with the loaded data.

If the operator publishes a route's bicycle policy, you can apply it to your copy of a GTFS feed by setting the `bikes_allowed` column in `trips.txt`. [Disclose the modification in the attribution](data-licences.md).

### Routing limits and assumptions

- Driving times exclude traffic delays and may be optimistic during the morning peak. Cycling times ignore gradients.
- `max_ride_s` limits travel time on the vehicle to, from or between stops, excluding pickup and parking time. The defaults are 20 minutes for a bicycle, 15 for a kick scooter and 30 for a car. With `parked_at`, the default is 60 minutes for all three. You can set a limit from 5 to 60 minutes, expressed in seconds. Cycling between transit legs is also capped at 15 minutes. Direct journeys can take up to 90 minutes by bicycle and 45 by kick scooter.
- The core checks mapped access and maximum stay restrictions when selecting parking. OpenStreetMap may omit local restrictions, and the planner has no live occupancy data.
- Operators may require a bicycle ticket or reservation even if the timetable omits these conditions.
- Where cycling is prohibited, the planner assumes you can push the bicycle if pedestrian access and local rules allow it. If pushing is also prohibited and the restriction is missing from the map, [define an exclusion area](configuration.md#areas-without-bicycles).

## Addresses

The core accepts stops and coordinates. To search by street address, connect your app to a geocoder. The web app supports [Pelias](https://pelias.io). See [Addresses and places](../web/README.md#addresses-and-places) for setup instructions.
