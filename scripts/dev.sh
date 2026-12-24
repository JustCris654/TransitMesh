#!/usr/bin/env bash
# Builds graph and core (release), starts the graph services, the core and the
# web dev server against the real core. Ctrl-C stops everything.
#
# Default (interregional): one tm-graph per open feed of feeds/catalog.json
# (same ports, ids and licence texts as docker-compose.yml), the core
# planning across all of them on the whole-extract walk network
# (docs/deploy.md).
# TM_SINGLE=1: the old stack, ACTV only (one graph, ACTV OSM walk network).
#
# Usage: scripts/dev.sh                          # every catalog feed
#        FEEDS=actv-aut,trenitalia-veneto scripts/dev.sh   # a subset
#        TM_SINGLE=1 scripts/dev.sh              # ACTV only
# Note:  Ctrl-C (or SIGTERM) stops everything. A shell that starts dev.sh as a
#        background job (`scripts/dev.sh &`) makes bash ignore SIGINT for it; use
#        SIGTERM or run it in the foreground.
# Env:   FEEDS (catalog ids, comma-separated; default all), CORE_PORT (8080),
#        WEB_PORT (5173), GRAPH_PORT (8081, TM_SINGLE only), TM_SINGLE (unset;
#        1 = ACTV only).
#        Graph ports come from the catalog (8081..). In interregional mode the
#        core's TM_OSM_PATH defaults to data/osm/region-walk.osm.pbf.
#        TM_BOUNDARIES_PATH (data/osm/boundaries.osm.pbf): the municipalities, for
#        the town of every place. Without the file places have none.
#        TM_PARKING_PATH (data/osm/parking.osm.pbf): where a traveller can leave
#        their own bicycle or car. Without the file no car can be left.
#        TM_NO_BICYCLES_FILE (feeds/venice-no-bicycles.geojson): the areas where
#        nobody may take a bicycle, not even pushed. Set it empty for none.
#        TM_SHARING_FILE (feeds/sharing.json): the shared vehicles, read live
#        from public GBFS feeds. Set it empty to turn them off.
#        A missing GTFS file stops dev.sh for a required feed and is skipped
#        (with a warning) for an optional one.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

graph_port="${GRAPH_PORT:-8081}"
core_port="${CORE_PORT:-8080}"
web_port="${WEB_PORT:-5173}"
single="${TM_SINGLE:-0}"

export TM_BOUNDARIES_PATH="${TM_BOUNDARIES_PATH-data/osm/boundaries.osm.pbf}"
export TM_PARKING_PATH="${TM_PARKING_PATH-data/osm/parking.osm.pbf}"
export TM_NO_BICYCLES_FILE="${TM_NO_BICYCLES_FILE-feeds/venice-no-bicycles.geojson}"
export TM_SHARING_FILE="${TM_SHARING_FILE-feeds/sharing.json}"

log() { printf '[dev] %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

for tool in cargo node npm curl python3; do
  command -v "$tool" >/dev/null || die "$tool is required"
done

# Feeds to start: id port file optional name licence_name licence_url attribution
# realtime.
feed_lines=()
if [[ "$single" == "1" ]]; then
  required=(data/gtfs/actv_aut.zip data/osm/actv-walk.osm.pbf)
else
  required=(data/osm/region-walk.osm.pbf)
  list_args=(list)
  [[ -n "${FEEDS:-}" ]] && list_args+=(--only "$FEEDS")
  mapfile -t all_lines < <(python3 scripts/feeds.py "${list_args[@]}")
  ((${#all_lines[@]})) || die "no feeds selected"
  for line in "${all_lines[@]}"; do
    IFS=$'\t' read -r id _ file optional _ <<<"$line"
    if [[ -s "$file" ]]; then
      feed_lines+=("$line")
    elif [[ "$optional" == "1" ]]; then
      log "warning: $file is missing, skipping optional feed $id"
    else
      die "$file is missing (feed $id): run scripts/fetch-data.sh first"
    fi
  done
fi
for f in "${required[@]}"; do
  [[ -s "$f" ]] || die "$f is missing: run scripts/fetch-data.sh first"
done

pids=()
cleanup() {
  trap - EXIT INT TERM
  if ((${#pids[@]})); then
    log "stopping"
    kill "${pids[@]}" 2>/dev/null || true
    wait "${pids[@]}" 2>/dev/null || true
  fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

wait_ok() { # name url pid
  local i
  for ((i = 0; i < 240; i++)); do
    kill -0 "$3" 2>/dev/null || die "$1 exited during startup"
    if curl -fs "$2" 2>/dev/null | grep -q '"status" *: *"ok"'; then
      log "$1 ready"
      return
    fi
    sleep 0.5
  done
  die "$1 not ready after 120 s"
}

log "building graph and core (release)"
cargo build --release -j 4 -p tm-graph -p tm-core

# npm writes this file at the end of every install.
installed=web/node_modules/.package-lock.json
if [[ ! -f $installed || web/package-lock.json -nt $installed ]]; then
  log "installing web dependencies"
  (cd web && npm ci)
fi

if [[ "$single" == "1" ]]; then
  TM_FEED_ID=actv-aut TM_GRAPH_ADDR="127.0.0.1:$graph_port" TM_GTFS_PATH=data/gtfs/actv_aut.zip \
    TM_REALTIME="$(python3 scripts/feeds.py list --only actv-aut | cut -f 9)" \
    target/release/tm-graph &
  pids+=($!)
  wait_ok "graph actv-aut" "http://127.0.0.1:$graph_port/health" "${pids[-1]}"
  graphs_desc="graph :$graph_port"
  TM_CORE_ADDR="127.0.0.1:$core_port" TM_GRAPH_URL="http://127.0.0.1:$graph_port" \
    target/release/tm-core &
else
  # Start every graph first (they load in parallel), then wait for each.
  graphs=() waits=()
  for line in "${feed_lines[@]}"; do
    IFS=$'\t' read -r id port file optional name lic_name lic_url attribution realtime <<<"$line"
    TM_FEED_ID="$id" TM_GRAPH_ADDR="127.0.0.1:$port" TM_GTFS_PATH="$file" \
      TM_FEED_NAME="$name" TM_FEED_LICENCE_NAME="$lic_name" TM_FEED_LICENCE_URL="$lic_url" \
      TM_FEED_ATTRIBUTION="$attribution" TM_REALTIME="$realtime" target/release/tm-graph &
    pids+=($!)
    waits+=("$id $port ${pids[-1]}")
    sep=$([[ "$optional" == "1" ]] && echo '?=' || echo '=')
    graphs+=("$id$sep""http://127.0.0.1:$port")
  done
  for w in "${waits[@]}"; do
    read -r id port pid <<<"$w"
    wait_ok "graph $id" "http://127.0.0.1:$port/health" "$pid"
  done
  graphs_desc="${#graphs[@]} graphs"
  tm_graphs="$(IFS=,; echo "${graphs[*]}")"
  if ! grep -q '=http' <<<"${tm_graphs//\?=http/}"; then
    die "every selected feed is optional; the core needs at least one required graph"
  fi
  TM_CORE_ADDR="127.0.0.1:$core_port" \
    TM_OSM_PATH="${TM_OSM_PATH:-data/osm/region-walk.osm.pbf}" \
    TM_GRAPHS="$tm_graphs" \
    target/release/tm-core &
fi
pids+=($!)
wait_ok core "http://127.0.0.1:$core_port/health" "${pids[-1]}"

log "web on http://localhost:$web_port ($graphs_desc, core :$core_port); Ctrl-C to stop"
cd web
VITE_TM_MOCK=false TM_CORE_URL="http://127.0.0.1:$core_port" \
  ./node_modules/.bin/vite --port "$web_port" --strictPort &
pids+=($!)
wait "${pids[-1]}"
