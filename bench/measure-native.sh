#!/usr/bin/env bash
# Startup time and RSS of a native stack, on macOS and Linux. JSON on stdout.
#   START="cmd" STOP="cmd" RUNS=3 bench/measure-native.sh CORE_PORT GRAPH_PORT...
# START may return or stay in the foreground. "Peak" is the highest sum of the
# RSS sampled while the stack starts. Without START it measures a running stack.
set -euo pipefail
. "$(dirname "$0")/lib.sh"
runs=${RUNS:-3}; [[ -n "${START:-}" ]] || runs=1
settle=5; peak=0

ready() { curl -fsS -m 1 "http://127.0.0.1:$1/health" 2>/dev/null | grep -q '"ok"'; }
rss() { # PORT...: summed RSS (kB) of the processes that listen on the ports
  local pids; pids=$(for p in "$@"; do lsof -nP -t -iTCP:"$p" -sTCP:LISTEN 2>/dev/null || true; done | sort -u | paste -sd, -)
  [[ -n "$pids" ]] && ps -o rss= -p "$pids" | awk '{s+=$1} END {print s+0}' || echo 0
}
wait_ready() { # PORT...
  for p in "$@"; do
    until ready "$p"; do
      now_rss=$(rss "${ports[@]}"); (( now_rss > peak )) && peak=$now_rss
      sleep 0.05
    done
  done
}

ports=("$@"); core=$1; shift
for i in $(seq "$runs"); do
  peak=0; t0=$(now)
  if [[ -n "${START:-}" ]]; then
    ready "$core" && { echo "a core already answers on port $core" >&2; exit 1; }
    bash -c "$START" >&2 &
  fi
  wait_ready "$@"; t1=$(now)
  wait_ready "$core"; t2=$(now)
  sleep $settle
  c=$(rss "$core"); g=$(rss "$@"); (( c + g > peak )) && peak=$((c + g))
  [[ -n "${STOP:-}" ]] && { bash -c "$STOP" >&2; wait; while ready "$core"; do sleep 0.1; done; }
  echo "$t0 $t1 $t2 $c $g $peak"
done | python3 -c '
import json, os, sys
runs = []
for line in sys.stdin:
    t0, t1, t2, core, graphs, peak = map(float, line.split())
    run = {"core_rss_mb": core / 1024, "graphs_rss_mb": graphs / 1024}
    if os.environ.get("START"):
        run.update(graphs_ready_s=t1 - t0, ready_s=t2 - t0, peak_rss_mb=peak / 1024)
    runs.append({k: round(v, 2) for k, v in run.items()})
print(json.dumps({"runs": runs}, indent=1))'
