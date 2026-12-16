# TransitMesh

**TransitMesh** è un prototipo di *journey planner* multimodale e interregionale scritto in Rust (con interfaccia web React + MapLibre), progettato attorno a un'idea semplice: **una sola ricerca di percorso su un numero arbitrario di reti di trasporto pubblico, senza confini né ricuciture (*stitching*) lato client, con aggiunta, aggiornamento e rimozione a caldo dei grafi a zero downtime**.

---

## Indice

- [Architettura](#architettura)
- [Punti di forza e Hot Reloading dei grafi](#punti-di-forza-e-hot-reloading-dei-grafi)
- [Cosa gira sul Core e quali dati possiede](#cosa-gira-sul-core-e-quali-dati-possiede)
- [Cosa gira sui Grafi e quali dati possiedono](#cosa-gira-sui-grafi-e-quali-dati-possiedono)
- [Cosa chiede il Core ai singoli Grafi](#cosa-chiede-il-core-ai-singoli-grafi)
- [Algoritmi utilizzati](#algoritmi-utilizzati)
- [Modello del tempo](#modello-del-tempo)
- [Struttura della repository](#struttura-della-repository)
- [Avvio e test](#avvio-e-test)
- [Limiti attuali](#limiti-attuali)
- [Documentazione tecnica](#documentazione-tecnica)
- [Licenza](#licenza)

---

## Architettura

A differenza dei planner monolitici (dove mappa stradale e tutti gli orari vengono fusi in un unico artefatto compilato offline) o delle architetture multi-router (dove ogni area esegue una propria ricerca isolata e il client tenta di cucire i risultati ai confini), TransitMesh separa in modo netto la **rete stradale + motore di ricerca** dai **dati di trasporto pubblico**:

```mermaid
flowchart TB
    web["<b>web</b><br/>React + TypeScript · MapLibre GL"]

    subgraph core["tm-core (Axum, :8080)"]
        osm["Rete pedonale OSM<br/>(Arc&lt;StreetGraph&gt;)"]
        stops["Aggancio fermate<br/>e trasbordi OSM"]
        reg["Registry + Rebuild Worker<br/>(hot swap atomico)"]
        raptor["Selezione grafi (corridoio + BFS)<br/>+ Motore RAPTOR distribuito"]
        osm ~~~ stops
        reg ~~~ raptor
    end

    subgraph graphs["Microservizi TPL (solo dati GTFS)"]
        g1["<b>tm-graph (:8081)</b><br/>1 dataset GTFS"]
        g2["<b>tm-graph (:8082)</b><br/>1 dataset GTFS"]
        gn["<b>tm-graph (:808N)</b><br/>1 dataset GTFS"]
    end

    web -->|"HTTP/JSON<br/>POST /plan · GET /info · GET /stops"| core
    core -->|"HTTP/JSON (/v1/*) in parallelo"| graphs
    graphs -.->|"POST · DELETE /admin/graphs"| core
```

La separazione delle responsabilità è rigida e verificata dal contratto tipizzato (`tm-contract`):

- **`tm-core`** possiede l'intera rete stradale pedonale (OpenStreetMap), collega tutte le fermate di tutti i grafi in un unico spazio di indici, precalcola i trasbordi pedonali intra-rete e inter-rete ed esegue un'unica ricerca **RAPTOR** su tutte le reti rilevanti. **Non legge mai file GTFS.**
- **`tm-graph`** è un microservizio leggero e stateless per la ricerca: carica in memoria **un solo dataset GTFS**, lo indicizza in pattern pronti per RAPTOR e risponde a query puntuali sui dati di trasporto. **Non possiede mappe stradali, non calcola trasbordi e non esegue ricerche di percorso.**
- **`tm-contract`** definisce i tipi Rust (`serde`) condivisi da entrambe le API; una suite di test (`contract/tests/doc_examples.rs`) verifica che ogni esempio JSON in [`docs/contracts.md`](docs/contracts.md) corrisponda esattamente ai tipi compilati.
- **`web/`** è l'interfaccia utente (React + MapLibre) che interroga esclusivamente `tm-core` (include anche una modalità mock offline).

---

## Punti di forza e Hot Reloading dei grafi

### 1. Hot reloading dei grafi a zero downtime (`/admin/graphs`)

Il punto di forza architetturale del sistema è la gestione **dinamica a caldo** del parco grafi, implementata con un modello a **generazioni immutabili e swap atomico** ([`core/src/registry.rs`](core/src/registry.rs), [`docs/graph-registration.md`](docs/graph-registration.md)):

```mermaid
sequenceDiagram
    participant G as tm-graph<br/>(nuovo o aggiornato)
    participant A as tm-core<br/>(handler /admin)
    participant W as tm-core<br/>(rebuild worker)

    Note over G: 1. Carica GTFS → /health = "ok"
    G->>A: POST /admin/graphs<br/>{ feed_id, url, feed_version }
    Note over A: 2. Verifica Bearer token (CT)<br/>GET {url}/v1/feed (sincrono)<br/>Check conflitti (409 se live)
    A->>W: 3. Aggiorna Registry + wake
    A-->>G: 202 { status: "pending" }

    Note over W: 4. Attesa coalesce (500 ms)<br/>5. Scarica snapshot solo dei<br/>grafi cambiati (in parallelo)<br/>6. Planner::build su thread bloccante<br/>(condivide StreetGraph)<br/>7. Swap atomico del Planner<br/>(graphs_version += 1)

    G->>A: POST /admin/graphs (heartbeat 30 s)
    A-->>G: 200 { status: "active" }

    Note over G: Su SIGINT / SIGTERM
    G->>A: DELETE /admin/graphs/{feed_id}
    A-->>G: 202 Accepted
    A->>W: Wake → ricostruzione senza il grafo
```

Le proprietà chiave di questo meccanismo sono:

- **Un unico percorso per quattro scenari operativi**:
  1. **Hot add**: un nuovo `tm-graph` avviato con `--register-url` si annuncia appena `/health` diventa `"ok"` e viene integrato nel planner senza riavviare il core.
  2. **Hot update degli orari**: riavviando un singolo `tm-graph` con un GTFS aggiornato, cambia il suo `feed_version` (hash SHA-256); alla registrazione successiva il core scarica i nuovi dati, aggiorna fermate/trasbordi e sostituisce la generazione senza toccare gli altri grafi.
  3. **Hot remove pulito**: su `SIGINT` o `SIGTERM`, il grafo invia `DELETE /admin/graphs/{feed_id}` (best-effort, timeout 2 s) e il core ricostruisce il planner senza quel grafo.
  4. **Auto-recovery dopo riavvio del core**: il `Registry` vive solo in memoria (nessuno stato persistente stantio su disco); i grafi ripetono il `POST /admin/graphs` come **heartbeat** (default ogni 30 s, configurabile `1..=3600`), per cui un core riavviato riacquisisce automaticamente tutti i grafi attivi (anche partendo con lista statica vuota).
- **Zero downtime e isolamento delle richieste in volo**:
  - `AppState` custodisce il planner attivo in un `RwLock<Option<Arc<Planner>>>`.
  - Ogni richiesta HTTP clona l'`Arc<Planner>` all'ingresso e rilascia subito il lock. Durante uno swap, le richieste già in corso terminano coerentemente sulla vecchia generazione (con i vecchi indici `StopIdx` e `GraphIdx`), mentre le nuove richieste entrano subito sulla nuova generazione. La vecchia generazione viene deallocata automaticamente al termine della sua ultima richiesta.
- **Riuso delle risorse pesanti tra generazioni**:
  - La rete stradale (`Arc<StreetGraph>`, la struttura più grande in RAM) viene caricata **una sola volta all'avvio** e condivisa tra tutte le generazioni: il file OSM PBF non viene mai riletto né duplicato in memoria.
  - Per i grafi invariati vengono riutilizzati sia gli snapshot già scaricati, sia il `GraphClient` (mantenendo il pool di connessioni HTTP), sia la `CalendarCache` (`Arc<Mutex<...>>`) finché `(feed_id, feed_version)` non cambia.
- **Coalescing delle raffiche e serializzazione dei build**:
  - Un unico *rebuild worker* asincrono esegue le ricostruzioni (mai due build concorrenti). Dopo una notifica attende una finestra di **coalescing di 500 ms**: se più grafi si registrano insieme all'avvio di uno stack, viene eseguita una sola ricostruzione complessiva.
- **Sicurezza e integrità**:
  - Gli endpoint `/admin/graphs` sono disattivati di default (rispondono `404 not_found`) finché non viene configurato `TM_REGISTER_TOKEN`.
  - Autenticazione `Authorization: Bearer <token>` con confronto in **tempo costante** (*constant-time*) e CORS ristretto (non espone `Authorization`).
  - Verifica sincrona di raggiungibilità (`GET {url}/v1/feed`) prima di accettare la registrazione e rilevamento conflitti (`409 conflict` se un altro processo vivo risponde già per lo stesso `feed_id` su un URL diverso, prevenendo hijack involontari).
  - Se il fetch o il build di un grafo fallisce, l'errore isola la singola voce (`state: "failed"`) senza compromettere la generazione attualmente in servizio.

### 2. Nessuna fase di build offline del grafo

Non esiste alcun passaggio di pre-compilazione su disco (`graph.obj` o simili) da rigenerare a ogni modifica di orario. Sia `tm-core` sia `tm-graph` caricano i dati grezzi in memoria all'avvio in pochi secondi e rilasciano al sistema operativo i buffer temporanei di caricamento (`malloc_trim`). Aggiornare una singola rete richiede di riavviare unicamente il suo processo `tm-graph`.

### 3. Ricerca unificata multi-grafo senza confini

Un unico RAPTOR opera sullo spazio globale delle fermate di tutti i grafi attivi, collegati da trasbordi pedonali reali calcolati sulla rete OSM. I cambi tra operatori o tra regioni diverse sono trattati esattamente come qualsiasi altro trasbordo, garantendo l'ottimalità di Pareto su `(orario di arrivo, numero di cambi)` lungo l'intero viaggio.

### 4. Isolamento dei guasti e degradazione graziosa

Ogni grafo gira in un processo isolato. Se un grafo va in crash o supera il timeout di 5 s durante un `/plan`, il core lo disattiva per quella ricerca, aggiunge un warning `graph_unavailable` nella risposta e continua a pianificare con i grafi rimanenti (restituisce `502 graph_unavailable` solo se falliscono tutti i grafi coinvolti). Se fallisce solo la richiesta delle geometrie finali (`trip-segments`), il core mantiene gli itinerari e degrada le geometrie di quel grafo a spezzate tra le fermate.

### 5. Latenza contenuta e parallelismo nativo

Nonostante la separazione in processi comunicanti via HTTP/JSON, le chiamate ai grafi sono **parallele per grafo e raggruppate per round** (un solo `POST /v1/patterns-by-stops` per grafo per round, escludendo i pattern già scaricati). Nei benchmark interni su stack multi-grafo rispetto a soluzioni monolitiche tradizionali (dettagli in [`bench/otp-compare/`](bench/otp-compare/)), il tempo di risposta si mantiene nell'ordine delle decine di millisecondi con un'impronta di memoria sensibilmente inferiore.

---

## Cosa gira sul Core e quali dati possiede

### Cosa gira su `tm-core`

| Area / Modulo | Responsabilità eseguite sul Core |
| --- | --- |
| **Caricamento OSM** (`osm.rs`, `street.rs`) | Decodifica parallela dei blob PBF, filtro delle strade percorribili a piedi, costruzione del grafo pedonale CSR, componenti connesse e griglia spaziale di snapping. |
| **Linking e trasbordi** (`stops.rs`) | Numerazione globale di tutte le fermate di tutti i grafi (`StopIdx`), snapping parallelo (Rayon) su `StreetGraph`, precalcolo di tutti i trasbordi pedonali intra-grafo e inter-grafo. |
| **Adiacenza e selezione grafi** (`graphs.rs`) | Costruzione del grafo di adiacenza tra grafi regionali; per ogni `/plan`, selezione dinamica dei grafi `endpoint` e `bridge` nel corridoio ellittico. |
| **Routing pedonale** (`walk.rs`) | Ricerca delle fermate di accesso/egresso (Dijkstra limitato), calcolo della camminata diretta e ricostruzione delle geometrie pedonali degli itinerari finali (A\*). |
| **Motore RAPTOR** (`raptor.rs`) | Ricerca a round su `PatternStore` popolato pigramente dai grafi, estrazione del fronte di Pareto `(arrivo, cambi)` e rerun locali per partenze successive. |
| **Orchestrazione `/plan`** (`planner.rs`, `plan.rs`) | Validazione richiesta, gestione `ServiceClock` e fusi orari, parallelizzazione chiamate HTTP ai grafi, filtraggio/deduplica itinerari e assemblaggio delle `Leg` contigue. |
| **Registry e Hot Reload** (`registry.rs`, `admin.rs`) | Gestione delle API `/admin/graphs`, macchina a stati dei grafi, coalescing (500 ms), rebuild asincrono e swap atomico delle generazioni di `Planner`. |
| **API client** (`lib.rs`) | Esposizione di `GET /health`, `GET /info`, `GET /stops` (servito direttamente dalla RAM del core senza chiamare i grafi) e `POST /plan`. |

> **Cosa NON gira sul core:** il core non apre né interpreta mai file GTFS e non memorizza in modo permanente orari, corse o geometrie dei mezzi pubblici.

### Quali dati possiede `tm-core` in memoria

1. **Rete stradale condivisa — `Arc<StreetGraph>`** (costruita una volta all'avvio, immutabile tra generazioni):
   - Coordinate dei nodi compatte in `i32` (`lon_e7`, `lat_e7`, precisione $10^{-7}$ gradi).
   - Lista archi non orientati deduplicati con lunghezza Haversine (`f32`).
   - Lista di adiacenza in formato **CSR** (*Compressed Sparse Row*: `first_out`, `heads`, `head_lengths`).
   - Etichette e dimensioni delle **componenti connesse**.
   - **Griglia spaziale CSR** (celle $0.002^\circ \times 0.003^\circ$, circa $220 \times 235\text{ m}$ a $45^\circ\text{ N}$) che mappa ogni cella agli archi il cui bounding box la interseca.
2. **Fermate collegate e trasbordi — `LinkedStops`** (ricostruita a ogni generazione di `Planner`):
   - Tutte le fermate di salita di tutti i grafi attivi concatenate in un unico spazio globale `StopIdx` (`u32`), con appartenenza `graph_of: Vec<GraphIdx>` (`u16`) e intervalli per grafo `ranges`.
   - Mappa inversa per grafo `HashMap<stop_id, StopIdx>` (poiché gli ID GTFS sono univoci solo all'interno del singolo grafo).
   - Aggancio `snaps: Vec<Option<Snap>>` di ogni fermata sull'arco stradale più vicino entro 500 m (le fermate senza strade nel raggio restano non collegate).
   - Indici `by_node` e `by_edge` per raccogliere istantaneamente le fermate incontrate durante un Dijkstra stradale.
   - Liste dei trasbordi pedonali precalcolati `transfers: Vec<Vec<StopWalk>>` (fermata destinazione, distanza in metri, durata in secondi) ordinate per distanza crescente (raggio default 1 000 m intra-grafo e 1 000 m inter-grafo).
3. **Metadati e client dei grafi — `Vec<RegionalGraph>`**:
   - `FeedInfo` (validità, bbox, `feed_version`, licenza/attribuzione, conteggi), mappa delle `Route` del grafo, timezone `Tz`, `GraphClient` HTTP (timeout 5 s).
   - **Cache del calendario** per grafo: `Arc<Mutex<HashMap<NaiveDate, ServiceDay>>>` (condivisa tra generazioni finché `(feed_id, feed_version)` rimane invariato).
4. **Adiacenza tra grafi — `Vec<BTreeSet<GraphIdx>>`**:
   - Due grafi sono collegati se esiste almeno un trasbordo pedonale tra una fermata del primo e una del secondo.
5. **Stato del registro — `Registry`**:
   - Voci dei grafi statici e registrati (`source`, `state`, `url`, `feed_version`, `registered_at`, `last_seen`, `error`), ultimi snapshot scaricati e contatore `graphs_version`.
6. **Stato effimero per richiesta — `PatternStore`** (allocato per il singolo `POST /plan` e rilasciato a fine risposta):
   - Pattern e corse ricevuti round per round dai grafi (già tradotti in `StopIdx` e normalizzati sull'orologio del piano), indice locale `by_stop`, flag `fetched` per fermata e set `known` dei `pattern_id` già scaricati per ciascun grafo.

---

## Cosa gira sui Grafi e quali dati possiedono

### Cosa gira su `tm-graph`

Ogni istanza `tm-graph` è un processo autonomo che serve **esattamente un dataset GTFS** (archivio `.zip` o directory di file `.txt`):

1. **Bind anticipato e stato di readiness**: apre subito la porta HTTP (`GET /health` risponde `200` con `"status": "loading"`, mentre gli endpoint `/v1/*` rispondono `503 not_ready`) e carica il GTFS su un thread bloccante.
2. **Caricamento parallelo e sanitizzazione GTFS** (`gtfs.rs`, `feed.rs`):
   - Calcola `feed_version` (primi 6 byte / 12 caratteri hex dello SHA-256 del file/directory).
   - Legge i CSV in streaming (tollerante a BOM e spazi), caricando `shapes.txt` in parallelo su un secondo thread.
   - Risolve gli orari di ogni corsa: ordina per `stop_sequence`, scarta corse invalide (< 2 fermate, sequenze duplicate o estremi senza orario), interpola eventuali orari intermedi mancanti (in proporzione a `shape_dist_traveled` o all'indice di fermata) e ripara eventuali orari decrescenti.
3. **Costruzione dei pattern FIFO** (`feed.rs`): raggruppa le corse per `(route_id, sequenza fermate)` e le divide in corsie prive di sorpassi (vedi [algoritmo `split_overtaking`](#3-pattern-fifo-senza-sorpassi-e-query-patterns-by-stops)).
4. **Risoluzione del calendario** (`calendar.rs`): combina regole settimanali di `calendar.txt` ed eccezioni (aggiunte/rimozioni) di `calendar_dates.txt` (entrambi opzionali) e determina `valid_from..=valid_to` sui servizi che hanno almeno una corsa.
5. **Esecuzione delle query di sola lettura** (`query.rs`, `geometry.rs`): risponde alle richieste HTTP del core su metadati, fermate, linee, calendario, pattern per fermate in finestra oraria e ritaglio geometrie.
6. **Auto-registrazione opzionale** (`register.rs`): se avviato con `--register-url` e `TM_REGISTER_TOKEN`, al termine del caricamento avvia un task per ciascun core configurato con registrazione iniziale (backoff esponenziale su errori di rete/5xx), heartbeat periodico e `DELETE` su `SIGINT`/`SIGTERM`.

> **Cosa NON gira sul grafo:** nessun dato OpenStreetMap, nessun calcolo di camminate o trasbordi, nessuna conoscenza degli altri grafi e nessun algoritmo di ricerca percorsi.

### Quali dati possiede ogni `tm-graph` in memoria

Tutto vive in una struttura immutabile `Feed` condivisa tra gli handler HTTP:

| Struttura | Contenuto in memoria |
| --- | --- |
| `FeedInfo` | `feed_id`, nome, editore, timezone, lingua, bbox delle fermate servite, `valid_from`/`valid_to`, `feed_version`, licenza/attribuzione, conteggi (fermate, linee, corse, pattern). |
| `stops: Vec<StopRec>` | Fermate GTFS (coordinate, nome, codice, `parent_station`) con flag `is_boarding` (`location_type` vuoto o `0`) e indice ordinato `boarding_stops`. |
| `routes: Vec<Route>` | Linee con `route_id`, `agency_id`, `agency_name`, nomi, `route_type`, `mode` normalizzato (`bus`, `tram`, `rail`, `ferry`), colori. |
| `trips: Vec<TripRec>` | Metadati per corsa (`trip_id`, riferimenti a route/service/shape/pattern e riga nel pattern, `headsign`, `id_rank` per spareggio deterministico senza confronti tra stringhe, `shape_dist_traveled` per fermata). |
| `patterns: Vec<PatternRec>` | Sequenza di fermate (`Vec<u32>`), corse ordinate per prima partenza e `id_rank`, matrici `arrivals` e `departures` in **layout row-major contiguo** (`righe = corse`, `colonne = fermate`) e vettore monotono `max_last_arrival` per ricerca binaria. |
| `stop_patterns: Vec<Vec<u32>>` | **Indice inverso** fermata $\to$ elenco ordinato e deduplicato dei pattern che la servono. |
| `calendar: Calendar` & `trips_per_service` | Regole settimanali per servizio, mappe `data -> eccezioni aggiunte/rimosse` e numero di corse per servizio. |
| `shapes: Vec<Shape>` | Sequenze di coordinate `[lon, lat]` e relativi `shape_dist_traveled` (se completi e non decrescenti). |
| Mappe di lookup | `stop_by_id`, `trip_by_id`, `pattern_by_id` (`HashMap<String, u32>`). |

---

## Cosa chiede il Core ai singoli Grafi

Tutta la comunicazione tra `tm-core` e `tm-graph` avviene via HTTP/1.1 + JSON (`docs/contracts.md`, sezione 2) con timeout di **5 s** per chiamata. Quando sono coinvolti più grafi, il core esegue sempre le chiamate **in parallelo** (un task Tokio per grafo).

| Fase del ciclo di vita | Endpoint chiamato dal Core | Cosa invia il Core | Cosa risponde il Grafo | Frequenza |
| --- | --- | --- | --- | --- |
| **Avvio core / Hot reload (snapshot)** | `GET /v1/feed` | — | Metadati, timezone, bbox, validità, `feed_version`, licenza, conteggi | 1 volta all'avvio o a ogni cambio di `feed_version` / registrazione |
| **Avvio core / Hot reload (snapshot)** | `GET /v1/stops` | — (opzionale `?bbox=...`) | Tutte le fermate di salita ordinate per `stop_id` | 1 volta per generazione / aggiornamento del grafo |
| **Avvio core / Hot reload (snapshot)** | `GET /v1/routes` | — | Tutte le linee con `mode`, nomi, colori e `agency_name` | 1 volta per generazione / aggiornamento del grafo |
| **Verifica registrazione** | `GET /v1/feed` | — | Conferma raggiungibilità e coerenza di `feed_id` e `feed_version` (e verifica conflitti sul vecchio URL) | Sincrono su `POST /admin/graphs` |
| **Controllo servizio per `/plan`** | `GET /v1/calendar` | `from=D-1&to=D` (o `D+1` se la finestra supera la mezzanotte; max 31 giorni) | Per ogni data: `in_feed_range`, `service_ids` attivi, `trip_count` | 1 volta per `(grafo, data)` — poi servito dalla `CalendarCache` del core |
| **Ricerca RAPTOR (round $k$)** | `POST /v1/patterns-by-stops` | `stop_ids` (solo le fermate marcate di quel grafo non ancora chieste, max 10 000), `date`, `[from_time, to_time]` (max 36 h), `exclude_pattern_ids` (pattern già in possesso del core) | Ogni pattern non escluso che serve almeno una delle fermate, con **tutte** le corse attive su `D-1`, `D`, `D+1` che intersecano la finestra (orari già shiftati sull'orologio di `D`), più le `routes` citate e `unknown_stop_ids` | 1 chiamata per grafo per round che incontra nuove fermate (tipicamente 2–5 round) |
| **Assemblaggio itinerari finali** | `POST /v1/trip-segments` | Lista di `(trip_id, from_index, to_index)` per le sole corse effettivamente presenti negli itinerari scelti (blocchi max 200) | Sequenza di `stop_ids` del tratto e geometria GeoJSON `LineString` ritagliata dalla shape GTFS (`from_shape: true/false`) | 1 chiamata per grafo presente negli itinerari finali |

> **Perché le chiamate restano poche:** in `POST /v1/patterns-by-stops`, la selezione delle corse dipende dal **pattern** e dalla finestra oraria, non dalla singola fermata richiesta. Un pattern scaricato al round 1 è quindi completo per tutti i round successivi e per tutti i rerun delle partenze successive; grazie a `exclude_pattern_ids` e al tracking delle fermate già chieste (`fetched`), il core non scarica mai due volte lo stesso pattern né interroga due volte la stessa fermata durante un `/plan`.

---

## Algoritmi utilizzati

### 1. Costruzione e indicizzazione della rete pedonale (`StreetGraph`)

- **Filtro pedonale OSM (`core/src/osm.rs`)**: decodifica i blob PBF in parallelo e mantiene le `way` con tag `highway` percorribili a piedi (esclude `motorway`, `motorway_link`, `construction`, `proposed`, `abandoned`, `disused`, `razed`, `raceway`, `bus_guideway`, `escape`, `no`, e `trunk` con `motorroad=yes`; rispetta la precedenza di `foot=*` rispetto ad `access=*`). Tutte le way pedonali sono trattate come bidirezionali.
- **Rappresentazione compatta (`core/src/street.rs`)**: ogni nodo di una way diventa vertice (le geometrie sono quindi esatte senza tabelle ausiliarie), salvato in coordinate `i32` a $10^{-7}$ gradi; gli archi sono memorizzati in adiacenza **CSR** con pesi Haversine in `f32`.
- **Componenti connesse e snapping**: una DFS iterativa etichetta le componenti connesse e ne salva la cardinalità. Lo `snap(punto, raggio)` usa una griglia uniforme CSR ($0.002^\circ \times 0.003^\circ$) e proietta il punto sugli archi delle celle nel raggio, **preferendo componenti con almeno 200 nodi** (`MIN_MAJOR_COMPONENT_NODES`): cortili chiusi o banchine isolate vengono usati solo se non esiste alcuna strada principale nel raggio.

### 2. Routing pedonale: Bounded Dijkstra e A\*

Entrambi gli algoritmi (`core/src/walk.rs`) operano in metri (durata convertita a velocità costante `1.3 m/s`, arrotondata al secondo) su uno spazio di ricerca `(dist, pred)` **`thread_local!`** con **azzeramento pigro (*lazy clearing*)** basato sulla lista dei nodi toccati: il costo di ogni ricerca dipende dai soli nodi visitati, non dalla dimensione della rete stradale.

- **Bounded Dijkstra (uno-a-molti)**:
  - Usa una coda di priorità binaria e si arresta oltre la distanza limite.
  - Utilizzato all'avvio / rebuild per precalcolare in parallelo (Rayon) tutti i **trasbordi pedonali** tra fermate (default `1 000 m` intra-grafo e `TM_CROSS_TRANSFER_M`, default `1 000 m`, inter-grafo).
  - Utilizzato a ogni `/plan` per trovare le fermate di **accesso** dall'origine e di **egresso** verso la destinazione entro `max_access_m` (default `1 000 m`, configurabile per richiesta da `100` a `5 000 m`). Essendo la rete pedonale simmetrica, la stessa routine serve accesso ed egresso.
- **A\* (uno-a-uno con geometria)**:
  - Usa come euristica la distanza planare locale verso la destinazione moltiplicata per `0.99` (garantendo ammissibilità rispetto alla distanza geodetica) e termina immediatamente in $O(1)$ se origine e destinazione appartengono a componenti connesse diverse.
  - Utilizzato per calcolare la **camminata diretta** (fino a `20 km`) e per ricostruire le geometrie GeoJSON delle tratte a piedi degli itinerari finali.

### 3. Pattern FIFO senza sorpassi e query `patterns-by-stops`

RAPTOR richiede che in ogni "route" (pattern) le corse siano ordinate e rispettino la proprietà **FIFO** (nessuna corsa può sorpassarne un'altra lungo la sequenza di fermate). Poiché i feed GTFS non garantiscono questa proprietà (es. corse espresse e locali sulla stessa sequenza), `tm-graph` implementa `split_overtaking` (`graph/src/feed.rs`):

- Le corse vengono raggruppate per `(route_id, sequenza esatta di fermate)`.
- Un algoritmo **greedy first-fit** assegna ciascuna corsa alla prima "corsia" (*lane*) in cui, inserita per ordine di partenza, precede la corsa successiva e segue la precedente in **tutti** gli arrivi e le partenze, verificando la coerenza anche sotto gli shift di **$-86\thinspace 400$, $0$ e $+86\thinspace 400$ secondi** (perché una stessa risposta combina corse dei giorni `D-1`, `D` e `D+1`). Se nessuna corsia è compatibile, ne apre una nuova (`pattern_id = "{route_id}:{n}"`).
- Ogni pattern memorizza gli orari in array **row-major** e precalcola il vettore monotono `max_last_arrival[r] = max(arrivi finali delle righe 0..=r)`.
- In `POST /v1/patterns-by-stops` (`graph/src/query.rs`), per ogni pattern candidato individuato tramite l'indice inverso `stop_patterns` e per ciascun giorno $o \in \lbrace -1, 0, +1 \rbrace$, il grafo individua la fascia di righe rilevanti con **due ricerche binarie** (`prima_partenza <= to` e `max_last_arrival >= from`), filtrando poi le sole righe con servizio attivo. Il costo per pattern è $O(\log T + k)$ dove $k$ è il numero di corse nella finestra.

### 4. Selezione dinamica dei grafi per singola richiesta

Con molti grafi attivi, il core evita di interrogare reti irrilevanti per il viaggio (`core/src/graphs.rs`):

1. **Grafi `endpoint`**: tutti i grafi che possiedono almeno una fermata di accesso (vicina all'origine) o di egresso (vicina alla destinazione).
2. **Corridoio ellittico**: una fermata collegata $s$ appartiene al corridoio origine-destinazione se
   $$d(O, s) + d(s, D) \le 1.5 \cdot d(O, D) + 2\text{ km}$$
   (distanze Haversine; è un'ellisse con fuochi in $O$ e $D$).
3. **Grafi `bridge`**: visita in ampiezza (**BFS**) sul grafo di adiacenza tra grafi a partire dagli `endpoint`, aggiungendo ogni grafo adiacente che abbia almeno `2` fermate nel corridoio (`MIN_CORRIDOR_STOPS`) e proseguendo la visita anche dai bridge stessi (supporta catene di più reti intermedie).
4. I grafi fuori periodo di validità per la data richiesta vengono esclusi con warning `graph_out_of_range`; tutti i grafi non selezionati non ricevono alcuna chiamata HTTP.

### 5. RAPTOR distribuito con caricamento pigro (*Lazy Round-Driven RAPTOR*)

Il motore di ricerca (`core/src/raptor.rs`) implementa **RAPTOR** (*Round-bAsed Public Transit Optimized Router*, Delling, Pajor, Werneck) adattato a una sorgente distribuita:

- **Potature preliminari**: prima di avviare il TPL vengono scartate le fermate di accesso/egresso la cui singola camminata supera già la camminata diretta; se `accesso_min + egresso_min >= camminata_diretta`, la ricerca transit non viene nemmeno avviata.
- **Round 0**: inizializza le etichette `WalkLabel` per ogni fermata di accesso (`arrivo = t0 + durata_accesso`, `ready = arrivo`) e le marca.
- **Round $k = 1 \dots M + 1$** (dove $M$ è `TM_MAX_TRANSFERS`, default `5` cambi $\Rightarrow$ `6` round, configurabile in `0..=10`):
  1. **Fetch pigro in parallelo**: raccoglie le fermate marcate non ancora interrogate, le partiziona per grafo e invia un `POST /v1/patterns-by-stops` parallelo per ciascun grafo con la finestra `[t0, t0 + search_window_s]` (default `3 h`, configurabile per richiesta `30 min .. 12 h`) e i pattern già noti in `exclude_pattern_ids`.
  2. **Scansione dei pattern**: raccoglie in una `BTreeMap` ogni pattern che tocca una fermata marcata partendo dalla sua posizione marcata più a monte. Lungo il pattern:
     - *Discesa*: se la corsa corrente migliora `best_ride[s]` ed è migliore di `target_best` (potatura sul target), aggiorna `rides[k][s]`.
     - *Salita*: se `ready[s]` consente di anticipare la corsa corrente, trova con **ricerca binaria** la prima corsa con partenza $\ge \text{ready}[s]$.
  3. **Rilassamento dei trasbordi**: dalle fermate migliorate da una corsa, rilassa i trasbordi a piedi precalcolati (`transfers[s]`) aggiornando `walks[k][t]` (al massimo un trasbordo a piedi tra due corse). Le etichette `best_ride` e `best` sono separate: una camminata non pota mai una corsa in arrivo, evitando di nascondere soluzioni valide verso fermate vicine alla destinazione.
  4. **Valutazione destinazione e marcatura**: aggiorna `target_best` tramite `rides[k][s] + egress[s]` e marca le fermate il cui istante `ready` migliora (applicando `min_transfer_s = 60 s` per i cambi alla stessa fermata).
- **Fronte di Pareto**: poiché ogni round entra nei risultati solo se migliora strettamente `target_best`, le soluzioni ricostruite a ritroso formano esattamente il fronte di Pareto su `(arrivo, numero di cambi)`.

### 6. Partenze successive, selezione itinerari e geometrie

- **Partenze successive a costo di rete zero**: per riempire gli slot fino a `max_itineraries` (`3..=5`, default `3`), il core rilancia RAPTOR partendo da `partenza_migliore + 1 s` utilizzando **esclusivamente i pattern già caricati in `PatternStore`** (nessuna ulteriore chiamata ai grafi), deduplicando per sequenza di `(graph, trip_id)`.
- **Selezione e ottimizzazione delle attese**: scarta le soluzioni che camminano almeno quanto la camminata diretta; include la camminata diretta se $\le 2\text{ km}$ o se arriva non dopo la prima opzione TPL; ritarda la partenza della prima camminata di accesso per eliminare l'attesa superflua alla fermata di salita.
- **Ritaglio geometrie lato grafo (`graph/src/geometry.rs`)**: per ogni tratta selezionata, taglia la `Shape` GTFS tramite `shape_dist_traveled` se disponibile su corsa e shape; altrimenti proietta le fermate in ordine lungo la polilinea scegliendo il primo passaggio entro `50 m` dal punto più vicino (gestendo correttamente anelli e percorsi di andata/ritorno). Oltre `500 m` di scostamento o in assenza di shape, ricade su una spezzata tra fermate (`from_shape: false`).

---

## Modello del tempo

Tutti gli orari scambiati tra core e grafi sono interi `ServiceTime` (`i32`) espressi in secondi sull'**orologio del giorno di servizio GTFS** di una data di riferimento `D` (lo zero è *"mezzogiorno locale di `D` meno 12 ore"*, così da rimanere coerente anche nei giorni di cambio d'ora DST).

- **Folding di `D-1`, `D` e `D+1` lato grafo**: per una richiesta sulla data `D`, il grafo restituisce in una sola risposta anche le corse notturne del giorno precedente (shiftate di `-86 400 s`, quindi eventualmente con orari negativi) e del giorno successivo (shiftate di `+86 400 s`, quindi eventualmente `>= 86 400 s`), identificandole con `service_date`. Il core non necessita così di logica speciale a cavallo della mezzanotte.
- **`ServiceClock` lato core**: il fuso orario del piano è quello del primo grafo; eventuali grafi in fusi orari differenti ricevono un offset calcolato per data sottratto alle finestre in uscita e sommato agli orari in ingresso. L'API esterna di `tm-core` espone sempre timestamp **RFC 3339 con offset**.

---

## Struttura della repository

| Percorso | Contenuto |
| --- | --- |
| [`contract/`](contract/) | Crate `tm-contract`: tipi serde delle API graph, core e admin + test di verifica degli esempi JSON in `docs/contracts.md`. |
| [`core/`](core/) | Crate `tm-core`: rete pedonale OSM, linking fermate, trasbordi, selezione grafi, RAPTOR, `Registry` + hot reloading, API HTTP (`:8080`) e binario di test `tm-mock-graph`. |
| [`graph/`](graph/) | Crate `tm-graph`: caricamento GTFS, costruzione pattern FIFO, calendario, query `/v1/*`, ritaglio geometrie e auto-registrazione (`:8081`). |
| [`web/`](web/) | App frontend Vite + React + TypeScript + MapLibre GL (`:5173`), con modalità mock offline (`VITE_TM_MOCK=true`). |
| [`docs/`](docs/) | Specifiche di contratto, design architetturale, dettagli su hot reloading, pianificazione interregionale e licenze dei dati. |
| [`scripts/`](scripts/) | Script di utilità per preparazione dati, ritaglio GTFS/OSM, generazione file Compose e avvio locale. |
| [`bench/otp-compare/`](bench/otp-compare/) | Suite di benchmark comparativi (latenza, throughput, RAM, tempi di avvio e qualità degli itinerari). |
| [`Dockerfile.rust`](Dockerfile.rust), [`Dockerfile.web`](Dockerfile.web) | Immagini container per i binari Rust (`BIN=tm-graph` / `BIN=tm-core`) e per l'app web. |

---

## Avvio e test

### Prerequisiti

- **Rust 1.83+** (MSRV impostata nel workspace `Cargo.toml`)
- **Node.js 22+** (per il frontend `web/`)
- Opzionali per la preparazione di estratti locali: `osmium-tool`, `python3`, `curl`, `unzip`

### Compilazione

```bash
cargo build --release --workspace
```

### Modalità 1 — Configurazione statica multi-grafo

Avvia un processo `tm-graph` per ciascun dataset GTFS (zip o directory di `.txt`) e collega `tm-core` con `TM_GRAPHS` (usa `id?=url` per grafi opzionali) o `TM_GRAPHS_FILE`:

```bash
target/release/tm-graph --port 8081 --gtfs path/to/feed-a.zip --feed-id feed-a &
target/release/tm-graph --port 8082 --gtfs path/to/feed-b.zip --feed-id feed-b &

TM_OSM_PATH=path/to/walk.osm.pbf \
TM_GRAPHS="feed-a=http://127.0.0.1:8081,feed-b=http://127.0.0.1:8082" \
  target/release/tm-core
```

### Modalità 2 — Hot reloading (auto-registrazione dinamica)

Imposta `TM_REGISTER_TOKEN` sul core (anche con lista statica vuota `TM_GRAPHS=`) e avvia, aggiorna o ferma i grafi in qualsiasi momento:

```bash
# 1. Avvia il core con registrazione abilitata
TM_REGISTER_TOKEN=dev-secret \
TM_OSM_PATH=path/to/walk.osm.pbf \
TM_GRAPHS="" \
  target/release/tm-core &

# 2. Avvia uno o più grafi: si registrano automaticamente appena pronti
TM_REGISTER_TOKEN=dev-secret \
  target/release/tm-graph --port 8081 --gtfs path/to/feed-a.zip --feed-id feed-a \
    --register-url http://127.0.0.1:8080 &

TM_REGISTER_TOKEN=dev-secret \
  target/release/tm-graph --port 8082 --gtfs path/to/feed-b.zip --feed-id feed-b \
    --register-url http://127.0.0.1:8080 &

# 3. Ispeziona lo stato del registro e la versione della generazione attiva
curl -s -H "Authorization: Bearer dev-secret" http://127.0.0.1:8080/admin/graphs
```

In ambienti containerizzati, passare `--advertise-url` (o `TM_ADVERTISE_URL`) con l'indirizzo raggiungibile dal core (es. `http://graph-a:8081`).

### Esempio di richiesta `POST /plan`

```bash
curl -s http://127.0.0.1:8080/plan \
  -H 'content-type: application/json' \
  -d '{
    "from": { "lat": 45.4825, "lon": 12.2318 },
    "to": { "lat": 45.4381, "lon": 12.3197 },
    "departure": "2026-12-01T08:00:00+01:00",
    "max_itineraries": 5,
    "search_window_s": 10800,
    "max_access_m": 1000
  }'
```

### Frontend web

```bash
cd web && npm install && npm run dev
# Modalità mock offline senza servizi Rust:
cd web && VITE_TM_MOCK=true npm run dev
```

### Variabili d'ambiente principali

| Servizio | Variabile | Default | Descrizione |
| --- | --- | --- | --- |
| `tm-core` | `TM_CORE_ADDR` | `0.0.0.0:8080` | Indirizzo di ascolto HTTP |
| `tm-core` | `TM_OSM_PATH` | `data/osm/...` | File `.osm.pbf` della rete stradale |
| `tm-core` | `TM_GRAPHS` / `TM_GRAPHS_FILE` / `TM_GRAPH_URL` | `http://127.0.0.1:8081` | Elenco grafi statici (`id=url`, `id?=url` opzionale) |
| `tm-core` | `TM_REGISTER_TOKEN` | disattivato | Abilita `/admin/graphs` (Bearer token) e permette lista statica vuota |
| `tm-core` | `TM_MAX_TRANSFERS` | `5` (`0..=10`) | Numero massimo di cambi (round RAPTOR = valore + 1) |
| `tm-core` | `TM_CROSS_TRANSFER_M` | `1000` (`0..=2000`) | Distanza massima di trasbordo pedonale tra grafi diversi (m) |
| `tm-core` | `TM_OPTIONAL_GRAPH_WAIT_S` | `30` (`0..=3600`) | Attesa massima all'avvio per grafi statici opzionali (s) |
| `tm-graph` | `TM_GRAPH_ADDR` / `--addr` / `--port` | `0.0.0.0:8081` | Indirizzo/porta di ascolto |
| `tm-graph` | `TM_GTFS_PATH` / `--gtfs` | — | Percorso dello zip o directory GTFS |
| `tm-graph` | `TM_FEED_ID` / `--feed-id` | — | Identificativo univoco del grafo |
| `tm-graph` | `TM_FEED_NAME`, `TM_FEED_LICENCE_*`, `TM_FEED_ATTRIBUTION` | — | Metadati e attribuzione esposti in `/v1/feed` |
| `tm-graph` | `TM_REGISTER_URL` / `--register-url` | disattivato | Uno o più URL core separati da virgola per auto-registrazione |
| `tm-graph` | `TM_ADVERTISE_URL` / `--advertise-url` | da `--addr` | URL comunicato al core per richiamare il grafo |
| `tm-graph` | `TM_REGISTER_INTERVAL_S` / `--register-interval-s` | `30` (`1..=3600`) | Intervallo di heartbeat verso il core (s) |
| `tm-graph` | `TM_REGISTER_TOKEN` | — | Bearer token condiviso con il core (solo env) |

### Test

```bash
cargo test --workspace            # unit + integration test Rust (su fixture e mock graph)
cd web && npm test                # vitest
cd web && npm run lint            # oxlint
cd web && npm run build           # tsc -b && vite build
```

> Nota MSRV: `Cargo.lock` è mantenuto compatibile con Rust 1.83 (`CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo +stable update` in caso di aggiornamento dipendenze).

---

## Limiti attuali

- **Rete stradale fissa a runtime**: l'estratto OSM viene caricato una sola volta all'avvio del core; un grafo registrato a caldo le cui fermate ricadono fuori dall'estratto viene accettato nel registro ma risulta con `0` fermate collegate.
- **Solo trasporto pubblico + camminata**: niente bici, micromobilità, auto, tariffe, accessibilità o dati in tempo reale (GTFS-RT).
- **Modello trasbordi semplificato**: velocità pedonale fissa a `1.3 m/s`, tempo minimo di cambio alla stessa fermata fisso a `60 s`; `transfers.txt`, `levels.txt`, `pickup_type` e `drop_off_type` sono attualmente ignorati.
- **Euristica del corridoio**: un grafo `bridge` utile solo tramite una deviazione superiore a $1.5 \cdot d(O,D) + 2\text{ km}$ non viene interrogato.
- **Nessuna cache persistente dei pattern**: tra richieste diverse il core mette in cache solo `/v1/calendar` per `(grafo, data)`.

---

## Documentazione tecnica

- [`docs/contracts.md`](docs/contracts.md) — Specifica normativa delle API (`tm-graph`, `tm-core`, `/admin/graphs`) con esempi JSON validati dai test.
- [`docs/graph-registration.md`](docs/graph-registration.md) — Design dettagliato di auto-registrazione, rebuild worker e hot swap delle generazioni.
- [`docs/interregional.md`](docs/interregional.md) — Pianificazione multi-grafo, selezione a corridoio ellittico e gestione guasti.
- [`docs/transitmesh-design.md`](docs/transitmesh-design.md) — Visione progettuale del prototipo.
- [`docs/jb-core-graph-funzionamento.pdf`](docs/jb-core-graph-funzionamento.pdf) — Documento tecnico esteso su algoritmi e strutture dati.
- [`core/README.md`](core/README.md), [`graph/README.md`](graph/README.md), [`web/README.md`](web/README.md) — Dettagli per singolo componente.
- [`docs/data-licences.md`](docs/data-licences.md) — Licenze e obblighi di attribuzione dei dati esterni e cartografici.

---

## Licenza

Il codice sorgente di questa repository è rilasciato sotto **[GNU General Public License v3.0 (GPL-3.0)](https://www.gnu.org/licenses/gpl-3.0.html)** (testo integrale in [`LICENSE`](LICENSE)). Copyright 2026 Cristian Scapin.

Questa licenza copre **solo il codice sorgente**. I dati cartografici OpenStreetMap sono soggetti a [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/) (`© OpenStreetMap contributors`), mentre le licenze open e le attribuzioni dei dataset GTFS scaricati sono documentate separatamente in [`docs/data-licences.md`](docs/data-licences.md).
