import { useEffect, useState } from 'react'
import { apiClient, isAbortError } from '../api/client.ts'
import type { LatLon, StopPlace } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'

export type StopSearchState =
  | { status: 'idle' }
  /** `query`: what was asked for, which the field may no longer say. */
  | { status: 'success'; query: string; places: StopPlace[] }
  /** `isMissing`: this core has no search. */
  | { status: 'error'; isMissing: boolean }

const MIN_LETTERS = 2
/** Wait for a pause in the typing. */
const SETTLE_MS = 180
const MAX_PLACES = 8

/** Stations and stops whose name matches `query`; the last answer stays while the next one loads. */
export function useStopSearch({ query, getNear }: { query: string; getNear: () => LatLon | null }) {
  const [state, setState] = useState<StopSearchState>({ status: 'idle' })
  const text = query.trim()
  const isLongEnough = text.length >= MIN_LETTERS

  useEffect(() => {
    if (!isLongEnough) return
    const controller = new AbortController()
    const timer = setTimeout(async () => {
      try {
        const places = await apiClient.searchStops({ query: text, near: getNear(), limit: MAX_PLACES, signal: controller.signal })
        if (!controller.signal.aborted) setState({ status: 'success', query: text, places })
      } catch (error) {
        if (controller.signal.aborted || isAbortError(error)) return
        setState({ status: 'error', isMissing: isApiError(error) && error.code === 'not_found' })
      }
    }, SETTLE_MS)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  }, [text, isLongEnough, getNear])

  return isLongEnough ? state : IDLE
}

const IDLE: StopSearchState = { status: 'idle' }

/** The place that Enter takes: none while the list still answers an older query. */
export function findPlaceToPick({ search, query, index }: { search: StopSearchState; query: string; index: number }) {
  return search.status === 'success' && search.query === query.trim() ? (search.places[index] ?? null) : null
}
