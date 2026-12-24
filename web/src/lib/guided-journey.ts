import type { Itinerary, PlanRequest } from '../api/contract.ts'
import { KEEP_JOURNEY_S } from '../guidance/settings.ts'
import { isSharedLeg } from './legs.ts'
import { readStored, writeStored } from './storage.ts'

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
/** To be raised when the shape of what is saved changes: a journey of another version is dropped. */
const VERSION = 3

export function saveJourney({ itinerary, request, timeZone }: Omit<GuidedJourney, 'isResumed'>) {
  writeStored(KEY, JSON.stringify({ version: VERSION, itinerary, request, timeZone, savedMs: Date.now() }))
}

export function deleteJourney() {
  writeStored(KEY, null)
}

/** What cannot be read, does not fit or is too old is deleted. */
export function loadJourney(): GuidedJourney | null {
  const saved = parse(readStored(KEY))
  const isKnown = saved?.version === VERSION && Array.isArray(saved.itinerary?.legs) && saved.itinerary.legs.length > 0 && saved.request?.to && saved.timeZone
  if (isKnown && Date.now() - saved.savedMs < KEEP_JOURNEY_S * 1000) return { itinerary: saved.itinerary, request: saved.request, timeZone: saved.timeZone, isResumed: true }
  deleteJourney()
  return null
}

function parse(text: string | null) {
  try {
    return JSON.parse(text ?? 'null')
  } catch {
    return null
  }
}

/** Guidance follows walks and rides by public transport, today and not after their end. */
export function canGuide({ departure, arrival, legs, vehicle_use }: Itinerary, nowMs: number) {
  return vehicle_use === null && !legs.some(isSharedLeg) && Date.parse(arrival) > nowMs && Date.parse(departure) - nowMs < KEEP_JOURNEY_S * 1000
}
