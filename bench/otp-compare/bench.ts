// Query benchmark: TransitMesh (POST /plan) vs OpenTripPlanner (GraphQL planConnection).
// Zero dependencies; run with Node >= 22.18 (native TypeScript stripping):
//   node bench/otp-compare/bench.ts --out bench/otp-compare/results/bench.json
import { writeFileSync, mkdirSync, readFileSync, existsSync } from "node:fs";
import { dirname } from "node:path";
import { PAIRS, type Pair } from "./pairs.ts";

// ---------- options ----------
const argv = process.argv.slice(2);
const opt = (name: string, def: string): string => {
  const i = argv.indexOf(`--${name}`);
  return i >= 0 && argv[i + 1] ? argv[i + 1]! : def;
};
const TM_URL = opt("tm", "http://127.0.0.1:8080");
const OTP_URL = opt("otp", "http://127.0.0.1:8090");
const OTP_B_URL = opt("otp-b", "http://127.0.0.1:8091");
const DEPARTURE = opt("departure", "2026-11-30T08:00:00+01:00");
const RUNS = Number(opt("runs", "30"));
const WARMUP = Number(opt("warmup", "20"));
const CONC = opt("conc", "4,16").split(",").map(Number);
const CONC_SECONDS = Number(opt("conc-seconds", "20"));
const OUT = opt("out", "bench/otp-compare/results/bench.json");
const MAX_ITIN = Number(opt("itineraries", "5"));
// Re-run part of a benchmark and merge it into OUT (e.g. after a stall on the shared box):
//   --systems otp-b --phases load   (phases: quality,latency,load; systems: tm,otp,otp-b,otp-first50)
const SYSTEMS = opt("systems", "tm,otp,otp-b,otp-first50").split(",");
const PHASES = opt("phases", "quality,latency,load").split(",");

// ---------- normalised result ----------
interface Leg {
  mode: string;
  route: string | null;
  from: string;
  to: string;
  dep: number;
  arr: number;
  distanceM: number;
}
interface Itin {
  start: number;
  end: number;
  durationS: number;
  transfers: number;
  walkM: number;
  legs: Leg[];
}
interface Plan {
  itineraries: Itin[];
  serverMs: number | null;
  warnings: string[];
}
interface System {
  name: "tm" | "otp" | "otp-first50" | "otp-b";
  plan(pair: Pair): Promise<Plan>;
  /** Same request, body not parsed: used for latency timing. */
  raw(pair: Pair): Promise<void>;
}

const t = (s: string) => Date.parse(s);

// ---------- TransitMesh ----------
function tmBody(pair: Pair): string {
  return JSON.stringify({ from: pair.from, to: pair.to, departure: DEPARTURE, max_itineraries: MAX_ITIN });
}
const tm: System = {
  name: "tm",
  async raw(pair) {
    const r = await fetch(`${TM_URL}/plan`, { method: "POST", headers: { "content-type": "application/json" }, body: tmBody(pair) });
    await r.arrayBuffer();
    if (!r.ok) throw new Error(`tm ${r.status}`);
  },
  async plan(pair) {
    const r = await fetch(`${TM_URL}/plan`, { method: "POST", headers: { "content-type": "application/json" }, body: tmBody(pair) });
    if (!r.ok) throw new Error(`tm ${r.status} ${await r.text()}`);
    const j: any = await r.json();
    return {
      serverMs: j.timing?.total_ms ?? null,
      warnings: (j.warnings ?? []).map((w: any) => w.code),
      itineraries: j.itineraries.map((it: any): Itin => ({
        start: t(it.departure),
        end: t(it.arrival),
        durationS: it.duration_s,
        transfers: it.transfers,
        walkM: it.walk_distance_m,
        legs: it.legs.map((l: any): Leg => ({
          mode: l.mode,
          route: l.route ? (l.route.short_name ?? l.route.route_id) : null,
          from: l.from.name,
          to: l.to.name,
          dep: t(l.departure),
          arr: t(l.arrival),
          distanceM: l.distance_m,
        })),
      })),
    };
  },
};

// ---------- OpenTripPlanner ----------
function otpQuery(pair: Pair, first: number): string {
  const loc = (c: { lat: number; lon: number }) => `{location:{coordinate:{latitude:${c.lat},longitude:${c.lon}}}}`;
  const query = `{ planConnection(origin:${loc(pair.from)} destination:${loc(pair.to)}
    dateTime:{earliestDeparture:"${DEPARTURE}"} first:${first}) {
    routingErrors{code}
    edges{node{start end duration numberOfTransfers walkDistance
      legs{mode distance from{name departure{scheduledTime}} to{name arrival{scheduledTime}} route{shortName}}}}}}`;
  return JSON.stringify({ query });
}
function otp(name: "otp" | "otp-first50" | "otp-b", first: number, base = OTP_URL): System {
  const post = (pair: Pair) =>
    fetch(`${base}/otp/gtfs/v1`, { method: "POST", headers: { "content-type": "application/json" }, body: otpQuery(pair, first) });
  return {
    name,
    async raw(pair) {
      const r = await post(pair);
      await r.arrayBuffer();
      if (!r.ok) throw new Error(`otp ${r.status}`);
    },
    async plan(pair) {
      const r = await post(pair);
      const j: any = await r.json();
      if (j.errors) throw new Error(`otp graphql: ${JSON.stringify(j.errors).slice(0, 300)}`);
      const pc = j.data.planConnection;
      return {
        serverMs: null,
        warnings: (pc.routingErrors ?? []).map((e: any) => e.code),
        itineraries: pc.edges.map(({ node: n }: any): Itin => ({
          start: t(n.start),
          end: t(n.end),
          durationS: n.duration,
          transfers: n.numberOfTransfers,
          walkM: Math.round(n.walkDistance),
          legs: n.legs.map((l: any): Leg => ({
            mode: l.mode,
            route: l.route?.shortName ?? null,
            from: l.from.name,
            to: l.to.name,
            dep: t(l.from.departure.scheduledTime),
            arr: t(l.to.arrival.scheduledTime),
            distanceM: Math.round(l.distance),
          })),
        })),
      };
    },
  };
}

// ---------- stats ----------
const pct = (sorted: number[], q: number) => {
  if (!sorted.length) return NaN;
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.ceil(q * sorted.length) - 1));
  return sorted[idx]!;
};
function stats(ms: number[]) {
  const s = [...ms].sort((a, b) => a - b);
  const mean = s.reduce((a, b) => a + b, 0) / (s.length || 1);
  return { n: s.length, min: s[0]!, p50: pct(s, 0.5), p95: pct(s, 0.95), max: s[s.length - 1]!, mean };
}
const now = () => performance.now();

async function timed(sys: System, pair: Pair): Promise<number> {
  const t0 = now();
  await sys.raw(pair);
  return now() - t0;
}

// ---------- latency (single client) ----------
async function latency(sys: System) {
  // global warm-up: round-robin over all pairs so JIT/caches see every route
  for (let i = 0; i < WARMUP * PAIRS.length; i++) await sys.raw(PAIRS[i % PAIRS.length]!);
  const out: Record<string, ReturnType<typeof stats>> = {};
  for (const pair of PAIRS) {
    const xs: number[] = [];
    for (let i = 0; i < RUNS; i++) xs.push(await timed(sys, pair));
    out[pair.id] = stats(xs);
    console.error(`  ${sys.name} ${pair.id}: p50 ${out[pair.id]!.p50.toFixed(1)} ms p95 ${out[pair.id]!.p95.toFixed(1)} ms`);
  }
  return out;
}

// ---------- concurrent load (closed loop) ----------
async function load(sys: System, clients: number) {
  const lat: number[] = [];
  let errors = 0;
  const end = now() + CONC_SECONDS * 1000;
  const t0 = now();
  await Promise.all(
    Array.from({ length: clients }, async (_, c) => {
      let i = c; // desynchronise clients over the pairs
      while (now() < end) {
        const pair = PAIRS[i++ % PAIRS.length]!;
        const s = now();
        try {
          await sys.raw(pair);
          lat.push(now() - s);
        } catch {
          errors++;
        }
      }
    }),
  );
  const elapsed = (now() - t0) / 1000;
  return { clients, seconds: elapsed, requests: lat.length, errors, throughput_rps: lat.length / elapsed, latency: stats(lat) };
}

// ---------- quality ----------
const rome = new Intl.DateTimeFormat("it-IT", { timeZone: "Europe/Rome", hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const hhmm = (ms: number) => rome.format(new Date(ms));
// An itinerary's identity for cross-system comparison: boarding time + route name of each transit leg.
const transitSig = (it: Itin) =>
  it.legs
    .filter((l) => l.mode !== "walk" && l.mode !== "WALK")
    .map((l) => `${hhmm(l.dep)} ${l.route ?? "?"}`)
    .join(" > ");
const maxWalkLeg = (p: Plan) =>
  Math.max(0, ...p.itineraries.flatMap((i) => i.legs.filter((l) => l.mode.toLowerCase() === "walk").map((l) => l.distanceM)));
const walkOnly = (it: Itin) => it.legs.every((l) => l.mode === "walk" || l.mode === "WALK");

function summarise(p: Plan) {
  const its = p.itineraries;
  const transit = its.filter((i) => !walkOnly(i));
  const earliest = its.length ? Math.min(...its.map((i) => i.end)) : null;
  const earliestTransit = transit.length ? Math.min(...transit.map((i) => i.end)) : null;
  const fastest = its.length ? its.reduce((a, b) => (b.durationS < a.durationS ? b : a)) : null;
  return {
    count: its.length,
    transit_count: transit.length,
    walk_only: its.length - transit.length,
    earliest_arrival: earliest ? hhmm(earliest) : null,
    earliest_arrival_ms: earliest,
    earliest_transit_arrival: earliestTransit ? hhmm(earliestTransit) : null,
    earliest_transit_arrival_ms: earliestTransit,
    min_transfers: its.length ? Math.min(...its.map((i) => i.transfers)) : null,
    fastest_duration_min: fastest ? Math.round(fastest.durationS / 60) : null,
    modes: [...new Set(its.flatMap((i) => i.legs.map((l) => l.mode.toLowerCase())))].sort(),
    itineraries: its.map((i) => ({
      dep: hhmm(i.start),
      arr: hhmm(i.end),
      min: Math.round(i.durationS / 60),
      transfers: i.transfers,
      walk_m: i.walkM,
      sig: transitSig(i) || "walk",
      legs: i.legs.map((l) => `${l.mode.toLowerCase()}${l.route ? " " + l.route : ""}`).join(" | "),
    })),
    sigs: its.map(transitSig),
    max_walk_leg_m: maxWalkLeg(p),
    warnings: p.warnings,
  };
}

function compare(sa: ReturnType<typeof summarise>, sb: ReturnType<typeof summarise>) {
  return {
    ...sb,
    earliest_arrival_diff_min:
      sa.earliest_arrival_ms != null && sb.earliest_arrival_ms != null ? Math.round((sb.earliest_arrival_ms - sa.earliest_arrival_ms) / 60000) : null,
    same_earliest_arrival: sa.earliest_arrival_ms === sb.earliest_arrival_ms,
    common_itineraries: sa.sigs.filter((s) => sb.sigs.includes(s) && s !== "").length,
  };
}

async function quality() {
  const out: Record<string, unknown> = {};
  for (const pair of PAIRS) {
    const [a, b, c] = await Promise.all([tm.plan(pair), otp("otp", MAX_ITIN).plan(pair), otp("otp-b", MAX_ITIN, OTP_B_URL).plan(pair)]);
    const sa = summarise(a);
    out[pair.id] = { tm: sa, otp: compare(sa, summarise(b)), "otp-b": compare(sa, summarise(c)) };
  }
  return out;
}

/** Effective walking speed of every walk leg of all itineraries over all pairs (m/s). */
async function walkSpeeds() {
  const res: Record<string, { speed_mps: number; distance_m: number }> = {};
  const systems: System[] = [tm, otp("otp", MAX_ITIN), otp("otp-b", MAX_ITIN, OTP_B_URL)];
  for (const sys of systems) {
    let d = 0;
    let s = 0;
    for (const pair of PAIRS) {
      for (const it of (await sys.plan(pair)).itineraries)
        for (const l of it.legs) if (l.mode.toLowerCase() === "walk" && l.distanceM > 0) { d += l.distanceM; s += (l.arr - l.dep) / 1000; }
    }
    res[sys.name] = { speed_mps: d / s, distance_m: d };
  }
  return res;
}

// ---------- main ----------
async function main() {
  console.error(`departure ${DEPARTURE}, ${RUNS} runs/pair after ${WARMUP * PAIRS.length} warm-up requests, itineraries ${MAX_ITIN}`);
  const all: System[] = [tm, otp("otp", MAX_ITIN), otp("otp-b", MAX_ITIN, OTP_B_URL), otp("otp-first50", 50)];
  const systems = all.filter((s) => SYSTEMS.includes(s.name));
  const merging = existsSync(OUT) && (PHASES.length < 3 || SYSTEMS.length < 4);
  const result: any = merging
    ? JSON.parse(readFileSync(OUT, "utf8"))
    : { latency: {}, load: {} };
  const meta = {
    when: new Date().toISOString(), departure: DEPARTURE, runs: RUNS, warmup_per_pair: WARMUP, itineraries: MAX_ITIN,
    conc: CONC, conc_seconds: CONC_SECONDS, node: process.version,
  };
  if (merging) {
    // keep the original run's meta; only record what was re-run
    result.meta.reruns = [...(result.meta.reruns ?? []), { systems: SYSTEMS, phases: PHASES, at: meta.when, runs: RUNS, conc_seconds: CONC_SECONDS }];
  } else result.meta = meta;
  result.pairs = PAIRS.map(({ id, name, kind }) => ({ id, name, kind }));
  if (PHASES.includes("quality")) {
    console.error("quality");
    result.quality = await quality();
    result.walk_speeds = await walkSpeeds();
  }
  for (const sys of systems) {
    if (PHASES.includes("latency")) {
      console.error(`latency ${sys.name}`);
      result.latency[sys.name] = await latency(sys);
    }
    if (PHASES.includes("load")) {
      result.load[sys.name] = [];
      for (const c of CONC) {
        console.error(`load ${sys.name} x${c}`);
        const r = await load(sys, c);
        console.error(`  ${r.throughput_rps.toFixed(1)} req/s, p50 ${r.latency.p50.toFixed(1)} p95 ${r.latency.p95.toFixed(1)} errors ${r.errors}`);
        result.load[sys.name].push(r);
      }
    }
  }
  mkdirSync(dirname(OUT), { recursive: true });
  writeFileSync(OUT, JSON.stringify(result, null, 1));
  console.error(`wrote ${OUT}`);
}
main().catch((e) => {
  console.error(e);
  process.exit(1);
});
