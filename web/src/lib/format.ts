import type { GraphPlanStatus, LatLon, Timing } from '../api/contract.ts'
import type { NetworkChange } from './legs.ts'
import { getOperatorName } from './networks.ts'

const CLOCK = /T(\d{2}):(\d{2})/
const DATE = /^(\d{4})-(\d{2})-(\d{2})/

const kilometres = new Intl.NumberFormat('it-IT', { maximumFractionDigits: 1 })
// The dates are calendar dates, so they are formatted in UTC whatever the browser zone is.
const longDate = new Intl.DateTimeFormat('it-IT', { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' })
const weekdayDate = new Intl.DateTimeFormat('it-IT', { weekday: 'short', day: 'numeric', month: 'short', timeZone: 'UTC' })

/**
 * `HH:MM` of an RFC 3339 time as written, i.e. in the feed time zone the core
 * uses for its offsets (not the browser's zone).
 */
export function formatClock(dateTime: string) {
  const match = CLOCK.exec(dateTime)
  if (!match) return '--:--'
  return `${match[1]}:${match[2]}`
}

/** Calendar days between the dates written in two RFC 3339 times (`+1` after midnight). */
export function getDayOffset({ from, to }: { from: string; to: string }) {
  const fromDate = parseDatePart(from)
  const toDate = parseDatePart(to)
  if (fromDate === null || toDate === null) return 0
  return Math.round((toDate - fromDate) / 86_400_000)
}

/** `2026-11-16...` to `16 novembre 2026`; the input itself when it is not a date. */
export function formatDate(date: string) {
  const utcMs = parseDatePart(date)
  return utcMs === null ? date : longDate.format(utcMs)
}

/** `2026-11-30...` to `lun 30 nov`; `''` when it is not a date. */
export function formatWeekdayDate(date: string) {
  const utcMs = parseDatePart(date)
  return utcMs === null ? '' : weekdayDate.format(utcMs)
}

/** Seconds to `12 min` / `1 h 05 min` / `2 h`; anything positive shows at least `1 min`. */
export function formatDuration(seconds: number) {
  if (!Number.isFinite(seconds) || seconds <= 0) return '0 min'
  const totalMinutes = Math.max(1, Math.round(seconds / 60))
  const hours = Math.floor(totalMinutes / 60)
  const minutes = totalMinutes % 60
  if (hours === 0) return `${minutes} min`
  if (minutes === 0) return `${hours} h`
  return `${hours} h ${String(minutes).padStart(2, '0')} min`
}

/** Metres to `260 m` / `1,2 km` (Italian decimal comma). */
export function formatDistance(metres: number) {
  if (!Number.isFinite(metres) || metres < 0) return '0 m'
  if (metres < 1000) return `${Math.round(metres)} m`
  return `${kilometres.format(metres / 1000)} km`
}

export function formatTransfers(transfers: number) {
  if (transfers <= 0) return 'diretto'
  if (transfers === 1) return '1 cambio'
  return `${transfers} cambi`
}

export function formatStopCount(count: number) {
  return count === 1 ? '1 fermata' : `${count} fermate`
}

/** `diretto`, `1 cambio`, `2 cambi (1 di rete)`: changes, and how many of them switch network. */
export function formatChanges({ transfers, networkChanges }: { transfers: number; networkChanges: number }) {
  const base = formatTransfers(transfers)
  return networkChanges > 0 && transfers > 0 ? `${base} (${networkChanges} di rete)` : base
}

/** `Cambio rete ACTV → Trenitalia` */
export function formatNetworkChange(change: Pick<NetworkChange, 'fromOperator' | 'toOperator'>) {
  return `Cambio rete ${change.fromOperator} → ${change.toOperator}`
}

/** `161 m a piedi · 2 min`; `stessa fermata` when the change needs no walk. */
export function formatNetworkChangeWalk(change: Pick<NetworkChange, 'walkDistanceM' | 'walkDurationS'>) {
  if (change.walkDistanceM <= 0 && change.walkDurationS <= 0) return 'stessa fermata'
  return `${formatDistance(change.walkDistanceM)} a piedi · ${formatDuration(change.walkDurationS)}`
}

/**
 * `84 ms totali · grafo 31 ms · 6 chiamate`; with several graphs
 * `42 ms totali · 3 grafi 14 ms (11 ms in parallelo) · 14 chiamate`.
 */
export function formatTiming(timing: Timing) {
  const calls = formatCalls(timing.graph_calls)
  const graphCount = timing.graphs.length
  if (graphCount < 2) return `${timing.total_ms} ms totali · grafo ${timing.graph_ms} ms · ${calls}`
  return `${timing.total_ms} ms totali · ${graphCount} grafi ${timing.graph_ms} ms (${timing.graph_wall_ms} ms in parallelo) · ${calls}`
}

const GRAPH_STATUS_NOTES: Record<GraphPlanStatus, string> = {
  used: '',
  no_service: ' (nessuna corsa)',
  out_of_range: ' (fuori calendario)',
  failed: ' (errore)',
}

/**
 * Per-graph call stats, one string per graph selected for the plan:
 * `ACTV: 6 chiamate, 6 ms`, `MOM: 0 chiamate, 0 ms (fuori calendario)`.
 */
export function formatGraphTimings(timing: Timing) {
  return timing.graphs.map((graph) => {
    const name = getOperatorName({ feedId: graph.graph_id }) ?? graph.graph_id
    return `${name}: ${formatCalls(graph.calls)}, ${graph.ms} ms${GRAPH_STATUS_NOTES[graph.status] ?? ''}`
  })
}

function formatCalls(count: number) {
  return count === 1 ? '1 chiamata' : `${count} chiamate`
}

/** `45.48245, 12.23175` */
export function formatPoint(point: LatLon) {
  return `${point.lat.toFixed(5)}, ${point.lon.toFixed(5)}`
}

/** How long ago an RFC 3339 time was: `12 s fa`, `4 min fa`. */
export function formatAge({ dateTime, nowMs }: { dateTime: string; nowMs: number }) {
  const seconds = Math.max(0, Math.round((nowMs - Date.parse(dateTime)) / 1000))
  return seconds < 90 ? `${seconds} s fa` : `${formatDuration(seconds)} fa`
}

function parseDatePart(dateTime: string) {
  const match = DATE.exec(dateTime)
  if (!match) return null
  return Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]))
}
