import type { Itinerary, PlanRequest } from '../api/contract.ts'
import { KEEP_JOURNEY_S } from '../guidance/settings.ts'
import { isSharedLeg } from './legs.ts'

/** The journey under guidance, kept in the browser until it ends so that a page loaded again goes on with it. */
export interface GuidedJourney {
  itinerary: Itinerary
  /** The search it comes from. */
  request: PlanRequest
  timeZone: string
  /** The page was loaded again during the journey. */
  isResumed: boolean
}

const KEY = 'tm-guided-journey'

export function saveJourney({ itinerary, request, timeZone }: Omit<GuidedJourney, 'isResumed'>) {
  localStorage.setItem(KEY, JSON.stringify({ itinerary, request, timeZone, savedMs: Date.now() }))
}

export function deleteJourney() {
  localStorage.removeItem(KEY)
}

export function loadJourney(): GuidedJourney | null {
  const saved = localStorage.getItem(KEY)
  if (saved === null) return null
  const { itinerary, request, timeZone, savedMs } = JSON.parse(saved)
  if (Date.now() - savedMs < KEEP_JOURNEY_S * 1000) return { itinerary, request, timeZone, isResumed: true }
  deleteJourney()
  return null
}

/** Guidance follows walks and rides by public transport, today and not after their end. */
export function canGuide({ departure, arrival, legs }: Itinerary, nowMs: number) {
  return !legs.some(isSharedLeg) && Date.parse(arrival) > nowMs && Date.parse(departure) - nowMs < KEEP_JOURNEY_S * 1000
}
