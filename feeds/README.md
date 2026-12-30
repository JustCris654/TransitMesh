# Feed catalogues for the example deployments

The two Compose files in the repository root use open transport data from Italy. The project uses both deployments for testing. To run TransitMesh with your own timetables, follow the [setup guide](../docs/index.md). You won't need the Italian catalogues.

| File | Contents |
| --- | --- |
| `catalog.json` | 10 networks in north-east Italy for `docker-compose.yml`. Downloads go in `data/`. |
| `italy.json` | 44 networks across Italy for `docker-compose.italy.yml`. Downloads go in `data/italy/`. |
| `sharing.json` | 5 vehicle sharing systems that the core polls in both deployments. |
| `venice-no-bicycles.geojson` | [Bicycle exclusion areas](../docs/configuration.md#areas-without-bicycles) in Venice's historic centre and on nearby islands. Both catalogues reference this file as `no_bicycles_file` in the `compose` block. |

Each feed is a timetable dataset served by a separate graph. The feed catalogue defines the downloads, Compose services, network names, licences and credits. Each graph sends its feed's `licence_name`, `licence_url` and `attribution` to the core, the journey planning service that supplies these details to clients.

Include only openly licensed data available without credentials. Use the licence stated by the publisher or the distribution portal. For `mom-treviso`, the catalogue uses the licence recorded in Transitland Atlas. Each catalogue's `skipped` list explains why specific feeds were excluded. The same licence and access rules apply to real-time sources and to systems in `sharing.json`.

## Download and prepare the data

Run the download script from the repository root.

```bash
scripts/fetch-data.sh
```

The script downloads timetables and street data, clips feeds where configured, adjusts [GTFS route colours](#gtfs-route-colours) and applies [bicycle carriage rules](#bicycles-on-board). If a release build of `tm-graph` is available, the script tests each selected feed by loading it once. It writes a report to `data/fetch-report.txt` in the default deployment. The script reuses existing downloads where possible and regenerates prepared files when their inputs or settings change.

| Setting | Effect |
| --- | --- |
| `CATALOG=feeds/italy.json` | Select the national catalogue, or supply your own path. The script needs the `actv-aut` feed to calculate the bounds of a small test map. |
| `FORCE=1` | Download and prepare the data again, including the street map. |
| `FEEDS=sta,actv-nav` | Limit timetable downloads to these feed IDs. Make sure the ACTV bus feed is already on disk if you exclude it. |
| `OSM_URL=...` | Download a different street extract. The [openstreetmap.fr mirror](https://download.openstreetmap.fr/extracts/europe/) covers the same regions as Geofabrik. |
| `SMOKE=0` | Skip the final feed import tests. |
| `REGION_WALK=cells` | Keep streets near stops to reduce memory use. This requires Osmium and GTFS feeds. Towns between clusters of stops may lose street coverage. |

The script keeps the original GTFS download as `x_published.zip` beside `x.zip`, or as the `source_file` for a clipped feed. Keep the publisher's original attribution in the catalogue. The script appends `, con modifiche` for clipped feeds and feeds with bicycle rules. When the script changes any route colours or verifies a source update date, it records those facts in `transitmesh_credits.txt` inside the prepared archive. The graph adds the corresponding notices to the attribution at load time. The notices follow the timetable through renewals and rollbacks.

For a data.gouv.fr resource, set `data_gouv_resource` to its resource metadata URL. The importer checks the original ZIP against the portal's checksum before using the resource's `last_modified` date. If the metadata is unavailable or refers to another edition, preparation fails and the current timetable stays in place. Retry when the portal has indexed the download.

## Add or remove a feed

1. Edit the catalogue. For a new feed, copy a similar entry. Set the `id`, `feed_name` and `operator`, the Compose `service` and `port`, the download `url` and destination `file`, and the licence fields `licence_name`, `licence_url` and `attribution`. Every feed requires `"usage": "open"`. The script rejects `request_headers`.
2. Choose any optional settings that apply.
   - `"clip": {"source_file": "data/gtfs/x_full.zip", "to": "extract"}` limits a GTFS feed to the map extract.
   - `"format": "netex"` selects NeTEx. The graph reads these feeds as published, without clipping or bicycle rules.
   - `"optional": true` lets the stack start without this feed. Keep at least one required feed.
   - `bicycles` lists [route-specific bicycle rules](#bicycles-on-board).
   - `realtime` lists public sources in [`--realtime` format](../docs/configuration.md#real-time).
3. Update `EXPECTED_COUNTS` in `scripts/tests/test_feeds.py` to reflect the new feed count.
4. Regenerate the Compose files and run the tests.

   ```bash
   python3 scripts/feeds.py compose                              # docker-compose.yml
   python3 scripts/feeds.py --catalog feeds/italy.json compose   # docker-compose.italy.yml
   python3 -m unittest discover -s scripts/tests
   ```

For a custom catalogue, set the output file in a `compose` block as in `feeds/italy.json`. Otherwise the generator writes `docker-compose.yml`. Never edit generated Compose files by hand.

## GTFS clipping

`scripts/clip-gtfs.py` retains trips with at least two calls inside the selected area. It keeps the boarding stops those trips serve and their parent stations. If a trip leaves and re-enters the area, the last stop before the gap connects directly to the first stop after it. Before discarding stops outside the area, the script interpolates missing times between timed stops using the full trip.

The script removes unused routes, services and shapes. It trims shape points to a padded bounding box and strips numeric operator prefixes from matching route short names. It copies the remaining files unchanged.

The script also corrects the order of misplaced shape points. In Trenitalia's national NeTEx source, some station points appear too early in the sequence. The converted GTFS shapes can therefore double back between stations. In the check published on 24 December 2026 with commit `33a8e616`, 22 of 74,710 interstation segments were still excessively long after clipping. The exact feed edition and hardware were not recorded. Most segments have no intermediate shape points and appear as straight lines on the map.

## GTFS route colours

During import and renewal, `scripts/feeds.py` replaces black, grey and muted route colours in `routes.txt`. It selects a vivid background and sets `route_text_color` to white. The feed ID and original colour seed the selection. Routes with the same colour share a replacement regardless of letter case or row order. The script avoids colours already used in the feed.

Routes with a blank `route_color` share one fallback colour per feed. The same rule applies if the column is missing. The script assigns this colour last to preserve the replacements for explicit shades.

The script changes a colour if its largest RGB channel is at most 40 or the difference between its largest and smallest channels is at most 32, on a scale of 0 to 255. It leaves malformed non-empty values alone. When all three channels are at least 200, the web app already uses the transport mode's colour, so the script preserves the published value.

## Bicycles on board

The planner allows bicycles on board only when the timetable explicitly permits them. Most GTFS feeds do not specify permission in `bikes_allowed`. To supplement a feed, add rules backed by the operator's published policy. Each rule must link to the policy over HTTPS.

```json
"bicycles": [
  {
    "routes": ["IC"],
    "allowed": true,
    "source_url": "https://www.trenitalia.com/it/intercity/comfort-a-bordo/trasporto-bici.html"
  }
]
```

When preparing the feed, `scripts/feeds.py` writes the rules to `bikes_allowed` in `trips.txt`, overriding any conflicting publisher values. The `routes` list accepts route short names and IDs. If two rules assign different permissions to the same route, even through different identifiers, preparation fails and the current file stays in place.

Add a rule only if the operator explicitly permits or prohibits unfolded bicycles. A requirement to buy a ticket or make a reservation, or a limit on capacity, still permits carriage. Conditions such as "Only on some vehicles" or "only at some hours" cannot be applied reliably to individual trips in these feeds. This is why the catalogues omit rules for Trenitalia regional trains and Trenord. NeTEx feeds do not accept catalogue rules.

A catalogue rule applies to a whole route, and `bikes_allowed` applies to a whole trip. Neither can express a restriction on boarding or alighting at a particular stop. For example, the planner may suggest boarding or alighting with a bicycle at Caroman on Venice ferry line 11, where the operator prohibits it. If a route name changes and a rule no longer matches, the [nightly update](../docs/deploy.md#timetable-updates) reports `no route` followed by the unmatched name.

## Direct source credits

When a publisher requires a direct credit, start `attribution` with the HTTPS source URL followed by a space and the credit text. Keep the terms of use in `licence_url`. The clients can then link to the source alongside the data and still link to the terms in the licence list. The [Swiss terms](https://opentransportdata.swiss/it/terms-of-use/) also require updates at the source's cadence. Check the annual timetable URL when the service year changes.

## Nightly updates

Use `python3 scripts/feeds.py renew` as described in the [deployment guide](../docs/deploy.md#timetable-updates). For the north-east stack, add the following entry to cron.

```
15 3 * * * cd /srv/transitmesh && python3 scripts/feeds.py renew --restart 'docker compose restart {service}'
```

For the national stack, insert `--catalog feeds/italy.json` before `renew` and `-f docker-compose.italy.yml` after `docker compose`. When preparation settings change, `renew` reprocesses the current feed. It updates timetables only.

After updating the repository, run `scripts/fetch-data.sh` once to prepare the map extracts too. The script produces `osm/parking.osm.pbf` and `osm/boundaries.osm.pbf`. Without the parking extract, the planner cannot suggest car parks or identify bicycle parking facilities.

## Local development

`scripts/dev.sh` runs the north-east stack without Docker. It builds the Rust services in release mode and starts the web development server. Use Bash 4 or later. On macOS, install a newer version with `brew install bash`. To start a subset of networks, run `FEEDS=actv-aut,trenitalia-veneto scripts/dev.sh`.

## Coverage and maintenance

- **Validity dates.** Some publishers, including the Venice ferry and Tuscany bus operators, issue timetables every few weeks. The core reports dates outside feed validity. [Schedule nightly updates](../docs/deploy.md#timetable-updates) to keep feeds current.
- **Download URLs.** The script resolves versioned TPER URLs from the publisher's page. For the Swiss feed and operators around Milan, update the `url` in the catalogue when the publisher changes the file name or timetable year.
- **Local service gaps.** In much of Abruzzo, Molise, Umbria and Basilicata, the catalogues cover only trains and coaches because open local feeds were unavailable. They also lack open city bus feeds for Padova and Vicenza.
- **Walking distance.** By default the planner allows up to 1 km on foot to the first stop and another kilometre from the last stop. If all stops are farther away, increase the walking limit or enable another access mode.
