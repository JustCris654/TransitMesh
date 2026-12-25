# Feeds of the example stacks

These catalogs belong to the two Compose files at the root of the repository, which run TransitMesh over open data of Italy: an example with many networks, and what the project is tested with. TransitMesh does not need them. [The guide](../docs/index.md) shows how to run it over timetables of your own.

| File | What is in it |
| --- | --- |
| `catalog.json` | 10 networks of north-east Italy, for `docker-compose.yml`. Data in `data/` |
| `italy.json` | 44 networks of the whole country, for `docker-compose.italy.yml`. Data in `data/italy/` |
| `sharing.json` | 5 systems of shared vehicles, which the core reads live in both stacks |
| `venice-no-bicycles.geojson` | The old town of Venice and the islands around it, where [nobody may take a bicycle](../docs/configuration.md#areas-without-bicycles). Both catalogs name it as `no_bicycles_file` in their `compose` block |

Everything else follows from a catalog: what is downloaded, the Compose file, the names, the licences and the credits. `licence_name`, `licence_url` and `attribution` of each feed go to its graph, and from there to every client.

Only data with an open licence and without credentials is in a catalog. The licence is stated by the publisher or by the portal that publishes the data; for `mom-treviso` it is the one recorded in Transitland Atlas. The `skipped` list of each catalog has the feeds that were looked at and left out, with the reason. The same rules hold for the real-time sources, and for the systems of `sharing.json`.

## Get the data

```bash
scripts/fetch-data.sh
```

It downloads every timetable, cuts those that go beyond the area, marks in some of them the lines that [take bicycles](#bicycles-on-board), downloads the streets, loads each feed once in `tm-graph` if there is a release build, and writes what it did to `data/fetch-report.txt`. Files that are there already are kept.

| Setting | What it does |
| --- | --- |
| `CATALOG=feeds/italy.json` | The other catalog, or one of your own. It needs the feed `actv-aut`, whose stops give the area of a small street map. |
| `FORCE=1` | Download and prepare everything again, the streets too. |
| `FEEDS=sta,actv-nav` | Only these timetables. |
| `OSM_URL=...` | The streets from another place. The [mirror of openstreetmap.fr](https://download.openstreetmap.fr/extracts/europe/) has the same areas as Geofabrik. |
| `SMOKE=0` | Do not load the feeds at the end. |
| `REGION_WALK=cells` | Keep only the streets around the stops. The core then needs less memory, but towns between two groups of stops are missing, and a journey cannot start there. |

## Add or remove a feed

1. Edit the catalog. Each feed has an `id`, a `feed_name`, an `operator`, a `service` name and a `port` for Compose, the `url` and the `file` it is saved as, and the texts of its licence: `licence_name`, `licence_url`, `attribution`. Copy a neighbour. `"usage": "open"` is required, and `request_headers` are refused.
2. Optional: `"clip": {"source_file": "data/gtfs/x_full.zip", "to": "extract"}` cuts a national timetable to the area, `"format": "netex"` says that the feed is NeTEx, which is used as published, `"optional": true` lets the stack start without the feed, `bicycles` says which lines [take bicycles](#bicycles-on-board), and `realtime` lists open real-time sources in the form that [`--realtime`](../docs/configuration.md#real-time) takes.
3. Write the Compose file again and check everything:

   ```bash
   python3 scripts/feeds.py compose                              # docker-compose.yml
   python3 scripts/feeds.py --catalog feeds/italy.json compose   # docker-compose.italy.yml
   python3 -m unittest discover -s scripts/tests
   ```

   A catalog of your own needs a `compose` block that names its file, as in `feeds/italy.json`. Without one the command writes `docker-compose.yml`.

4. Change the number of feeds in `EXPECTED_COUNTS` of `scripts/tests/test_feeds.py`.

Do not edit the Compose files by hand.

## What a cut does

`scripts/clip-gtfs.py` keeps the stops inside the area and their stations. A trip that leaves the area and comes back keeps its stops inside, and the gap becomes one hop. A missing time is interpolated on the whole trip before the stops outside are dropped. Trips with fewer than two stops left are dropped, and so are the lines, services and shapes that nothing uses any more. The rest of the files is copied.

For trains the script also puts the points of a line in order. In the national NeTEx file of Trenitalia many points between two stations are in the wrong order, so that a line runs back and forth. After the cut 22 of the 74,710 ways between two stations are still wrong. Most ways have no point between the stations at all and are straight on the map.

## Bicycles on board

A journey with a bicycle on board uses only the trips of which the timetable says that they take one, in `bikes_allowed` of GTFS, and most timetables say nothing. A feed in a catalog can therefore have rules, each with the page of the operator that it comes from:

```json
"bicycles": [
  {
    "routes": ["IC"],
    "allowed": true,
    "source_url": "https://www.trenitalia.com/it/intercity/comfort-a-bordo/trasporto-bici.html"
  }
]
```

When `scripts/feeds.py` prepares the feed, it writes them into `bikes_allowed` of `trips.txt`, also where the publisher says something else. `routes` are short names or ids of lines. If two rules disagree about one line, preparation fails and the file in use stays in place. Everything else in the feed stays as it is, and the file as published is kept too: `x_published.zip` next to `x.zip`, or the `source_file` of a cut.

There is a rule only where the page clearly says yes or no for a bicycle that is not folded. A ticket, a reservation or few places are still a yes. "Only on some vehicles" or "only at some hours" is no rule, because the timetable does not tell these trips apart: this is why the regional trains of Trenitalia and Trenord have none. A NeTEx feed takes no rules.

A rule is for a whole line, as `bikes_allowed` is for a whole trip. The timetable cannot say that a bicycle may not get on or off at one stop, so a journey can do it where the operator forbids it: at Caroman, on line 11 of the ferries of Venice. When the publisher gives a line another name its rule is lost; the nightly [renewal](../docs/deploy.md#keep-the-timetables-fresh) then prints `no route` with the name.

The credit of a feed with rules, as of one that is cut, ends with `, con modifiche` for the clients: licences such as CC BY ask to say that the data was changed. `scripts/feeds.py` adds it; the catalogs keep the text of the publisher.

## Renew every night

`python3 scripts/feeds.py renew` works as [Deploy](../docs/deploy.md#keep-the-timetables-fresh) describes it. For these stacks, from cron:

```
15 3 * * * cd /srv/transitmesh && python3 scripts/feeds.py renew --restart 'docker compose restart {service}'
```

For the whole of Italy put `--catalog feeds/italy.json` before `renew` and `-f docker-compose.italy.yml` after `docker compose`. When the catalog says something else about how to prepare a feed, `renew` prepares the edition in use again. It does the timetables only: after an update of the repository run `scripts/fetch-data.sh` once, which also makes `osm/parking.osm.pbf` and `osm/boundaries.osm.pbf` out of the streets. Without the first no car is offered, and no parking place for bicycles is known.

`scripts/dev.sh` runs the north-east stack without Docker, with a release build and the web app in development mode. It needs bash 4 or later, which macOS does not have by itself (`brew install bash`). `FEEDS=actv-aut,trenitalia-veneto scripts/dev.sh` starts only some of the networks.

## Things to know

- **Timetables end.** Some publishers post a new file every few weeks, such as the ferries of Venice and the buses of Tuscany. A date outside a timetable is reported as such. A command for every night [keeps them fresh](../docs/deploy.md#keep-the-timetables-fresh).
- **Some addresses change.** Those of TPER name a version, which the script reads from the page of the publisher. Those of the Swiss feed and of the operators around Milan name a file or a year, and need a new `url` in the catalog when the publisher posts the next one.
- **Gaps on the map are gaps in the open data.** Large parts of Abruzzo, Molise, Umbria and Basilicata publish nothing open, and there only trains and coaches are found. Padova and Vicenza have no open feed of their town buses.
- **Walks to a stop** are up to 1 km unless a request says more, so a place farther than that from every stop has no journey.
