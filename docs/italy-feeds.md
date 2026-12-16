# Open active GTFS feeds in Italy (docker-compose.italy.yml)

A second, larger stack next to the nord-est one: the whole Italian walk
network and all 44 open-licensed GTFS feeds found active in Italy on
2026-12-02 that download without credentials. The machine-readable result is
[`feeds/italy.json`](../feeds/italy.json); the compose file
`docker-compose.italy.yml` is generated from it.

## Run it

```bash
CATALOG=feeds/italy.json scripts/fetch-data.sh          # into data/italy/ (gitignored)
docker compose -f docker-compose.italy.yml up --build   # 44 graphs :8081-:8156, core :8080, web :5173
```

- Run one stack at a time: the Italy and nord-est stacks publish the same
  ports (:8080, :5173, graph ports from :8081). Stop the running one first
  (`docker compose down`, or `docker compose -f docker-compose.italy.yml
  down`). The Italy file sets its own Compose project name
  (`transitmesh-italy`, `compose.project` in the catalog), so it never
  takes over or orphans the nord-est containers.
- Everything goes to `data/italy/` (`compose.data_dir` in the catalog): the
  Italy extract, the polygon, the feeds, the walk network and its own
  `.fetch-state.json`, so it never mixes with or deletes the nord-est files in
  `data/`. The compose file mounts `./data/italy` as `/app/data`.
- Memory: about 20 GB, ~17.5 GB of it the core and ~2.7 GB across the 44 open
  graphs (see [Measured](#measured-2026-12-02)). Disk: ~4 GB in `data/italy/`
  (2.6 GB extract, 0.8 GB walk network, open feeds including the raw Swiss
  feed).
- Geofabrik (the catalog's `extract.url`) was slow on the check day (about
  0.7 MB/s, one stall); the openstreetmap.fr mirror served the same extract
  at 17 MB/s:
  `OSM_URL=https://download.openstreetmap.fr/extracts/europe/italy-latest.osm.pbf CATALOG=feeds/italy.json scripts/fetch-data.sh`.
  The GTFS clips use the Geofabrik polygon either way.
- Regenerate the compose file after a catalog change with
  `scripts/feeds.py --catalog feeds/italy.json compose` (`--check` fails when
  it is stale; `python3 -m unittest discover -s scripts/tests` checks both
  catalogs).
- The web subtitle says `Italia: 44 reti` (`compose.region` in the catalog,
  passed to the web container as `VITE_TM_REGION`).

Like the nord-est stack, the core waits for every graph to be healthy. Graphs
flagged `optional` in the catalog get `required: false` in `depends_on`: if
one fails to start, for example because its download failed, `docker compose
up` warns and the core starts without it (it lists it in `/info`
`unavailable_graphs` after `TM_OPTIONAL_GRAPH_WAIT_S`).

## Scope and method

- Area: the Geofabrik Italy extract and polygon
  (<https://download.geofabrik.de/europe/italy/italy.poly>, Italy plus San
  Marino and the Vatican). Feeds with stops abroad are clipped to the polygon
  (`clip.to = "extract"`): Trenitalia, STA, Trenord, BlaBlaCar Bus,
  Trenitalia France and the Swiss national feed (the international ones keep
  their hops between Italian stops). `scripts/clip-gtfs.py` filters the big
  files while reading them, so the Swiss feed (3.75 GB `stop_times.txt`)
  clips in about 2 min with a 565 MB peak. The Piemonte regional file is
  clipped too, to drop the 44 600 regional stops it lists but does not serve.
- Sources: Mobility Database (`feeds_v2.csv`, 174 Italian GTFS rows),
  Transitland Atlas (65 Italian feeds), dati.gov.it CKAN
  (`q=gtfs`, 149 datasets), the regional portals dati.toscana.it,
  dati.regione.liguria.it, dati.piemonte.it (smartdatanet API), the Agenzia
  TPL Milano GTFS page, sardegnamobilita.it, data.gouv.fr and
  opentransportdata.swiss (cross-border operators), and web search for the
  regions these do not cover.
- Every candidate was downloaded and inspected: boarding stops inside the
  polygon, trips, the service days actually used by trips (calendar plus
  calendar_dates). **Active** means at least one service day between
  2026-12-02 and 2026-12-15. Every accepted feed then loaded in
  `target/release/tm-graph` (`scripts/feeds.py smoke`, `/health` `ok`).
- Licence bar follows the nord-est rules ([northeast-feeds.md](northeast-feeds.md)):
  only `open` feeds where the publisher or its open-data portal states an
  open licence are included. Non-commercial, unverified, unknown-licence and
  credential-gated feeds are skipped.
- Duplicates: one feed per service. The national Trenitalia feed (deryclem,
  CC BY 4.0) replaces the regional Trenitalia subsets of Toscana, Liguria,
  Piemonte and Sardegna.
- Ids, services and ports of the 10 open nord-est feeds (8081–8090) are kept,
  except `trenitalia-veneto`, which becomes `trenitalia` (national, port
  8083). The remaining 34 open feeds across Italy use ports 8101, 8104–8132,
  8141 and 8154–8156.

## Feeds

Stops, trips and RSS from the smoke load of every feed in `tm-graph`
(2026-12-02); calendar as the graph reports it. Clipped feeds count the stops
left inside Italy.

### Open feeds (44)

| id (port) | operator | area | modes | stops | trips | calendar (graph) | RSS | licence / terms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `actv-aut` (8081) | ACTV S.p.A. (AVM group) | Venezia, Mestre, Lido, Chioggia and the Riviera del Brenta (Veneto) | bus, tram | 2255 | 77792 | 2026-12-04..2027-01-10 | 102 MB | [IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |
| `mom-treviso` (8082) | MOM Mobilita di Marca S.p.A. | Provincia di Treviso (Veneto) | bus | 4356 | 7699 | 2026-12-02..2027-03-31 | 30 MB | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `trenitalia` (8083) | Trenitalia S.p.A. (GTFS by deryclem/trenitalia-gtfs from the CCISS NAP NeTEx) | Trenitalia national rail (regional, intercity, high speed), clipped to the Italy extract | rail | 1875 clipped | 26415 | 2026-11-21..2027-12-11 | 45 MB | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `actv-nav` (8084) | ACTV S.p.A. (AVM group) | Venice lagoon: vaporetti and motonavi (Venezia, Lido, Murano, Burano, Punta Sabbioni, Chioggia) | ferry | 152 | 11843 | 2026-11-20..2026-12-23 | 13 MB | [IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |
| `tt-urbano` (8085) | Trentino trasporti S.p.A. | Urban networks of Trento, Rovereto and Pergine Valsugana (Trentino) | bus, cable car | 1116 | 3817 | 2026-09-10..2027-06-08 | 12 MB | [CC BY 4.0](https://www.trentinotrasporti.it/it/opendata-it) |
| `tt-extra` (8086) | Trentino trasporti S.p.A. | Province-wide extra-urban buses plus the Trento-Male-Mezzana railway (Trentino) | bus, rail | 2857 | 3079 | 2026-09-10..2027-06-25 | 61 MB | [CC BY 4.0](https://www.trentinotrasporti.it/it/opendata-it) |
| `sta` (8087) | STA Strutture Trasporto Alto Adige / altoadigemobilita (incl. SASA urban buses, SAD and Trenitalia regional trains, funiculars) | Alto Adige / Suedtirol, with cross-border lines to Tyrol (AT) | bus, rail, funicular | 6164 clipped | 60374 | 2025-12-14..2026-12-12 | 531 MB | [CC0 1.0](https://gtfs.api.opendatahub.com/v1/dataset) |
| `tper-bo` (8088) | TPER S.p.A. | Bologna urban and provincial buses (Emilia-Romagna) | bus | 6336 | 27510 | 2026-12-01..2027-06-05 | 46 MB | [CC BY 3.0 IT (Creative Commons Attribuzione 3.0 Italia)](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-fe` (8089) | TPER S.p.A. | Ferrara urban and provincial buses (Emilia-Romagna) | bus | 2813 | 3002 | 2026-11-05..2027-06-05 | 19 MB | [CC BY 3.0 IT (Creative Commons Attribuzione 3.0 Italia)](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-mx` (8090) | TPER S.p.A. (Marconi Express) | Marconi Express people mover: Bologna Centrale FS, Lazzaretto, Bologna Aeroporto (Emilia-Romagna) | monorail | 3 | 3591 | 2026-04-21..2026-12-31 | 7 MB | [CC BY 3.0 IT (Creative Commons Attribuzione 3.0 Italia)](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `italo` (8101) | Italo - Nuovo Trasporto Viaggiatori (GTFS by deryclem) | Italo high-speed rail and ItaloBus, national | rail, bus | 63 | 213 | 2026-11-21..2027-02-02 | 20 MB | [CC BY 4.0](https://github.com/deryclem/italo-gtfs) |
| `trenord` (8104) | Trenord S.r.l. (Regione Lombardia) | Lombardy regional rail, suburban S lines, Malpensa Express | rail | 490 clipped | 8470 | 2026-07-26..2026-12-12 | 26 MB | [CC BY 4.0](https://www.dati.lombardia.it/) |
| `atm-milano` (8105) | ATM Milano (Comune di Milano / AMAT) | Milano metro, tram, bus and the ATM interurban lines | rail, tram, bus | 4913 | 137699 | 2026-12-01..2027-01-04 | 114 MB | [CC BY 4.0](https://dati.comune.milano.it/dataset/ds929-orari-del-trasporto-pubblico-locale-nel-comune-di-milano-in-formato-gtfs) |
| `airpullman` (8106) | Airpullman S.p.A. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | Monza and Brianza buses | bus | 872 | 2845 | 2026-09-11..2026-12-31 | 16 MB | [CC BY 4.0](https://www.agenziatpl.it/open-data/gtfs) |
| `movibus` (8107) | Movibus S.r.l. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | North-west Milan province buses | bus | 503 | 5134 | 2026-09-07..2026-12-31 | 24 MB | [CC BY 4.0](https://www.agenziatpl.it/open-data/gtfs) |
| `net` (8108) | NET Nord Est Trasporti S.r.l. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | North-east Milan province buses | bus | 909 | 7430 | 2026-11-16..2026-12-22 | 13 MB | [CC BY 4.0](https://www.agenziatpl.it/open-data/gtfs) |
| `stav` (8109) | STAV S.p.A. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | Milano - Vigevano / Pavia area buses | bus | 293 | 3919 | 2026-09-14..2026-12-31 | 13 MB | [CC BY 4.0](https://www.agenziatpl.it/open-data/gtfs) |
| `piemonte-amc` (8110) | Regione Piemonte / 5T (AMC Casale Monferrato) | Casale Monferrato buses (Piemonte) | bus | 636 clipped | 1193 | 2026-01-01..2026-12-31 | 10 MB | [CC BY 4.0](https://www.dati.piemonte.it/) |
| `amt-genova` (8111) | AMT Genova S.p.A. (Comune di Genova) | Genova urban buses, metro, funiculars, lifts, Navebus | bus, rail, ferry | 2755 | 70394 | 2026-11-27..2027-01-16 | 46 MB | [CC BY 4.0](https://dati.comune.genova.it/) |
| `autolinee-toscane` (8112) | Autolinee Toscane S.p.A. (Regione Toscana) | Tuscany regional bus network (all urban and extra-urban lots) | bus | 33700 | 208713 | 2026-12-02..2026-12-22 | 910 MB | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |
| `tft` (8113) | TFT Trasporto Ferroviario Toscano (Regione Toscana) | Arezzo - Sinalunga and Arezzo - Stia railways | rail | 25 | 118 | 2026-09-08..2026-12-12 | 6 MB | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |
| `toremar` (8114) | Toremar Toscana Regionale Marittima (Regione Toscana) | Ferries to Elba, Capraia, Giglio, Gorgona | ferry | 10 | 16928 | 2026-01-14..2026-12-31 | 13 MB | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |
| `gest` (8115) | GEST S.p.A. (Regione Toscana) | Firenze tramway (T1, T2) | tram | 61 | 6974 | 2026-08-10..2026-12-30 | 14 MB | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |
| `roma` (8116) | Roma Servizi per la Mobilita (ATAC, Roma TPL, Trenitalia urban lines) | Roma metro, tram, bus, urban rail | rail, tram, bus | 8333 | 178883 | 2026-11-23..2027-01-06 | 308 MB | [CC BY 4.0](https://dati.comune.roma.it/catalog/dataset/a7dadb4a-66ae-4eff-8ded-a102064702ba) |
| `calabria` (8117) | Regione Calabria (CORE, regional bus operators) | Calabria regional and urban buses | bus | 6415 | 5018 | 1970-01-01..2027-12-31 | 16 MB | [CC BY 4.0](https://dati.regione.calabria.it/opendata/dataset/07d67f06-f0ee-4749-9668-1974fc83fab6) |
| `amtab` (8118) | AMTAB S.p.A. (Bari) | Bari urban buses | bus | 1107 | 4277 | 2026-11-30..2026-12-22 | 19 MB | [CC BY 4.0](https://opendata.comune.bari.it/dataset/1692384a-748f-47f6-b372-42cca9eaeba0) |
| `stp-brindisi` (8119) | STP Brindisi S.p.A. | Brindisi province extra-urban buses | bus | 798 | 4172 | 2026-12-01..2026-12-31 | 9 MB | [CC BY 4.0](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `stp-brindisi-urbano` (8120) | STP Brindisi S.p.A. | Brindisi urban buses | bus | 355 | 4990 | 2026-12-01..2026-12-31 | 9 MB | [CC BY 4.0](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `stp-francavilla` (8121) | STP Brindisi S.p.A. | Francavilla Fontana urban buses | bus | 62 | 314 | 2026-12-01..2026-12-31 | 6 MB | [CC BY 4.0](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `stp-ostuni` (8122) | STP Brindisi S.p.A. | Ostuni urban buses | bus | 58 | 1016 | 2026-12-01..2026-12-31 | 6 MB | [CC BY 4.0](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `sgm-lecce` (8123) | SGM S.p.A. (Lecce) | Lecce urban buses | bus | 306 | 1940 | 2026-06-14..2027-09-12 | 7 MB | [CC BY 4.0](https://www.dati.gov.it/) |
| `cerignola` (8124) | STC Societa Trasporti Cerignola (Comune di Cerignola) | Cerignola urban buses | bus | 41 | 150 | 2026-10-01..2027-12-31 | 6 MB | [CC BY 4.0](https://github.com/Comune-di-Cerignola/trasporti-gtfs) |
| `atm-messina` (8125) | ATM S.p.A. Messina | Messina tram and buses | tram, bus | 1527 | 2357 | 2026-08-01..2026-12-31 | 23 MB | [CC BY 4.0](https://dati.comune.messina.it/) |
| `arst` (8126) | ARST S.p.A. Trasporti Regionali della Sardegna | Sardinia regional buses, metro Cagliari and Sassari, rail | bus, tram, rail | 3450 | 5565 | 2026-01-01..2026-12-31 | 87 MB | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) |
| `ctm-cagliari` (8127) | CTM S.p.A. Cagliari | Cagliari metropolitan buses and trolleybuses | bus | 1049 | 13718 | 2026-12-02..2027-01-31 | 19 MB | [CC BY 3.0](https://www.ctmcagliari.it/opendata/) |
| `aspo-olbia` (8128) | ASPO S.p.A. Olbia | Olbia urban buses | bus | 422 | 394 | 2026-10-27..2026-12-31 | 8 MB | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) |
| `atp-nuoro` (8129) | ATP Nuoro | Nuoro urban buses | bus | 315 | 365 | 2026-01-01..2026-12-31 | 9 MB | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) |
| `atp-sassari` (8130) | ATP Sassari | Sassari urban buses | bus | 1032 | 3404 | 2026-10-20..2026-12-10 | 13 MB | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) |
| `sardegna-mare` (8131) | Regione Sardegna (Delcomar, Maddalena Lines) | Ferries to the minor islands of Sardinia | ferry | 7 | 388 | 2026-01-01..2027-03-28 | 6 MB | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) |
| `sardegna-privati` (8132) | Regione Sardegna (private licensed bus operators) | Sardinia private regional bus lines | bus | 1968 | 1733 | 2026-01-01..2027-06-30 | 41 MB | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) |
| `amts` (8141) | AMTS Catania S.p.A. | Catania urban buses, BRT and Alibus | bus | 1399 | 7257 | 2026-11-27..2026-12-23 | 12 MB | [IODL 2.0](https://www.amts.ct.it/open-data) |
| `blablacar-bus` (8154) | BlaBlaCar Bus (Comuto) | European coaches, clipped to Italy (Milano, Torino, Venezia, Bologna, Firenze, Genova, Bari...) | bus | 15 clipped | 71 | 2026-12-02..2027-01-04 | 6 MB | [ODbL](https://www.data.gouv.fr/datasets/blablacar-bus-horaires-theoriques-et-temps-reel-du-reseau-europeen) |
| `trenitalia-france` (8155) | Trenitalia France | Paris - Lyon - Torino - Milano Frecciarossa, clipped to Italy | rail | 3 clipped | 44 | 2026-12-01..2026-12-11 | 5 MB | [Licence Ouverte 2.0](https://www.data.gouv.fr/datasets/horaires-des-trains-trenitalia-france) |
| `swiss-crossborder` (8156) | Swiss operators via opentransportdata.swiss (SBB, TILO, RhB, FART, PostAuto, lake ferries) | Swiss lines into Italy, clipped to the Italy polygon (Tirano, Domodossola and the Vigezzina, Como, Varese, Luino, Malpensa, Chiavenna, Campione, Lake Lugano and Lake Maggiore) | rail, bus, ferry | 425 clipped | 17558 | 2025-12-14..2026-12-12 | 15 MB | [opentransportdata.swiss terms of use (open data, cite the source)](https://opentransportdata.swiss/en/terms-of-use/) |

## Skipped

| operator | area | licence | reason |
| --- | --- | --- | --- |
| [Regione Liguria (ATC Esercizio, Riviera Trasporti, AMT Genova extra-urban and urban, TPL Linea)](https://srvcarto.regione.liguria.it/dtuff/download_statico/opendata/trasporti/GTFS/GTFS-IT-ITC3-ATC-20260614-20260912.zip) | Liguria | [CC BY 4.0](https://dati.regione.liguria.it/) | Expired: the regional files on dati.regione.liguria.it are summer 2026 timetables (last service day between 2026-08-04 and 2026-09-13); no winter file was published at check time. AMT Genova urban is covered by the Comune di Genova feed (amt-genova). |
| [Regional Trenitalia subsets (Regione Toscana, Regione Liguria, Regione Piemonte rail 5188, Regione Sardegna)](https://www.sardegnamobilita.it/opendata/dati_trenitalia.zip) | Toscana, Liguria, Piemonte, Sardegna | CC BY / CC BY 4.0 | Duplicates of the national Trenitalia feed (trenitalia), which covers the same stations including Sardinia. |
| [Regione Piemonte, older regional bus dataset (5186)](https://api.smartdatanet.it/api/ServizioProgrammatoDelTrasportoPubblicoRegionePiemonteAutobus_5186/attachment/5185/1/GTFS_BUS_IT_PIE.zip) | Piemonte | [CC BY 4.0](https://www.dati.piemonte.it/) | Expired: a 2020 timetable. |
| [AMAT Palermo](https://opendata.comune.palermo.it/js/server/uploads/dataset/gtfs/amat_gtfs.zip) | Palermo | [CC BY 4.0](https://opendata.comune.palermo.it/) | Expired: the current file ends 2026-11-30 and the newest dated file on dati.gov.it (_31082026075636.zip) ends 2026-10-31; re-check, Palermo publishes a new file per period. |
| [Kyma Mobilita (AMAT Taranto)](https://www.kymamobilita.it/wp-content/uploads/2022/12/google_transit.zip) | Taranto | [not stated](https://www.kymamobilita.it/open-data/) | Expired: service ends 2025-12-31. |
| [Comune di Matera (Miccolis urban)](http://wgmatera.paesit.it/documents/1027/download) | Matera | [CC BY 4.0](http://dati.comune.matera.it/) | Host does not resolve. |
| [STAR Mobility (Agenzia TPL Milano)](https://usbshare.agenziatpl.it/index.php/s/t8jDLJrcEHxSnJQ/download) | Lodi / Milano south | [CC BY 4.0](https://www.agenziatpl.it/open-data/gtfs) | Expired: 2025-07-29_STAR.zip ends 2025-09-11. |
| [Agenzia TPL Como, Lecco, Varese (ASF, Linee Lecco, AMSC, FNMA, Arriva/Addabus, Autolinee Varesine, SACO, STIE)](https://www.tplcomoleccovarese.it/atpcolc/zf/index.php/servizi-aggiuntivi/index/index/idtesto/172) | Como, Lecco, Varese | not stated | Expired: winter 2025-26 files only; the 2026-27 files were not published at check time. |
| [FCE Ferrovia Circumetnea (official file)](https://www.circumetnea.it/download/general-transit-feed-specification-fce-01-02-2025-28-02-2028/?wpdmdl=17798) | Catania | [not stated](https://www.circumetnea.it/) | Calendar covers February 2025 only and no open licence is stated. |
| [Regione Sardegna ferry extras (Corsica links, Tirrenia, Sardinia Ferries, Grimaldi)](https://www.sardegnamobilita.it/opendata/R_SARDEGTRASP_00010_1_dati_mare_corsica.zip) | Sardinia ferries | [CC BY 4.0](https://www.sardegnamobilita.it/open-data) | Expired (2022 to 2026-10-31). |
| [Busitalia Veneto official GTFS-BIV (bus) and GTFS-BIV-TRAM](https://gtfs-biv.fsbusitalia.com/) | Padova | [authorization required (bus); not stated (tram)](https://gtfs-biv.fsbusitalia.com/) | The bus file answers 401 (credentials); the tram file has no stated open licence. |
| Regione Marche combined feed (trasporti.marche.it) | Marche | [CC BY-NC-ND 3.0 IT (Transitland)](http://creativecommons.org/licenses/by-nc-nd/3.0/it/) | Sent only through a request form (name and e-mail) under a non-open licence; the old download paths answer 404. |
| [Corsica Ferries](https://www.data.gouv.fr/api/1/datasets/r/b95d6838-1143-4653-840f-eebc33c16fa7) | Ferries between Italy, Corsica and France | [Licence Ouverte 2.0](https://www.data.gouv.fr/datasets/programme-des-rotations-corsica-ferries) | Not active inside Italy: clipped to the Italian ports, the only Italy-Italy sailings (Livorno and Piombino to Golfo Aranci) end 2026-10-10; the rest of the winter schedule goes to Corsica or France. |
| [SkyAlps (Open Data Hub), STA demand-responsive services (GTFS-Flex)](https://gtfs.api.opendatahub.com/v1/dataset/skyalps-flight-data/raw) | Bolzano | [CC0](https://gtfs.api.opendatahub.com/v1/dataset) | Flights, and GTFS-Flex, which tm-graph does not read. |
| [National Access Point NeTEx (cciss.it): TUA Abruzzo, Molise, Marche operators, ATB/TEB Bergamo, APAM, STPS, Navigazione Laghi, ATVO, AIR Campania, Busitalia Campania, SITA Sud and others](https://www.cciss.it/nap/mmtis/public/en/catalog/Asset?maxRows=1000) | Italy | [no licence, no contract (NAP field)](https://www.cciss.it/nap/mmtis/public/en/catalog/Dataset) | NeTEx only (542 gzipped NeTEx files, no GTFS), downloadable without login: needs a NeTEx to GTFS conversion, which this catalog does not do. deryclem converts Trenitalia and Italo (used above). |
| Operators with no open, credential-free GTFS found | Abruzzo, Molise, Basilicata, Campania, Sicilia, Puglia, Lombardia, Veneto | n/a | PDF timetables, NeTEx only, or no open-licensed GTFS (checked 2026-12-02): TUA, ATM Molise, FAL, Ferrotramviaria, FSE, Cotrap, AST, AIR Campania, CSTP, ATB, Brescia Mobilita, SVT Vicenza, ATVO, Arriva Veneto, Itabus, MarinoBus, ferry companies (Liberty Lines, Caremar, Siremar, Moby, GNV). |

## Measured (2026-12-02)

Run on the dev box (22 cores, 62 GB RAM, Docker Engine 29.10.1, Compose
v5.8.1) on 2026-12-02, data from `CATALOG=feeds/italy.json
scripts/fetch-data.sh` (Italy extract from the openstreetmap.fr mirror,
timestamp 2026-12-01T02:38Z).

- Walk network `region-walk.osm.pbf`: 783 MB, 68.5 M nodes, 7.0 M ways. Every
  open feed answered `/health` `ok` in `tm-graph`; the largest were Autolinee
  Toscane (5 s, about 900 MB RSS), STA (4 s, 531 MB) and Roma (3 s, 308 MB).
  The 44 open feeds total 102 244 boarding stops and ~2.7 GB RSS across their
  `tm-graph` processes.
- Core: street graph 40.5 s (65.8 M walk nodes, 68.4 M edges, largest
  component 57.0 M nodes), ready ~44 s after start, ~17.5 GB RSS idle.
- Tests: `python3 -m unittest discover -s scripts/tests` (both catalogs,
  compose files up to date, `docker compose config` of both files),
  `cd web && npm test`, `npm run lint`, `tsc -b`. The streaming change in
  `clip-gtfs.py` gives byte-identical output (Trenitalia and STA clipped with
  the old and the new script).

Sample open-feed plans, departure Thursday 2026-12-03 08:00 (`max_itineraries`
3, all HTTP 200, 0.1 to 1 s; first itinerary shown):

| from | to | itinerary |
| --- | --- | --- |
| Milano Centrale | Roma Termini | Italo 08:15 to 11:25 (or Trenitalia FR 08:30 to 11:41) |
| Torino Porta Nuova | Genova Brignole | Trenitalia RV 08:30 to 10:39 |
| Firenze Duomo | Siena Piazza del Campo | Autolinee Toscane C4, 131, 130; 08:01 to 10:00 |
| Bari Centrale | Lecce Piazza Sant'Oronzo | Trenitalia RV 08:02 to 09:45, SGM Lecce bus |
| Cagliari Piazza Matteotti | Sassari Piazza d'Italia | Trenitalia REG via Ozieri Chilivani, 08:33 to 11:49 |
| Venezia Piazzale Roma | Bologna Piazza Maggiore | Trenitalia RV, FR Mestre 08:34 to Bologna 09:49, TPER bus 27 |
| Reggio Calabria | Cosenza | Calabria bus, Trenitalia FR to Lamezia, Calabria buses; 08:22 to 11:46 |
| Pescara Centrale | Ancona | Trenitalia FR 08:02 to 09:22 |
| Domodossola | Santa Maria Maggiore | Vigezzina (swiss-crossborder, line 72) 08:26 to 09:11 |
| Tirano | Sondrio | Trenord RE8 08:08 to 08:39 |
| Como San Giovanni | Varese | Trenord S40 08:36 to 09:24 |
| Milano Duomo | Roma Colosseo | none (over the 3 h window, see Limits) |
| Bolzano | Trieste | none (over the 3 h window) |

The web app on the Italy stack shows `Italia: 44 reti`, all 44 open networks
in the legend, and plans Mestre stazione to Padova stazione (Italo, Trenitalia
RV and FR, STA EC) from the example buttons. Warnings seen on 2026-12-03:
`actv-aut` is out of range because the ACTV file published that day starts on
2026-12-04.

### After the plan tunables (2026-12-02)

Same box, same data, same day, core rebuilt with the new defaults (5
transfers instead of 4, walking transfers 1 km instead of 500 m and 600 m
between graphs) and the request fields `search_window_s` and `max_access_m`.

- Core ready in ~39 s; RSS when ready ~17.6 GB, as before.
- Plans, departure Thursday 2026-12-03 08:00, `max_itineraries` 3, median
  `total_ms` of 3 runs after one warm-up, with `graph_calls` / `rounds`.
  "old" is the previous build with its defaults (3 h window):

| from | to | old | new, 3 h | new, 6 h | new, 12 h |
| --- | --- | --- | --- | --- | --- |
| Mestre stazione | Padova stazione | 424 ms (first request, 23 / 3) | 82 ms (23 / 3) | 130 ms | 107 ms |
| Venezia Piazzale Roma | Bologna Piazza Maggiore | 192 ms (56 / 5) | 155 ms (55 / 5) | 308 ms | 531 ms |
| Torino Porta Nuova | Genova Brignole | 205 ms (56 / 5) | 148 ms (57 / 6) | 269 ms | 340 ms |
| Firenze Duomo | Siena Piazza del Campo | 184 ms (15 / 5) | 159 ms (18 / 6) | 285 ms | 350 ms |
| Bari Centrale | Lecce Sant'Oronzo | 80 ms (38 / 5) | 63 ms (33 / 4) | 137 ms | 160 ms |
| Milano Centrale | Roma Termini | 333 ms (151 / 5) | 371 ms (154 / 6) | 597 ms | 744 ms |
| Milano Duomo | Roma Colosseo | 247 ms, none (151 / 5) | 243 ms, none (172 / 6) | 810 ms, 08:01 to 11:36, 2 changes | 1 222 ms |
| Bolzano station | Trieste station | 145 ms (64 / 5) | 134 ms (62 / 6) | 421 ms | 517 ms |
| Trento centre | Roma centre | 115 ms, none (117 / 5) | 137 ms, none (147 / 6) | 837 ms, 08:00 to 14:31, 5 changes | 1 199 ms |

  The old build had part of its memory swapped out when measured, so its
  column is slower than it should be (the first row most of all). With the
  default window the new defaults cost nothing visible: the same first
  itineraries, up to 26 % more graph calls on the longest pairs. A 6 h
  window finds the two journeys the 3 h window misses and takes 0.1 to 0.8 s;
  12 h takes up to 1.2 s. No graph call timed out (the only warning is
  `actv-aut` out of range).
- `max_access_m` 5000 with the 3 h window: 71 to 497 ms on the same pairs.
  Milano Duomo to Roma Colosseo is then found with the default window (08:01
  to 11:50, 1 change, walking to a farther station).
- Memory while planning: every thread that runs a walk search keeps a search
  space sized for the whole street graph (two 4-byte arrays per node, 526 MB
  here) until the thread ends. The first plans after 100 s without requests
  ran with 10 more threads (45 to 55) and the data segment went from 19.1 GB
  to 24.3 GB, back to 19.1 GB 15 s later (probably the blocking threads
  started to reopen the graph connections, not verified). The benchmark right
  after the restart peaked at 28.1 GB RSS. The mechanism is older than these
  changes (`core/src/walk.rs` is untouched; the old build peaked at 18.3 GB
  after an hour of lighter use): budget about 28 GB for the core, not
  17.5 GB.

## Limits

- The core fetches trips for a window after the departure: 3 h by default,
  up to 12 h with the request field `search_window_s` (contract 3.3). With
  the default, journeys longer than about 3 h find no itinerary: Milano
  Duomo to Roma Colosseo or Bolzano to Trieste answered 200 with no
  itinerary (measured above, before the field existed), while Milano
  Centrale to Roma Termini (3 h 10 min door to door, Italo 08:15 to 11:25)
  works. Italy-wide distances make the default visible.
- Access and egress walks default to 1 km (`max_access_m`, up to 5 km per
  request), so places far from any stop of
  a loaded feed (for example most of Abruzzo, Molise, Umbria and Basilicata,
  which publish no open, credential-free GTFS) get only rail or BlaBlaCar Bus
  itineraries, if any.
- Many feeds have short or rolling calendars (Autolinee Toscane three weeks,
  AMTAB, Agenzia TPL files ending in December,
  Trenord and STA ending with the 2026-12-13 timetable change). Re-run
  `FORCE=1 CATALOG=feeds/italy.json scripts/fetch-data.sh` before testing on
  later dates. Feeds whose URL names a file or a period (Agenzia TPL shares,
  Liguria, Palermo, and the Swiss permalink, which names the timetable year)
  need a catalog update when the publisher posts a new one: after the
  2026-12-13 timetable change set `swiss-crossborder` to
  `https://data.opentransportdata.swiss/en/dataset/timetable-2027-gtfs2020/permalink`
  (already published).
- The core holds ~17.5 GB for the whole-Italy walk network and 102 244 stops
  across the 44 open feeds, compared with 2.33 GB for the nord-est. A smaller
  machine can use `REGION_WALK=cells` (walk network only around the stops, see
  [northeast-feeds.md](northeast-feeds.md#street-network)); it was not
  measured for Italy.
