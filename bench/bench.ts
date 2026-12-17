// Query benchmark for TransitMesh (POST /plan).
// Zero dependencies; run with Node >= 22.18 (native TypeScript stripping):
//   node bench/bench.ts --out bench/results/bench.json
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
const DEPARTURE = opt("departure", "2026-11-30T08:00:00+01:00");
const RUNS = Number(opt("runs", "30"));
const WARMUP = Number(opt("warmup", "20"));
const CONC = opt("conc", "4,16").split(",").map(Number);
const CONC_SECONDS = Number(opt("conc-seconds", "20"));
const OUT = opt("out", "bench/results/bench.json");
const MAX_ITIN = Number(opt("itineraries", "5"));
// Re-run part of the benchmark and merge it into OUT:
//   --phases latency   (phases: quality,latency,load)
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

const t = (s: string) => Date.parse(s);

// ---------- TransitMesh client ----------
function tmBody(pair: Pair): string {
  return JSON.stringify({ from: pair.from, to: pair.to, departure: DEPARTURE, max_itineraries: MAX_ITIN });
}

/** Same request as plan(), body not parsed: used for latency and load timing. */
async function rawPlan(pair: Pair): Promise<void> {
  const r = await fetch(`${TM_URL}/plan`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: tmBody(pair),
  });
  await r.arrayBuffer();
  if (!r.ok) throw new Error(`tm ${r.status}`);
}

async function fetchPlan(pair: Pair): Promise<Plan> {
  const r = await fetch(`${TM_URL}/plan`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: tmBody(pair),
  });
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

async function timed(pair: Pair): Promise<number> {
  const t0 = now();
  await rawPlan(pair);
  return now() - t0;
}

// ---------- latency (single client) ----------
async function latency() {
  // global warm-up: round-robin over all pairs so caches see every route
  for (let i = 0; i < WARMUP * PAIRS.length; i++) await rawPlan(PAIRS[i % PAIRS.length]!);
  const out: Record<string, ReturnType<typeof stats>> = {};
  for (const pair of PAIRS) {
    const xs: number[] = [];
    for (let i = 0; i < RUNS; i++) xs.push(await timed(pair));
    out[pair.id] = stats(xs);
    console.error(`  ${pair.id}: p50 ${out[pair.id]!.p50.toFixed(1)} ms p95 ${out[pair.id]!.p95.toFixed(1)} ms`);
  }
  return out;
}

// ---------- concurrent load (closed loop) ----------
async function load(clients: number) {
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
          await rawPlan(pair);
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
const transitSig = (it: Itin) =>
  it.legs
    .filter((l) => l.mode.toLowerCase() !== "walk")
    .map((l) => `${hhmm(l.dep)} ${l.route ?? "?"}`)
    .join(" > ");
const maxWalkLeg = (p: Plan) =>
  Math.max(0, ...p.itineraries.flatMap((i) => i.legs.filter((l) => l.mode.toLowerCase() === "walk").map((l) => l.distanceM)));
const walkOnly = (it: Itin) => it.legs.every((l) => l.mode.toLowerCase() === "walk");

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

async function quality() {
  const out: Record<string, ReturnType<typeof summarise>> = {};
  let walkDistM = 0;
  let walkSec = 0;
  for (const pair of PAIRS) {
    const p = await fetchPlan(pair);
    out[pair.id] = summarise(p);
    for (const it of p.itineraries) {
      for (const l of it.legs) {
        if (l.mode.toLowerCase() === "walk" && l.distanceM > 0) {
          walkDistM += l.distanceM;
          walkSec += (l.arr - l.dep) / 1000;
        }
      }
    }
  }
  return { quality: out, walk_speed: { speed_mps: walkSec > 0 ? walkDistM / walkSec : 0, distance_m: walkDistM } };
}

// ---------- main ----------
async function main() {
  console.error(`departure ${DEPARTURE}, ${RUNS} runs/pair after ${WARMUP * PAIRS.length} warm-up requests, itineraries ${MAX_ITIN}`);
  const merging = existsSync(OUT) && PHASES.length < 3;
  const result: any = merging
    ? JSON.parse(readFileSync(OUT, "utf8"))
    : { latency: {}, load: [] };
  const meta = {
    when: new Date().toISOString(),
    departure: DEPARTURE,
    runs: RUNS,
    warmup_per_pair: WARMUP,
    itineraries: MAX_ITIN,
    conc: CONC,
    conc_seconds: CONC_SECONDS,
    node: process.version,
  };
  if (!merging) result.meta = meta;
  result.pairs = PAIRS.map(({ id, name, kind }) => ({ id, name, kind }));
  if (PHASES.includes("quality")) {
    console.error("quality");
    const q = await quality();
    result.quality = q.quality;
    result.walk_speed = q.walk_speed;
  }
  if (PHASES.includes("latency")) {
    console.error("latency");
    result.latency = await latency();
  }
  if (PHASES.includes("load")) {
    result.load = [];
    for (const c of CONC) {
      console.error(`load x${c}`);
      const r = await load(c);
      console.error(`  ${r.throughput_rps.toFixed(1)} req/s, p50 ${r.latency.p50.toFixed(1)} p95 ${r.latency.p95.toFixed(1)} errors ${r.errors}`);
      result.load.push(r);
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
