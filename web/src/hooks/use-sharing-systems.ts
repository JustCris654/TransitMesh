import { useEffect, useState } from 'react'
import { apiClient } from '../api/client.ts'
import type { SharingSystem } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'

const NO_SYSTEMS: SharingSystem[] = []
/** While the core does not answer, or has not read every system yet. */
const RETRY_DELAY_MS = 20_000

/**
 * The sharing systems of the core. `[]` while unknown and, for good, when the
 * core has no such service: the app then shows nothing about shared vehicles.
 */
export function useSharingSystems() {
  const [systems, setSystems] = useState(NO_SYSTEMS)

  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    let timer: ReturnType<typeof setTimeout> | undefined

    async function load() {
      let isComplete = false
      try {
        const answer = await apiClient.fetchSharingSystems({ signal })
        if (signal.aborted) return
        setSystems(answer)
        isComplete = answer.every((system) => system.updated_at !== null)
      } catch (error) {
        if (signal.aborted) return
        isComplete = isApiError(error) && error.code === 'not_found'
      }
      if (!isComplete) timer = setTimeout(load, RETRY_DELAY_MS)
    }

    void load()
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [])

  return systems
}
