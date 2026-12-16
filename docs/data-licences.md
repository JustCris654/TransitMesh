# Licenze e attribuzioni dei dati

Il codice di questa repository è rilasciato sotto [GNU General Public License v3.0 (GPL-3.0)](../LICENSE). Tale licenza copre esclusivamente il codice sorgente: i dati cartografici (OpenStreetMap ODbL 1.0) e i feed GTFS open scaricati tramite gli script mantengono ciascuno la propria licenza open e i propri obblighi di attribuzione.

## Dati cartografici (OpenStreetMap)

- **Fonte:** estratti [OpenStreetMap](https://www.openstreetmap.org/) (via [Geofabrik](https://download.geofabrik.de/) o mirror compatibili).
- **Licenza:** [Open Database License (ODbL) 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
- **Attribuzione richiesta:** `© OpenStreetMap contributors` (riportata automaticamente dal core in `GET /info` e mostrata sulla mappa dall'app web).

## Feed di trasporto pubblico (GTFS)

Ogni istanza `tm-graph` dichiara i metadati di licenza e la riga di attribuzione del proprio feed in `GET /v1/feed`, propagati dal core in `GET /info` e mostrati nel frontend.

I cataloghi dei feed e le relative analisi dettagliate sono documentati in:

- [`feeds/catalog.json`](../feeds/catalog.json) e [`docs/northeast-feeds.md`](northeast-feeds.md) (stack nord-est: 10 feed open);
- [`feeds/italy.json`](../feeds/italy.json) e [`docs/italy-feeds.md`](italy-feeds.md) (stack Italia completa: 44 feed open).

### Tabella licenze (catalogo `feeds/catalog.json`)

| id | operatore | area | uso | licenza / termini |
| --- | --- | --- | --- | --- |
| `actv-aut` | ACTV S.p.A. (gruppo AVM) | Venezia, Mestre, Lido, Chioggia e Riviera del Brenta | open | [IODL 2.0 / CC BY (Regolamento open data Comune di Venezia, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |
| `mom-treviso` | MOM Mobilità di Marca S.p.A. | Provincia di Treviso | open | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `trenitalia-veneto` | Trenitalia S.p.A. (GTFS da `deryclem/trenitalia-gtfs` su NeTEx CCISS NAP) | Rete ferroviaria nazionale ritagliata sull'estratto | open | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| `actv-nav` | ACTV S.p.A. (gruppo AVM) | Laguna di Venezia (vaporetti e motonavi) | open | [IODL 2.0 / CC BY (Regolamento open data Comune di Venezia, art. 6)](https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf) |
| `tt-urbano` | Trentino trasporti S.p.A. | Reti urbane di Trento, Rovereto e Pergine Valsugana | open | [CC BY 4.0](https://www.trentinotrasporti.it/it/opendata-it) |
| `tt-extra` | Trentino trasporti S.p.A. | Extraurbano provinciale e ferrovia Trento-Malè-Mezzana | open | [CC BY 4.0](https://www.trentinotrasporti.it/it/opendata-it) |
| `sta` | STA Strutture Trasporto Alto Adige / altoadigemobilità | Alto Adige / Südtirol (incl. linee transfrontaliere Tirolo) | open | [CC0 1.0](https://gtfs.api.opendatahub.com/v1/dataset) |
| `tper-bo` | TPER S.p.A. | Bologna urbano e provinciale | open | [CC BY 3.0 IT](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-fe` | TPER S.p.A. | Ferrara urbano e provinciale | open | [CC BY 3.0 IT](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |
| `tper-mx` | TPER S.p.A. (Marconi Express) | People mover Bologna Centrale FS – Aeroporto | open | [CC BY 3.0 IT](https://solweb.tper.it/web/tools/open-data/open-data.aspx) |

### Righe di attribuzione dei feed open (catalogo `feeds/catalog.json`)

- `actv-aut`: Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia
- `mom-treviso`: Dati trasporto pubblico: MOM Mobilità di Marca S.p.A. (CC BY 4.0)
- `trenitalia-veneto`: Dati ferroviari: Trenitalia S.p.A. / CCISS MMTIS, GTFS by deryclem/trenitalia-gtfs (CC BY 4.0)
- `actv-nav`: Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia
- `tt-urbano`: Dati trasporto pubblico: Trentino trasporti S.p.A. (CC BY 4.0)
- `tt-extra`: Dati trasporto pubblico: Trentino trasporti S.p.A. (CC BY 4.0)
- `sta`: Dati trasporto pubblico: STA - Strutture Trasporto Alto Adige, via Open Data Hub (CC0)
- `tper-bo`: Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)
- `tper-fe`: Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)
- `tper-mx`: Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)

Per le licenze e le attribuzioni di tutti i feed dello stack nazionale completo, consultare [`docs/italy-feeds.md`](italy-feeds.md).
