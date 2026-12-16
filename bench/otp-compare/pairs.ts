// Origin/destination pairs shared by both systems. Coordinates are [lon, lat]
// as in core/tests/interregional_real.rs (first five), plus five more realistic trips.
// (A Chioggia → Piazzale Roma pair was tried and dropped: TM's 3 h window finds nothing, OTP only a 4 h-later trip.)
export interface Pair {
  id: string;
  name: string;
  from: { lat: number; lon: number };
  to: { lat: number; lon: number };
  /** Which feeds a sensible answer needs; only informational. */
  kind: "interregional" | "actv-only" | "regional";
}

const p = (lon: number, lat: number) => ({ lat, lon });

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
];
