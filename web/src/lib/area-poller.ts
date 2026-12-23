import type { Bbox } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'
import { containsBbox, padBbox } from './network-stops.ts'

/** Wait for the map to settle before asking for a new area. */
const SETTLE_MS = 250
/** Data older than this many intervals is taken off the map when the core stops answering. */
const STALE_INTERVALS = 3

export interface AreaPollerOptions<T> {
  /** From the end of an answer to the next request. */
  intervalMs: number
  /** The visible area; `null` while the map is too far out for this data. */
  getView: () => Bbox | null
  fetchArea: (options: { bbox: Bbox; signal: AbortSignal }) => Promise<T>
  /** `null`: the last data is too old to show. */
  onData: (data: T | null) => void
}

/**
 * Keeps live data of the visible area fresh. At most one request is in flight:
 * the next one starts `intervalMs` after an answer, and a view outside the
 * requested area aborts the one it replaces. Nothing is asked while the tab is
 * hidden or the map too far out, nor ever again once the core says that it has
 * no such service.
 */
export function createAreaPoller<T>({ intervalMs, getView, fetchArea, onData }: AreaPollerOptions<T>) {
  let timer: ReturnType<typeof setTimeout> | undefined
  let request: { bbox: Bbox; controller: AbortController } | null = null
  let loaded: { bbox: Bbox; atMs: number } | null = null
  let isStopped = false

  function pause() {
    clearTimeout(timer)
    request?.controller.abort()
    request = null
  }

  /** Call it when the map has moved. */
  function refresh() {
    if (isStopped) return
    const view = document.hidden ? null : getView()
    if (!view) return pause()
    if (request && containsBbox({ outer: request.bbox, inner: view })) return
    pause()
    const isCovered = loaded !== null && containsBbox({ outer: loaded.bbox, inner: view })
    const dueMs = isCovered && loaded ? loaded.atMs + intervalMs - Date.now() : 0
    timer = setTimeout(() => void load(padBbox({ bbox: view })), Math.max(SETTLE_MS, dueMs))
  }

  async function load(bbox: Bbox) {
    const controller = new AbortController()
    request = { bbox, controller }
    try {
      const data = await fetchArea({ bbox, signal: controller.signal })
      if (controller.signal.aborted) return
      loaded = { bbox, atMs: Date.now() }
      onData(data)
    } catch (error) {
      if (controller.signal.aborted) return
      if (isApiError(error) && error.code === 'not_found') return stop()
      if (loaded && Date.now() - loaded.atMs > STALE_INTERVALS * intervalMs) {
        loaded = null
        onData(null)
      }
    }
    request = null
    timer = setTimeout(refreshNow, intervalMs)
  }

  /** The interval has passed: ask again even though the area is covered. */
  function refreshNow() {
    const view = document.hidden ? null : getView()
    if (view) void load(padBbox({ bbox: view }))
  }

  function stop() {
    isStopped = true
    pause()
    document.removeEventListener('visibilitychange', refresh)
  }

  document.addEventListener('visibilitychange', refresh)
  refresh()
  return { refresh, stop }
}
