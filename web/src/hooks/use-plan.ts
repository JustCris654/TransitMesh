import { useCallback, useEffect, useRef, useState } from 'react'
import { apiClient, isAbortError } from '../api/client.ts'
import type { PlanRequest, PlanResponse } from '../api/contract.ts'

export type PlanState =
  | { status: 'idle' }
  | { status: 'loading'; request: PlanRequest }
  | { status: 'success'; request: PlanRequest; response: PlanResponse }
  | { status: 'error'; request: PlanRequest; error: unknown }

/** `POST /plan` state; a new search or reset aborts the one in flight. */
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
        setState({ status: 'success', request, response })
        onSuccessRef.current?.(response)
      }
    } catch (error) {
      if (isAbortError(error) || controller.signal.aborted) return
      console.error('POST /plan failed', error)
      setState({ status: 'error', request, error })
    }
  }, [])

  const reset = useCallback(() => {
    controllerRef.current?.abort()
    controllerRef.current = null
    setState({ status: 'idle' })
  }, [])

  useEffect(() => () => controllerRef.current?.abort(), [])

  return { state, search, reset }
}
