# Feeds

The repository names two sets of open timetables. A catalog is a JSON file, and everything else follows from it: what is downloaded, the Compose file, the names and the credits.

| Catalog | Area | Networks | Compose file | Data |
| --- | --- | ---: | --- | --- |
| [`feeds/catalog.json`](../feeds/catalog.json) | North-east Italy: Veneto, Friuli-Venezia Giulia, Trentino-Alto Adige, Emilia-Romagna | 10 | `docker-compose.yml` | `data/` |
| [`feeds/italy.json`](../feeds/italy.json) | The whole of Italy | 44 | `docker-compose.italy.yml` | `data/italy/` |

[`feeds/sharing.json`](../feeds/sharing.json) lists five public systems of shared vehicles, which the core reads live in both stacks. The operators, the licences and the credits of all of them are in [Data and licences](data-licences.md).

Only data with an open licence and without credentials is in a catalog. The licence is stated by the publisher or by the portal that publishes the data; for `mom-treviso` it is the one recorded in Transitland Atlas. The `skipped` list of each catalog has the feeds that were looked at and left out, with the reason: no licence, only for non-commercial use, behind a login, expired, or the same service in another feed.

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
2. Optional: `"clip": {"source_file": "data/gtfs/x_full.zip", "to": "extract"}` cuts a national timetable to the area, `"format": "netex"` says that the feed is NeTEx, which is used as published, `"optional": true` lets the stack start without the feed, `bicycles` says which lines [take bicycles](#bicycles-on-board), and `realtime` lists open real-time sources in the form that [`--realtime`](configuration.md#real-time) takes.
3. Write the Compose file again and check everything:

   ```bash
   python3 scripts/feeds.py compose                              # docker-compose.yml
   python3 scripts/feeds.py --catalog feeds/italy.json compose   # docker-compose.italy.yml
   python3 -m unittest discover -s scripts/tests
   ```

   A catalog of your own needs a `compose` block that names its file, as in `feeds/italy.json`. Without one the command writes `docker-compose.yml`.

4. Add the feed to [Data and licences](data-licences.md). The tests fail when its credit is missing there, and when the number of feeds is not the one in `scripts/tests/test_feeds.py`.

Do not edit the Compose files by hand.

## What a cut does

`scripts/clip-gtfs.py` keeps the stops inside the area and their stations. A trip that leaves the area and comes back keeps its stops inside, and the gap becomes one hop. Trips with fewer than two stops left are dropped, and so are the lines, services and shapes that nothing uses any more. The rest of the files is copied.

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

When `scripts/feeds.py` prepares the feed, it writes them into `bikes_allowed` of `trips.txt`, also where the publisher says something else. `routes` are short names or ids of lines. Everything else in the feed stays as it is, and the file as published is kept too: `x_published.zip` next to `x.zip`, or the `source_file` of a cut.

There is a rule only where the page clearly says yes or no for a bicycle that is not folded. A ticket, a reservation or few places are still a yes. "Only on some vehicles" or "only at some hours" is no rule, because the timetable does not tell these trips apart: this is why the regional trains of Trenitalia and Trenord have none. A NeTEx feed takes no rules.

A rule is for a whole line, as `bikes_allowed` is for a whole trip. The timetable cannot say that a bicycle may not get on or off at one stop, so a journey can do it where the operator forbids it: at Caroman, on line 11 of the ferries of Venice. When the publisher gives a line another name its rule is lost; the nightly [renewal](deploy.md#keep-the-timetables-fresh) then prints `no route` with the name.

The credit of a feed with rules, as of one that is cut, ends with `, con modifiche` for the clients: [licences](data-licences.md#what-is-changed).

## Things to know

- **Timetables end.** Some publishers post a new file every few weeks, such as the ferries of Venice and the buses of Tuscany. A date outside a timetable is reported as such. A command for every night [keeps them fresh](deploy.md#keep-the-timetables-fresh).
- **Some addresses change.** Those of TPER name a version, which the script reads from the page of the publisher. Those of the Swiss feed and of the operators around Milan name a file or a year, and need a new `url` in the catalog when the publisher posts the next one.
- **Gaps on the map are gaps in the open data.** Large parts of Abruzzo, Molise, Umbria and Basilicata publish nothing open, and there only trains and coaches are found. Padova and Vicenza have no open feed of their town buses.
- **Walks to a stop** are up to 1 km unless a request says more, so a place farther than that from every stop has no journey.
