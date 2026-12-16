#!/usr/bin/env bash
# Lifecycle numbers for TransitMesh, on a private copy of the stack (own
# network, no published ports) so the running compose stack is untouched.
# TM has no build step and no graph file: GTFS is parsed by each tm-graph and
# the OSM extract is read by tm-core at every start, so "build" = startup.
# Uses the images the compose file built (transitmesh-graph / transitmesh-core).
# Prints JSON on stdout. Run from the repo root.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
. "$here/lib.sh"
runs=${RUNS:-3}
net=tmbench
cleanup() { docker rm -f tmb-actv tmb-mom tmb-tren tmb-core >/dev/null 2>&1 || true; docker network rm $net >/dev/null 2>&1 || true; }
trap cleanup EXIT
cleanup; docker network create $net >/dev/null

wait_ok() { # container port
  until docker exec "$1" curl -fsS "http://127.0.0.1:$2/health" 2>/dev/null | grep -q '"status":"ok"'; do sleep 0.1; done
}
start_graph() { # name feed-id port zip
  docker run -d --name "$1" --network $net --network-alias "$1" -v "$repo/data:/app/data:ro" \
    -e TM_GRAPH_ADDR=0.0.0.0:$3 -e TM_FEED_ID=$2 -e TM_GTFS_PATH=data/gtfs/$4 transitmesh-graph >/dev/null
}
results=()
for i in $(seq "$runs"); do
  cleanup; docker network create $net >/dev/null
  t0=$(now)
  start_graph tmb-actv actv-aut 8081 actv_aut.zip
  start_graph tmb-mom mom-treviso 8082 mom_treviso.zip
  start_graph tmb-tren trenitalia-veneto 8083 trenitalia_veneto.zip
  wait_ok tmb-actv 8081; ta=$(now)
  wait_ok tmb-mom 8082;  tm=$(now)
  wait_ok tmb-tren 8083; tt=$(now)
  t1=$tt
  docker run -d --name tmb-core --network $net -v "$repo/data:/app/data:ro" \
    -e TM_CORE_ADDR=0.0.0.0:8080 -e TM_OSM_PATH=data/osm/region-walk.osm.pbf \
    -e TM_GRAPHS=actv-aut=http://tmb-actv:8081,mom-treviso=http://tmb-mom:8082,trenitalia-veneto=http://tmb-tren:8083 \
    transitmesh-core >/dev/null
  wait_ok tmb-core 8080; t2=$(now)
  sleep 5
  line=$(python3 - <<PY
import json
print(json.dumps({"graphs_ready_s": round($t1-$t0,2), "actv_ready_s": round($ta-$t0,2), "mom_ready_s": round($tm-$t0,2),
  "tren_ready_s": round($tt-$t0,2), "core_ready_after_graphs_s": round($t2-$t1,2), "total_ready_s": round($t2-$t0,2),
  "rss_mb": {"actv": round($(rss_kb tmb-actv)/1024,1), "mom": round($(rss_kb tmb-mom)/1024,1), "tren": round($(rss_kb tmb-tren)/1024,1), "core": round($(rss_kb tmb-core)/1024,1)},
  "peak_rss_mb": {"actv": round($(peak_rss_kb tmb-actv)/1024,1), "mom": round($(peak_rss_kb tmb-mom)/1024,1), "tren": round($(peak_rss_kb tmb-tren)/1024,1), "core": round($(peak_rss_kb tmb-core)/1024,1)}}))
PY
)
  results+=("$line")
done
printf '%s\n' "${results[@]}" | python3 -c '
import json,sys
runs=[json.loads(l) for l in sys.stdin]
print(json.dumps({"runs":runs}, indent=1))'
