# Data licences and attributions

The source code in this repository is released under the [GNU General Public License v3.0 (GPL-3.0)](../LICENSE). That licence covers the source code only: the map data (OpenStreetMap ODbL 1.0) and the open GTFS feeds downloaded by the scripts each keep their own open licence and attribution requirements. If you run TransitMesh for others, or publish a picture of it, show the credits below.

## Map data (OpenStreetMap)

- **Source:** [OpenStreetMap](https://www.openstreetmap.org/) extracts (via [Geofabrik](https://download.geofabrik.de/) or compatible mirrors).
- **Licence:** [Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
- **Required attribution:** `© OpenStreetMap contributors` (reported automatically by the core in `GET /info` and shown on the map in the web app).
- **Used for:** the streets, the boundaries of the Italian municipalities (`data/osm/boundaries.osm.pbf`) and the parking places for bicycles and cars (`data/osm/parking.osm.pbf`), all cut out of the same extract by `scripts/fetch-data.sh`.

## Public transport feeds (GTFS)

Every `tm-graph` has the licence and the attribution of its feed in `GET /v1/feed`. The core passes them on in `GET /info` and `GetInfo`, and the web app shows them.

These are the feeds of [`feeds/catalog.json`](../feeds/catalog.json) (the first ten rows, north-east Italy) and of [`feeds/italy.json`](../feeds/italy.json) (all rows but `trenitalia-veneto`, which is `trenitalia` there). All are open data that can be downloaded without credentials. [Feeds](feeds.md) says how they were chosen; the `skipped` list of each catalog has the ones left out, with the reason.

| id | operator | area | licence or terms | stated at |
| --- | --- | --- | --- | --- |
| `actv-aut` | ACTV S.p.A. (AVM group) | Venice, Mestre, Lido, Chioggia and Riviera del Brenta | [IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |  |
| `mom-treviso` | MOM Mobilità di Marca S.p.A. | Province of Treviso | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [Transitland Atlas](https://github.com/transitland/transitland-atlas) |
| `trenitalia-veneto` | Trenitalia S.p.A. (GTFS by `deryclem/trenitalia-gtfs` from CCISS NAP NeTEx) | National rail network clipped to the extract | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |  |
| `actv-nav` | ACTV S.p.A. (AVM group) | Venice Lagoon (vaporetti and motorboats) | [IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |  |
| `tt-urbano` | Trentino trasporti S.p.A. | Urban networks of Trento, Rovereto and Pergine Valsugana | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [trentinotrasporti.it](https://www.trentinotrasporti.it/it/opendata-it) |
| `tt-extra` | Trentino trasporti S.p.A. | Provincial extra-urban buses and Trento-Malè-Mezzana railway | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [trentinotrasporti.it](https://www.trentinotrasporti.it/it/opendata-it) |
| `sta` | STA Strutture Trasporto Alto Adige / altoadigemobilità (incl. SASA urban buses, SAD and Trenitalia regional trains, funiculars) | Alto Adige / Südtirol (incl. cross-border lines to Tyrol) | [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/) | [gtfs.api.opendatahub.com](https://gtfs.api.opendatahub.com/v1/dataset) |
| `tper-bo` | TPER S.p.A. | Bologna urban and provincial | [CC BY 3.0 IT (Creative Commons Attribuzione 3.0 Italia)](https://creativecommons.org/licenses/by/3.0/it/) | [solweb.tper.it](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-fe` | TPER S.p.A. | Ferrara urban and provincial | [CC BY 3.0 IT (Creative Commons Attribuzione 3.0 Italia)](https://creativecommons.org/licenses/by/3.0/it/) | [solweb.tper.it](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-mx` | TPER S.p.A. (Marconi Express) | Bologna Centrale FS – Airport people mover | [CC BY 3.0 IT (Creative Commons Attribuzione 3.0 Italia)](https://creativecommons.org/licenses/by/3.0/it/) | [solweb.tper.it](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `trenitalia` | Trenitalia S.p.A. (GTFS by deryclem/trenitalia-gtfs from the CCISS NAP NeTEx) | Trenitalia national rail (regional, intercity, high speed), clipped to the Italy extract | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |  |
| `italo` | Italo - Nuovo Trasporto Viaggiatori (GTFS by deryclem) | Italo high-speed rail and ItaloBus, national | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [github.com](https://github.com/deryclem/italo-gtfs) |
| `trenord` | Trenord S.r.l. (Regione Lombardia) | Lombardy regional rail, suburban S lines, Malpensa Express | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.lombardia.it](https://www.dati.lombardia.it/) |
| `atm-milano` | ATM Milano (Comune di Milano / AMAT) | Milano metro, tram, bus and the ATM interurban lines | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.comune.milano.it](https://dati.comune.milano.it/dataset/ds929-orari-del-trasporto-pubblico-locale-nel-comune-di-milano-in-formato-gtfs) |
| `airpullman` | Airpullman S.p.A. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | Monza and Brianza buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [agenziatpl.it](https://www.agenziatpl.it/open-data/gtfs) |
| `movibus` | Movibus S.r.l. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | North-west Milan province buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [agenziatpl.it](https://www.agenziatpl.it/open-data/gtfs) |
| `net` | NET Nord Est Trasporti S.r.l. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | North-east Milan province buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [agenziatpl.it](https://www.agenziatpl.it/open-data/gtfs) |
| `stav` | STAV S.p.A. (Agenzia TPL Milano, Monza Brianza, Lodi, Pavia) | Milano - Vigevano / Pavia area buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [agenziatpl.it](https://www.agenziatpl.it/open-data/gtfs) |
| `piemonte-amc` | Regione Piemonte / 5T (AMC Casale Monferrato) | Casale Monferrato buses (Piemonte) | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.piemonte.it](https://www.dati.piemonte.it/) |
| `amt-genova` | AMT Genova S.p.A. (Comune di Genova) | Genova urban buses, metro, funiculars, lifts, Navebus | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.comune.genova.it](https://dati.comune.genova.it/) |
| `autolinee-toscane` | Autolinee Toscane S.p.A. (Regione Toscana) | Tuscany regional bus network (all urban and extra-urban lots) | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |  |
| `tft` | TFT Trasporto Ferroviario Toscano (Regione Toscana) | Arezzo - Sinalunga and Arezzo - Stia railways | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |  |
| `toremar` | Toremar Toscana Regionale Marittima (Regione Toscana) | Ferries to Elba, Capraia, Giglio, Gorgona | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |  |
| `gest` | GEST S.p.A. (Regione Toscana) | Firenze tramway (T1, T2) | [CC BY (Regione Toscana open data)](https://dati.toscana.it/dataset/8bb8f8fe-fe7d-41d0-90dc-49f2456180d1) |  |
| `roma` | Roma Servizi per la Mobilita (ATAC, Roma TPL, Trenitalia urban lines) | Roma metro, tram, bus, urban rail | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.comune.roma.it](https://dati.comune.roma.it/catalog/dataset/a7dadb4a-66ae-4eff-8ded-a102064702ba) |
| `calabria` | Regione Calabria (CORE, regional bus operators) | Calabria regional and urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.regione.calabria.it](https://dati.regione.calabria.it/opendata/dataset/07d67f06-f0ee-4749-9668-1974fc83fab6) |
| `amtab` | AMTAB S.p.A. (Bari) | Bari urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [opendata.comune.bari.it](https://opendata.comune.bari.it/dataset/1692384a-748f-47f6-b372-42cca9eaeba0) |
| `stp-brindisi` | STP Brindisi S.p.A. | Brindisi province extra-urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [stpbrindisi.it](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `stp-brindisi-urbano` | STP Brindisi S.p.A. | Brindisi urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [stpbrindisi.it](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `stp-francavilla` | STP Brindisi S.p.A. | Francavilla Fontana urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [stpbrindisi.it](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `stp-ostuni` | STP Brindisi S.p.A. | Ostuni urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [stpbrindisi.it](https://www.stpbrindisi.it/index.php/linee-e-orari/open-data) |
| `sgm-lecce` | SGM S.p.A. (Lecce) | Lecce urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.gov.it](https://www.dati.gov.it/) |
| `cerignola` | STC Societa Trasporti Cerignola (Comune di Cerignola) | Cerignola urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [github.com](https://github.com/Comune-di-Cerignola/trasporti-gtfs) |
| `atm-messina` | ATM S.p.A. Messina | Messina tram and buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [dati.comune.messina.it](https://dati.comune.messina.it/) |
| `arst` | ARST S.p.A. Trasporti Regionali della Sardegna | Sardinia regional buses, metro Cagliari and Sassari, rail | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [sardegnamobilita.it](https://www.sardegnamobilita.it/open-data) |
| `ctm-cagliari` | CTM S.p.A. Cagliari | Cagliari metropolitan buses and trolleybuses | [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) | [ctmcagliari.it](https://www.ctmcagliari.it/opendata/) |
| `aspo-olbia` | ASPO S.p.A. Olbia | Olbia urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [sardegnamobilita.it](https://www.sardegnamobilita.it/open-data) |
| `atp-nuoro` | ATP Nuoro | Nuoro urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [sardegnamobilita.it](https://www.sardegnamobilita.it/open-data) |
| `atp-sassari` | ATP Sassari | Sassari urban buses | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [sardegnamobilita.it](https://www.sardegnamobilita.it/open-data) |
| `sardegna-mare` | Regione Sardegna (Delcomar, Maddalena Lines) | Ferries to the minor islands of Sardinia | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [sardegnamobilita.it](https://www.sardegnamobilita.it/open-data) |
| `sardegna-privati` | Regione Sardegna (private licensed bus operators) | Sardinia private regional bus lines | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) | [sardegnamobilita.it](https://www.sardegnamobilita.it/open-data) |
| `amts` | AMTS Catania S.p.A. | Catania urban buses, BRT and Alibus | [IODL 2.0](https://www.dati.gov.it/iodl/2.0/) | [amts.ct.it](https://www.amts.ct.it/open-data) |
| `blablacar-bus` | BlaBlaCar Bus (Comuto) | European coaches, clipped to Italy (Milano, Torino, Venezia, Bologna, Firenze, Genova, Bari...) | [ODbL](https://opendatacommons.org/licenses/odbl/1-0/) | [data.gouv.fr](https://www.data.gouv.fr/datasets/blablacar-bus-horaires-theoriques-et-temps-reel-du-reseau-europeen) |
| `trenitalia-france` | Trenitalia France | Paris - Lyon - Torino - Milano Frecciarossa, clipped to Italy | [Licence Ouverte 2.0](https://www.etalab.gouv.fr/licence-ouverte-open-licence/) | [data.gouv.fr](https://www.data.gouv.fr/datasets/horaires-des-trains-trenitalia-france) |
| `swiss-crossborder` | Swiss operators via opentransportdata.swiss (SBB, TILO, RhB, FART, PostAuto, lake ferries) | Swiss lines into Italy, clipped to the Italy polygon (Tirano, Domodossola and the Vigezzina, Como, Varese, Luino, Malpensa, Chiavenna, Campione, Lake Lugano and Lake Maggiore) | [opentransportdata.swiss terms of use (open data, cite the source)](https://opentransportdata.swiss/en/terms-of-use/) |  |

### What is changed

`scripts/feeds.py` changes some of these files before they are used. Then the credit that clients get ends with `, con modifiche`, as CC BY asks.

- **Cut to the area** ([what a cut does](feeds.md#what-a-cut-does)): `trenitalia-veneto`, `tt-extra`, `sta`, `tper-bo` and `tper-fe` in `feeds/catalog.json`; `trenitalia`, `sta`, `trenord`, `piemonte-amc`, `blablacar-bus`, `trenitalia-france` and `swiss-crossborder` in `feeds/italy.json`.
- **Bicycles**: whether a line takes them (`bikes_allowed`) is written by this project into `trenitalia-veneto`, `trenitalia`, `actv-nav`, `tt-extra`, `sta`, `italo`, `atm-milano`, `amt-genova`, `roma` and `arst`, from the page of the operator that the `source_url` of each [rule](feeds.md#bicycles-on-board) names. The publisher of the timetable says nothing about it, or something else.

### Attribution strings

The exact `attribution` of each feed in the catalogs, without that addition:

- `actv-aut`: `Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia`
- `mom-treviso`: `Dati trasporto pubblico: MOM Mobilità di Marca S.p.A. (CC BY 4.0)`
- `trenitalia-veneto`: `Dati ferroviari: Trenitalia S.p.A. / CCISS MMTIS, GTFS by deryclem/trenitalia-gtfs (CC BY 4.0)`
- `actv-nav`: `Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia`
- `tt-urbano`: `Dati trasporto pubblico: Trentino trasporti S.p.A. (CC BY 4.0)`
- `tt-extra`: `Dati trasporto pubblico: Trentino trasporti S.p.A. (CC BY 4.0)`
- `sta`: `Dati trasporto pubblico: STA - Strutture Trasporto Alto Adige, via Open Data Hub (CC0)`
- `tper-bo`: `Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)`
- `tper-fe`: `Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)`
- `tper-mx`: `Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)`
- `trenitalia`: `Dati ferroviari: Trenitalia S.p.A. / CCISS MMTIS, GTFS by deryclem/trenitalia-gtfs (CC BY 4.0)`
- `italo`: `Dati: Italo - Nuovo Trasporto Viaggiatori S.p.A. via NAP/CCISS, GTFS by deryclem/italo-gtfs (CC BY 4.0)`
- `trenord`: `Dati: Regione Lombardia, Orario Ferroviario Regionale (Trenord) (CC BY 4.0)`
- `atm-milano`: `Dati: Comune di Milano / ATM S.p.A. (CC BY 4.0)`
- `airpullman`: `Dati: Agenzia TPL bacino Milano, Monza e Brianza, Lodi e Pavia / Airpullman S.p.A. (CC BY 4.0)`
- `movibus`: `Dati: Agenzia TPL bacino Milano, Monza e Brianza, Lodi e Pavia / Movibus S.r.l. (CC BY 4.0)`
- `net`: `Dati: Agenzia TPL bacino Milano, Monza e Brianza, Lodi e Pavia / NET Nord Est Trasporti (CC BY 4.0)`
- `stav`: `Dati: Agenzia TPL bacino Milano, Monza e Brianza, Lodi e Pavia / STAV S.p.A. (CC BY 4.0)`
- `piemonte-amc`: `Dati: Regione Piemonte, AMP, CSI Piemonte, 5T (CC BY 4.0)`
- `amt-genova`: `Dati: AMT Genova S.p.A. / Comune di Genova (CC BY 4.0)`
- `autolinee-toscane`: `Dati: Regione Toscana / Autolinee Toscane S.p.A. (CC BY)`
- `tft`: `Dati: Regione Toscana / TFT S.p.A. (CC BY)`
- `toremar`: `Dati: Regione Toscana / Toremar S.p.A. (CC BY)`
- `gest`: `Dati: Regione Toscana / GEST S.p.A. (CC BY)`
- `roma`: `Dati: Roma Servizi per la Mobilita / Roma Capitale (CC BY 4.0)`
- `calabria`: `Dati: Regione Calabria (CC BY 4.0)`
- `amtab`: `Dati: AMTAB S.p.A. / Comune di Bari (CC BY 4.0)`
- `stp-brindisi`: `Dati: STP Brindisi S.p.A. (CC BY 4.0)`
- `stp-brindisi-urbano`: `Dati: STP Brindisi S.p.A. (CC BY 4.0)`
- `stp-francavilla`: `Dati: STP Brindisi S.p.A. (CC BY 4.0)`
- `stp-ostuni`: `Dati: STP Brindisi S.p.A. (CC BY 4.0)`
- `sgm-lecce`: `Dati: SGM S.p.A. / Regione Puglia (CC BY 4.0)`
- `cerignola`: `Dati: Comune di Cerignola (CC BY 4.0)`
- `atm-messina`: `Dati: ATM S.p.A. Messina / Comune di Messina (CC BY 4.0)`
- `arst`: `Dati: ARST S.p.A. / Regione Sardegna (CC BY 4.0)`
- `ctm-cagliari`: `Dati: CTM S.p.A. Cagliari (CC BY 3.0)`
- `aspo-olbia`: `Dati: ASPO S.p.A. / Regione Sardegna (CC BY 4.0)`
- `atp-nuoro`: `Dati: ATP Nuoro / Regione Sardegna (CC BY 4.0)`
- `atp-sassari`: `Dati: ATP Sassari / Regione Sardegna (CC BY 4.0)`
- `sardegna-mare`: `Dati: Regione Sardegna (CC BY 4.0)`
- `sardegna-privati`: `Dati: Regione Sardegna (CC BY 4.0)`
- `amts`: `Dati: AMTS Catania S.p.A. (IODL 2.0)`
- `blablacar-bus`: `Dati: BlaBlaCar Bus via data.gouv.fr (ODbL)`
- `trenitalia-france`: `Dati: Trenitalia France via data.gouv.fr (Licence Ouverte 2.0)`
- `swiss-crossborder`: `Dati: opentransportdata.swiss (Swiss national timetable)`

### Real-time sources

The `realtime` list of a feed in the catalogs names the GTFS Realtime sources that its publisher offers without credentials, under the licence and with the attribution of the feed (checked on 2026-12-23):

| id | sources | where the publisher offers them |
| --- | --- | --- |
| `actv-aut`, `actv-nav` | trip updates, vehicle positions | "Open Data Real Time" in the [ACTV data catalogue](https://actv.avmspa.it/it/content/catalogo-dei-dati-metadati-e-banche-dati-actv), next to the GTFS files |
| `roma` | trip updates, vehicle positions | Two resources of the [Roma Capitale dataset](https://dati.comune.roma.it/catalog/dataset/a7dadb4a-66ae-4eff-8ded-a102064702ba) (CC BY 4.0) that also has the GTFS file |

Not in the catalogs: the service alerts of Rome, which the operator publishes but the dataset with the licence does not have; the real-time server of Cerignola, which the open-data page of the municipality does not name; and the BusOne proxies, which are for non-commercial use only.

## Shared vehicles (GBFS)

The core reads the systems of [`feeds/sharing.json`](../feeds/sharing.json) live and forwards licence and attribution of each in `SharingService.ListSharingSystems`. No request carries credentials. Checked on 2026-12-23.

| id | operator | area | licence / terms |
| --- | --- | --- | --- |
| `nextbike-gorizia` | Nomago d.o.o. | Gorizia | CC0 1.0 (`license_id` in the feed) |
| `odh-merano` | Comune di Merano | Merano | [CC0 (dataset list of the Open Data Hub)](https://gbfs.api.opendatahub.com/v1/dataset) |
| `nextbike-bergamo` | nextbike GmbH | Bergamo | CC0 1.0 (`license_id` in the feed) |
| `cooltra-torino` | Cooltra | Turin | CC0 1.0: the feed names no licence, which [GBFS 3.0](https://github.com/MobilityData/gbfs/blob/v3.0/gbfs.md#system_informationjson) defines as CC0 |
| `nextbike-senigallia` | TIER Mobility SE Filiale Italiana (nextbike) | Senigallia, Mondolfo | CC0 1.0 (`license_id` in the feed) |

Attribution strings:

- `nextbike-gorizia`: `Dati bike sharing: Nomago Bikes via nextbike (CC0)`
- `odh-merano`: `Dati bike sharing: Comune di Merano, via Open Data Hub (CC0)`
- `nextbike-bergamo`: `Dati bike sharing: nextbike Bergamo (CC0)`
- `cooltra-torino`: `Dati scooter sharing: Cooltra (CC0)`
- `nextbike-senigallia`: `Dati bike sharing: Fa.Mo.Se via nextbike (CC0)`

### Systems left out

| System | Area | Why |
| --- | --- | --- |
| Verona Bike, BikeMi (IGPDecaux) | Verona, Milan | The feeds work without credentials (`https://gbfs.urbansharing.com/bikeverona.it/gbfs.json`, `.../bikemi.com/gbfs.json`) and the operator lists them on an "Open Data" page, but neither the feeds (GBFS 2.3) nor the page name a licence. |
| RideMovi | Padua, Bologna, Venice, Florence, Milan, Turin, Rome | The discovery document is public, the data asks for credentials (401). |
| BIT Mobility | Every city tried, among them Venice, Verona, Padua, Vicenza, Treviso, Trento and Bologna | Asks for credentials (401). |
| Voi | Italy | Asks for credentials (401). |
| Dott (and TIER) | 36 Italian cities tried | No public feed for Italy (404); it has them for other countries. |
| Bolzano, Papin (Open Data Hub) | Bolzano, Val Pusteria | CC0, but the feeds listed no station when checked: `https://gbfs.otp.opendatahub.com/bz/2.1/gbfs.json`, `.../papin/2.1/gbfs.json`. |
| Carsharing Südtirol (Open Data Hub) | Alto Adige | The published address answers 404. |
| Nova Gorica (nextbike) | Slovenia | Outside Italy. |
| Bird | Florence, Milan, Rome | Own licence agreement (of 25 September 2018), not an open licence; no vehicles in Florence and Milan. |
| Lime | Bari, Naples | 404, and its own terms. |
| Cooltra | Milan, Rome | The feeds work but listed no vehicle. |
| Zeus | Anzio, Augusta, Mazara del Vallo | No licence named (GBFS 2.2). |
| Amicarnapoli | Naples | 404. |

## Data in this documentation

- The example of [the guide](index.md) and of [Examples](examples.md) uses the timetables of the [Administration des transports publics](https://data.public.lu/fr/datasets/horaires-et-arrets-des-transport-publics-gtfs/) of Luxembourg, GTFS under CC BY 4.0 and [NeTEx](https://data.public.lu/fr/datasets/horaires-et-arrets-des-transport-publics-netex/) under CC0, and streets of OpenStreetMap.
- The recorded plans in [A plan in motion](internals/plan-in-motion.md) hold stops, lines and times of ten feeds: `actv-aut`, `mom-treviso`, `trenitalia`, `actv-nav`, `tt-urbano`, `tt-extra`, `sta`, `tper-bo`, `tper-fe` and `tper-mx`. Their walks follow streets of OpenStreetMap.
