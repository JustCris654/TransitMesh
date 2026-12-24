import type { Itinerary, LatLon, Leg, PlanRequest, RefreshRequest, RideUpdate, TransitMode, TripDetail, VehiclePosition } from '../api/contract.ts'
import { formatClock, formatDuration } from '../lib/format.ts'
import { haversineMetres } from '../lib/geo.ts'
import { getLineLabel, isTransitLeg } from '../lib/legs.ts'
import { formatAtStop, formatRfc3339 } from '../lib/time.ts'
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
  /**
   * How the rides stand; `isFailed` when the core did not answer. `updates` is
   * the answer of `RefreshItinerary`, and `trips` are then only the lines that
   * were not known. A core without that call gives `trips` and `vehicles`.
   */
  | { type: 'refresh'; trips: TripDetail[]; vehicles: VehiclePosition[]; updates?: RideUpdate[]; isFailed: boolean }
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

/** A ride after the next change that cannot be taken as planned, or only just. */
export interface ChangeProblem {
  /** Of the ride, in the legs. */
  index: number
  kind: 'tight' | 'lost' | 'canceled'
  /** How many refreshes in a row have said so. */
  seen: number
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
  /** When they got there. */
  atStopMs: number | null
  /** The last step of the walk that was told. */
  toldTurn: number
  /** The walk began behind the traveller. */
  isBehind: boolean
  /** The most seconds to spare that there were on this walk. */
  bestMarginS: number
  /** Those on the screen. */
  shownMarginS: number | null

  /** The vehicle of the ride to come, on its line. */
  vehicle: Vehicle | null
  /** The ride given up as missed: it can still come, late. */
  givenUp: { leg: Leg; track: Track } | null
  /** The departure last told to the traveller. */
  toldDepartureMs: number | null
  refreshedMs: number

  /** `nextM`: where on the line `nextStop` is. */
  lost: { reason: LostReason; nextStop: string | null; nextM: number } | null
  /** `fallback`: for a core that does not know the vehicle under way. */
  search: { kind: 'journey' | 'walk'; request: PlanRequest; fallback?: PlanRequest; mustArriveBeforeMs: number } | null
  proposals: Itinerary[] | null
  /** Without one of the `proposals` the journey cannot go on as planned; else they are only better. */
  isWayNeeded: boolean
  change: ChangeProblem | null
  /** The core has `RefreshItinerary`, and with it plans from on board. */
  hasRefresh: boolean
  /** When a new walk took the place of the one before. */
  rerouteMs: number[]

  hiddenMs: number | null
  /** The page is back, or was loaded again: find the traveller from nothing. */
  placingMs: number | null
  /** Asked after that. Not clear: the traveller picks one of `options`. */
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

/** The next stop of the vehicle under way where there is time to press the button, with its position in the trip; `null` when there is none. */
export function getNextStop(s: GuidanceState) {
  const { stops, board, isWhole } = s.tracks[s.legIndex]
  const alongM = getRideAlong(s)
  const next = stops.findIndex((stop, index) => index > board && !stop.isSkipped && stop.alongM > alongM + set.BUTTON_M)
  if (next < 0) return null
  const first = isWhole ? 0 : (getLeg(s).from_index ?? null)
  return { ...stops[next], tripIndex: first === null ? null : first + next }
}

/** Seconds from getting off the ride `index` to being at the stop of the one after it. */
export function getWalkAfterS(s: GuidanceState, index: number) {
  const next = s.itinerary.legs.findIndex((leg, at) => at > index && isTransitLeg(leg))
  return s.itinerary.legs.slice(index + 1, next < 0 ? undefined : next).reduce((sum, leg) => sum + leg.duration_s, 0)
}

/** What there is between getting off and the departure of the ride `index`, in words. */
export function getChangeTime(s: GuidanceState, index: number) {
  const before = s.itinerary.legs.findLastIndex((leg, at) => at < index && isTransitLeg(leg))
  const walkS = getWalkAfterS(s, before)
  return { time: formatDuration((getDepartureMs(s, index) - getAlightMs(s, before)) / 1000), walk: walkS >= set.TIGHT_S ? formatDuration(walkS) : null }
}

/** Three new walks in a few minutes: whoever goes another way does not want to hear about it. */
export function isQuiet(s: GuidanceState) {
  return s.rerouteMs.filter((atMs) => s.nowMs - atMs <= set.QUIET_WITHIN_S * 1000).length >= set.QUIET_AFTER
}

/** Two feeds, or two versions of a timetable, can have a part each of one train. */
function hasSameNumber(a: Leg | undefined, b: Leg | undefined) {
  return a?.mode === 'rail' && b?.mode === 'rail' && a.trip_short_name !== null && a.trip_short_name === b.trip_short_name
}

/** Whether a journey that was found begins on the vehicle under way. */
export function beginsAboard(s: GuidanceState, { legs: [first] }: Itinerary) {
  return isAboard(s) && (first.trip_id === getLeg(s).trip_id || hasSameNumber(first, getLeg(s)))
}

/**
 * The ride after this one is the same train: nobody gets off between the two. By
 * the timetable, because only one of them can have real-time data. Of a train that
 * splits, the parts have the same number too, but none ends where the other calls.
 */
export function goesOn(s: GuidanceState, index = s.legIndex) {
  const [leg, next] = s.itinerary.legs.slice(index, index + 2)
  if (!hasSameNumber(leg, next)) return false
  const gapMs = Date.parse(next.scheduled_departure ?? next.departure) - Date.parse(leg.scheduled_arrival ?? leg.arrival)
  if (Math.abs(gapMs) > set.STAY_ON_S * 1000 || haversineMetres(leg.to, next.from) > set.SAME_STATION_M) return false
  const [{ stops }, { stops: others }] = s.tracks.slice(index, index + 2)
  const callsAtEnd = (a: LatLon[], b: LatLon[]) => a.some((stop) => haversineMetres(stop, b[b.length - 1]) <= set.SAME_STATION_M)
  return callsAtEnd(others, stops) || callsAtEnd(stops, others)
}

/** Where the traveller gets off the vehicle under way, and how many stops there are until then. */
export function getExit(s: GuidanceState) {
  let index = s.legIndex
  let stopsLeft = countStopsLeft(s)
  while (goesOn(s, index)) {
    index++
    const { stops, board, alight } = s.tracks[index]
    stopsLeft += stops.slice(board + 1, alight + 1).filter((stop) => !stop.isSkipped).length
  }
  return { index, name: s.itinerary.legs[index].to.name, stopsLeft }
}

/** Near enough to the stop to get off at to say "here": some feeds have its point far from the line. */
export function isAtExit(s: GuidanceState) {
  const fix = getFix(s)
  const track = s.tracks[s.legIndex]
  const isBesideIt = track.isExact && isOnLine(s) && Math.abs((s.alongM ?? 0) - getAlightM(track)) <= set.HERE_MAX_M
  return isBesideIt || (fix !== null && haversineMetres(fix, getLeg(s).to) <= set.HERE_MAX_M)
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

/** The first thing to do on a walk that begins behind, until there is progress on it. */
export function isTurningBack(s: GuidanceState) {
  return s.isBehind && s.furthestM - (s.entry?.alongM ?? 0) < set.TURN_BACK_M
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
  return getOwnPace(s) ?? (leg.mode === 'walk' && leg.distance_m > 0 && leg.duration_s > 0 ? leg.distance_m / leg.duration_s : (s.request.walk_speed_mps ?? 1.3))
}

/** `null` until the walk is long enough to say. */
export function getOwnPace(s: GuidanceState) {
  const { entry } = s
  if (s.phase !== 'walk' || !entry || s.alongM === null || s.alongM - entry.alongM < set.PACE_AFTER_M) return null
  const first = s.trail.find((fix) => fix.atMs >= entry.atMs && fix.alongM !== undefined)
  if (first?.alongM === undefined || s.alongMs - first.atMs < set.PACE_WINDOW_S * 1000) return null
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
  const spareS = s.itinerary.legs[index].mode === 'rail' ? set.TRAIN_MARGIN_S : set.BUS_MARGIN_S
  return getDepartureMs(s, index) - (getWayThereS(s) + spareS) * 1000
}

/** Seconds on foot to the first ride. A plan that starts at its stop has none: then from where the traveller is, unless that is too far to walk. */
export function getWayThereS(s: GuidanceState) {
  const index = getRideIndex(s)
  const planS = s.itinerary.legs.slice(0, index).reduce((sum, leg) => sum + leg.duration_s, 0)
  const fix = getFix(s)
  if (planS > 0 || !fix) return planS
  const distanceM = haversineMetres(fix, s.itinerary.legs[index].from)
  return distanceM > set.START_MAX_M ? 0 : (distanceM * set.WALK_DETOUR) / getPace(s)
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

/** `bus 4L`, `treno RV 3632`; an underground, that has no number, is a `treno della linea 3`. */
export function nameVehicle(s: GuidanceState, index: number) {
  const { mode, route } = s.itinerary.legs[index]
  const { number } = s.tracks[index]
  const noun = MODE_NOUNS[mode as TransitMode]
  const label = getLineLabel({ mode, route })
  const line = mode === 'rail' && number === null ? `della linea ${label}` : label
  return [noun, label.toLowerCase() === noun ? null : line, number].filter(Boolean).join(' ')
}

/** `HH:MM` at the stop where the ride `index` starts. */
export function getDepartureClock(s: GuidanceState, index: number) {
  return formatClock(s.itinerary.legs[index].departure)
}

/** `HH:MM` of a moment at the stop that has the time `stopTime`. */
export function toClock(epochMs: number, stopTime: string) {
  return formatClock(formatAtStop({ epochMs, stopTime }))
}

export interface Needs {
  /** The rides whose times are wanted, and the one whose vehicle is. */
  rides: Leg[]
  vehicleOf: Leg | null
  /** Of `rides`, those whose whole line is not known yet. */
  lines: Leg[]
  /** The same as one call; `null` when the plan came from a core without it. */
  refresh: RefreshRequest | null
  refreshS: number
  search: PlanRequest | null
}

/** The journey is over for long, and nobody ended the guidance. */
export function isForgotten(s: GuidanceState) {
  const last = s.itinerary.legs.findLastIndex(isTransitLeg)
  return last >= 0 && s.nowMs > getAlightMs(s, last) + (getWalkAfterS(s, last) + set.FORGOTTEN_S) * 1000
}

/** What to ask the core, and how often. */
export function getNeeds(s: GuidanceState): Needs {
  const rides = s.phase === 'done' || isForgotten(s) ? [] : s.itinerary.legs.filter((leg, index) => index >= s.legIndex && isTransitLeg(leg))
  const nextMs = isAboard(s) ? getAlightMs(s, s.legIndex) : rides.length > 0 ? Date.parse(rides[0].departure) : Infinity
  const toNextS = (nextMs - s.nowMs) / 1000
  const isBeforeRide = !isAboard(s) && toNextS < set.SOON_S
  const refreshS = toNextS > set.FAR_S || s.lost?.reason === 'missed' ? set.REFRESH_FAR_S : isBeforeRide ? set.REFRESH_WAITING_S : set.REFRESH_S
  const lines = rides.filter((ride) => !s.tracks[s.itinerary.legs.indexOf(ride)].isWhole)
  return { rides, vehicleOf: isAboard(s) ? null : (rides[0] ?? null), lines, refresh: toRefresh(s, rides), refreshS, search: s.search?.request ?? null }
}

/** No position of the traveller is sent, only when they are at the stop. */
function toRefresh(s: GuidanceState, legs: Leg[]): RefreshRequest | null {
  const rides = legs.flatMap(({ feed_id, trip_id, service_date, from_index, to_index, from, to }, at) => {
    if (!feed_id || !trip_id || !service_date || from_index == null || to_index == null) return []
    return [{ feed_id, trip_id, service_date, from_index, to_index, from_stop_id: from.stop_id, to_stop_id: to.stop_id, walk_after_s: getWalkAfterS(s, s.itinerary.legs.indexOf(legs[at])) }]
  })
  if (rides.length === 0 || rides.length < legs.length) return null
  const isWaiting = s.phase === 'wait' || s.phase === 'board'
  // Who waits was there since then: with the present time a late bus would be lost.
  const readyMs = isWaiting ? (s.atStopMs ?? s.nowMs) : s.nowMs + (getWalkLeft(s) / getPace(s)) * 1000
  return {
    rides,
    to: s.request.to,
    to_place: s.request.to_place,
    ready_at: isAboard(s) ? null : formatRfc3339({ epochMs: readyMs, timeZone: s.timeZone }),
    // They are on the screen at the stop, and needed when a change is lost.
    alternatives: isWaiting || (s.change !== null && s.change.kind !== 'tight'),
    avoid_modes: s.request.avoid_modes,
    walk_speed_mps: s.request.walk_speed_mps,
  }
}
