# Data licences and attributions

The source code in this repository is released under the [GNU General Public License v3.0 (GPL-3.0)](../LICENSE). That licence covers the source code only: the map data (OpenStreetMap ODbL 1.0) and the open GTFS feeds downloaded by the scripts each keep their own open licence and attribution requirements.

## Map data (OpenStreetMap)

- **Source:** [OpenStreetMap](https://www.openstreetmap.org/) extracts (via [Geofabrik](https://download.geofabrik.de/) or compatible mirrors).
- **Licence:** [Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
- **Required attribution:** `© OpenStreetMap contributors` (reported automatically by the core in `GET /info` and shown on the map in the web app).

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
