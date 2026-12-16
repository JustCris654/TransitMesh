# Shared helpers for the lifecycle scripts.
now() { date +%s.%N; }
# peak_rss_kb CONTAINER: highest VmHWM (kB) over the processes in the container.
peak_rss_kb() {
  docker exec "$1" sh -c 'cat /proc/[0-9]*/status 2>/dev/null' 2>/dev/null |
    awk '/^VmHWM:/ {if ($2>m) m=$2} END {print m+0}'
}
# rss_kb CONTAINER: current RSS (kB) summed over the processes in the container.
rss_kb() {
  docker exec "$1" sh -c 'cat /proc/[0-9]*/status 2>/dev/null' 2>/dev/null |
    awk '/^VmRSS:/ {s+=$2} END {print s+0}'
}
# watch_peak CONTAINER OUTFILE: keep the last non-zero peak in OUTFILE until the container is gone.
watch_peak() {
  local c=$1 out=$2 v
  : >"$out"
  while docker inspect "$c" >/dev/null 2>&1; do
    v=$(peak_rss_kb "$c")
    [ "${v:-0}" -gt 0 ] && echo "$v" >"$out"
    sleep 0.3
  done
}
