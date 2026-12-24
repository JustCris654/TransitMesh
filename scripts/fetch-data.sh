#!/usr/bin/env bash
# Downloads and prepares everything in feeds/catalog.json into data/
# (gitignored), or in another catalog (CATALOG=feeds/italy.json) into that
# catalog's data directory (compose.data_dir, data/italy for the Italy one):
#   - every GTFS feed (download, validate, clip to the extract polygon when the
#     catalog says so), via scripts/feeds.py and scripts/clip-gtfs.py;
#   - the catalog's Geofabrik OSM extract and its polygon (nord-est, or the
#     whole of Italy for feeds/italy.json);
#   - data/osm/actv-walk.osm.pbf: walkable ways around the ACTV stops
#     (single-graph default, TM_SINGLE=1 in scripts/dev.sh);
#   - data/osm/region-walk.osm.pbf: walkable ways for the multi-graph setup,
#     by default the whole extract (feeds/README.md);
#   - data/osm/boundaries.osm.pbf: the Italian municipalities of the extract, for
#     the town of every place;
#   - data/osm/parking.osm.pbf: the parking places for bicycles and cars;
#   - a smoke load of every feed output in target/release/tm-graph, if built;
#   - data/fetch-report.txt with a section per feed.
#
# Usage: scripts/fetch-data.sh                 # skip files that already exist
#        FORCE=1 scripts/fetch-data.sh         # re-download and re-clip everything
#        FEEDS=sta,tper-bo scripts/fetch-data.sh   # only these feeds (no OSM changes
#                                                  # unless the outputs are missing)
#        CATALOG=feeds/italy.json scripts/fetch-data.sh   # every open Italian feed and the
#                                              # whole-Italy walk network, in data/italy
#                                              # (feeds/README.md)
#
# Clipped GTFS outputs and region-walk are redone automatically when their
# inputs or clip settings change (data/.fetch-state.json, data/osm/.region-walk.spec),
# and the boundaries and parking places when the extract is newer.
#
# Env overrides: CATALOG (default feeds/catalog.json; relative paths are taken
# from the repo root), DATA_DIR (default the catalog's compose.data_dir, else
# data), FORCE, FEEDS, OSM_URL, POLY_URL, BBOX_PAD_DEG (ACTV
# walk clip pad, default 0.02), REGION_WALK (extract | cells, default extract),
# CELL_DEG and CELL_MARGIN_M (cells mode, default 0.02 and 2000), SMOKE (1/0,
# default 1 when target/release/tm-graph exists), SMOKE_PORT (default 9301).
# Needs: curl, unzip, python3, and osmium-tool (or osmconvert as a fallback,
# which cannot filter highways or do the cells mode).
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
catalog="${CATALOG:-feeds/catalog.json}"
[[ "$catalog" == /* ]] || catalog="$repo_root/$catalog"
[[ -f "$catalog" ]] || { echo "[fetch-data] error: catalog $catalog not found" >&2; exit 1; }
catalog_rel="${catalog#"$repo_root"/}"
data_dir="${DATA_DIR:-$repo_root/$(python3 -I "$repo_root/scripts/feeds.py" --catalog "$catalog" get compose.data_dir --default data)}"
feeds_py=(python3 -I "$repo_root/scripts/feeds.py" --catalog "$catalog" --data-dir "$data_dir")
force="${FORCE:-0}"
# ~2 km of padding so origins just outside the outermost ACTV stops still link.
pad_deg="${BBOX_PAD_DEG:-0.02}"
region_mode="${REGION_WALK:-extract}"
cell_deg="${CELL_DEG:-0.02}"
# Core walk: bounded Dijkstra up to 1 km plus 600 m inter-graph transfers.
cell_margin_m="${CELL_MARGIN_M:-2000}"
graph_bin="$repo_root/target/release/tm-graph"
if [[ -z "${SMOKE:-}" ]]; then
  [[ -x "$graph_bin" ]] && smoke=1 || smoke=0
else
  smoke="$SMOKE"
fi

log() { printf '[fetch-data] %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

for tool in curl unzip python3; do
  command -v "$tool" >/dev/null || die "$tool is required"
done

osm_url="${OSM_URL:-$("${feeds_py[@]}" get extract.url)}"
poly_url="${POLY_URL:-$("${feeds_py[@]}" get extract.poly_url)}"

extract_name="$("${feeds_py[@]}" get extract.name)"
[[ "$extract_name" =~ ^[a-z0-9-]+$ ]] || die "extract.name must be a plain slug, got $extract_name"
osm_full="$data_dir/osm/$extract_name-latest.osm.pbf"
poly="$data_dir/osm/$extract_name.poly"
osm_clip="$data_dir/osm/actv-clip.osm.pbf"
osm_walk="$data_dir/osm/actv-walk.osm.pbf"
region_clip="$data_dir/osm/region-clip.osm.pbf"
region_walk="$data_dir/osm/region-walk.osm.pbf"
boundaries="$data_dir/osm/boundaries.osm.pbf"
parking="$data_dir/osm/parking.osm.pbf"
region_spec_file="$data_dir/osm/.region-walk.spec"
cells="$data_dir/osm/region-cells.geojson"
report="$data_dir/fetch-report.txt"

# A `data/` created by `docker compose up` without data is owned by root.
ensure_writable_data_dir() {
  local hint="if Docker created it as root (docker compose up without data), run: sudo chown -R \$USER:\$USER data"
  mkdir -p "$data_dir" 2>/dev/null || die "cannot create $data_dir; $hint"
  [[ -w "$data_dir" ]] || die "$data_dir is not writable; $hint"
  mkdir -p "$data_dir/gtfs" "$data_dir/osm" 2>/dev/null \
    || die "cannot create $data_dir/gtfs and $data_dir/osm; $hint"
  [[ -w "$data_dir/gtfs" && -w "$data_dir/osm" ]] \
    || die "$data_dir/gtfs or $data_dir/osm is not writable; $hint"
}
ensure_writable_data_dir

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

download() {
  local url="$1" dest="$2"
  if [[ -s "$dest" && "$force" != "1" ]]; then
    log "keeping existing $(basename "$dest") (FORCE=1 to re-download)"
    return
  fi
  mkdir -p "$(dirname "$dest")"
  log "downloading $url"
  curl -fL --retry 3 --retry-delay 5 --progress-bar -o "$dest.part" "$url" \
    || die "download failed: $url"
  mv "$dest.part" "$dest"
}

# Size and time of a file. The options of `stat` differ between Linux and macOS.
stamp() { python3 -Ic 'import os, sys; s = os.stat(sys.argv[1]); print(s.st_size, int(s.st_mtime))' "$1"; }

human_size() { du -h "$1" | cut -f1; }

osm_counts() {
  command -v osmium >/dev/null || { echo "n/a"; return; }
  osmium fileinfo -e "$1" | awk '/Number of nodes/{n=$4} /Number of ways/{w=$4} END{print n" nodes, "w" ways"}'
}

# --- GTFS --------------------------------------------------------------------

download "$poly_url" "$poly"
grep -q '^END' "$poly" || die "$poly does not look like a .poly file"

gtfs_args=(gtfs --report "$tmp/feeds.txt")
[[ "$force" == "1" ]] && gtfs_args+=(--force)
[[ -n "${FEEDS:-}" ]] && gtfs_args+=(--only "$FEEDS")
"${feeds_py[@]}" "${gtfs_args[@]}" || die "GTFS step failed (see messages above)"

# --- OSM ---------------------------------------------------------------------

download "$osm_url" "$osm_full"

clip_tool="kept"
# Clips the walkable OSM ways to a bbox: clip_osm BBOX CLIP_OUT WALK_OUT.
clip_osm() {
  local bbox="$1" clip="$2" walk="$3"
  if [[ -s "$walk" && "$force" != "1" ]]; then
    log "keeping existing $(basename "$walk") (FORCE=1 to re-clip)"
    return
  fi
  if command -v osmium >/dev/null; then
    clip_tool="osmium"
    log "clipping OSM to $bbox with osmium -> $(basename "$walk")"
    # --set-bounds writes the clip bbox into the header; tags-filter keeps it and
    # the core reports it as the street network extent in GET /info.
    osmium extract --overwrite --strategy complete_ways --set-bounds -b "$bbox" -o "$clip" "$osm_full"
    osmium tags-filter --overwrite -o "$walk" "$clip" w/highway
  elif command -v osmconvert >/dev/null; then
    clip_tool="osmconvert"
    log "osmium not found; clipping with osmconvert (no highway filter)"
    osmconvert "$osm_full" -b="$bbox" --complete-ways --out-pbf -o="$clip"
    cp "$clip" "$walk"
  else
    clip_tool="none"
    log "WARNING: neither osmium nor osmconvert found; OSM left unclipped."
    log "Install osmium-tool (apt install osmium-tool / brew install osmium-tool) and rerun,"
    log "or point the core at $osm_full (much slower to load)."
  fi
}

# ACTV-only walk network (single-graph default).
actv_zip="$data_dir/gtfs/actv_aut.zip"
[[ -s "$actv_zip" ]] || die "$actv_zip is missing (actv-aut feed)"
actv_bbox="$("${feeds_py[@]}" stop-bbox "$actv_zip" --pad "$pad_deg")"
log "ACTV stop bbox + ${pad_deg} deg: $actv_bbox"
clip_osm "$actv_bbox" "$osm_clip" "$osm_walk"

# Region walk network for all graphs.
case "$region_mode" in
  extract)
    region_spec="extract $(stamp "$osm_full")"
    ;;
  cells)
    command -v osmium >/dev/null || die "REGION_WALK=cells needs osmium"
    cells_args=(cells "$tmp/cells.geojson" --cell-deg "$cell_deg" --margin-m "$cell_margin_m")
    cells_note="$("${feeds_py[@]}" "${cells_args[@]}")"
    region_spec="cells $cell_deg $cell_margin_m $(sha256sum "$tmp/cells.geojson" | cut -d' ' -f1) $(stamp "$osm_full")"
    ;;
  *) die "REGION_WALK must be extract or cells, got $region_mode" ;;
esac
if [[ -s "$region_walk" && "$force" != "1" && "$(cat "$region_spec_file" 2>/dev/null)" == "$region_spec" ]]; then
  log "keeping existing $(basename "$region_walk") ($region_mode, FORCE=1 to rebuild)"
  region_note="kept existing ($region_mode)"
elif command -v osmium >/dev/null; then
  if [[ "$region_mode" == extract ]]; then
    log "region walk: highway ways of the whole extract -> $(basename "$region_walk")"
    osmium tags-filter --overwrite -o "$region_walk.part.osm.pbf" "$osm_full" w/highway
    # The bbox clip of earlier versions is no longer needed.
    rm -f "$region_clip" "$cells"
    region_note="whole extract, highway ways"
  else
    log "region walk: $cells_note -> $(basename "$region_walk")"
    cp "$tmp/cells.geojson" "$cells"
    osmium extract --overwrite --strategy complete_ways --set-bounds -p "$cells" -o "$region_clip" "$osm_full"
    osmium tags-filter --overwrite -o "$region_walk.part.osm.pbf" "$region_clip" w/highway
    region_note="stop cells: $cells_note"
  fi
  mv "$region_walk.part.osm.pbf" "$region_walk"
  printf '%s\n' "$region_spec" > "$region_spec_file"
else
  log "WARNING: osmium not found; $(basename "$region_walk") not rebuilt"
  region_note="not built (osmium missing)"
fi

# Cuts the objects with a tag out of the extract: osm_objects FILTER OUT WITHOUT, which
# says what is missing without the file. The coordinates go on the ways, which saves the
# core from joining them with the nodes.
osm_objects() {
  local filter="$1" out="$2" without="$3"
  if [[ -s "$out" && "$force" != "1" && ! "$osm_full" -nt "$out" ]]; then
    log "keeping existing $(basename "$out") (FORCE=1 to rebuild)"
  elif command -v osmium >/dev/null; then
    log "$filter of the extract -> $(basename "$out")"
    osmium tags-filter --overwrite -o "$tmp/objects.osm.pbf" "$osm_full" "$filter"
    osmium add-locations-to-ways --overwrite -f pbf,add_metadata=false \
      -o "$out.part.osm.pbf" "$tmp/objects.osm.pbf"
    mv "$out.part.osm.pbf" "$out"
  else
    log "WARNING: osmium not found; without $(basename "$out") $without"
  fi
}

# Municipalities: only what is in Italy has a ref:ISTAT.
osm_objects r/ref:ISTAT "$boundaries" "places have no town"
osm_objects nwr/amenity=bicycle_parking,parking "$parking" "no car can be left at a station"

# --- smoke test --------------------------------------------------------------

smoke_status="skipped (SMOKE=0 or no $graph_bin; cargo build --release)"
if [[ "$smoke" == "1" ]]; then
  smoke_args=(smoke --binary "$graph_bin" --port "${SMOKE_PORT:-9301}" --report "$tmp/smoke.txt")
  [[ -n "${FEEDS:-}" ]] && smoke_args+=(--only "$FEEDS")
  if "${feeds_py[@]}" "${smoke_args[@]}"; then
    smoke_status="ok"
  else
    smoke_status="FAILED (see the [smoke] section)"
  fi
fi

# --- report ------------------------------------------------------------------

{
  echo "fetched_at: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "catalog: $catalog_rel (checked_on $("${feeds_py[@]}" get checked_on))"
  [[ -n "${FEEDS:-}" ]] && echo "feeds: only $FEEDS"
  echo "smoke: $smoke_status"
  echo
  echo "[osm]"
  echo "osm_url: $osm_url"
  echo "osm_full: $osm_full ($(human_size "$osm_full"))"
  echo "poly: $poly ($poly_url)"
  echo "actv_clip_bbox: $actv_bbox"
  echo "clip_tool: $clip_tool"
  [[ -f "$osm_walk" ]] && echo "actv_walk: $osm_walk ($(human_size "$osm_walk"), $(osm_counts "$osm_walk"))"
  echo "region_walk_mode: $region_note"
  if [[ -f "$region_walk" ]]; then echo "region_walk: $region_walk ($(human_size "$region_walk"), $(osm_counts "$region_walk"))"; fi
  if [[ -f "$boundaries" ]]; then echo "boundaries: $boundaries ($(human_size "$boundaries"))"; fi
  if [[ -f "$parking" ]]; then echo "parking: $parking ($(human_size "$parking"))"; fi
  echo
  cat "$tmp/feeds.txt"
  if [[ -f "$tmp/smoke.txt" ]]; then cat "$tmp/smoke.txt"; fi
} > "$report"

log "done; report in $report"
cat "$report"
[[ "$smoke_status" == FAILED* ]] && die "smoke test failed"
exit 0
