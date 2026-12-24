import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { apiClient, type ApiClient } from '../api/client.ts'
import type { FeedSummary, InfoResponse } from '../api/contract.ts'
import { getFeedValidity, type Validity } from '../lib/feeds.ts'
import { DEFAULT_TIME_ZONE } from '../lib/time.ts'

export interface InfoState {
  info: InfoResponse | null
  /** The regional graphs of `GetInfo`; `[]` until it answers. */
  feeds: FeedSummary[]
  /** Europe/Rome until `GetInfo` answers. */
  timeZone: string
  /** Dates the core accepts (at least one feed has a timetable); `null` until `GetInfo` answers. */
  validity: Validity | null
  /** The last startup `GetInfo` failure; `null` once it has answered. */
  error: unknown
  /** Asks for `GetInfo` again when one of `feedIds` is new, as that of a graph registered after startup. */
  refreshIfUnknown: (feedIds: string[]) => void
}

const NO_FEEDS: FeedSummary[] = []
/** The core may still be starting (or be started after the page): keep asking. */
const RETRY_DELAY_MS = 5000

/**
 * Asks for `GetInfo` until it answers, then again for a feed that the last
 * answer did not have. At most one request is in flight, and a feed that
 * stays unknown is not asked for twice.
 */
export function createInfoLoader({
  fetchInfo,
  onInfo,
  onError,
}: {
  fetchInfo: ApiClient['fetchInfo']
  onInfo: (info: InfoResponse) => void
  /** Only before the first answer: later the last one stays good. */
  onError: (error: unknown) => void
}) {
  const controller = new AbortController()
  const { signal } = controller
  let timer: ReturnType<typeof setTimeout> | undefined
  let isLoading = false
  let hasAnswered = false
  let hasLoggedFailure = false
  let knownIds: string[] = []
  /** Feeds that the next answer may have. */
  let wantedIds: string[] = []
  /** Feeds that an answer did not have. */
  let missingIds: string[] = []

  async function load() {
    clearTimeout(timer)
    isLoading = true
    try {
      const info = await fetchInfo({ signal })
      if (signal.aborted) return
      hasAnswered = true
      knownIds = info.feeds.map((feed) => feed.feed_id)
      missingIds = [...missingIds, ...wantedIds].filter((id) => !knownIds.includes(id))
      onInfo(info)
    } catch (error) {
      if (signal.aborted) return
      if (hasAnswered) {
        console.warn('GetInfo refresh failed', error)
      } else {
        if (!hasLoggedFailure) console.error('GetInfo failed, retrying', error)
        hasLoggedFailure = true
        onError(error)
        timer = setTimeout(load, RETRY_DELAY_MS)
      }
    }
    wantedIds = []
    isLoading = false
  }

  function refreshIfUnknown(feedIds: string[]) {
    const newIds = feedIds.filter((id) => !knownIds.includes(id) && !missingIds.includes(id))
    if (newIds.length === 0) return
    wantedIds.push(...newIds)
    if (!isLoading) void load()
  }

  function stop() {
    controller.abort()
    clearTimeout(timer)
  }

  void load()
  return { refreshIfUnknown, stop }
}

export function useInfo(): InfoState {
  const [info, setInfo] = useState<InfoResponse | null>(null)
  const [error, setError] = useState<unknown>(null)
  const loaderRef = useRef<ReturnType<typeof createInfoLoader> | null>(null)

  useEffect(() => {
    const onInfo = (answer: InfoResponse) => {
      setInfo(answer)
      setError(null)
    }
    const loader = createInfoLoader({ fetchInfo: apiClient.fetchInfo, onInfo, onError: setError })
    loaderRef.current = loader
    return loader.stop
  }, [])

  const refreshIfUnknown = useCallback((feedIds: string[]) => loaderRef.current?.refreshIfUnknown(feedIds), [])
  const validity = useMemo(() => getFeedValidity(info?.feeds ?? NO_FEEDS), [info])

  return { info, feeds: info?.feeds ?? NO_FEEDS, timeZone: info?.timezone ?? DEFAULT_TIME_ZONE, validity, error, refreshIfUnknown }
}
