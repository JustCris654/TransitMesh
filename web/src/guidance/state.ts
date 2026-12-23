import type { Itinerary, LatLon, Leg, PlanRequest, TransitMode, TripDetail, VehiclePosition } from '../api/contract.ts'
import { formatClock } from '../lib/format.ts'
import { haversineMetres } from '../lib/geo.ts'
import { getLineLabel, isTransitLeg } from '../lib/legs.ts'
import { formatRfc3339 } from '../lib/time.ts'
import { getLength } from './path.ts'
import * as set from './settings.ts'
import { getAlightM, getAlongAt, getBoardM, type Track } from './track.ts'

/** The state of the guidance, the events that change it (`engine.ts`), and what can be read from it. */

/** `board`: maybe on the vehicle, maybe not. `off`: the alert to get off was given. */
export type Phase = 'ready' | 'walk' | 'wait' | 'board' | 'ride' | 'off' | 'done'

/** A measured position. */
export interface Fix extends LatLon {
  atMs: number
  accuracyM: number
  /** Progress on the leg of that moment, when it was on its line. */
  alongM?: number
}

/** Where in the journey the traveller could be. */
export interface Placement {
  phase: Phase
  legIndex: number
}

/** A correction by the traveller, who is always right. */
export type Tap = 'boarded' | 'got_off' | 'at_stop' | 'search' | 'confirm'

export type GuidanceEvent = { atMs: number } & (
  | { type: 'start'; itinerary: Itinerary; request: PlanRequest; timeZone: string; isResumed: boolean }
  | { type: 'position'; lat: number; lon: number; accuracyM: number; measuredMs: number }
  | { type: 'tick' }
  /** Answers of `GetTrip` and `ListVehiclePositions`; `isFailed` when the core did not answer. */
  | { type: 'refresh'; trips: TripDetail[]; vehicles: VehiclePosition[]; isFailed: boolean }
  /** The answer to `getNeeds().search`. */
  | { type: 'plan'; itineraries: Itinerary[] }
  /** One of the proposals. */
  | { type: 'choose'; index: number }
  | { type: 'tap'; tap: Tap }
  /** The answer to `question`. */
  | { type: 'place'; placement: Placement }
  | { type: 'hidden' }
  | { type: 'visible' }
)

export interface Vehicle extends LatLon {
  /** Where on its line it is, and the least that it can be: on a road that the line uses twice nobody can say which. */
  alongM: number
  leastM: number
  measuredMs: number
}

export type LostReason = 'missed' | 'passed' | 'early' | 'off_route'

export interface GuidanceState {
  itinerary: Itinerary
  /** One for each leg. */
  tracks: Track[]
  /** The search the journey comes from: new ones differ only in the start. */
  request: PlanRequest
  timeZone: string
  nowMs: number

  phase: Phase
  phaseMs: number
  legIndex: number

  /** The last positions, without a pause between them, and jumps that wait for others to agree. */
  trail: Fix[]
  doubtful: Fix[]
  /** When a position last came that is too coarse to be used. */
  coarseMs: number | null
  /** Where the traveller was at the start. */
  origin: Fix | null
  /** How many positions in a row were at the speed of a vehicle. */
  fastCount: number

  /** Progress on the current leg, `null` before the first position on it, and when it was measured; the furthest one; and the distance from the line. */
  alongM: number | null
  alongMs: number
  furthestM: number
  besideM: number
  /** The first position on the current leg. */
  entry: { atMs: number; alongM: number } | null
  /** How late the traveller's vehicle is on its best known times. */
  lagMs: number
  /** Since when each lasting condition holds. */
  since: Record<string, number>
  /** Where the traveller waits: the stop, or where they said that they are at it. */
  waitingAt: LatLon | null
  /** The last step of the walk that was told. */
  toldTurn: number

  /** The vehicle of the ride to come, on its line. */
  vehicle: Vehicle | null
  /** The ride given up as missed: it can still come, late. */
  givenUp: { leg: Leg; track: Track } | null
  /** The departure last told to the traveller. */
  toldDepartureMs: number | null
  refreshedMs: number

  /** `nextM`: where on the line `nextStop` is. */
  lost: { reason: LostReason; nextStop: string | null; nextM: number } | null
  search: { kind: 'journey' | 'walk'; request: PlanRequest; mustArriveBeforeMs: number } | null
  proposals: Itinerary[] | null
  /** When a new walk took the place of the one before. */
  rerouteMs: number[]

  hiddenMs: number | null
  /** The page is back, or was loaded again: find the traveller from nothing. */
  placingMs: number | null
  /** Asked after that. Not clear: the first of `options` is only a little more likely than another. */
  question: { atMs: number; options: Placement[]; isClear: boolean } | null
  /** Where the traveller was before the clock alone placed them: the first position looks again from there. */
  guessedFrom: Pick<GuidanceState, 'phase' | 'legIndex' | 'alongM' | 'alongMs' | 'furthestM' | 'lagMs'> | null
  /** Messages already given. */
  said: string[]
}

export function getLeg(s: GuidanceState) {
  return s.itinerary.legs[s.legIndex]
}

/** The ride under way or the next one; `-1` when none is left. */
export function getRideIndex(s: GuidanceState) {
  return s.itinerary.legs.findIndex((leg, index) => index >= s.legIndex && isTransitLeg(leg))
}

export function isAboard(s: GuidanceState) {
  return s.phase === 'ride' || s.phase === 'off'
}

export function getFix(s: GuidanceState): Fix | null {
  return s.trail[s.trail.length - 1] ?? null
}

export function hasSignal(s: GuidanceState) {
  const fix = getFix(s)
  return fix !== null && s.nowMs - fix.atMs <= set.NO_SIGNAL_S * 1000
}

/** How far beside its line the current leg still counts as followed. */
export function getBesideLimit(s: GuidanceState) {
  if (!s.tracks[s.legIndex].isExact) return Infinity
  return Math.max(getLeg(s).mode === 'walk' ? set.OFF_PATH_M : set.BESIDE_LINE_M, 1.5 * (getFix(s)?.accuracyM ?? 0) + 15)
}

/** On the line of the current leg, with a position that says so. */
export function isOnLine(s: GuidanceState) {
  return hasSignal(s) && s.alongM !== null && s.besideM <= getBesideLimit(s)
}

/** Long after its departure and without a signal, only the traveller knows whether the ride was taken. */
export function isRideUnknown(s: GuidanceState) {
  const index = getRideIndex(s)
  return index >= 0 && !isAboard(s) && !hasSignal(s) && s.nowMs >= getDepartureMs(s, index) + set.GONE_AFTER_S * 1000
}

/** Distance along the ride: measured, or without a signal where the vehicle is due. */
export function getRideAlong(s: GuidanceState) {
  if (hasSignal(s) && s.alongM !== null) return s.alongM
  const track = s.tracks[s.legIndex]
  return Math.max(s.alongM ?? getBoardM(track), Math.min(getAlightM(track), getAlongAt(track, s.nowMs - s.lagMs)))
}

/** Three new walks in a few minutes: whoever goes another way does not want to hear about it. */
export function isQuiet(s: GuidanceState) {
  return s.rerouteMs.filter((atMs) => s.nowMs - atMs <= set.QUIET_WITHIN_S * 1000).length >= set.QUIET_AFTER
}

/** Stops still to come up to the one to get off at, that one included. */
export function countStopsLeft(s: GuidanceState) {
  const { stops, board, alight } = s.tracks[s.legIndex]
  const alongM = getRideAlong(s)
  return Math.max(1, stops.slice(board + 1, alight + 1).filter((stop) => !stop.isSkipped && stop.alongM + set.PASSED_STOP_M > alongM).length)
}

/** What the traveller walks to: the end of the walk, or the stop they went away from. */
export function getGoal(s: GuidanceState) {
  const leg = getLeg(s)
  return leg.mode === 'walk' ? leg.to : leg.from
}

/** Metres left of the current walk. */
export function getWalkLeft(s: GuidanceState) {
  const leg = getLeg(s)
  const fix = getFix(s)
  if (s.phase === 'walk' && leg.mode === 'walk' && s.alongM !== null && s.besideM <= getBesideLimit(s)) return getLength(s.tracks[s.legIndex].path) - s.alongM
  if (s.phase === 'walk' && fix) return haversineMetres(fix, getGoal(s)) * set.WALK_DETOUR
  return leg.mode === 'walk' ? leg.distance_m : 0
}

/** Metres a second: the traveller's own pace of the last minute once they are under way, else that of the plan. */
export function getPace(s: GuidanceState) {
  const leg = getLeg(s)
  const planned = leg.mode === 'walk' && leg.distance_m > 0 && leg.duration_s > 0 ? leg.distance_m / leg.duration_s : 1.3
  const { entry } = s
  if (s.phase !== 'walk' || !entry || s.alongM === null || s.alongM - entry.alongM < set.PACE_AFTER_M) return planned
  const first = s.trail.find((fix) => fix.atMs >= entry.atMs && fix.alongM !== undefined)
  if (first?.alongM === undefined || s.alongMs - first.atMs < set.PACE_WINDOW_S * 1000) return planned
  return Math.min(set.HURRY_MPS, Math.max(set.MIN_PACE_MPS, ((s.alongM - first.alongM) * 1000) / (s.alongMs - first.atMs)))
}

export function getDepartureMs(s: GuidanceState, index: number) {
  return Date.parse(s.itinerary.legs[index].departure)
}

/** Seconds from the arrival at the stop to the departure of the next ride. */
export function getMarginS(s: GuidanceState) {
  return (getDepartureMs(s, getRideIndex(s)) - s.nowMs) / 1000 - getWalkLeft(s) / getPace(s)
}

/** When to leave for the first ride, with some minutes to spare at the stop. */
export function getLeaveMs(s: GuidanceState) {
  const index = getRideIndex(s)
  const walkS = s.itinerary.legs.slice(0, index).reduce((sum, leg) => sum + leg.duration_s, 0)
  const spareS = s.itinerary.legs[index].mode === 'rail' ? set.TRAIN_MARGIN_S : set.BUS_MARGIN_S
  return getDepartureMs(s, index) - (walkS + spareS) * 1000
}

/** When the traveller gets off the ride `index`: on board, by where the vehicle is. */
export function getAlightMs(s: GuidanceState, index: number) {
  const isShifted = isAboard(s) && index === s.legIndex && Math.abs(s.lagMs) >= set.LAG_S * 1000
  return Date.parse(s.itinerary.legs[index].arrival) + (isShifted ? s.lagMs : 0)
}

/** When the journey ends, from here on. */
export function getArrivalMs(s: GuidanceState) {
  let atMs = s.phase === 'ready' && getRideIndex(s) >= 0 ? Math.max(s.nowMs, getLeaveMs(s)) : s.nowMs
  for (const [index, leg] of s.itinerary.legs.entries()) {
    if (index < s.legIndex) continue
    if (isTransitLeg(leg)) atMs = Math.max(atMs, getAlightMs(s, index))
    else atMs += (index === s.legIndex ? getWalkLeft(s) / getPace(s) : leg.duration_s) * 1000
  }
  return atMs
}

const MODE_NOUNS: Record<TransitMode, string> = { bus: 'bus', tram: 'tram', rail: 'treno', ferry: 'battello' }

/** `bus 4L`, `treno RV 3632`. */
export function nameVehicle(s: GuidanceState, index: number) {
  const { mode, route } = s.itinerary.legs[index]
  const noun = MODE_NOUNS[mode as TransitMode]
  const label = getLineLabel({ mode, route })
  return [noun, label.toLowerCase() === noun ? null : label, mode === 'rail' ? s.tracks[index].number : null].filter(Boolean).join(' ')
}

/** `HH:MM` in the time zone of the feeds. */
export function toClock(s: GuidanceState, epochMs: number) {
  return formatClock(formatRfc3339({ epochMs, timeZone: s.timeZone }))
}

export interface Needs {
  /** The rides whose times are wanted, and the one whose vehicle is. */
  rides: Leg[]
  vehicleOf: Leg | null
  refreshS: number
  search: PlanRequest | null
}

/** What to ask the core, and how often. */
export function getNeeds(s: GuidanceState): Needs {
  const rides = s.phase === 'done' ? [] : s.itinerary.legs.filter((leg, index) => index >= s.legIndex && isTransitLeg(leg))
  const nextMs = isAboard(s) ? getAlightMs(s, s.legIndex) : rides.length > 0 ? Date.parse(rides[0].departure) : Infinity
  const toNextS = (nextMs - s.nowMs) / 1000
  const isBeforeRide = !isAboard(s) && toNextS < set.SOON_S
  const refreshS = toNextS > set.FAR_S ? set.REFRESH_FAR_S : isBeforeRide ? set.REFRESH_WAITING_S : set.REFRESH_S
  return { rides, vehicleOf: isAboard(s) ? null : (rides[0] ?? null), refreshS, search: s.search?.request ?? null }
}
