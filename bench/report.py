#!/usr/bin/env python3
"""Turns results/*.json into results/results.md (tables + notes.md) and results/latency.png.

    python3 bench/report.py [--out-dir DIR]     # needs matplotlib for the chart
"""
import json, os, statistics, sys

here = os.path.dirname(os.path.abspath(__file__))
res = os.path.join(here, "results")
out_dir = sys.argv[sys.argv.index("--out-dir") + 1] if "--out-dir" in sys.argv else res
os.makedirs(out_dir, exist_ok=True)

bench = json.load(open(os.path.join(res, "bench.json")))
tm_life = json.load(open(os.path.join(res, "tm-lifecycle.json")))["runs"]
meta = bench["meta"]
pairs = [p for p in bench["pairs"] if p["id"] in bench["latency"]]  # not those that failed


def med(xs):
    return statistics.median(xs)


def rng(xs, nd=1):
    xs = [round(x, nd) for x in xs]
    return f"{med(xs):g} ({min(xs):g}-{max(xs):g})" if len(xs) > 1 else f"{xs[0]:g}"


md = []
w = md.append

# ---- lifecycle ----
w("## Startup and memory\n")
w(f"The table reports the median and range (minimum to maximum) across {len(tm_life)} cold starts with fresh containers and a warm page cache.\n")
tm_core_peak = [r["peak_rss_mb"]["core"] for r in tm_life]
tm_graph_peak_sum = [sum(r["peak_rss_mb"][k] for k in ("actv", "mom", "tren")) for r in tm_life]
tm_total_peak = [a + b for a, b in zip(tm_core_peak, tm_graph_peak_sum)]
tm_idle = [sum(r["rss_mb"].values()) for r in tm_life]
w("| Metric | TransitMesh (core + 3 graphs) |")
w("| --- | --- |")
w(f"| Total time to readiness | {rng([r['total_ready_s'] for r in tm_life])} s |")
w(f"| Time until all 3 graphs were ready | {rng([r['graphs_ready_s'] for r in tm_life])} s (actv {rng([r['actv_ready_s'] for r in tm_life])} s, mom {rng([r['mom_ready_s'] for r in tm_life])} s, tren {rng([r['tren_ready_s'] for r in tm_life])} s) |")
w(f"| Additional time until the core was ready | {rng([r['core_ready_after_graphs_s'] for r in tm_life])} s |")
w(f"| Sum of individual peak RSS values | {rng(tm_total_peak, 0)} MB total (core {rng(tm_core_peak, 0)}, actv {rng([r['peak_rss_mb']['actv'] for r in tm_life], 0)}, mom {rng([r['peak_rss_mb']['mom'] for r in tm_life], 0)}, tren {rng([r['peak_rss_mb']['tren'] for r in tm_life], 0)}) |")
w(f"| Idle RSS after startup | {rng(tm_idle, 0)} MB total (core {rng([r['rss_mb']['core'] for r in tm_life], 0)}, actv {rng([r['rss_mb']['actv'] for r in tm_life], 0)}, mom {rng([r['rss_mb']['mom'] for r in tm_life], 0)}, tren {rng([r['rss_mb']['tren'] for r in tm_life], 0)}) |")
w("")

# ---- latency ----
L = bench["latency"]
w(f"## Single-client latency\n\nThe client measured elapsed time in milliseconds for {meta['runs']} requests per pair after {meta['warmup_per_pair'] * len(pairs)} warm-up requests.\n")
w("| Pair | p50 (ms) | p95 (ms) | min (ms) | max (ms) | mean (ms) |")
w("| --- | ---: | ---: | ---: | ---: | ---: |")
for p in pairs:
    s = L[p["id"]]
    w(f"| {p['name']} | {s['p50']:.1f} | {s['p95']:.1f} | {s['min']:.1f} | {s['max']:.1f} | {s['mean']:.1f} |")
def allp(key):
    return statistics.median([L[p["id"]][key] for p in pairs])
w(f"| **Median across pairs** | {allp('p50'):.1f} | {allp('p95'):.1f} | {allp('min'):.1f} | {allp('max'):.1f} | {allp('mean'):.1f} |")
w("")

# ---- load ----
w(f"## Concurrent load\n\nLocal clients ran in a closed loop for {meta['conc_seconds']} s per load level, cycling through all {len(pairs)} pairs.\n")
w("| Clients | Throughput (req/s) | p50 (ms) | p95 (ms) | Errors |")
w("| ---: | ---: | ---: | ---: | ---: |")
for r in bench["load"]:
    w(f"| {r['clients']} | {r['throughput_rps']:.1f} | {r['latency']['p50']:.1f} | {r['latency']['p95']:.1f} | {r['errors']} |")
w("")

# ---- quality ----
Q = bench["quality"]
ws = bench["walk_speed"]
w(f"## Itinerary quality\n\nThe client sent one request per pair. The default departure was {meta['departure']} and the limit was {meta['itineraries']} itineraries.\n")
w(f"Across all walking legs ({ws['distance_m']} m in total), the effective walking speed was {ws['speed_mps']:.2f} m/s.\n")
w("| Pair | Itineraries | Dominated | Earliest arrival | Fewest transfers | Shortest duration (min) | Longest walk (m) |")
w("| --- | ---: | ---: | :---: | ---: | ---: | ---: |")
for p in pairs:
    q = Q[p["id"]]
    tr = q["min_transfers"] if q["min_transfers"] is not None else "-"
    fast = q["fastest_duration_min"] if q["fastest_duration_min"] is not None else "-"
    w(f"| {p['name']} | {q['count']} | {q.get('dominated', '-')} | {q['earliest_arrival'] or '-'} | {tr} | {fast} | {q['max_walk_leg_m']} |")
w("")
w("Each entry lists departure and arrival times, duration in minutes, transfers, walking distance in metres and the sequence of legs.\n")
for p in pairs:
    q = Q[p["id"]]
    w(f"<details><summary>{p['name']}</summary>\n")
    if q["warnings"]:
        w(f"Warnings: {', '.join(q['warnings'])}\n")
    for it in q["itineraries"]:
        w(f"- {it['dep']}-{it['arr']} ({it['min']} min, transfers {it['transfers']}, {it['walk_m']} m on foot) | {it['legs']}")
    if not q["itineraries"]:
        w("- No itinerary returned.")
    w("\n</details>\n")

notes = os.path.join(here, "notes.md")
body = "\n".join(md)
head = f"# TransitMesh benchmark results\n\nThe `bench/` client recorded these results at {meta['when']} with a default departure of `{meta['departure']}` and Node {meta['node']}.\n\n"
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

labels = [p["name"] for p in pairs]
y = np.arange(len(pairs))
bw = 0.38
p50 = [L[p["id"]]["p50"] for p in pairs]
p95 = [L[p["id"]]["p95"] for p in pairs]

fig, ax = plt.subplots(figsize=(11, 1.5 + 0.32 * len(pairs)))
ax.barh(y - bw / 2, p50, bw, label="p50", color="#2a9d8f")
ax.barh(y + bw / 2, p95, bw, label="p95", color="#2a9d8f", alpha=0.45, hatch="//")
ax.set_yticks(y)
ax.set_yticklabels(labels, fontsize=8)
ax.invert_yaxis()
ax.margins(y=0.01)
ax.set_xlabel("Latency, ms (client-side, single client)")
ax.set_title(f"Plan latency per OD pair ({meta['runs']} runs each after warm-up, {meta['itineraries']} itineraries)", fontsize=11)
ax.legend(fontsize=9)
ax.grid(axis="x", alpha=0.3)
fig.tight_layout()
fig.savefig(os.path.join(out_dir, "latency.png"), dpi=130)
print("wrote", os.path.join(out_dir, "latency.png"))
