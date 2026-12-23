import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { apiClient, isAbortError, type ApiClient } from '../api/client.ts'
import type { FeedSummary, InfoResponse } from '../api/contract.ts'
import { getFeedValidity, type Validity } from '../lib/feeds.ts'
import { DEFAULT_TIME_ZONE } from '../lib/time.ts'

export interface InfoState {
  info: InfoResponse | null
  /** The regional graphs of `GetInfo`; `[]` until it answers. */
  feeds: FeedSummary[]
  timeZone: string
  attributions: string[]
  /** Dates the core accepts (at least one feed has a timetable); `null` until `GetInfo` answers. */
  validity: Validity | null
  /** The last startup `GetInfo` failure; `null` once it has answered. */
  error: unknown
  /**
   * Refetches `GetInfo` when any of `feedIds` is missing from the current
   * `feeds` (for example a graph registered after startup). No-op when every
   * id is already known or was already tried without appearing.
   */
  refreshIfUnknown: (feedIds: readonly (string | null | undefined)[]) => Promise<void>
}

export interface InfoRefresher {
  /** Whether a `GetInfo` fetch (startup or refresh) is currently in flight. */
  isInFlight: () => boolean
  /** Tracks an in-flight `GetInfo` fetch (e.g. startup) so concurrent refreshes share it. */
  trackInFlight: (promise: Promise<InfoResponse>) => void
  /**
   * Refetches `GetInfo` when `feedIds` has at least one id missing from the
   * current `info.feeds` that has not already been tried without appearing.
   * At most one refetch runs at a time; concurrent calls share it.
   */
  refreshIfUnknown: (feedIds: readonly (string | null | undefined)[]) => Promise<void>
  /** Aborts any in-flight refetch and ignores its outcome. */
  abort: () => void
}

export interface InfoRefresherOptions {
  fetchInfo: (options?: { signal?: AbortSignal }) => Promise<InfoResponse>
  onInfo: (info: InfoResponse) => void
  onWarn?: (message: string, reason: unknown) => void
  initialInfo?: InfoResponse | null
}

const NO_FEEDS: FeedSummary[] = []
const FALLBACK_ATTRIBUTIONS = ['© OpenStreetMap contributors (ODbL)']
/** The core may still be starting (or be started after the page): keep asking. */
const RETRY_DELAY_MS = 5000

/**
 * Coordinates on-demand `GetInfo` refetches when `Plan` or `ListStopsInBbox` returns a
 * `feed_id` not yet in `info.feeds`: at most one request in flight, remembers
 * ids that stayed unknown after a refetch, and keeps the previous info on error.
 */
export function createInfoRefresher({
  fetchInfo,
  onInfo,
  onWarn = (message, reason) => console.warn(message, reason),
  initialInfo = null,
}: InfoRefresherOptions): InfoRefresher {
  let currentInfo: InfoResponse | null = initialInfo
  let isAborted = false
  let inFlight: Promise<void> | null = null
  let inFlightController: AbortController | null = null
  const triedUnknownIds = new Set<string>()
  const pendingRequestedIds = new Set<string>()

  function getKnownIds(info: InfoResponse | null): Set<string> {
    const ids = new Set<string>()
    for (const feed of info?.feeds ?? []) {
      if (typeof feed?.feed_id === 'string' && feed.feed_id.length > 0) ids.add(feed.feed_id)
    }
    return ids
  }

  function applyInfo(info: InfoResponse) {
    currentInfo = info
    const knownIds = getKnownIds(info)
    for (const id of triedUnknownIds) {
      if (knownIds.has(id)) triedUnknownIds.delete(id)
    }
    for (const id of pendingRequestedIds) {
      if (!knownIds.has(id)) triedUnknownIds.add(id)
    }
    pendingRequestedIds.clear()
  }

  function trackInFlight(promise: Promise<InfoResponse>) {
    if (isAborted) return
    const tracked = promise.then(
      (response) => {
        if (inFlight === tracked) inFlight = null
        if (isAborted) return
        applyInfo(response)
      },
      () => {
        if (inFlight === tracked) inFlight = null
        pendingRequestedIds.clear()
      },
    )
    inFlight = tracked
  }

  function refreshIfUnknown(feedIds: readonly (string | null | undefined)[]): Promise<void> {
    if (isAborted) return Promise.resolve()
    const knownIds = getKnownIds(currentInfo)
    const unknownIds: string[] = []
    for (const id of feedIds ?? []) {
      if (typeof id !== 'string' || id.length === 0) continue
      if (knownIds.has(id) || triedUnknownIds.has(id)) continue
      unknownIds.push(id)
    }
    if (unknownIds.length === 0) return Promise.resolve()

    for (const id of unknownIds) pendingRequestedIds.add(id)
    if (inFlight) return inFlight

    const controller = new AbortController()
    inFlightController = controller
    const request = fetchInfo({ signal: controller.signal })
      .then((response) => {
        if (inFlight === request) inFlight = null
        if (inFlightController === controller) inFlightController = null
        if (isAborted || controller.signal.aborted) return
        applyInfo(response)
        onInfo(response)
      })
      .catch((reason: unknown) => {
        if (inFlight === request) inFlight = null
        if (inFlightController === controller) inFlightController = null
        pendingRequestedIds.clear()
        if (isAborted || isAbortError(reason) || controller.signal.aborted) return
        onWarn('GetInfo refresh failed', reason)
      })

    inFlight = request
    return request
  }

  function abort() {
    isAborted = true
    inFlightController?.abort()
    inFlightController = null
    inFlight = null
    pendingRequestedIds.clear()
  }

  return { isInFlight: () => inFlight !== null, trackInFlight, refreshIfUnknown, abort }
}

/**
 * `GetInfo` at startup, retried every few seconds until it answers, plus
 * `refreshIfUnknown` to pick up graphs registered later. Until `GetInfo` answers:
 * OSM-only attribution, Europe/Rome and unknown validity.
 */
export function useInfo(client: Pick<ApiClient, 'fetchInfo'> = apiClient): InfoState {
  const [info, setInfo] = useState<InfoResponse | null>(null)
  const [error, setError] = useState<unknown>(null)
  const clientRef = useRef(client)
  const refresherRef = useRef<InfoRefresher | null>(null)

  useEffect(() => {
    clientRef.current = client
  })

  useEffect(() => {
    const controller = new AbortController()
    let retryTimer: ReturnType<typeof setTimeout> | undefined
    let hasLoggedFailure = false

    const refresher = createInfoRefresher({
      fetchInfo: (options) => clientRef.current.fetchInfo(options),
      onInfo: (response) => {
        clearTimeout(retryTimer)
        retryTimer = undefined
        setInfo(response)
        setError(null)
      },
    })
    refresherRef.current = refresher

    function load() {
      if (refresher.isInFlight()) {
        retryTimer = setTimeout(load, RETRY_DELAY_MS)
        return
      }
      const request = clientRef.current.fetchInfo({ signal: controller.signal })
      refresher.trackInFlight(request)
      request
        .then((response) => {
          if (controller.signal.aborted) return
          clearTimeout(retryTimer)
          retryTimer = undefined
          setInfo(response)
          setError(null)
        })
        .catch((reason: unknown) => {
          if (isAbortError(reason) || controller.signal.aborted) return
          if (!hasLoggedFailure) console.error('GetInfo failed, retrying', reason)
          hasLoggedFailure = true
          setError(reason)
          retryTimer = setTimeout(load, RETRY_DELAY_MS)
        })
    }

    load()
    return () => {
      controller.abort()
      clearTimeout(retryTimer)
      refresher.abort()
      refresherRef.current = null
    }
  }, [])

  const refreshIfUnknown = useCallback(
    (feedIds: readonly (string | null | undefined)[]) => refresherRef.current?.refreshIfUnknown(feedIds) ?? Promise.resolve(),
    [],
  )

  const validity = useMemo(() => getFeedValidity(info?.feeds), [info])
  const attributions = info?.attributions?.length ? info.attributions : FALLBACK_ATTRIBUTIONS

  return {
    info,
    feeds: info?.feeds ?? NO_FEEDS,
    timeZone: info?.timezone ?? DEFAULT_TIME_ZONE,
    attributions,
    validity,
    error,
    refreshIfUnknown,
  }
}
