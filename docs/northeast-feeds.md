# Open GTFS feeds for the nord-est extract

Research for milestone 1, checked on 2026-11-29. The machine-readable result
is [`feeds/catalog.json`](../feeds/catalog.json); this page explains it.

## Scope and method

- Area: the Geofabrik `nord-est` extract (`data/osm/nord-est-latest.osm.pbf`,
  bbox `9.195461,43.72977,14.82597,47.31101` from `osmium fileinfo`). Geofabrik's
  nord-est is Veneto, Friuli-Venezia Giulia, Trentino-Alto Adige **and
  Emilia-Romagna**. Milestone 1 focused on the first three and listed the
  Emilia-Romagna feeds as `optional`; since milestone 2 every open feed inside
  the extract is required (the goal is as many open feeds as possible).
- "Inside" means inside the extract polygon
  (<https://download.geofabrik.de/europe/italy/nord-est.poly>), not the bbox.
  The bbox also covers Innsbruck, Lienz, Landeck, Lombardy and Nova Gorica.
- Sources: Transitland Atlas (`feeds/*.dmfr.json`), Mobility Database
  (`feeds_v2.csv`), dati.gov.it CKAN API (`q=gtfs`, 149 datasets),
  data.civis.bz.it, dati.friuliveneziagiulia.it, the Open Data Hub GTFS API,
  operator websites, web search. dati.trentino.it answered 503 and dati.veneto.it
  has no CKAN API; their datasets are federated on dati.gov.it, which was searched.
- Licence bar for the accepted (open) feeds: open licence stated by the
  publisher (or the portal that publishes the data). Non-commercial,
  unknown-licence, unverified, API-key and authorization-only feeds are
  skipped.
- Each accepted feed was downloaded to `data/gtfs/`, inspected (boarding stops
  = `location_type` empty or 0, polygon test, calendar range, agency,
  `feed_info`) and smoke-loaded with the current `target/release/tm-graph`
  (no code change). All loaded with 0 dropped trips.

## Accepted feeds

| id | operator | area | modes | boarding stops (total / inside) | calendar | source URL | licence | notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `actv-aut` (8081) | ACTV S.p.A. | Venezia, Mestre, Lido, Chioggia, Riviera del Brenta | bus, tram | 2230 / 2230 | 2026-11-16..2027-01-15 | <https://actv.avmspa.it/sites/default/files/attachments/opendata/automobilistico/actv_aut.zip> | IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6), [regulation PDF](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) | Existing. |
| `mom-treviso` (8082) | MOM Mobilità di Marca | Provincia di Treviso | bus | 4358 / 4358 | 2026-11-29..2027-03-31 | <https://mobilitadimarca.it/treviso/google_transit.zip> | CC BY 4.0, [licence](https://creativecommons.org/licenses/by/4.0/) (per Transitland Atlas) | Existing. calendar_dates only. |
| `trenitalia-veneto` (8083) | Trenitalia (GTFS by deryclem) | National rail, clipped to the nord-est extract | rail | 1940 / 357 (national file) | 2026-11-21..2027-12-11 | <https://raw.githubusercontent.com/deryclem/trenitalia-gtfs/main/gtfs-trenitalia.zip> | CC BY 4.0, [licence](https://creativecommons.org/licenses/by/4.0/) | Existing. Since milestone 2 clipped to the extract polygon (`clip.to = "extract"`; before: ACTV+MOM stop bbox). Brings Trenitalia regional rail in FVG, Trentino, Alto Adige and Emilia-Romagna. The id, port and file name `trenitalia_veneto.zip` are kept for compatibility. |
| `actv-nav` (8084) | ACTV S.p.A. | Venice lagoon vaporetti | ferry | 152 / 152 | 2026-11-20..2026-12-23 | <https://actv.avmspa.it/sites/default/files/attachments/opendata/navigazione/actv_nav.zip> | Same as `actv-aut` (same catalogue entry, [ACTV data catalogue](https://actv.avmspa.it/it/content/catalogo-dei-dati-metadati-e-banche-dati-actv)) | Short validity, ACTV replaces the file every few weeks. Fills the "no vaporetto" gap. |
| `tt-urbano` (8085) | Trentino trasporti S.p.A. | Trento, Rovereto, Pergine urban | bus, cable car | 1116 / 1116 | 2026-09-10..2027-06-08 | <https://www.trentinotrasporti.it/opendata/google_transit_urbano_tte.zip> | CC BY 4.0, [operator open-data page](https://www.trentinotrasporti.it/it/opendata-it) | Also on dati.gov.it as Provincia Autonoma di Trento, CC BY 4.0. Transitland Atlas says CC BY 2.5 (stale). Trento-Sardagna cable car is route_type 5 (mapped to tram). |
| `tt-extra` (8086) | Trentino trasporti S.p.A. | Trentino extra-urban + Trento-Malè-Mezzana railway | bus, rail | 2857 / 2842 | 2026-09-10..2027-06-25 | <https://www.trentinotrasporti.it/opendata/google_transit_extraurbano_tte.zip> | CC BY 4.0, [operator open-data page](https://www.trentinotrasporti.it/it/opendata-it) | Clip to extract: 15 stops in Lombardy (Tonale, Valle Sabbia). |
| `sta` (8087) | STA / altoadigemobilità (incl. SASA, SAD, regional trains) | Alto Adige / Südtirol | bus, rail, funicular | 6326 / 6100 | 2025-12-14..2026-12-12 | <https://gtfs.api.opendatahub.com/v1/dataset/sta-time-tables/raw> | CC0, [Open Data Hub dataset index](https://gtfs.api.opendatahub.com/v1/dataset) (`"license":"CC0"`) | 155 MB zip, 606 MB shapes. Clip to the extract polygon (stops in Austria up to Vienna). **Timetable year ends 2026-12-12**: re-download after the 13 December change. Unclipped load 6.6 s, 559 MB RSS. Funicular route_type 7 is mapped to bus. |
| `tper-bo` (8088) | TPER S.p.A. | Bologna urban + province (Emilia-Romagna) | bus | 6336 / 6264 | 2026-11-23..2027-06-05 | [versioned download](https://solweb.tper.it/web/tools/open-data/open-data-download.aspx?source=solweb.tper.it&filename=gommagtfsbo&version=20261123&format=zip) | CC BY 3.0 IT, [TPER open data page](https://solweb.tper.it/web/tools/open-data/open-data.aspx) | URL needs the current `version`; without it the server returns HTML. `scripts/feeds.py` reads it from the open-data page (`resolve` in the catalog), with the catalog URL as fallback. Clip to extract (72 stops in Tuscany). Required since milestone 2. |
| `tper-fe` (8089) | TPER S.p.A. | Ferrara urban + province (Emilia-Romagna) | bus | 2813 / 2811 | 2026-11-05..2027-06-05 | [versioned download](https://solweb.tper.it/web/tools/open-data/open-data-download.aspx?source=solweb.tper.it&filename=gommagtfsfe&version=20261105&format=zip) | CC BY 3.0 IT, [TPER open data page](https://solweb.tper.it/web/tools/open-data/open-data.aspx) | Versioned URL as above. Lines reach Rovigo province. Required since milestone 2. |
| `tper-mx` (8090) | TPER S.p.A. (Marconi Express) | Bologna Centrale FS, Lazzaretto, Bologna Aeroporto | monorail (route_type 12, rail in the graph) | 3 / 3 | 2026-04-21..2026-12-31 | [versioned download](https://solweb.tper.it/web/tools/open-data/open-data-download.aspx?source=solweb.tper.it&filename=gtfsmex&version=20260421&format=zip) | CC BY 3.0 IT, [TPER open data page](https://solweb.tper.it/web/tools/open-data/open-data.aspx) | Added in milestone 2. Airport people mover, 3591 trips. Loads in tm-graph (12 ms, 8 MB). Short validity: re-download when TPER publishes the next version. |

All feeds are plain zips with GTFS files at the root (no nested zip), UTF-8,
timezone Europe/Rome. Non-preset feed ids get the ACTV name and licence in the
graph unless `--name`, `--licence-name`, `--licence-url` and `--attribution`
are passed; later milestones should take them from the catalog.

## Skipped feeds

| operator | area | URL | licence | reason |
| --- | --- | --- | --- | --- |
| ATVO | San Donà, Jesolo, Portogruaro | n/a | n/a | PDF timetables only. NeTEx conversions only behind the busmaps API. |
| SVT Vicenza | Vicenza | n/a | n/a | No GTFS published; a 2021 civic access request for GTFS was denied (svt.vi.it access register). |
| Arriva Veneto | Veneto | n/a | n/a | No GTFS found anywhere (Transitland, Mobility Database, dati.gov.it, operator site). |
| Infrastrutture Venete rail | Adria-Mestre, Rovigo-Chioggia | n/a | n/a | No GTFS found anywhere (same sources); not in the Trenitalia feed. |
| Ferrovie Udine Cividale | Udine-Cividale | n/a | n/a | No GTFS found anywhere (same sources). |
| Busitalia Veneto, official GTFS-BIV | Padova, SIR tram | <https://gtfs-biv.fsbusitalia.com/> | authorization required | Needs credentials, which this project does not use. |
| SASA | Bolzano, Merano | (in `sta`) | CC0 | Covered by the STA feed; no separate feed. |
| Trentino Trasporti Esercizio, old host | Trentino | `http://www.ttesercizio.it/opendata/...` | CC BY | Superseded by the trentinotrasporti.it URLs. |
| Trenord / Regione Lombardia rail | Lombardy | <https://www.dati.lombardia.it/download/3z4k-mxz9/application%2Fzip> | CC BY 4.0 | Outside the extract except a few terminal stations (Verona) already in Trenitalia. |
| Slovenian NAP (Nomago Nova Gorica, Arriva Jesenice) | Slovenia | <https://b2b.nap.si/data/b2b.gtfs.nova-gorica> | CC BY-SA 4.0 | Outside the polygon and API key required. |

## Fetch and clip (milestone 2)

`scripts/fetch-data.sh` is driven by `feeds/catalog.json` through
`scripts/feeds.py` (Python standard library, curl for downloads):

- Each feed is downloaded to `clip.source_file` (or `file` when there is no
  clip); an existing file is kept unless `FORCE=1`. Feeds with a `resolve`
  block (TPER) get the current versioned URL from the publisher page first; if
  it differs from the URL recorded for the existing file, the new version is
  downloaded. If the page cannot be parsed the catalog `url` is used.
- The zip must contain `stops.txt` with boarding stops; an HTML error page is
  rejected and deleted. A failing required feed stops the script with the
  feed id and the reason; an optional one is reported and skipped.
- `clip.to = "extract"` runs `scripts/clip-gtfs.py --poly data/osm/nord-est.poly`
  (polygon from `extract.poly_url`). Clips are redone when the source file,
  the clip spec, the polygon or `clip-gtfs.py` change (signatures in
  `data/.fetch-state.json`, which also lists the files the script wrote, so a
  feed dropped from the catalog has its outputs removed; files in
  `data/gtfs` the script did not write are never touched).
- `FEEDS=id,id` limits the run to some feeds; `SMOKE=0` skips the graph load
  check.
- `data/fetch-report.txt` gets one section per feed: usage (`open`), operator,
  URL (and how it was resolved), licence name and URL, attribution, download
  size and sha256, boarding stops before and after the clip, stop bbox,
  calendar validity, agency, clip summary, then a `[smoke]` section with the
  tm-graph load.

Long-distance rail calls inside the extract are kept: the STA clip, for
example, still reaches Cattolica (latitude 43.96) and Rimini through trains
from Alto Adige to the Adriatic coast, all inside Emilia-Romagna.

### Clipped feeds and graph load (2026-11-29)

Run of `scripts/fetch-data.sh` on the dev box; every output loaded in
`target/release/tm-graph` and answered `/health` `ok`, 0 dropped trips.
"Ready" is time from process start to `/health` `ok`.

| id | port | file | boarding stops (raw / after clip) | trips | ready | RSS / peak |
| --- | --- | --- | --- | --- | --- | --- |
| `actv-aut` | 8081 | `data/gtfs/actv_aut.zip` | 2230 / 2230 | 64166 | 1.9 s | 67 / 175 MB |
| `mom-treviso` | 8082 | `data/gtfs/mom_treviso.zip` | 4358 / 4358 | 7839 | 0.2 s | 29 / 45 MB |
| `trenitalia-veneto` | 8083 | `data/gtfs/trenitalia_veneto.zip` | 1940 / 357 | 5573 | 0.2 s | 14 / 24 MB |
| `actv-nav` | 8084 | `data/gtfs/actv_nav.zip` | 152 / 152 | 11843 | 0.2 s | 13 / 24 MB |
| `tt-urbano` | 8085 | `data/gtfs/tt_urbano.zip` | 1116 / 1116 | 3817 | 0.1 s | 12 / 17 MB |
| `tt-extra` | 8086 | `data/gtfs/tt_extraurbano.zip` | 2857 / 2842 | 3079 | 0.5 s | 60 / 73 MB |
| `sta` | 8087 | `data/gtfs/sta.zip` | 6326 / 6098 | 60306 | 4.8 s | 530 / 692 MB |
| `tper-bo` | 8088 | `data/gtfs/tper_bologna.zip` | 6336 / 6264 | 28165 | 0.6 s | 45 / 102 MB |
| `tper-fe` | 8089 | `data/gtfs/tper_ferrara.zip` | 2813 / 2805 | 3002 | 0.1 s | 18 / 24 MB |
| `tper-mx` | 8090 | `data/gtfs/tper_mx.zip` | 3 / 3 | 3591 | 0.1 s | 6 / 8 MB |

All ten together: 811 MB RSS. STA stays the largest: its shapes are cut to
the polygon's bbox (plus 0.05 deg), which is most of the extract.

## Street network

The multi-graph core reads `data/osm/region-walk.osm.pbf` (same path as
before, so compose and `scripts/dev.sh` keep `TM_OSM_PATH`). Until milestone 1
it was the bbox `11.49,44.99,12.90,46.22` around the three Veneto feeds; with
feeds from Bologna to the Brenner it must cover the whole nord-est spread.
The core walks with a bounded Dijkstra up to 1 km by default (`max_access_m`
allows up to 5 km per request) and links graphs with transfers up to 1 km,
so any cut needs at least that margin around every stop.

Two options were built and measured with the release `tm-core`
(`TM_OSM_PATH` set to the file, one tiny graph, `tper-mx`, so the core can
reach `ok`; ready = process start to `/health` `ok`; RSS from
`/proc/<pid>/status`). The table compares the two options only: it dates from
before the network was contracted to its junctions, which cut time and memory
by three quarters. [core/README.md](../core/README.md#street-network) has the
current numbers.

| option | build | file | nodes / ways | street graph | ready | peak RSS (VmHWM) | RSS after load |
| --- | --- | --- | --- | --- | --- | --- | --- |
| old bbox clip (reference) | `osmium extract -b` + `tags-filter w/highway` | 36 MB | 3.44 M / 0.48 M | 3.29 M nodes, 1.4 s | 1.5 s | 457 MB | 312 MB |
| (a) whole extract | `osmium tags-filter w/highway` on `nord-est-latest.osm.pbf`, 7 s | 153 MB | 15.69 M / 1.68 M | 15.14 M nodes, 15.8 M edges, largest component 14.98 M, 7.7 s | 7.8 s | 1.94 GB | 1.69 GB |
| (b) stop cells | `feeds.py cells` (0.02 deg cells within 2 km of each of 26 225 boarding stops: 8 733 cells, 690 rectangles, about 30 000 km2), `osmium extract -p --strategy complete_ways --set-bounds` + `tags-filter`, 18 s | 92 MB | 8.83 M / 1.09 M | 8.47 M nodes, largest component 7.10 M, 4.1 s | 4.1 s | 1.13 GB | 0.98 GB |

**Choice: (a), the whole extract.** It stays well under the 3 to 4 GB budget
for the core, loads in seconds, needs no rebuild when feeds change, and is
one connected network: with (b) the largest component holds only 84 % of the
nodes, because roads leaving a cell are cut and towns between stop clusters
are missing, so an origin outside the cells cannot walk anywhere. (b) remains
available as `REGION_WALK=cells` (`CELL_DEG`, `CELL_MARGIN_M`) for smaller
machines.

Full stack check with (a): all ten graphs plus the core (`TM_GRAPHS` with the
ten feeds) on the dev box: sample plans worked across regions (Bologna airport to
Bolzano: Marconi Express then Frecciarossa; Venezia to Trento: ACTV bus then
rail). See [Docker Compose](#docker-compose-milestone-3) for the memory of the
whole stack.

## Docker Compose (milestone 3)

`docker-compose.yml` is generated from the catalog by `scripts/feeds.py
compose` and committed, so a fresh clone needs only `scripts/fetch-data.sh`
and `docker compose up --build`. Do not edit it by hand: change the catalog,
run `scripts/feeds.py compose`, commit the compose file.
`scripts/feeds.py compose --check` (and `scripts/tests/test_compose.py`)
fails when it is stale.

- One graph service per feed (catalog `service` and `port`, published as
  `port:port`), one shared image `transitmesh-graph` built once, env
  `TM_GRAPH_ADDR`, `TM_FEED_ID`, `TM_GTFS_PATH` and the catalog's
  `feed_name`, `licence_name`, `licence_url` and `attribution` as
  `TM_FEED_NAME`, `TM_FEED_LICENCE_NAME`, `TM_FEED_LICENCE_URL` and
  `TM_FEED_ATTRIBUTION` (`trenitalia-veneto` now reports "Trenitalia (rail,
  clipped to the nord-est extract)"; the built-in preset says the same).
  Values are written as double-quoted YAML strings with `$` doubled, so
  colons, brackets, quotes and accents in the attributions survive.
- The core lists every feed in `TM_GRAPHS` and depends on every graph being
  healthy; `TM_OSM_PATH` is the whole-extract walk network.
- `scripts/dev.sh` starts the same feeds without Docker (`FEEDS`,
  `TM_SINGLE=1`).

Memory: about 2.5 GB free for everything (1.7 GB for the 10 open graphs plus
core).

## Notes for the next milestones

- Freshness: `actv-nav` (ends 2026-12-23), `sta` (ends 2026-12-12),
  `tper-mx` (ends 2026-12-31) and `actv-aut` (ends 2027-01-15) need regular
  re-downloads (`FORCE=1 FEEDS=sta,actv-nav,...`; TPER feeds refresh by
  themselves when a new version is published).
- Compose (milestone 3, done): see [Docker Compose (milestone 3)](#docker-compose-milestone-3).
