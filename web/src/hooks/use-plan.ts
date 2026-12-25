import { useCallback, useEffect, useRef, useState } from 'react'
import { apiClient, isAbortError } from '../api/client.ts'
import type { PlanRequest, PlanResponse } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'
import { getListedUses, mergeItineraries, toMoreRequest, type Direction } from '../lib/more-itineraries.ts'

/** The last search for earlier or later itineraries: under way, how many it added, or failed. */
export type MoreState = { direction: Direction } & ({ status: 'loading' } | { status: 'error' } | { status: 'success'; added: number })

export type PlanState =
  | { status: 'idle' }
  | { status: 'loading'; request: PlanRequest }
  | { status: 'success'; request: PlanRequest; response: PlanResponse; more: MoreState | null }
  | { status: 'error'; request: PlanRequest; error: unknown }

/** `Plan` state; a new search or reset aborts the one in flight. */
export function usePlan({ onSuccess }: { onSuccess?: (response: PlanResponse) => void } = {}) {
  const [state, setState] = useState<PlanState>({ status: 'idle' })
  const controllerRef = useRef<AbortController | null>(null)
  const onSuccessRef = useRef(onSuccess)

  useEffect(() => {
    onSuccessRef.current = onSuccess
  })

  const search = useCallback(async (request: PlanRequest) => {
    controllerRef.current?.abort()
    const controller = new AbortController()
    controllerRef.current = controller
    setState({ status: 'loading', request })
    try {
      const response = await apiClient.fetchPlan({ request, signal: controller.signal })
      if (!controller.signal.aborted) {
        setState({ status: 'success', request, response, more: null })
        onSuccessRef.current?.(response)
      }
    } catch (error) {
      if (isAbortError(error) || controller.signal.aborted) return
      console.error('Plan failed', isApiError(error) ? error.code : 'unknown')
      setState({ status: 'error', request, error })
    }
  }, [])

  /** Looks further on one side of the itineraries of `current`, and adds what it finds. */
  const searchMore = useCallback(async ({ current, direction, timeZone }: { current: PlanState; direction: Direction; timeZone: string }) => {
    if (current.status !== 'success') return
    controllerRef.current?.abort()
    const controller = new AbortController()
    controllerRef.current = controller
    setState({ ...current, more: { direction, status: 'loading' } })
    const { request, response: known } = current
    try {
      const uses = getListedUses(request)
      const answers = await Promise.all(
        uses.map((use) =>
          apiClient.fetchPlan({ request: toMoreRequest({ request, itineraries: known.itineraries, use, direction, timeZone }), signal: controller.signal }).catch((error: unknown) => {
            // Outside the days of the timetable there is nothing more.
            if (isApiError(error) && error.code === 'date_out_of_range') return null
            throw error
          }),
        ),
      )
      if (controller.signal.aborted) return
      const response = uses.reduce((merged, use, index) => {
        const more = answers[index]
        return more ? mergeItineraries({ known: merged, more, use, direction, isArriveBy: request.arrive_by ?? false }) : merged
      }, known)
      setState({ ...current, response, more: { direction, status: 'success', added: response.itineraries.length - known.itineraries.length } })
      onSuccessRef.current?.(response)
    } catch (error) {
      if (isAbortError(error) || controller.signal.aborted) return
      console.error('Plan failed', isApiError(error) ? error.code : 'unknown')
      setState({ ...current, more: { direction, status: 'error' } })
    }
  }, [])

  const reset = useCallback(() => {
    controllerRef.current?.abort()
    controllerRef.current = null
    setState({ status: 'idle' })
  }, [])

  useEffect(() => () => controllerRef.current?.abort(), [])

  return { state, search, searchMore, reset }
}
