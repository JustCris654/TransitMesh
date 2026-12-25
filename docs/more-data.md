# Live data and vehicles

A map and timetables are enough to plan. The core and the graphs can read more, and each source on this page is optional. The examples go on from [the guide](index.md), with Luxembourg and Longwy.

## Delays and alerts

A graph reads the real-time data of its own network. Each source is one more option, `--realtime KIND=URL`. Longwy publishes two without a key. Stop its graph and start it again with them:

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

Every 30 seconds the graph asks them, and lays what they say over its timetable. Plans then use the predicted times, and leave out trips that are cancelled. A plan for next week does not change, and at night a source has nothing to say.

`KIND` is `gtfs-rt` for any GTFS Realtime message, or `siri-et`, `siri-vm` and `siri-sx` for [SIRI Lite](internals/siri.md). A source has to use the ids of the timetable that the graph has loaded. One that asks for a key cannot be read.

## Shared bicycles, scooters and cars

The core reads systems of shared vehicles in the [GBFS](https://gbfs.org) format, with or without stations. Name them in a file, here `data/border/sharing.json`:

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

`url` is the file where the system lists all its others. The core must reach it without a key and without being sent to another address.

Give the file to the core with `TM_SHARING_FILE=data/border/sharing.json` and restart it. A plan uses the vehicles when the request asks for them:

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

The core knows where vehicles stand now, not where they will be. For another day the answer supposes that they stay there. `sharing_modes` takes `bicycle`, `scooter`, `moped` and `car`.

## The traveller's own bicycle or car

A traveller can also use a vehicle of their own. The core needs to know where one may leave it, and the map has that. Take the parking places out of it:

```bash
osmium tags-filter data/border/streets.osm.pbf nwr/amenity=bicycle_parking,parking -o data/border/parking-raw.osm.pbf
osmium add-locations-to-ways data/border/parking-raw.osm.pbf -f pbf,add_metadata=false -o data/border/parking.osm.pbf
```

Restart the core with `TM_PARKING_PATH=data/border/parking.osm.pbf`. Without this file no car can be used, and a bicycle or a kick scooter can only be left at stations, where the answer says that no place for it is known.

`own_vehicle` in a request says which vehicle, `bicycle`, `scooter` or `car`, and what it may be used for:

- `whole_way`: from door to door. For a bicycle or a kick scooter.
- `park`: to a stop, leave it there, and go on by public transport. For every vehicle.
- `on_board`: take it along on the trains and buses that allow it. For a bicycle.

By bicycle to the train, half an hour earlier in Luxembourg than with the bus. The journeys without the vehicle stay in the list:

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

The end of the first leg says where to leave the bicycle:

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

In the evening the bicycle is still there. Send its position and `parking_id` with the request, and the way home ends with it:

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

The last two are the first journeys of the next morning without the bicycle: no bus goes up to Lexy in the evening.

By car to a station with a car park:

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

### A bicycle on board

`on_board` uses only trips of which the timetable says that they take a bicycle: `bikes_allowed` in GTFS, the facilities of a journey in NeTEx. Most timetables say nothing, these two as well, and then no trip takes one. `own_vehicles` in `GET /info` lists what a core can do with the data that it has.

If the operator says on its pages which lines take bicycles, you can write that into your copy of a GTFS file: `bikes_allowed` is a column of `trips.txt`. A changed file needs [a word in its credit](data-licences.md).

### What to know

- The times are without traffic and without hills. In the morning around a large town a car looks faster than it is.
- `max_ride_s` is the longest way on the vehicle to a stop: 20 minutes for a bicycle, 15 for a kick scooter and 30 for a car. With `parked_at` it is 60 minutes for all of them, because there is only one way home. The request can say otherwise, from 5 to 60 minutes. The whole way may take 90 minutes by bicycle and 45 by kick scooter.
- Parking places are as good as the map is. Nobody knows how many are free, and a car park beside a station can have rules that the map does not have.
- A yes to a bicycle on board can have conditions, such as a ticket or a reservation, that the timetable does not tell.
- A bicycle is pushed where the map says that riding is forbidden. If a place does not even allow that, and the map does not know, [draw the area](configuration.md#areas-without-bicycles).

## Addresses

The core knows stops and coordinates, not addresses. An app that lets people type one needs a geocoder. The web app works with [Pelias](https://pelias.io): see [its README](../web/README.md#addresses-and-places).
