// Origin/destination pairs for TransitMesh benchmarking. Coordinates are [lon, lat]
// as in core/tests/interregional_real.rs (first five); the first ten run on the three
// Veneto feeds, the others need the north-east stack (feeds/catalog.json).
export interface Pair {
  id: string;
  name: string;
  from: { lat: number; lon: number };
  to: { lat: number; lon: number };
  /** What the pair covers; only informational. */
  kind: "interregional" | "actv-only" | "regional" | "urban" | "rural" | "night" | "close" | "no-service";
  /** Date and time that replace those of --departure, with the same UTC offset. */
  date?: string;
  time?: string;
}

const p = (lon: number, lat: number) => ({ lat, lon });
/** A weekday of the ferry timetable, which starts on 2026-12-24. */
const FERRY_DATE = "2027-01-07";

export const PAIRS: Pair[] = [
  { id: "roma-padova", name: "Piazzale Roma → Padova (Corso Garibaldi)", from: p(12.3197, 45.4381), to: p(11.879, 45.4122), kind: "interregional" },
  { id: "mestre-treviso", name: "Mestre Piazza Ferretto → Treviso centro", from: p(12.242, 45.493), to: p(12.2452, 45.6664), kind: "interregional" },
  { id: "treviso-padova", name: "Treviso centro → Padova (Corso Garibaldi)", from: p(12.2452, 45.6664), to: p(11.879, 45.4122), kind: "interregional" },
  { id: "mestrefs-roma", name: "Mestre stazione → Piazzale Roma", from: p(12.2318, 45.4825), to: p(12.3197, 45.4381), kind: "regional" },
  { id: "lido", name: "Lido S.M. Elisabetta → Malamocco (ACTV only)", from: p(12.3695, 45.4182), to: p(12.3417, 45.3712), kind: "actv-only" },
  { id: "padovafs-trevisofs", name: "Padova FS → Treviso Centrale", from: p(11.8806, 45.4172), to: p(12.249, 45.6725), kind: "interregional" },
  { id: "mogliano-roma", name: "Mogliano Veneto centro → Piazzale Roma", from: p(12.238, 45.5675), to: p(12.3197, 45.4381), kind: "interregional" },
  { id: "dolo-roma", name: "Dolo centro → Piazzale Roma", from: p(12.0775, 45.4247), to: p(12.3197, 45.4381), kind: "regional" },
  { id: "mira-mestrefs", name: "Mira Taglio → Mestre stazione", from: p(12.132, 45.4325), to: p(12.2318, 45.4825), kind: "regional" },
  { id: "trevisofs-slucia", name: "Treviso Centrale → Venezia Santa Lucia", from: p(12.249, 45.6725), to: p(12.3207, 45.4412), kind: "interregional" },

  { id: "ve-ferry", name: "Venezia Ferrovia → Lido (ferry)", from: p(12.3212, 45.4412), to: p(12.3695, 45.4182), kind: "urban", date: FERRY_DATE },
  { id: "ve-rialto-mestre", name: "Rialto → Mestre Piazza Ferretto (ferry)", from: p(12.3355, 45.438), to: p(12.242, 45.493), kind: "urban", date: FERRY_DATE },
  { id: "bo-maggiore-fiera", name: "Bologna Piazza Maggiore → Fiera", from: p(11.343, 44.4938), to: p(11.362, 44.511), kind: "urban" },
  { id: "bo-panigale-orsola", name: "Bologna Borgo Panigale → Sant'Orsola", from: p(11.2747, 44.5177), to: p(11.3615, 44.4935), kind: "urban" },
  { id: "bofs-airport", name: "Bologna Centrale → aeroporto", from: p(11.3423, 44.5055), to: p(11.2932, 44.5306), kind: "urban" },
  { id: "tn-duomo-povo", name: "Trento Duomo → Povo", from: p(11.121, 46.067), to: p(11.156, 46.0662), kind: "urban" },

  { id: "trento-venezia", name: "Trento FS → Venezia Santa Lucia", from: p(11.1193, 46.0722), to: p(12.3207, 45.4412), kind: "interregional" },
  { id: "bolzano-bologna", name: "Bolzano FS → Bologna Centrale", from: p(11.3585, 46.4967), to: p(11.3423, 44.5055), kind: "interregional" },
  { id: "bolzano-bologna-centri", name: "Bolzano Piazza Walther → Bologna Piazza Maggiore", from: p(11.3548, 46.4983), to: p(11.343, 44.4938), kind: "interregional" },
  { id: "bologna-treviso", name: "Bologna Piazza Maggiore → Treviso centro", from: p(11.343, 44.4938), to: p(12.2452, 45.6664), kind: "interregional" },
  { id: "ferrara-padova", name: "Ferrara castello → Padova (Corso Garibaldi)", from: p(11.6198, 44.8375), to: p(11.879, 45.4122), kind: "interregional" },
  // Trains published by both Trenitalia and STA.
  { id: "bolzano-verona", name: "Bolzano FS → Verona Porta Nuova, 12:30", from: p(11.3585, 46.4967), to: p(10.982, 45.429), kind: "interregional", time: "12:30" },
  { id: "merano-trento", name: "Merano FS → Trento FS, 13:30", from: p(11.149, 46.673), to: p(11.1193, 46.0722), kind: "interregional", time: "13:30" },

  { id: "cavalese-predazzo", name: "Cavalese → Predazzo", from: p(11.46, 46.291), to: p(11.602, 46.311), kind: "rural" },
  { id: "malles-merano", name: "Malles → Merano", from: p(10.5465, 46.687), to: p(11.158, 46.6695), kind: "rural" },
  { id: "comacchio-ferrara", name: "Comacchio → Ferrara castello, 06:00", from: p(12.1822, 44.6945), to: p(11.6198, 44.8375), kind: "rural", time: "06:00" },
  { id: "montebelluna-valdobbiadene", name: "Montebelluna FS → Valdobbiadene", from: p(12.054, 45.7764), to: p(11.996, 45.9), kind: "rural" },

  { id: "night-mestre-roma", name: "Mestre Piazza Ferretto → Piazzale Roma, 23:50", from: p(12.242, 45.493), to: p(12.3197, 45.4381), kind: "night", time: "23:50" },
  { id: "night-padova-mestre", name: "Padova FS → Mestre Piazza Ferretto, 23:00", from: p(11.8806, 45.4172), to: p(12.242, 45.493), kind: "night", time: "23:00" },
  { id: "close-mestre-900m", name: "Mestre Piazza Ferretto → Corso del Popolo (900 m)", from: p(12.242, 45.493), to: p(12.245, 45.4875), kind: "close" },
  { id: "close-bologna-300m", name: "Bologna Piazza Maggiore → via Indipendenza (300 m)", from: p(11.343, 44.4938), to: p(11.3432, 44.4965), kind: "close" },
  { id: "none-cavalese-night", name: "Cavalese → Predazzo, 23:30 (nothing runs)", from: p(11.46, 46.291), to: p(11.602, 46.311), kind: "no-service", time: "23:30" },
  { id: "none-montebelluna-christmas", name: "Montebelluna FS → Valdobbiadene, Christmas (nothing runs)", from: p(12.054, 45.7764), to: p(11.996, 45.9), kind: "no-service", date: "2026-12-25" },
  { id: "none-asolo", name: "Asolo → Treviso centro (no stop within 1000 m)", from: p(11.914, 45.8003), to: p(12.2452, 45.6664), kind: "no-service" },
];
