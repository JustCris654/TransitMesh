#!/usr/bin/env python3
"""Turns results/*.json into results/results.md (tables + notes.md) and results/latency.png.

    python3 bench/otp-compare/report.py [--out-dir DIR]     # needs matplotlib for the chart
"""
import glob, json, os, statistics, sys

here = os.path.dirname(os.path.abspath(__file__))
res = os.path.join(here, "results")
out_dir = sys.argv[sys.argv.index("--out-dir") + 1] if "--out-dir" in sys.argv else res
os.makedirs(out_dir, exist_ok=True)

bench = json.load(open(os.path.join(res, "bench.json")))
otp_life = [json.load(open(f)) for f in sorted(glob.glob(os.path.join(res, "otp-lifecycle-*.json")))]
tm_life = json.load(open(os.path.join(res, "tm-lifecycle.json")))["runs"]
meta = bench["meta"]
pairs = bench["pairs"]


def med(xs):
    return statistics.median(xs)


def rng(xs, nd=1):
    xs = [round(x, nd) for x in xs]
    return f"{med(xs):g} ({min(xs):g}-{max(xs):g})" if len(xs) > 1 else f"{xs[0]:g}"


md = []
w = md.append

# ---- lifecycle ----
w("## Graph build, startup and memory\n")
w(f"Median (min-max) over {len(otp_life)} OTP runs and {len(tm_life)} TransitMesh runs, cold start of fresh containers, page cache warm.\n")
tm_core_peak = [r["peak_rss_mb"]["core"] for r in tm_life]
tm_graph_peak_sum = [sum(r["peak_rss_mb"][k] for k in ("actv", "mom", "tren")) for r in tm_life]
tm_total_peak = [a + b for a, b in zip(tm_core_peak, tm_graph_peak_sum)]
tm_idle = [sum(r["rss_mb"].values()) for r in tm_life]
mb = lambda b: b / 1048576
w("| Metric | TransitMesh (core + 3 graphs) | OpenTripPlanner 2.10.0 (one graph) |")
w("| --- | --- | --- |")
w(f"| Graph build (time) | none: no build step, GTFS/OSM parsed at every start | {rng([r['otp_build_s'] for r in otp_life])} s |")
w(f"| Graph build peak RSS | n/a (see startup) | {rng([r['otp_build_peak_rss_mb'] for r in otp_life], 0)} MB (-Xmx4g) |")
w(f"| Graph on disk | none (in-memory only); inputs 23.0+4.7+0.8 MB GTFS, 37.5 MB OSM | {rng([mb(r['otp_graph_bytes']) for r in otp_life], 0)} MB graph.obj |")
w(f"| Startup to ready | {rng([r['total_ready_s'] for r in tm_life])} s total (graphs {rng([r['graphs_ready_s'] for r in tm_life])} s, then core {rng([r['core_ready_after_graphs_s'] for r in tm_life])} s) | {rng([r['otp_startup_s'] for r in otp_life])} s (load graph.obj) |")
w(f"| Peak RSS during startup | {rng(tm_total_peak, 0)} MB sum of 4 processes (core {rng(tm_core_peak, 0)}) | {rng([r['otp_startup_peak_rss_mb'] for r in otp_life], 0)} MB (-Xmx3g) |")
w(f"| Idle RSS after start | {rng(tm_idle, 0)} MB sum (core {rng([r['rss_mb']['core'] for r in tm_life], 0)}, actv {rng([r['rss_mb']['actv'] for r in tm_life], 0)}, mom {rng([r['rss_mb']['mom'] for r in tm_life], 0)}, tren {rng([r['rss_mb']['tren'] for r in tm_life], 0)}) | {rng([r['otp_idle_rss_mb'] for r in otp_life], 0)} MB |")
w("")

# ---- latency ----
L = bench["latency"]
w(f"## Query latency, single client (ms, client-side wall time, {meta['runs']} runs per pair after {meta['warmup_per_pair'] * len(pairs)} warm-up requests)\n")
w("A = OTP with its native walking model (nominal 1.3 m/s, effective about 1.07), B = OTP with walk speed tuned so the effective speed matches TM (about 1.3 m/s). Both on the same graph.\n")
w("| Pair | TM p50 | TM p95 | OTP A p50 | OTP A p95 | OTP B p50 | OTP B p95 | A/TM p50 |")
w("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
for p in pairs:
    a, b, c = L["tm"][p["id"]], L["otp"][p["id"]], L["otp-b"][p["id"]]
    w(f"| {p['name']} | {a['p50']:.1f} | {a['p95']:.1f} | {b['p50']:.1f} | {b['p95']:.1f} | {c['p50']:.1f} | {c['p95']:.1f} | {b['p50'] / a['p50']:.1f}x |")
def allp(k, key):
    return statistics.median([L[k][p["id"]][key] for p in pairs])
w(f"| **median over pairs** | {allp('tm','p50'):.1f} | {allp('tm','p95'):.1f} | {allp('otp','p50'):.1f} | {allp('otp','p95'):.1f} | {allp('otp-b','p50'):.1f} | {allp('otp-b','p95'):.1f} | {allp('otp','p50') / allp('tm','p50'):.1f}x |")
w("")
w("`first:50` variant of OTP A (returns up to 50 itineraries instead of 5, closer to OTP's own default `numItineraries`):\n")
w("| Pair | OTP A first:5 p50 / p95 | OTP A first:50 p50 / p95 |")
w("| --- | ---: | ---: |")
for p in pairs:
    b, c = L["otp"][p["id"]], L["otp-first50"][p["id"]]
    w(f"| {p['name']} | {b['p50']:.1f} / {b['p95']:.1f} | {c['p50']:.1f} / {c['p95']:.1f} |")
w("")

# ---- load ----
w(f"## Concurrent load (closed loop, {meta['conc_seconds']} s per level, requests cycle over the {len(pairs)} pairs, client on the same machine)\n")
w("| System | Clients | Throughput (req/s) | p50 ms | p95 ms | Errors |")
w("| --- | ---: | ---: | ---: | ---: | ---: |")
names = {"tm": "TransitMesh", "otp": "OTP A first:5", "otp-b": "OTP B first:5", "otp-first50": "OTP A first:50"}
for k in ("tm", "otp", "otp-b", "otp-first50"):
    for r in bench["load"][k]:
        w(f"| {names[k]} | {r['clients']} | {r['throughput_rps']:.1f} | {r['latency']['p50']:.1f} | {r['latency']['p95']:.1f} | {r['errors']} |")
w("")

# ---- quality ----
Q = bench["quality"]
ws = bench["walk_speeds"]
w("## Result quality (one request per pair, 2026-11-30 08:00 Europe/Rome, 5 itineraries max)\n")
w(f"Effective walking speed over all walk legs returned: TM {ws['tm']['speed_mps']:.2f} m/s, OTP A {ws['otp']['speed_mps']:.2f} m/s, OTP B {ws['otp-b']['speed_mps']:.2f} m/s.\n")
w("Earliest arrival is the earliest `end` over all returned itineraries (including walk-only). `common` = itineraries with the same boarding times and route names on every transit leg as one of TM's. Diff = OTP minus TM, minutes (positive = OTP arrives later).\n")
w("| Pair | TM n / earliest / min transfers | OTP A n / earliest / min transfers | A diff | A common | OTP B n / earliest / min transfers | B diff | B common |")
w("| --- | --- | --- | ---: | ---: | --- | ---: | ---: |")
fmt = lambda x: f"{x['count']} / {x['earliest_arrival'] or '-'} / {x['min_transfers'] if x['min_transfers'] is not None else '-'}"
for p in pairs:
    q = Q[p["id"]]
    da, db = q["otp"]["earliest_arrival_diff_min"], q["otp-b"]["earliest_arrival_diff_min"]
    w(f"| {p['name']} | {fmt(q['tm'])} | {fmt(q['otp'])} | {da if da is not None else '-'} | {q['otp']['common_itineraries']} | {fmt(q['otp-b'])} | {db if db is not None else '-'} | {q['otp-b']['common_itineraries']} |")
w("")
w("Longest single walk leg returned (m): " + "; ".join(f"{p['id']}: TM {Q[p['id']]['tm']['max_walk_leg_m']}, A {Q[p['id']]['otp']['max_walk_leg_m']}, B {Q[p['id']]['otp-b']['max_walk_leg_m']}" for p in pairs) + "\n")
w("Itineraries per pair (departure-arrival, minutes, transfers, walk metres, legs):\n")
for p in pairs:
    q = Q[p["id"]]
    w(f"<details><summary>{p['name']}</summary>\n")
    for sysname, label in (("tm", "TransitMesh"), ("otp", "OTP A"), ("otp-b", "OTP B")):
        w(f"**{label}**" + (f" (warnings: {', '.join(q[sysname]['warnings'])})" if q[sysname]["warnings"] else "") + "\n")
        for it in q[sysname]["itineraries"]:
            w(f"- {it['dep']}-{it['arr']} ({it['min']} min, {it['transfers']} transfers, walk {it['walk_m']} m): {it['legs']}")
        if not q[sysname]["itineraries"]:
            w("- (none)")
        w("")
    w("</details>\n")

notes = os.path.join(here, "notes.md")
body = "\n".join(md)
head = f"# TransitMesh vs OpenTripPlanner 2.10.0\n\nGenerated {meta['when']} by `bench/otp-compare` (departure `{meta['departure']}`, Node {meta['node']}).\n\n"
text = head + (open(notes).read() + "\n\n" if os.path.exists(notes) else "") + body + "\n"
open(os.path.join(out_dir, "results.md"), "w").write(text)
print("wrote", os.path.join(out_dir, "results.md"))

# ---- chart ----
try:
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    import numpy as np
except ImportError:
    print("matplotlib missing: no chart (pip install matplotlib)")
    sys.exit(0)

labels = [p["name"].replace(" → ", "\n→ ").replace(" (", "\n(") for p in pairs]
x = np.arange(len(pairs))
bw = 0.13
series = [("tm", "TransitMesh", "#2a9d8f"), ("otp", "OTP 2.10.0 A (native walking)", "#e76f51"), ("otp-b", "OTP 2.10.0 B (walk tuned to TM)", "#e9c46a")]
fig, ax = plt.subplots(figsize=(18, 7))
for i, (k, label, color) in enumerate(series):
    p50 = [L[k][p["id"]]["p50"] for p in pairs]
    p95 = [L[k][p["id"]]["p95"] for p in pairs]
    ax.bar(x + (2 * i - 2.5) * bw, p50, bw, label=f"{label} p50", color=color)
    ax.bar(x + (2 * i - 1.5) * bw, p95, bw, label=f"{label} p95", color=color, alpha=0.45, hatch="//")
ax.set_xticks(x)
ax.set_xticklabels(labels, fontsize=7.5)
ax.set_ylabel("latency, ms (client-side, single client)")
ax.set_title(f"Plan latency per OD pair, {meta['runs']} runs each after warm-up, departure {meta['departure']}, 5 itineraries")
ax.legend(ncol=3, fontsize=8)
ax.grid(axis="y", alpha=0.3)
fig.tight_layout()
fig.savefig(os.path.join(out_dir, "latency.png"), dpi=130)
print("wrote", os.path.join(out_dir, "latency.png"))
