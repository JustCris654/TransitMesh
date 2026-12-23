// Query benchmark for TransitMesh (POST /plan), and the comparison of two results.
// Zero dependencies; run with Node >= 22.18 (native TypeScript stripping):
//   node bench/bench.ts --tm http://127.0.0.1:8080 --out before.json
//   node bench/bench.ts compare before.json after.json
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
const DEPARTURE = opt("departure", "2026-12-16T08:00:00+01:00");
const RUNS = Number(opt("runs", "30"));
const WARMUP = Number(opt("warmup", "20"));
const CONC = opt("conc", "4,16").split(",").map(Number);
const CONC_SECONDS = Number(opt("conc-seconds", "20"));
const OUT = opt("out", "bench/results/bench.json");
const MAX_ITIN = Number(opt("itineraries", "5"));
// Output of measure-native.sh, stored in the result for the comparison.
const LIFECYCLE = opt("lifecycle", "");
// Re-run part of the benchmark and merge it into OUT:
//   --phases latency   (phases: quality,latency,load)
const PHASES = opt("phases", "quality,latency,load").split(",");

// ---------- TransitMesh client ----------
/** `--departure` with the date or the time of the pair, if it has its own. */
function departureOf(pair: Pair): string {
  const [date, rest] = DEPARTURE.split("T") as [string, string];
  return `${pair.date ?? date}T${pair.time ? `${pair.time}:00${rest.slice(8)}` : rest}`;
}

/** The body text and the time until it was read; throws with the message of an error answer. */
async function post(pair: Pair): Promise<{ text: string; ms: number }> {
  const t0 = performance.now();
  const r = await fetch(`${TM_URL}/plan`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ from: pair.from, to: pair.to, departure: departureOf(pair), max_itineraries: MAX_ITIN }),
  });
  const text = await r.text();
  const ms = performance.now() - t0;
  if (!r.ok) throw new Error(`${pair.id}: HTTP ${r.status} ${text}`);
  return { text, ms };
}

// ---------- stats ----------
const sum = (xs: number[]) => xs.reduce((a, b) => a + b, 0);
const mean = (xs: number[]) => sum(xs) / (xs.length || 1);
function stats(ms: number[]) {
  const s = [...ms].sort((a, b) => a - b);
  const pct = (q: number) => s[Math.max(0, Math.ceil(q * s.length) - 1)] ?? NaN;
  return { n: s.length, min: s[0]!, p50: pct(0.5), p95: pct(0.95), max: s[s.length - 1]!, mean: mean(s) };
}
const median = (xs: number[]) => stats(xs).p50;

// ---------- latency (single client) ----------
async function latency(pairs: Pair[]) {
  // global warm-up: round-robin over all pairs so caches see every route
  for (let i = 0; i < WARMUP * pairs.length; i++) await post(pairs[i % pairs.length]!);
  const ms = new Map(pairs.map((p) => [p.id, [] as number[]]));
  const timings = new Map(pairs.map((p) => [p.id, [] as any[]]));
  // Round-robin, so that a slow moment of the machine does not hit one pair only.
  for (let i = 0; i < RUNS; i++) {
    for (const pair of pairs) {
      const r = await post(pair);
      ms.get(pair.id)!.push(r.ms);
      timings.get(pair.id)!.push(JSON.parse(r.text).timing);
    }
  }
  const out: Record<string, any> = {};
  for (const { id } of pairs) {
    // The core reports whole milliseconds: a mean keeps more than a median.
    const server = Object.fromEntries(
      ["total_ms", "graph_wall_ms", "graph_calls", "rounds"].map((k) => [k, mean(timings.get(id)!.map((t) => t[k] ?? 0))]),
    );
    out[id] = { ...stats(ms.get(id)!), server };
    console.error(`  ${id}: p50 ${out[id].p50.toFixed(1)} ms p95 ${out[id].p95.toFixed(1)} ms`);
  }
  return out;
}

// ---------- concurrent load (closed loop) ----------
async function load(pairs: Pair[], clients: number) {
  const lat: number[] = [];
  let errors = 0;
  const t0 = performance.now();
  const end = t0 + CONC_SECONDS * 1000;
  await Promise.all(
    Array.from({ length: clients }, async (_, c) => {
      let i = c; // desynchronise clients over the pairs
      while (performance.now() < end) {
        try {
          lat.push((await post(pairs[i++ % pairs.length]!)).ms);
        } catch {
          errors++;
        }
      }
    }),
  );
  const elapsed = (performance.now() - t0) / 1000;
  return { clients, seconds: elapsed, requests: lat.length, errors, throughput_rps: lat.length / elapsed, latency: stats(lat) };
}

// ---------- quality ----------
const rome = new Intl.DateTimeFormat("it-IT", { timeZone: "Europe/Rome", hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const hhmm = (ms: number) => rome.format(new Date(ms));

/** One itinerary of the result file. */
interface Option {
  dep_ms: number;
  arr_ms: number;
  dep: string;
  arr: string;
  min: number;
  transfers: number;
  walk_m: number;
  /** Departure and line of every ride, or "walk". */
  sig: string;
  legs: string;
}

function option(it: any): Option {
  const rides = it.legs.filter((l: any) => l.mode !== "walk");
  const line = (l: any) => l.route?.short_name ?? l.route?.route_id ?? "";
  const [dep_ms, arr_ms] = [Date.parse(it.departure), Date.parse(it.arrival)];
  return {
    dep_ms,
    arr_ms,
    dep: hhmm(dep_ms),
    arr: hhmm(arr_ms),
    min: Math.round(it.duration_s / 60),
    transfers: it.transfers,
    walk_m: it.walk_distance_m,
    sig: rides.map((l: any) => `${hhmm(Date.parse(l.departure))} ${line(l) || "?"}`).join(" > ") || "walk",
    legs: it.legs.map((l: any) => `${l.mode} ${line(l)}`.trim()).join(" | "),
  };
}

/** `b` is as good as `a` in departure, arrival and transfers, give or take `slack` ms. */
const covers = (b: Option, a: Option, slack = 0) =>
  b.dep_ms >= a.dep_ms - slack && b.arr_ms <= a.arr_ms + slack && b.transfers <= a.transfers;
/** The direct walk is left out: a ride may be slower than walking and still useful. */
const rides = (options: Option[]) => options.filter((o) => o.sig !== "walk");
/** Options that another one beats. Of equal ones, the first counts as good. */
const dominated = (options: Option[]) =>
  options.filter((a, i) => options.some((b, j) => i !== j && covers(b, a) && (!covers(a, b) || j < i)));

async function quality() {
  const out: Record<string, any> = {};
  let walkDistM = 0;
  let walkSec = 0;
  for (const pair of PAIRS) {
    let plan: any;
    try {
      plan = JSON.parse((await post(pair)).text);
    } catch (e) {
      // e.g. outside the coverage of a smaller stack: no timing for this pair
      out[pair.id] = { error: String(e), itineraries: [] };
      console.error(`  ${e}`);
      continue;
    }
    const walks = plan.itineraries.flatMap((i: any) => i.legs.filter((l: any) => l.mode === "walk"));
    walkDistM += sum(walks.map((l: any) => l.distance_m));
    walkSec += sum(walks.map((l: any) => l.duration_s));
    const options: Option[] = plan.itineraries.map(option);
    const first = options[0]; // sorted by arrival, then transfers
    const worse = dominated(rides(options)).length;
    out[pair.id] = {
      departure: departureOf(pair),
      count: options.length,
      non_dominated: rides(options).length - worse,
      dominated: worse,
      earliest_arrival: first?.arr ?? null,
      wait_and_travel_min: first ? (first.arr_ms - Date.parse(departureOf(pair))) / 60_000 : null,
      transfers: first?.transfers ?? null,
      walk_m: first?.walk_m ?? null,
      min_transfers: options.length ? Math.min(...options.map((o) => o.transfers)) : null,
      fastest_duration_min: options.length ? Math.min(...options.map((o) => o.min)) : null,
      max_walk_leg_m: Math.max(0, ...walks.map((l: any) => l.distance_m)),
      itineraries: options,
      warnings: plan.warnings.map((w: any) => w.code),
    };
  }
  return { quality: out, walk_speed: { speed_mps: walkSec > 0 ? walkDistM / walkSec : 0, distance_m: walkDistM } };
}

// ---------- compare ----------
/** Differences under a minute are rounding of walks, not another itinerary. */
const SLACK_MS = 60_000;

function compare(before: any, after: any): string {
  const out: string[] = [`| Metric | Before | After | Change |`, `| --- | ---: | ---: | ---: |`];
  const row = (name: string, b: number | undefined, a: number | undefined, digits = 1) => {
    if (b === undefined || a === undefined || Number.isNaN(b) || Number.isNaN(a)) return;
    const change = b === a ? "0 %" : b === 0 ? "new" : `${a > b ? "+" : ""}${(((a - b) / b) * 100).toFixed(1)} %`;
    out.push(`| ${name} | ${b.toFixed(digits)} | ${a.toFixed(digits)} | ${change} |`);
  };
  const shared = before.pairs.filter((p: any) => before.quality[p.id] && after.quality[p.id]);
  const both = (get: (r: any, id: string) => any) => (name: string, fold: (xs: number[]) => number, digits?: number) => {
    // Only pairs with a value on both sides, so that the totals are comparable.
    const values = shared.map((p: any) => [get(before, p.id), get(after, p.id)]).filter((v: any) => v.every((x: any) => x != null));
    if (values.length) row(name, fold(values.map((v: any) => v[0])), fold(values.map((v: any) => v[1])), digits);
  };
  both((r, id) => r.quality[id].itineraries.length === 0 ? 1 : 0)("Pairs without an itinerary", sum, 0);
  both((r, id) => r.quality[id].wait_and_travel_min)("Departure to earliest arrival, mean (min)", mean);
  both((r, id) => r.quality[id].itineraries[0]?.min)("Travel time of the earliest arrival, mean (min)", mean);
  both((r, id) => r.quality[id].transfers)("Transfers of the earliest arrival, mean", mean, 2);
  both((r, id) => r.quality[id].walk_m)("Walking of the earliest arrival, mean (m)", mean, 0);
  both((r, id) => r.quality[id].non_dominated)("Non-dominated options, total", sum, 0);
  both((r, id) => r.quality[id].dominated)("Dominated options, total", sum, 0);
  const latencies = (key: string) => both((r, id) => r.latency[id]?.[key]);
  latencies("p50")("Latency p50, median over pairs (ms)", median);
  latencies("p95")("Latency p95, median over pairs (ms)", median);
  const server = (key: string) => both((r, id) => r.latency[id]?.server?.[key]);
  server("total_ms")("Server time, mean over pairs (ms)", mean);
  server("graph_wall_ms")("Server time waiting for graphs, mean (ms)", mean);
  server("graph_calls")("Graph calls per plan, mean", mean);
  server("rounds")("RAPTOR rounds per plan, mean", mean);
  for (const b of before.load) {
    const a = after.load.find((l: any) => l.clients === b.clients);
    if (!a) continue;
    row(`Throughput, ${b.clients} clients (req/s)`, b.throughput_rps, a.throughput_rps);
    row(`Latency p95, ${b.clients} clients (ms)`, b.latency.p95, a.latency.p95);
    row(`Errors, ${b.clients} clients`, b.errors, a.errors, 0);
  }
  const lifecycle = (key: string) => [before, after].map((r) => r.lifecycle && median(r.lifecycle.runs.map((x: any) => x[key])));
  for (const [name, key, digits] of [
    ["Startup, graphs ready (s)", "graphs_ready_s", 2],
    ["Startup, core ready (s)", "ready_s", 2],
    ["Idle RSS, core (MB)", "core_rss_mb", 0],
    ["Idle RSS, all graphs (MB)", "graphs_rss_mb", 0],
    ["Peak RSS during startup, all (MB)", "peak_rss_mb", 0],
  ] as const) {
    const [b, a] = lifecycle(key);
    row(name, b, a, digits);
  }
  for (const p of shared) row(`p50 ${p.id} (ms)`, before.latency[p.id]?.p50, after.latency[p.id]?.p50);

  const lists: Record<string, string[]> = { Better: [], Worse: [], Mixed: [] };
  for (const p of shared) {
    const [failedBefore, failsNow] = [before, after].map((r) => r.quality[p.id].error);
    if (!failedBefore !== !failsNow) {
      lists[failsNow ? "Worse" : "Better"]!.push(`- ${p.name}: ${failsNow ? `now fails: ${failsNow}` : "no longer fails"}`);
      continue;
    }
    const [b, a]: Option[][] = [before, after].map((r) => r.quality[p.id].itineraries);
    const missing = (from: Option[], others: Option[]) => {
      const good = rides(from).filter((o) => !dominated(rides(from)).includes(o));
      return good.filter((o) => !rides(others).some((x) => covers(x, o, SLACK_MS)));
    };
    const [lost, gained] = [missing(b!, a!), missing(a!, b!)];
    const arrival = a![0] && b![0] ? a![0].arr_ms - b![0].arr_ms : 0;
    const fewer = before.quality[p.id].dominated - after.quality[p.id].dominated;
    const notes: string[] = [];
    if (Math.abs(arrival) >= SLACK_MS) notes.push(`earliest arrival ${b![0]!.arr} → ${a![0]!.arr}`);
    const list = (os: Option[]) => os.map((o) => `${o.dep}-${o.arr} (${o.sig})`).join(", ");
    if (lost.length) notes.push(`lost ${list(lost)}`);
    if (gained.length) notes.push(`gained ${list(gained)}`);
    if (fewer) notes.push(`dominated options ${before.quality[p.id].dominated} → ${after.quality[p.id].dominated}`);
    if (!notes.length) continue;
    const better = arrival <= -SLACK_MS || gained.length > 0 || fewer > 0;
    const worse = arrival >= SLACK_MS || lost.length > 0 || fewer < 0;
    lists[better && worse ? "Mixed" : better ? "Better" : "Worse"]!.push(`- ${p.name}: ${notes.join("; ")}`);
  }
  for (const [title, items] of Object.entries(lists)) out.push("", `${title}: ${items.length} of ${shared.length} pairs`, ...(items.length ? ["", ...items] : []));
  return out.join("\n");
}

// ---------- main ----------
async function main() {
  if (argv[0] === "compare") {
    const [before, after] = argv.slice(1, 3).map((f) => JSON.parse(readFileSync(f, "utf8")));
    console.log(compare(before, after));
    return;
  }
  console.error(`departure ${DEPARTURE}, ${RUNS} runs/pair after ${WARMUP * PAIRS.length} warm-up requests, itineraries ${MAX_ITIN}`);
  const merging = existsSync(OUT) && PHASES.length < 3;
  const result: any = merging ? JSON.parse(readFileSync(OUT, "utf8")) : { latency: {}, load: [] };
  if (!merging) {
    result.meta = {
      when: new Date().toISOString(),
      departure: DEPARTURE,
      runs: RUNS,
      warmup_per_pair: WARMUP,
      itineraries: MAX_ITIN,
      conc: CONC,
      conc_seconds: CONC_SECONDS,
      node: process.version,
    };
  }
  result.pairs = PAIRS.map(({ id, name, kind }) => ({ id, name, kind }));
  if (LIFECYCLE) result.lifecycle = JSON.parse(readFileSync(LIFECYCLE, "utf8"));
  if (PHASES.includes("quality")) {
    console.error("quality");
    Object.assign(result, await quality());
  }
  const pairs = PAIRS.filter((p) => !result.quality?.[p.id]?.error);
  if (!pairs.length) throw new Error("no pair can be planned: check --tm and --departure");
  if (PHASES.includes("latency")) {
    console.error("latency");
    result.latency = await latency(pairs);
  }
  if (PHASES.includes("load")) {
    result.load = [];
    for (const c of CONC) {
      console.error(`load x${c}`);
      const r = await load(pairs, c);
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
