#!/usr/bin/env bash
# Lifecycle numbers for OTP: graph build (time, peak RSS, graph.obj size) and
# startup (time to ready, idle RSS). Run from anywhere; prints JSON on stdout.
#   OTP_BUILD_XMX=4g OTP_XMX=3g bench/otp-compare/measure-otp.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/lib.sh"
compose="docker compose -f $here/docker-compose.otp.yml"
$compose --profile build down -v >/dev/null 2>&1 || true

# --- build ---
$compose --profile build rm -sf otp-build >/dev/null 2>&1 || true
t0=$(now)
$compose --profile build run --name otp-build-bench otp-build >"$here/results/otp-build.log" 2>&1 &
runpid=$!
for _ in $(seq 100); do docker inspect otp-build-bench >/dev/null 2>&1 && break; sleep 0.1; done
watch_peak otp-build-bench /tmp/otp-build-peak &
wpid=$!
wait $runpid || { echo "build failed, see results/otp-build.log" >&2; exit 1; }
t1=$(now)
wait $wpid || true
docker rm -f otp-build-bench >/dev/null 2>&1 || true
build_peak=$(cat /tmp/otp-build-peak)
graph_bytes=$(docker run --rm -v otp-compare_otp-graph:/graph --entrypoint sh opentripplanner/opentripplanner:2.10.0 -c 'stat -c %s /graph/graph.obj')

# --- startup (cold JVM, graph from disk) ---
$compose up -d otp >/dev/null
s0=$(now)
c=$($compose ps -q otp)
until curl -fsS -o /dev/null "http://127.0.0.1:8090/otp/" 2>/dev/null; do sleep 0.1; done
s1=$(now)
sleep 5
idle_rss=$(rss_kb "$c")
peak_start=$(peak_rss_kb "$c")

python3 - <<PY
import json
print(json.dumps({
 "otp_build_s": round($t1-$t0,1), "otp_build_peak_rss_mb": round($build_peak/1024),
 "otp_graph_bytes": $graph_bytes,
 "otp_startup_s": round($s1-$s0,1), "otp_idle_rss_mb": round($idle_rss/1024),
 "otp_startup_peak_rss_mb": round($peak_start/1024),
}, indent=1))
PY
