# TransitMesh, idea di prototipo

## L'idea in una riga

TransitMesh è un journey planner che ti trova il percorso migliore con qualsiasi mezzo e poi ti accompagna durante il viaggio, anche quando attraversi più regioni.

## Il problema

Chi si sposta ogni giorno usa più mezzi diversi: treno, autobus, bici, monopattino in sharing, auto propria o a noleggio. I planner di oggi lavorano bene dentro una singola area, ma quando il viaggio passa da una regione all'altra il risultato peggiora o non arriva proprio. Poi, una volta scelto il percorso, finisce lì e nessuno ti segue mentre viaggi.

## Cosa fa TransitMesh

- **Pianifica con tutti i mezzi.** Combina mezzi pubblici, piedi, micromobilità, bici propria, auto a noleggio e auto propria in un unico percorso.
- **Ti accompagna.** Dopo che hai scelto un percorso ti segue in tempo reale e ti dà le indicazioni passo passo.
- **Si adatta.** Se vai più lento o più veloce del previsto, o se cambia il traffico, aggiorna il percorso e i tempi.

## L'idea centrale: una sola ricerca, senza confini

Al centro c'è un unico motore di ricerca dei percorsi. Ogni ricerca gira lì, in un posto solo.

### Il core tiene la mappa grande

Il core tiene con sé tutta la rete stradale, presa da OpenStreetMap, anche per l'Italia intera. Dalla mappa si tengono solo le cose che servono a muoversi: strade, ciclabili, sentieri, sensi unici, accessi e limiti di velocità. Edifici, uso del suolo, punti di interesse e confini si scartano.

Con la mappa in locale, il core fa da solo tutta la parte su strada: piedi, bici, micromobilità, auto, il collegamento tra strada e fermate, i trasbordi a piedi tra fermate e la navigazione passo passo durante il viaggio. Ai confini tra regioni la strada non si interrompe, perché la mappa è una sola.

Stima a occhio, da verificare con un import vero: l'estratto OSM dell'Italia pesa circa 2 GB e, filtrato e compattato, dovrebbe stare in pochi GB di memoria. Basta un'istanza del core, replicabile in orizzontale perché la mappa è di sola lettura e si prepara una volta prima dell'avvio.

### I grafi regionali portano solo il trasporto pubblico

Le regioni, per esempio Veneto, Lombardia e Piemonte, sono coperte da grafi regionali che si attaccano al core. Ogni grafo porta solo i dati del trasporto pubblico della sua regione, presi da GTFS o NeTEx: fermate, linee, corse e calendari, più in futuro gli aggiornamenti in tempo reale.

Un grafo regionale non è un motore di ricerca completo. Risponde a domande precise e il core gli chiede queste informazioni solo quando gli servono, mentre cerca. Aggiungere una regione vuol dire attaccare il suo grafo, senza toccare la mappa del core.

Per questo, dentro una ricerca i confini tra regioni spariscono. Il motore vede un'unica rete continua e trova il percorso migliore anche se attraversa tre regioni.

### Ricapitolando

- **Core con la mappa grande:** rete stradale di tutta l'area, ricerca dei percorsi, navigazione.
- **Grafi attaccabili:** solo dati del trasporto pubblico, uno per regione.

### Prestazioni con RAPTOR

L'ipotesi è che con RAPTOR come algoritmo per il trasporto pubblico non si perda molto: i dati che servono a una singola ricerca sono pochi rispetto all'intera rete e il core li chiede al grafo giusto in pochi millisecondi. RAPTOR lavora a giri, uno per ogni cambio di mezzo, e di solito bastano pochi giri, quindi le richieste ai grafi restano poche se il core raccoglie tutto quello che gli serve per un giro in una sola richiesta.

Il punto da misurare sono i viaggi lunghi: per un viaggio interregionale RAPTOR può toccare molte linee e corse in un intervallo di ore, e i dati richiesti crescono. Se serve, il core può tenere una copia in cache degli orari del giorno, che cambiano di rado, e chiedere ai grafi solo le novità.

## Il confronto con OpenTripPlanner

In OpenTripPlanner ogni router copre una sola area ed esegue da solo la sua ricerca. Per un viaggio tra due regioni bisogna chiedere un piano separato a ciascun router e poi cucire i pezzi lato client. Ai confini il risultato può essere peggiore di quello possibile, e il lavoro cresce con ogni regione in più.

In TransitMesh un viaggio interregionale è una sola ricerca, non un insieme di piani da cucire.

## Perché conta

- I viaggi tra regioni diventano normali quanto quelli dentro una città.
- Si può aggiungere una regione nuova collegando il suo grafo, senza ricostruire tutto.
- Le indicazioni durante il viaggio restano coerenti anche quando si passa il confine.

## Cosa vogliamo verificare con il prototipo

1. Che una ricerca unica su due regioni dia percorsi buoni quanto un'unica mappa fusa.
2. Che i grafi regionali possano restare sottili e indipendenti, con solo i dati del trasporto pubblico.
3. Che chiedere ai grafi i dati durante la ricerca costi pochi millisecondi anche per viaggi lunghi.
4. Quanta memoria serve davvero al core per la mappa stradale dell'Italia filtrata.
5. Che seguire l'utente e ricalcolare il percorso sia utile davvero e non dia fastidio.

## Domande aperte

- Quanti dei viaggi reali attraversano una regione?
- Quali mezzi servono già dal primo prototipo?
- Il prototipo deve poter usare i router OpenTripPlanner che esistono già?

## Come viene prototipato

Ogni passo diventa una bozza da condividere: una draft PR con screenshot dei percorsi principali, un breve video e, se servono, mock in Figma o immagini. Niente viene unito, pubblicato o condiviso senza il sì di Cristian.
