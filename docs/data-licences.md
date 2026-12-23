# Data licences and attributions

The source code in this repository is released under the [GNU General Public License v3.0 (GPL-3.0)](../LICENSE). That licence covers the source code only: the map data (OpenStreetMap ODbL 1.0) and the open GTFS feeds downloaded by the scripts each keep their own open licence and attribution requirements.

## Map data (OpenStreetMap)

- **Source:** [OpenStreetMap](https://www.openstreetmap.org/) extracts (via [Geofabrik](https://download.geofabrik.de/) or compatible mirrors).
- **Licence:** [Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
- **Required attribution:** `© OpenStreetMap contributors` (reported automatically by the core in `GET /info` and shown on the map in the web app).
- **Used for:** the streets, and the boundaries of the Italian municipalities (`data/osm/boundaries.osm.pbf`), cut out of the same extract by `scripts/fetch-data.sh`.

## Public transit feeds (GTFS)

Each `tm-graph` instance exposes its feed's licence metadata and attribution string in `GET /v1/feed`. The core forwards these in `GET /info`, and the frontend displays them.

The feed catalogs and detailed reviews are documented in:

- [`feeds/catalog.json`](../feeds/catalog.json) and [`docs/northeast-feeds.md`](northeast-feeds.md) (`nord-est` stack: 10 open feeds)
- [`feeds/italy.json`](../feeds/italy.json) and [`docs/italy-feeds.md`](italy-feeds.md) (full Italy stack: 44 open feeds)

### Licence table (`feeds/catalog.json`)

| id | operator | area | usage | licence / terms |
| --- | --- | --- | --- | --- |
| `actv-aut` | ACTV S.p.A. (AVM group) | Venice, Mestre, Lido, Chioggia and Riviera del Brenta | open | [IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |
| `mom-treviso` | MOM Mobilità di Marca S.p.A. | Province of Treviso | open | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `trenitalia-veneto` | Trenitalia S.p.A. (GTFS by `deryclem/trenitalia-gtfs` from CCISS NAP NeTEx) | National rail network clipped to the extract | open | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `actv-nav` | ACTV S.p.A. (AVM group) | Venice Lagoon (vaporetti and motorboats) | open | [IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |
| `tt-urbano` | Trentino trasporti S.p.A. | Urban networks of Trento, Rovereto and Pergine Valsugana | open | [CC BY 4.0](https://www.trentinotrasporti.it/it/opendata-it) |
| `tt-extra` | Trentino trasporti S.p.A. | Provincial extra-urban buses and Trento-Malè-Mezzana railway | open | [CC BY 4.0](https://www.trentinotrasporti.it/it/opendata-it) |
| `sta` | STA Strutture Trasporto Alto Adige / altoadigemobilità | Alto Adige / Südtirol (incl. cross-border lines to Tyrol) | open | [CC0 1.0](https://gtfs.api.opendatahub.com/v1/dataset) |
| `tper-bo` | TPER S.p.A. | Bologna urban and provincial | open | [CC BY 3.0 IT](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-fe` | TPER S.p.A. | Ferrara urban and provincial | open | [CC BY 3.0 IT](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-mx` | TPER S.p.A. (Marconi Express) | Bologna Centrale FS – Airport people mover | open | [CC BY 3.0 IT](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |

### Attribution strings for open feeds (`feeds/catalog.json`)

These are the exact `attribution` strings configured in `feeds/catalog.json` and returned by `GET /v1/feed` and `GET /info`:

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

For licences and attributions across all feeds in the full national stack, see [`docs/italy-feeds.md`](italy-feeds.md).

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
| Bird | Florence, Milan, Rome | [Own licence agreement](https://www.bird.co/wp-content/uploads/2019/03/GBFS-Data-License-Agreement-2018-09-25.pdf), not an open licence; no vehicles in Florence and Milan. |
| Lime | Bari, Naples | 404, and its own terms. |
| Cooltra | Milan, Rome | The feeds work but listed no vehicle. |
| Zeus | Anzio, Augusta, Mazara del Vallo | No licence named (GBFS 2.2). |
| Amicarnapoli | Naples | 404. |
