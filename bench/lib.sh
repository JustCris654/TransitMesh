# Helpers for the lifecycle measurement script.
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
