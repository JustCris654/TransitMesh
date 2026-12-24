import type { Itinerary, LatLon, Leg, PlanRequest, RideUpdate, VehiclePosition } from '../api/contract.ts'
import { formatClock, formatDistance, formatDuration, formatStopCount } from '../lib/format.ts'
import { getBearing, haversineMetres, toLatLon } from '../lib/geo.ts'
import { getLineLabel, isTransitLeg } from '../lib/legs.ts'
import { TRANSIT_MODES } from '../lib/search-options.ts'
import { formatAtStop, formatRfc3339 } from '../lib/time.ts'
import { TEXTS, type Message, type MessageId } from './messages.ts'
import { getLength, getPointAt, listPasses, projectOn } from './path.ts'
import * as set from './settings.ts'
import {
  beginsAboard,
  countStopsLeft,
  getAlightMs,
  getArrivalMs,
  getBesideLimit,
  getChangeTime,
  getDepartureClock,
  getDepartureMs,
  getExit,
  getFix,
  getGoal,
  getLeaveMs,
  getLeg,
  getMarginS,
  getNextStop,
  getOwnPace,
  getPace,
  getRideAlong,
  getRideIndex,
  getWalkAfterS,
  getWalkLeft,
  goesOn,
  hasSignal,
  isAboard,
  isAtExit,
  isOnLine,
  isQuiet,
  isRideUnknown,
  isTurningBack,
  nameVehicle,
  type ChangeProblem,
  type Fix,
  type GuidanceEvent,
  type GuidanceState,
  type LostReason,
  type Phase,
  type Placement,
  type Tap,
  type Vehicle,
} from './state.ts'
import { applyTrip, applyUpdate, cutRide, getAlightM, getAlongAt, getBoardM, getLag, getTimeAt, takeAlternative, toTrack, type Track } from './track.ts'
import { describeFirstTurns, describeJoined, describeTurn, getNextTurns } from './turns.ts'

/**
 * The guidance during a journey: a state and an event give the next state and
 * the messages for the traveller. It reads no clock, no sensor and no network,
 * so a recorded journey can be played again in a test.
 *
 * The chosen itinerary is the truth about the ride: who moves along the line of
 * the planned ride is on it. The position of the phone says where the traveller
 * is, the best known times say when the vehicles come.
 */
export function step(previous: GuidanceState | null, event: GuidanceEvent): { state: GuidanceState; messages: Message[] } {
  const messages: Message[] = []
  if (event.type === 'start') return { state: begin(event), messages }
  if (!previous) throw new Error('the first event must be a start')
  // A copy: below, its fields are replaced, and what they hold is never changed.
  const s = { ...previous, nowMs: Math.max(previous.nowMs, event.atMs), since: { ...previous.since } }
  // The clock of the phone was set back: what was measured by the old one is of no use.
  if (event.atMs < previous.nowMs - 60_000) Object.assign(s, { nowMs: event.atMs, trail: [], doubtful: [], since: {} })
  const say: Say = (id, key, text) => {
    if (key !== null && s.said.includes(`${id} ${key}`)) return
    if (key !== null) s.said = [...s.said, `${id} ${key}`]
    messages.push({ id, text })
  }
  if (event.type === 'position') keepPosition(s, event)
  if (event.type === 'refresh') readRefresh(s, event, say)
  if (event.type === 'tick') renewSearch(s)
  if (event.type === 'plan') readPlan(s, event.itineraries, say)
  if (event.type === 'choose') choose(s, event.index)
  if (event.type === 'tap') correct(s, event.tap, say)
  if (event.type === 'place') settle(s, event.placement, getFix(s))
  // The traveller knows better than any position.
  if (event.type === 'tap' || event.type === 'place') s.guessedFrom = null
  if (event.type === 'hidden') s.hiddenMs = s.nowMs
  if (event.type === 'visible') comeBack(s)
  if (s.guessedFrom && hasSignal(s)) Object.assign(s, s.guessedFrom, { guessedFrom: null, placingMs: s.nowMs })
  if (s.placingMs !== null) place(s, s.placingMs)
  if (s.question && isAnswered(s, s.question)) s.question = null
  if (s.placingMs === null && s.phase !== 'done') dropGone(s)
  if (s.placingMs === null && s.phase !== 'done') ADVANCE[s.phase](s, say)
  return { state: s, messages }
}

/**
 * Gives a message, unless it was given before with the same key: for what stays
 * true for a while. With `null` always, for what happens once each time.
 */
type Say = (id: MessageId, key: string | null, text: string) => void

const ADVANCE: Record<Exclude<Phase, 'done'>, (s: GuidanceState, say: Say) => void> = {
  ready: advanceReady,
  walk: advanceWalk,
  wait: advanceWait,
  board: advanceBoard,
  ride: advanceRide,
  off: advanceOff,
}

/** Nothing is known yet of where the traveller is on the leg. */
const NEW_LEG = { alongM: null, alongMs: 0, furthestM: 0, besideM: Infinity, entry: null, lagMs: 0, waitingAt: null, toldTurn: -1, isBehind: false, bestMarginS: -Infinity, shownMarginS: null }
const NOT_LOST = { lost: null, search: null, proposals: null }

function begin({ atMs, itinerary, request, timeZone, isResumed }: Extract<GuidanceEvent, { type: 'start' }>): GuidanceState {
  const first = itinerary.legs.find(isTransitLeg)
  // Who starts after the departure is probably on board already.
  const isUnderWay = isResumed || (first !== undefined && atMs > Date.parse(first.departure))
  return {
    itinerary,
    tracks: itinerary.legs.map(toTrack),
    request,
    timeZone,
    nowMs: atMs,
    phase: 'ready',
    phaseMs: atMs,
    legIndex: 0,
    trail: [],
    doubtful: [],
    coarseMs: null,
    origin: null,
    fastCount: 0,
    ...NEW_LEG,
    since: {},
    vehicle: null,
    givenUp: null,
    toldDepartureMs: null,
    refreshedMs: atMs,
    ...NOT_LOST,
    atStopMs: null,
    isWayNeeded: false,
    change: null,
    hasRefresh: false,
    rerouteMs: [],
    hiddenMs: null,
    placingMs: isUnderWay ? atMs : null,
    question: null,
    guessedFrom: null,
    said: [],
  }
}

// Positions.

function keepPosition(s: GuidanceState, { lat, lon, accuracyM, measuredMs }: Extract<GuidanceEvent, { type: 'position' }>) {
  if (s.nowMs - measuredMs > set.MAX_POSITION_AGE_S * 1000) return
  if (accuracyM > set.MAX_ACCURACY_M) {
    s.coarseMs = measuredMs
    return
  }
  const fix: Fix = { lat, lon, accuracyM, atMs: measuredMs }
  const last = getFix(s)
  if (last && last.atMs >= fix.atMs) return
  const maxMps = s.phase === 'walk' || s.phase === 'ready' ? set.MAX_FOOT_MPS : set.MAX_VEHICLE_MPS
  if (last && getNeededSpeed(last, fix) > maxMps) {
    const before = s.doubtful[s.doubtful.length - 1]
    s.doubtful = before && getNeededSpeed(before, fix) <= set.MAX_VEHICLE_MPS ? [...s.doubtful, fix] : [fix]
    if (s.doubtful.length < set.AGREEING_POSITIONS) return
    // What came before the jump says nothing about the speed.
    s.trail = s.doubtful
  } else {
    const isAfterGap = last !== null && fix.atMs - last.atMs > set.GAP_S * 1000
    s.trail = isAfterGap ? [fix] : [...s.trail.filter(({ atMs }) => fix.atMs - atMs <= set.TRAIL_S * 1000), fix]
  }
  s.doubtful = []
  s.origin ??= fix
  s.fastCount = isFast(s) ? s.fastCount + 1 : 0
  // Until the traveller is found, a position says nothing of the leg that they were on.
  if (s.placingMs === null) follow(s, fix)
}

/** The least speed that explains two positions, each somewhere in its circle. */
function getNeededSpeed(a: Fix, b: Fix) {
  return Math.max(0, haversineMetres(a, b) - a.accuracyM - b.accuracyM) / Math.max(1, (b.atMs - a.atMs) / 1000)
}

/** Progress on the current leg. Only near the last known point, so that loops stay in order. */
function follow(s: GuidanceState, fix: Fix) {
  const track = s.tracks[s.legIndex]
  const isRide = isTransitLeg(getLeg(s))
  // Back to the stop on foot: there is no path.
  if (s.phase === 'done' || (isRide && s.phase === 'walk')) return
  const part = { path: track.path, point: fix, ...getWindow(s, fix.atMs) }
  const ahead = projectOn({ ...part, fromM: Math.max(part.fromM, s.furthestM - set.FOLLOW_BACK_M) })
  // Nobody turns back on the way, unless there is nothing ahead.
  const { alongM, besideM } = (isRide ? null : findWithinReach(s, fix)) ?? (ahead.besideM <= getBesideLimit(s) ? ahead : projectOn(part))
  s.besideM = besideM
  if (besideM > getBesideLimit(s)) return
  s.alongM = alongM
  s.alongMs = fix.atMs
  s.trail = s.trail.with(-1, { ...fix, alongM })
  s.furthestM = Math.max(s.furthestM, alongM)
  s.entry ??= { atMs: fix.atMs, alongM }
  if (isRide) s.lagMs = getLag(track, alongM, fix.atMs)
}

/** Where somebody on foot can have got to: a path often comes back close beside itself. `null` when they are not there. */
function findWithinReach(s: GuidanceState, fix: Fix) {
  const toM = s.alongM === null ? set.REACH_FIRST_M : s.furthestM + (set.MAX_FOOT_MPS * (fix.atMs - s.alongMs)) / 1000 + set.REACH_M
  const found = projectOn({ path: s.tracks[s.legIndex].path, point: fix, fromM: Math.max(0, s.furthestM - set.REACH_BACK_M), toM })
  const isBeyond = s.alongM === null && found.alongM >= toM
  return !isBeyond && found.besideM <= Math.max(set.REACH_BESIDE_M, fix.accuracyM) ? found : null
}

/** Where on the line of the current leg to look for the traveller, and where they should be: a line can use a road twice. */
function getWindow(s: GuidanceState, atMs: number) {
  const track = s.tracks[s.legIndex]
  const isRide = isTransitLeg(getLeg(s))
  if (s.alongM !== null) {
    const dueM = isRide ? getAlongAt(track, atMs - s.lagMs) : 0
    const aheadM = set.FOLLOW_M + ((isRide ? set.MAX_VEHICLE_MPS : set.MAX_FOOT_MPS) * (atMs - s.alongMs)) / 1000
    return { fromM: s.alongM - set.FOLLOW_M, toM: s.alongM + aheadM, nearM: Math.max(dueM, s.furthestM + 10) }
  }
  if (!isRide) return { fromM: 0 }
  const boardM = getBoardM(track)
  if (s.phase !== 'board' && !isAboard(s)) return { fromM: boardM - set.FOLLOW_M, toM: boardM + set.FOLLOW_M, nearM: boardM }
  // The first position on the vehicle can come minutes after the departure.
  return { fromM: boardM - set.FOLLOW_M, toM: getAlightM(track) + set.FOLLOW_M, nearM: getAlongAt(track, atMs) }
}

/** The positions at the two ends of the last seconds; `null` when there are too few. */
function getStretch(s: GuidanceState, seconds: number) {
  const last = getFix(s)
  if (!last || !hasSignal(s)) return null
  const first = s.trail.findLast((fix) => last.atMs - fix.atMs >= seconds * 1000) ?? s.trail[0]
  const elapsedS = (last.atMs - first.atMs) / 1000
  return elapsedS < seconds / 2 ? null : { first, last, elapsedS }
}

/** Speed over the last seconds, straight from there to here; `null` when the positions do not say. */
function getSpeed(s: GuidanceState, seconds: number) {
  const stretch = getStretch(s, seconds)
  return stretch && haversineMetres(stretch.first, stretch.last) / stretch.elapsedS
}

function isFast(s: GuidanceState, seconds = set.SPEED_WINDOW_S) {
  return (getSpeed(s, isBoat(s, s.legIndex) ? set.BOAT_SPEED_S : seconds) ?? 0) >= getVehicleMps(s)
}

/** The boats of the Grand Canal are little faster than a walker. */
function isBoat(s: GuidanceState, index: number) {
  return s.itinerary.legs[index].mode === 'ferry'
}

function getVehicleMps(s: GuidanceState, index = s.legIndex) {
  return isBoat(s, index) ? set.BOAT_MPS : set.VEHICLE_MPS
}

function isStill(s: GuidanceState) {
  return (getSpeed(s, set.SPEED_WINDOW_S) ?? Infinity) < set.STILL_MPS
}

function isWalking(s: GuidanceState) {
  const speed = getSpeed(s, set.FOOT_WINDOW_S)
  return speed !== null && speed >= set.FOOT_MIN_MPS && speed <= Math.min(set.FOOT_MAX_MPS, getVehicleMps(s))
}

/** Whether a condition has been true for so long, without a break. */
function holds(s: GuidanceState, name: string, isTrue: boolean, seconds: number) {
  if (!isTrue) delete s.since[name]
  else s.since[name] ??= s.nowMs
  return isTrue && s.nowMs - s.since[name] >= seconds * 1000
}

/** One bad position is not enough to say that someone is off the line. */
function hasPositionsSince(s: GuidanceState, sinceMs: number) {
  return s.trail.filter(({ atMs }) => atMs >= sinceMs).length >= set.OFF_POSITIONS
}

// Before the ride.

function enter(s: GuidanceState, phase: Phase, legIndex = s.legIndex) {
  if (legIndex !== s.legIndex) Object.assign(s, NEW_LEG)
  Object.assign(s, { phase, legIndex, phaseMs: s.nowMs, entry: null, since: {}, fastCount: 0, question: null })
}

function advanceReady(s: GuidanceState, say: Say) {
  const index = getRideIndex(s)
  if (index < 0) return enter(s, 'walk')
  followRide(s, index, say)
  if (checkBoarding(s, index) || checkAtStop(s, index, say)) return
  const fix = getFix(s)
  const hasMoved = fix !== null && s.origin !== null && haversineMetres(s.origin, fix) >= Math.max(set.STARTED_M, fix.accuracyM)
  // Of who was told to leave the first steps count: the first corner can be near.
  const isTold = s.said.includes(`leave_now ${getTimeKey(s, index)}`)
  const hasProgress = s.entry !== null && s.alongM !== null && s.alongM - s.entry.alongM >= (isTold ? set.LEAVING_ALONG_M : set.STARTED_ALONG_M)
  if (holds(s, 'started', getLeg(s).mode === 'walk' && (hasMoved || hasProgress), isTold ? set.LEAVING_S : set.STARTED_S)) return enter(s, 'walk')
  if (checkMissed(s, index, say)) return
  if (s.nowMs >= getLeaveMs(s))
    say('leave_now', getTimeKey(s, index), TEXTS.leave_now({ vehicle: nameVehicle(s, index), time: getDepartureClock(s, index) }))
}

function advanceWalk(s: GuidanceState, say: Say) {
  if (checkPassed(s, say)) return
  const index = getRideIndex(s)
  if (index < 0) return walkToDestination(s, say)
  followRide(s, index, say)
  if (checkBoarding(s, index) || checkAtStop(s, index, say) || checkMissed(s, index, say)) return
  if (checkNotLeft(s)) return
  const leftS = (getDepartureMs(s, index) - s.nowMs) / 1000
  const marginS = getMarginS(s)
  s.bestMarginS = Math.max(s.bestMarginS, marginS)
  if (Math.abs(marginS - (s.shownMarginS ?? Infinity)) >= set.MARGIN_STEP_S) s.shownMarginS = marginS
  // A plan with little to spare is no news: a minute less than there was is, or a pace that does not make it. That of the plan is only a guess.
  const isWorse = marginS < s.bestMarginS - set.LATE_RISK_S || marginS < (getOwnPace(s) === null ? -set.LATE_RISK_S : 0)
  if (holds(s, 'late', hasSignal(s) && leftS > 0 && marginS < set.LATE_RISK_S && isWorse, set.LATE_RISK_FOR_S))
    say('late_risk', getTimeKey(s, index), TEXTS.late_risk({ vehicle: nameVehicle(s, index), wait: formatDuration(leftS), distance: formatDistance(getWalkLeft(s)) }))
  // Away from the stop for a while: there is no path back.
  if (getLeg(s).mode === 'walk') followPath(s, say)
}

function followPath(s: GuidanceState, say: Say) {
  tellTurn(s, say)
  checkPath(s)
}

/** Once, early enough for the pace, and with those that follow it at once. What was passed in the meantime is not told late. */
function tellTurn(s: GuidanceState, say: Say) {
  const turns = getNextTurns(s)
  const last = turns[turns.length - 1]
  if (!last || last.index <= s.toldTurn || !isOnLine(s) || isTurningBack(s)) return
  const aheadM = Math.min(set.TURN_MAX_M, Math.max(set.TURN_MIN_M, getPace(s) * set.TURN_S))
  if (turns[0].alongM - (s.alongM ?? 0) > aheadM) return
  s.toldTurn = last.index
  // The arrival has its own message.
  if (turns[0].step.maneuver === 'arrive' || isQuiet(s)) return
  say('turn', null, [describeTurn(s, turns[0]), describeJoined(turns)].filter(Boolean).join(', '))
}

/** The first positions can wander like someone who starts to walk. */
function checkNotLeft(s: GuidanceState) {
  const fix = getFix(s)
  const isNearStart = s.legIndex === 0 && getLeg(s).mode === 'walk' && fix !== null && haversineMetres(fix, getLeg(s).from) <= set.NOT_LEFT_M
  const isStanding = (getSpeed(s, set.FOOT_WINDOW_S) ?? Infinity) < set.FOOT_MIN_MPS
  if (!holds(s, 'not_left', isNearStart && isStanding && s.nowMs < getLeaveMs(s), set.NOT_LEFT_S)) return false
  enter(s, 'ready')
  s.origin = fix
  return true
}

function walkToDestination(s: GuidanceState, say: Say) {
  // The stop was the destination: who got off has arrived, wherever they go now. After a pause it can be a guess that they did.
  if (getLeg(s).distance_m === 0) return s.question || s.guessedFrom ? undefined : finish(s, say)
  const fix = getFix(s)
  const distanceM = fix && hasSignal(s) ? haversineMetres(fix, getGoal(s)) : Infinity
  const isStanding = holds(s, 'arrived', distanceM <= set.ARRIVED_STILL_M && isStill(s), set.ARRIVED_STILL_S)
  if ((distanceM <= set.ARRIVED_M && !hasWayRound(s, set.ARRIVED_M)) || isStanding) finish(s, say)
  else followPath(s, say)
}

function finish(s: GuidanceState, say: Say) {
  enter(s, 'done')
  Object.assign(s, NOT_LOST)
  say('arrived', null, TEXTS.arrived())
}

/** Left the path of a walk: a new one to the same place. */
function checkPath(s: GuidanceState) {
  const fix = getFix(s)
  if (!fix || s.search || s.lost || s.nowMs - (s.rerouteMs[s.rerouteMs.length - 1] ?? 0) < set.REROUTE_EVERY_S * 1000) return
  const isOff = hasSignal(s) && fix.accuracyM <= set.GOOD_ACCURACY_M && s.besideM > getBesideLimit(s) && !isFast(s)
  if (!holds(s, 'off_path', isOff, set.OFF_PATH_S) || !hasPositionsSince(s, s.since.off_path)) return
  const { lat, lon } = getGoal(s)
  const request = { from: { lat: fix.lat, lon: fix.lon }, to: { lat, lon }, avoid_modes: [...TRANSIT_MODES], walk_speed_mps: s.request.walk_speed_mps, walk_steps: true }
  s.search = { kind: 'walk', request, mustArriveBeforeMs: Infinity }
}

/** Near the end of the walk as the crow flies, but not on the path: there is a corner, a bridge or a railway between. */
function hasWayRound(s: GuidanceState, nearM: number) {
  const { path } = s.tracks[s.legIndex]
  if (getLeg(s).mode !== 'walk' || s.alongM === null || !isOnLine(s)) return false
  const [turn] = getNextTurns(s)
  return (turn !== undefined && turn.step.maneuver !== 'arrive') || getLength(path) - s.alongM > set.WALK_ROUND * nearM
}

function checkAtStop(s: GuidanceState, index: number, say: Say) {
  const fix = getFix(s)
  if (!fix || !hasSignal(s)) return false
  const { from } = s.itinerary.legs[index]
  const lastTwo = s.trail.slice(-2)
  const atM = Math.min(set.NEAR_STOP_M, Math.max(set.AT_STOP_M, fix.accuracyM))
  const isWithin = (metres: number) => lastTwo.length === 2 && lastTwo.every((position) => haversineMetres(position, from) <= metres)
  // The path can pass the stop and come back to it from a crossing.
  const isAt = isWithin(set.AT_STOP_SURE_M) || (isWithin(atM) && !hasWayRound(s, atM))
  if (!isAt && !holds(s, 'at_stop', haversineMetres(fix, from) <= set.NEAR_STOP_M && isStill(s), set.NEAR_STOP_STILL_S)) return false
  arriveAtStop(s, index, from, say)
  return true
}

function arriveAtStop(s: GuidanceState, index: number, { lat, lon }: LatLon, say: Say) {
  const { from, headsign } = s.itinerary.legs[index]
  enter(s, 'wait', index)
  Object.assign(s, { waitingAt: { lat, lon }, atStopMs: s.nowMs })
  // The walk here is not the start of a ride.
  s.trail = s.trail.slice(-1)
  say('at_stop', `${index} ${from.stop_id}`, TEXTS.at_stop({ stop: from.name, vehicle: nameVehicle(s, index), headsign }))
}

function advanceWait(s: GuidanceState, say: Say) {
  const index = s.legIndex
  followRide(s, index, say)
  if (checkBoarding(s, index)) return
  const fix = getFix(s)
  const awayM = fix && s.waitingAt && hasSignal(s) ? haversineMetres(fix, s.waitingAt) : 0
  const isAway = awayM > (getLeg(s).mode === 'rail' ? set.PLATFORM_M : set.AWAY_M)
  if (holds(s, 'away', isAway && !isFast(s), set.AWAY_S)) return enter(s, 'walk')
  tellArrival(s, index, say)
  if (!fix || isAway || mayBeAboard(s)) return
  const isLeftBehind = hasVehiclePassed(s, index) && fix.atMs > (s.vehicle?.measuredMs ?? 0)
  const isStillComing = s.vehicle !== null && s.vehicle.alongM < getBoardM(s.tracks[index])
  if (isLeftBehind || (!isStillComing && s.nowMs >= getDepartureMs(s, index) + set.GONE_AFTER_S * 1000)) replaceRide(s, index, 'gone', say)
}

function tellArrival(s: GuidanceState, index: number, say: Say) {
  const departureMs = getDepartureMs(s, index)
  const { stops, board } = s.tracks[index]
  // Where the source places the vehicle, it must have reached the stop before; else the time decides.
  const isSeenNear = s.vehicle !== null && s.vehicle.alongM >= stops[Math.max(0, board - 1)].alongM - set.PASSED_STOP_M
  if (s.nowMs < departureMs - set.ARRIVING_S * 1000 || !(s.vehicle ? isSeenNear : s.nowMs < departureMs + set.ARRIVING_S * 1000)) return
  if (!s.lost) say('arriving', getTimeKey(s, index), TEXTS.arriving({ vehicle: nameVehicle(s, index) }))
}

/** A ride is never given up for someone on the move, that is probably the ride itself, nor without a signal or just after a pause. */
function mayBeAboard(s: GuidanceState) {
  return s.fastCount > 0 || getSpeed(s, set.FOOT_WINDOW_S) === null
}

function hasVehiclePassed(s: GuidanceState, index: number) {
  return s.vehicle !== null && s.vehicle.leastM > getBoardM(s.tracks[index]) + set.VEHICLE_GONE_M
}

/** Canceled, or moved by some minutes. */
function followRide(s: GuidanceState, index: number, say: Say) {
  const { stops, board, alight } = s.tracks[index]
  if (s.itinerary.legs[index].realtime_state === 'canceled' || stops[board].isSkipped || stops[alight].isSkipped) return replaceRide(s, index, 'canceled', say)
  const departureMs = getDepartureMs(s, index)
  // Back to the timetable is no news of the vehicle.
  if (s.toldDepartureMs === null || s.itinerary.legs[index].realtime_state === null) s.toldDepartureMs = departureMs
  if (Math.abs(departureMs - s.toldDepartureMs) < set.DELAY_S * 1000) return
  s.toldDepartureMs = departureMs
  say('delay', null, TEXTS.delay({ vehicle: nameVehicle(s, index), time: getDepartureClock(s, index) }))
}

/** On foot: too far to be at the stop in time, or the vehicle has gone. */
function checkMissed(s: GuidanceState, index: number, say: Say) {
  const fix = getFix(s)
  if (!fix || mayBeAboard(s) || isGoingAlong(s, index, fix)) return false
  const leftS = (getDepartureMs(s, index) - s.nowMs) / 1000
  const { from, mode } = s.itinerary.legs[index]
  const isFar = haversineMetres(fix, from) > (mode === 'rail' ? set.PLATFORM_M : set.MISSED_FROM_M)
  const isTooFar = isFar && getWalkLeft(s) / set.HURRY_MPS > leftS + set.MISSED_GRACE_S
  const isLongGone = leftS < -(isFar ? set.MISSED_AFTER_S : set.GONE_AFTER_S)
  if (!isTooFar && !isLongGone && !hasVehiclePassed(s, index)) return false
  replaceRide(s, index, 'missed', say)
  return true
}

const GIVEN_UP = ['missed', 'gone', 'canceled', 'change_lost'] as const

function isToldGivenUp(s: GuidanceState, index: number) {
  return GIVEN_UP.some((id) => s.said.includes(`${id} ${getTripKey(s, index)}`))
}

/**
 * The next departure of the same line takes the place of a ride, when it is in
 * time for the rest of the journey. A better way is looked for and proposed.
 */
function replaceRide(s: GuidanceState, index: number, reason: (typeof GIVEN_UP)[number], say: Say) {
  if (s.lost) return
  const readyMs = s.nowMs + (s.phase === 'wait' ? 0 : (getWalkLeft(s) / set.HURRY_MPS) * 1000)
  if (!takeNext(s, index, reason, readyMs, say)) return lose(s, 'missed', null)
  Object.assign(s, { vehicle: null, toldDepartureMs: getDepartureMs(s, index) })
  searchJourney(s, getArrivalMs(s) - set.BETTER_S * 1000)
}

/** The same line from the same stop, for who is there at `readyMs`; `false` when it does not leave again in time. */
function takeNext(s: GuidanceState, index: number, reason: (typeof GIVEN_UP)[number], readyMs: number, say: Say) {
  const leg = s.itinerary.legs[index]
  const next = leg.alternatives.find(
    (other) =>
      other.keeps_connections &&
      other.from.stop_id === leg.from.stop_id &&
      getLineLabel(other) === getLineLabel(leg) &&
      Date.parse(other.departure) > Math.max(readyMs, getDepartureMs(s, index)),
  )
  const replaced = { vehicle: nameVehicle(s, index), time: getDepartureClock(s, index), next: next ? formatClock(next.departure) : null }
  // Once for a ride, also when it was taken back for a moment.
  if (!isToldGivenUp(s, index)) say(reason, getTripKey(s, index), TEXTS[reason](replaced))
  if (!next) return false
  if (reason !== 'canceled') s.givenUp = { leg, track: s.tracks[index] }
  setLeg(s, index, takeAlternative({ leg, alternative: next }))
  // What was measured on the line of the other trip says nothing on this one.
  if (index === s.legIndex) Object.assign(s, NEW_LEG, { waitingAt: s.waitingAt })
  return true
}

/**
 * Whether the rides after the next change can still be taken. The core judges
 * the times that it knows; the phone knows better how late the vehicle is that
 * the traveller is on, and which predictions a source has only lost for a moment.
 */
function checkChange(s: GuidanceState, updates: RideUpdate[], say: Say) {
  // Past the change, the way to the stop says whether the ride is missed.
  if (s.change && s.change.index <= getRideIndex(s)) s.change = null
  const problem = findChangeProblem(s, updates)
  const isSame = problem !== null && s.change?.index === problem.index && s.change.kind === problem.kind
  s.change = problem && { ...problem, seen: isSame ? (s.change?.seen ?? 0) + 1 : 1 }
  if (!s.change || s.change.seen < set.AGREEING_REFRESHES || s.lost) return
  const { index, kind } = s.change
  if (kind === 'tight') {
    if (isAlmostThere(s)) say('change_risk', getTripKey(s, index), TEXTS.change_risk(getChangeTime(s, index)))
    return
  }
  if (isToldGivenUp(s, index)) {
    if (!s.search && !s.proposals) searchJourney(s, Infinity)
    return
  }
  const hasNext = takeNext(s, index, kind === 'canceled' ? 'canceled' : 'change_lost', getReadyMs(s, index), say)
  if (hasNext) s.change = null
  searchJourney(s, hasNext ? getArrivalMs(s) - set.BETTER_S * 1000 : Infinity)
}

function findChangeProblem(s: GuidanceState, updates: RideUpdate[]): Omit<ChangeProblem, 'seen'> | null {
  const current = getRideIndex(s)
  if (current < 0) return null
  for (const [index, leg] of s.itinerary.legs.entries()) {
    if (index <= current || !isTransitLeg(leg)) continue
    const { stops, board, alight } = s.tracks[index]
    if (leg.realtime_state === 'canceled' || stops[board].isSkipped || stops[alight].isSkipped) return { index, kind: 'canceled' }
    if (goesOn(s, index - 1)) continue
    const spareS = (getDepartureMs(s, index) - getReadyMs(s, index)) / 1000
    // What was told stays so on board, where the times waver: whether they are in time after all shows at the stop.
    const isLost = s.change?.index === index && s.change.kind === 'lost' && s.change.seen >= set.AGREEING_REFRESHES
    if (isLost || spareS < (isAlmostThere(s) ? 0 : -set.LOST_FAR_S)) return { index, kind: 'lost' }
    // Of a ride that seldom leaves, the core calls tight also a little more.
    if (spareS < set.TIGHT_S || updates.find((update) => isOfRide(update, leg))?.change?.verdict === 'tight') return { index, kind: 'tight' }
  }
  return null
}

/** Soon at the change: the times are good now, and there is still something to do. */
function isAlmostThere(s: GuidanceState) {
  return isAboard(s) && getAlightMs(s, s.legIndex) - s.nowMs <= set.CHANGE_SOON_S * 1000
}

/** When the traveller is at the stop of a ride after a change. */
function getReadyMs(s: GuidanceState, index: number) {
  const before = s.itinerary.legs.findLastIndex((leg, at) => at < index && isTransitLeg(leg))
  return getAlightMs(s, before) + getWalkAfterS(s, before) * 1000
}

function isOfRide(ride: { feed_id: string; trip_id: string; service_date: string }, leg: Leg) {
  return ride.trip_id === leg.trip_id && ride.feed_id === leg.feed_id && ride.service_date === leg.service_date
}

function setLeg(s: GuidanceState, index: number, leg: Leg, track = toTrack(leg)) {
  s.itinerary = { ...s.itinerary, legs: s.itinerary.legs.with(index, leg) }
  s.tracks = s.tracks.with(index, track)
}

/** Tells the rides of a journey apart, also when another departure takes the place of one. */
function getTripKey(s: GuidanceState, index: number) {
  return `${index} ${s.itinerary.legs[index].trip_id}`
}

/** What was said about the stop to get off at is said again for another one of the same ride. */
function getStopKey(s: GuidanceState) {
  return `${getTripKey(s, s.legIndex)} ${getLeg(s).to.stop_id}`
}

/** What was said about a ride is said again when its time has changed. */
function getTimeKey(s: GuidanceState, index: number) {
  return `${getTripKey(s, index)} ${s.toldDepartureMs}`
}

// Boarding.

/** At the speed of a vehicle, or past the stop and on along the line. On the way to the stop, only on that line. */
function checkBoarding(s: GuidanceState, index: number) {
  const fix = getFix(s)
  if (!fix || !hasSignal(s) || isOnPlatform(s, index)) return false
  const { stops, board } = s.tracks[index]
  const { riddenM, isBeside } = locateOnRide(s, index, fix)
  const isMoving = s.phase === 'wait' ? s.fastCount >= 2 : !isBeside && riddenM > 0 && isRiding(s, index)
  const isAway = riddenM >= set.LEFT_STOP_M && haversineMetres(fix, s.waitingAt ?? stops[board]) >= set.LEFT_STOP_M
  if (!isMoving && !(s.phase !== 'ready' && isAway && isGoingAlong(s, index, fix))) return false
  const { waitingAt } = s
  enter(s, 'board', index)
  takeLateOne(s)
  s.waitingAt = waitingAt
  follow(s, fix)
  return true
}

/** A platform goes on for hundreds of metres along the line: before the departure only the speed of a train, for some seconds, is one. */
function isOnPlatform(s: GuidanceState, index: number) {
  return s.itinerary.legs[index].mode === 'rail' && !hasDeparted(s, index) && (getSpeed(s, set.FOOT_WINDOW_S) ?? 0) < set.TRAIN_MPS
}

/** Where a position is on a ride to come: metres after its stop, and whether it is beside the line. */
function locateOnRide(s: GuidanceState, index: number, point: LatLon) {
  const track = s.tracks[index]
  const boardM = getBoardM(track)
  // After the departure the vehicle can be anywhere on its way.
  const toM = hasDeparted(s, index) ? getAlightM(track) : boardM + 1000
  const { alongM, besideM } = projectOn({ path: track.path, point, fromM: boardM - set.FOLLOW_M, toM, nearM: boardM })
  return { riddenM: alongM - boardM, isBeside: track.isExact && besideM > set.BESIDE_LINE_M }
}

/** Metres a second along the line of a ride to come, below zero towards the stop. */
function getLineSpeed(s: GuidanceState, index: number, seconds: number) {
  const stretch = getStretch(s, seconds)
  return stretch && (locateOnRide(s, index, stretch.last).riddenM - locateOnRide(s, index, stretch.first).riddenM) / stretch.elapsedS
}

/** Whether somebody goes on along the line after the departure, also in a jam. The first positions after a pause do not say it yet: maybe. */
function isGoingAlong(s: GuidanceState, index: number, fix: Fix) {
  const speed = getLineSpeed(s, index, set.FOOT_WINDOW_S)
  const isGoing = speed === null ? s.question === null : speed >= set.FOOT_MIN_MPS
  return isGoing && hasDeparted(s, index) && !locateOnRide(s, index, fix).isBeside
}

/** Whether somebody who was not seen at the stop goes along the line as its vehicle does. */
function isRiding(s: GuidanceState, index: number) {
  if (!isBoat(s, index)) return s.fastCount >= 2 && (getLineSpeed(s, index, set.SPEED_WINDOW_S) ?? 0) >= set.VEHICLE_MPS
  return hasDeparted(s, index) && (getLineSpeed(s, index, set.BOAT_SPEED_S) ?? 0) >= set.BOAT_MPS
}

/** By the best known time, with some margin. A ride given up can still come at any moment. */
function hasDeparted(s: GuidanceState, index: number) {
  return s.givenUp?.leg.from.stop_id === s.itinerary.legs[index].from.stop_id || isDue(s, index)
}

function isDue(s: GuidanceState, index: number) {
  return s.nowMs >= getDepartureMs(s, index) - set.EARLY_DEPARTURE_S * 1000
}

/** Well before the departure that took its place, the vehicle that comes is the one given up. */
function takeLateOne(s: GuidanceState) {
  const { givenUp } = s
  if (givenUp?.leg.from.stop_id !== getLeg(s).from.stop_id || isDue(s, s.legIndex)) return
  setLeg(s, s.legIndex, givenUp.leg, givenUp.track)
  Object.assign(s, NEW_LEG, { givenUp: null, vehicle: null })
}

function advanceBoard(s: GuidanceState, say: Say) {
  const { stops, board, alight } = s.tracks[s.legIndex]
  const riddenM = s.alongM === null || s.besideM > getBesideLimit(s) ? 0 : s.alongM - stops[board].alongM
  // A boat is across the canal before anything else tells it from a walker: who is at the stop to get off at came with it.
  const fix = getFix(s)
  if (fix && isDue(s, s.legIndex) && riddenM >= set.LEFT_STOP_M && haversineMetres(fix, stops[alight]) <= set.OFF_HERE_M) return getOnBoard(s, say)
  if (riddenM >= set.BOARDED_M && (isBoat(s, s.legIndex) ? isOnBoat(s) : s.fastCount >= 2 && isFast(s, set.BOARDED_SPEED_S))) return getOnBoard(s, say)
  // The signal went while the vehicle was on its way: the clock goes on from there.
  if (riddenM >= set.LEFT_STOP_M && s.fastCount >= 2 && isDue(s, s.legIndex) && !hasSignal(s)) return getOnBoard(s, say)
  if (checkOffRoute(s, say)) return
  // A ride of one short stop is over before it is sure that the traveller is on board. Nobody walks this fast for so long.
  const isRidden = riddenM >= set.LEFT_STOP_M && (getSpeed(s, set.FOOT_WINDOW_S) ?? 0) >= set.VEHICLE_MPS
  if (isRidden && isDue(s, s.legIndex) && isTimeToGetOff(s) && !goesOn(s)) {
    s.since.told ??= s.nowMs
    tellOff(s, 'next_off', say)
  }
  if (s.fastCount === 0) {
    followRide(s, s.legIndex, say)
    tellArrival(s, s.legIndex, say)
  }
  if (s.nowMs - s.phaseMs < (riddenM >= set.BOARDED_M ? set.BOARDING_FAR_S : set.BOARDING_S) * 1000 || !hasSignal(s) || isFast(s)) return
  // Not on the move for a while: it was a bad position, or a walk.
  const { waitingAt } = s
  enter(s, 'wait')
  s.waitingAt = waitingAt ?? stops[board]
}

/** Who walks along the canal is little slower than a boat. Before its time, only what no walker does counts. */
function isOnBoat(s: GuidanceState) {
  const stretch = getStretch(s, set.BOARDED_BOAT_S)
  if (!stretch) return false
  const { first, last, elapsedS } = stretch
  const sureM = haversineMetres(first, last) - (first.accuracyM + last.accuracyM) / 2
  return sureM / elapsedS >= (hasDeparted(s, s.legIndex) ? set.BOARDED_BOAT_MPS : set.FOOT_MAX_MPS)
}

function getOnBoard(s: GuidanceState, say: Say | null) {
  takeLateOne(s)
  enter(s, 'ride')
  s.vehicle = null
  startHere(s)
  const { name, stopsLeft } = getExit(s)
  say?.('boarded', getTripKey(s, s.legIndex), TEXTS.boarded({ vehicle: nameVehicle(s, s.legIndex), stop: name, count: formatStopCount(stopsLeft) }))
}

// On board.

function advanceRide(s: GuidanceState, say: Say) {
  if (isPastJoint(s)) return stayOn(s, say, true)
  if (checkOffRoute(s, say)) return
  if (hasLeftEarly(s)) return lose(s, 'early', null)
  if (s.lost || !isTimeToGetOff(s)) return
  if (goesOn(s)) return stayOn(s, say)
  const alongM = getRideAlong(s)
  enter(s, 'off')
  // After a stretch without a signal the stop can be here already, or gone.
  if (alongM > getAlightM(s.tracks[s.legIndex]) - set.OFF_HERE_M && hasSignal(s)) return
  if (!isOnLine(s)) s.since.guessed = s.nowMs
  if (countStopsLeft(s) > 1) s.since.early = s.nowMs
  tellOff(s, 'next_off', say)
}

/** Off the line of this ride and on that of the next, which is the same train: no position came at the stop between the two. */
function isPastJoint(s: GuidanceState) {
  const fix = getFix(s)
  if (!fix || !hasSignal(s) || s.besideM <= getBesideLimit(s) || !goesOn(s)) return false
  const next = s.tracks[s.legIndex + 1]
  const { alongM, besideM } = projectOn({ path: next.path, point: fix, fromM: getBoardM(next), toM: getAlightM(next) })
  return next.isExact && besideM <= getBesideLimit(s) && alongM > getBoardM(next)
}

/** The next ride is the same train: it takes over at the stop between the two. */
function stayOn(s: GuidanceState, say: Say, isPast = false) {
  say('stay_on', getTripKey(s, s.legIndex), TEXTS.stay_on({ stop: getExit(s).name }))
  if (!isPast && getRideAlong(s) < getAlightM(s.tracks[s.legIndex]) - set.OFF_HERE_M) return
  const { lagMs } = s
  enter(s, 'ride', s.legIndex + 1)
  s.lagMs = lagMs
  const fix = getFix(s)
  if (fix && hasSignal(s)) follow(s, fix)
}

function tellOff(s: GuidanceState, id: 'next_off' | 'last_stop', say: Say) {
  const isSure = isOnLine(s)
  say(id, `${getStopKey(s)} ${isSure}`, TEXTS.next_off({ stop: getLeg(s).to.name, stopsLeft: countStopsLeft(s), isSure }))
}

/** The one safety net: away from the line of the ride, or back along it, at the speed of a vehicle. */
function checkOffRoute(s: GuidanceState, say: Say) {
  const isBack = s.alongM !== null && s.furthestM - s.alongM >= set.BACKWARDS_M
  const isOff = s.besideM > getBesideLimit(s) || isBack
  // Under way on the line again, also after a jam that looked like a walk.
  if ((s.lost?.reason === 'off_route' || s.lost?.reason === 'early') && !isOff && isFast(s)) Object.assign(s, NOT_LOST)
  if (!holds(s, 'off_route', isOff && isFast(s), set.OFF_ROUTE_S) || !hasPositionsSince(s, s.since.off_route)) return false
  if (s.lost || s.nowMs - s.phaseMs < set.OFF_ROUTE_AFTER_S * 1000) return false
  say('off_route', null, TEXTS.off_route())
  lose(s, 'off_route', null)
  return true
}

/** On foot beside the line, near a stop that is not the right one. */
function hasLeftEarly(s: GuidanceState) {
  const fix = getFix(s)
  const { stops, board, alight, isExact } = s.tracks[s.legIndex]
  const isNearStop = fix !== null && stops.slice(board, alight).some((stop) => haversineMetres(stop, fix) <= set.LEFT_EARLY_STOP_M)
  if (!holds(s, 'left_early', isWalking(s) && isExact && s.besideM > set.LEFT_EARLY_BESIDE_M && isNearStop, set.LEFT_EARLY_S) || s.lost) return false
  const first = s.trail.find(({ atMs }) => atMs >= s.since.left_early)
  return fix !== null && first !== undefined && haversineMetres(first, fix) >= set.LEFT_EARLY_M
}

/**
 * When the vehicle leaves the stop before. On a long hop only once little time
 * is left, and before a very short one a stop earlier.
 */
function isTimeToGetOff(s: GuidanceState) {
  const { stops, board, alight } = s.tracks[s.legIndex]
  const before = stops.slice(board, alight).filter((stop) => !stop.isSkipped)
  const last = before[before.length - 1] ?? stops[board]
  const alongM = getRideAlong(s)
  // The higher of the speed now and of the whole ride: a vehicle that stands will move again.
  const average = s.entry ? ((alongM - s.entry.alongM) * 1000) / Math.max(1000, s.nowMs - s.entry.atMs) : 0
  const speed = Math.max(getVehicleMps(s), average, getSpeed(s, 30) ?? 0)
  const isShortHop = (stops[alight].alongM - last.alongM) / Math.min(speed, set.SHORT_HOP_MPS) < set.SHORT_HOP_S
  const from = isShortHop ? (before[before.length - 2] ?? last) : last
  if (alongM < from.alongM + set.PASSED_STOP_M) return false
  const leftS = hasSignal(s) ? (stops[alight].alongM - alongM) / speed : (getAlightMs(s, s.legIndex) - s.nowMs) / 1000
  const { mode } = getLeg(s)
  return leftS <= (mode === 'bus' || mode === 'tram' ? set.NEXT_OFF_S : set.NEXT_OFF_SLOW_S)
}

function advanceOff(s: GuidanceState, say: Say) {
  // The alert came a stop earlier: the vehicle leaves the last one before theirs now.
  if (s.since.early !== undefined && !s.lost && countStopsLeft(s) === 1) {
    delete s.since.early
    if (getRideAlong(s) < getAlightM(s.tracks[s.legIndex]) - set.OFF_HERE_M) tellOff(s, 'last_stop', say)
  }
  const fix = getFix(s)
  // Still on board after the stop that was named instead.
  if (s.lost?.reason === 'passed' && isOnLine(s) && s.fastCount >= 2 && (s.alongM ?? 0) >= s.lost.nextM + set.PASSED_STOP_M) loseStop(s)
  if (!fix || !hasSignal(s) || s.lost || checkPassed(s, say)) return
  // The alert came by the clock: from now on the position says when it is time.
  if (s.since.guessed !== undefined && isOnLine(s)) return enter(s, 'ride')
  const { to } = getLeg(s)
  const alightM = getAlightM(s.tracks[s.legIndex])
  const distanceM = haversineMetres(fix, to)
  if (distanceM <= set.OFF_HERE_M || (isOnLine(s) && (s.alongM ?? 0) >= alightM - set.OFF_HERE_M)) {
    s.since.at_alight ??= s.nowMs
    // After a stretch without a signal the stop can be well behind.
    if (isAtExit(s)) say('off_here', getStopKey(s), TEXTS.off_here({ stop: to.name, turns: describeFirstTurns(s) }))
  }
  // Beside the line after the time of the arrival: got off while there was no signal.
  if (!isOnLine(s) && !isFast(s) && s.nowMs >= getAlightMs(s, s.legIndex)) s.since.at_alight ??= s.nowMs
  if (s.since.at_alight === undefined) return
  if (distanceM <= set.AT_DOOR_M) s.since.at_door ??= s.nowMs
  // Where the line ends at this stop, the distance from the line is that from the stop.
  const asideM = fix.accuracyM <= set.GOOD_ACCURACY_M ? set.GOT_OFF_M : getBesideLimit(s)
  const isAside = distanceM >= asideM && (s.besideM >= asideM || (s.alongM ?? 0) <= s.furthestM - asideM)
  const hasLeft = holds(s, 'aside', isAside && !isFast(s), set.GOT_OFF_ASIDE_S)
  // Before the stop a vehicle that crawls moves like a walker.
  const isOnFoot = holds(s, 'on_foot', distanceM >= set.GOT_OFF_M && isWalking(s), s.since.at_door === undefined ? set.LEFT_EARLY_S : set.GOT_OFF_WALK_S)
  const isStanding = holds(s, 'standing', distanceM <= set.NEAR_STOP_M, isChangeHere(s) ? set.SAME_STOP_S : set.GOT_OFF_STILL_S)
  if (hasLeft || isOnFoot || isStanding) getOff(s, say)
}

/** The next ride leaves from this stop, or from one beside it. */
function isChangeHere(s: GuidanceState) {
  const next = s.itinerary.legs.slice(s.legIndex + 1).find(isTransitLeg)
  return next !== undefined && haversineMetres(next.from, getLeg(s).to) <= set.SAME_STOP_M
}

function getOff(s: GuidanceState, say: Say) {
  const next = s.itinerary.legs[s.legIndex + 1]
  if (!next) return finish(s, say)
  enter(s, isTransitLeg(next) ? 'wait' : 'walk', s.legIndex + 1)
  Object.assign(s, { toldDepartureMs: null, waitingAt: next.from, atStopMs: s.nowMs })
  startHere(s)
}

/** Still on the vehicle past the stop to get off at. On foot too: getting off can be seen where it did not happen. */
function checkPassed(s: GuidanceState, say: Say) {
  const index = s.phase === 'off' ? s.legIndex : s.legIndex - 1
  const leg = s.itinerary.legs[index]
  const fix = getFix(s)
  if (!leg || !isTransitLeg(leg) || !fix || s.lost) return false
  // Who has gone so far along the path of the walk is off.
  if (getLeg(s).mode === 'walk' && (s.alongM ?? 0) >= set.PASSED_M) return false
  const { path, stops, alight, isExact } = s.tracks[index]
  const alightM = stops[alight].alongM
  // Where the line comes to the stop and leaves it by the same road, the progress so far tells the two apart.
  const isBefore = s.phase === 'off' && isOnLine(s) && (s.alongM ?? 0) < alightM
  const { alongM, besideM } = projectOn({ path, point: fix, fromM: alightM, toM: alightM + 2000 })
  // Where the line ends at this stop, whoever was there and is still on the vehicle is past it.
  const isLineOver = alight === stops.length - 1
  const isPast = isLineOver ? s.phase === 'off' && s.since.at_alight !== undefined : alongM - alightM >= set.PASSED_M && (!isExact || besideM <= set.BESIDE_LINE_M)
  // Bad positions can look like a vehicle: at the speed of a boat always, else for some seconds.
  const isSure = fix.accuracyM <= set.GOOD_ACCURACY_M || (!isBoat(s, index) && isFast(s, 30))
  const isUnderWay = isPast && !isBefore && isSure && s.fastCount >= 2 && haversineMetres(fix, leg.to) >= set.PASSED_M
  if (!holds(s, 'passed', isUnderWay, isBoat(s, index) ? set.BOAT_PASSED_S : set.PASSED_S)) return false
  if (s.phase === 'walk') enter(s, 'off', index)
  Object.assign(s, { alongM, alongMs: fix.atMs, furthestM: alongM })
  say('passed', null, TEXTS.passed({ next: loseStop(s) }))
  return true
}

/** Past the stop: the name of the next one where there is still time to press the button, and the way from there. */
function loseStop(s: GuidanceState) {
  const next = getNextStop(s)
  lose(s, 'passed', next)
  return next?.name ?? null
}

// Without the ride of the plan.

/** The journey cannot go on as planned. Where the traveller can do nothing else, a new one is looked for at once. */
function lose(s: GuidanceState, reason: LostReason, next: { name: string; alongM: number } | null) {
  Object.assign(s, NOT_LOST, { lost: { reason, nextStop: next?.name ?? null, nextM: next?.alongM ?? Infinity } })
  if (reason === 'missed' || reason === 'passed') searchJourney(s, Infinity)
}

/**
 * From the vehicle that the traveller is on, else from here and now. For a core
 * that cannot start on a vehicle, or does not know this one: from its next stop,
 * when it is there.
 */
function searchJourney(s: GuidanceState, mustArriveBeforeMs: number) {
  const { feed_id, trip_id, service_date } = getLeg(s)
  const isOnVehicle = isAboard(s) && s.lost?.reason !== 'off_route' && s.lost?.reason !== 'early'
  const next = isOnVehicle ? getNextStop(s) : null
  const canStartOnBoard = s.hasRefresh && next !== null && next.tripIndex !== null && feed_id && trip_id && service_date
  const { lat, lon } = next ?? getFix(s) ?? s.waitingAt ?? getLeg(s).from
  const toDeparture = (epochMs: number) => formatRfc3339({ epochMs, timeZone: s.timeZone })
  const request: PlanRequest = {
    ...s.request,
    from: { lat, lon },
    // The traveller is not at the place where they started any more.
    from_place: undefined,
    departure: toDeparture(next ? Math.max(s.nowMs, next.arrivalMs + s.lagMs) : s.nowMs),
    arrive_by: false,
    sharing_modes: undefined,
    leg_alternatives: true,
    walk_steps: true,
  }
  const onBoard = canStartOnBoard && { ...request, departure: toDeparture(s.nowMs), on_board: { feed_id, trip_id, service_date, next_index: next.tripIndex! } }
  s.search = { kind: 'journey', request: onBoard || request, fallback: onBoard ? request : undefined, mustArriveBeforeMs }
  Object.assign(s, { proposals: null, isWayNeeded: mustArriveBeforeMs === Infinity })
}

/** On another part of the journey, where nobody is lost any more. Another way that was found, or looked for, began before it: it is looked for anew from here. */
function startHere(s: GuidanceState) {
  const fix = getFix(s)
  if (fix && hasSignal(s)) follow(s, fix)
  const isWanted = !s.lost && (s.proposals !== null || s.search?.kind === 'journey')
  Object.assign(s, NOT_LOST)
  if (isWanted) searchJourney(s, s.isWayNeeded ? Infinity : getArrivalMs(s) - set.BETTER_S * 1000)
}

/** A search that nobody could answer for a while starts again from here and now: the first one offers vehicles that have left. */
function renewSearch(s: GuidanceState) {
  const { search } = s
  if (search?.kind !== 'journey' || s.nowMs - Date.parse(search.request.departure ?? '') < set.SEARCH_OLD_S * 1000) return
  if (s.lost?.reason === 'passed') loseStop(s)
  else searchJourney(s, search.mustArriveBeforeMs)
}

function readPlan(s: GuidanceState, itineraries: Itinerary[], say: Say) {
  const { search } = s
  s.search = null
  if (search?.kind === 'journey') {
    const found = itineraries.filter((itinerary) => Date.parse(itinerary.arrival) <= search.mustArriveBeforeMs && canBeTaken(s, itinerary)).slice(0, set.MAX_PROPOSALS)
    s.proposals = found.length > 0 || search.mustArriveBeforeMs === Infinity ? found : null
  }
  if (search?.kind !== 'walk') return
  s.rerouteMs = [...s.rerouteMs, s.nowMs]
  const walk = itineraries[0]?.legs[0]
  if (walk?.mode !== 'walk' || getLeg(s).mode !== 'walk') return
  setLeg(s, s.legIndex, { ...walk, to: getLeg(s).to })
  // The stop is the same, and with it the time that there was.
  Object.assign(s, NEW_LEG, { isBehind: beginsBehind(s), bestMarginS: s.bestMarginS })
  const fix = getFix(s)
  if (fix) follow(s, fix)
  if (!isQuiet(s)) say('rerouted', null, TEXTS.rerouted(s))
}

/** Whether the first metres of a walk go back where the traveller comes from. */
function beginsBehind(s: GuidanceState) {
  const stretch = isWalking(s) ? getStretch(s, set.FOOT_WINDOW_S) : null
  if (!stretch) return false
  const { path } = s.tracks[s.legIndex]
  const degrees = Math.abs(getBearing(stretch.first, stretch.last) - getBearing(toLatLon(path.points[0]), toLatLon(getPointAt({ path, alongM: set.TURN_BACK_M }))))
  return Math.min(degrees, 360 - degrees) > set.TURN_BACK_DEGREES
}

/** What was found is over once its first vehicle has left, or the one under way is at its stop. Where they get off anyway, it stays. */
function dropGone(s: GuidanceState) {
  const left = s.proposals?.filter((itinerary) => canBeTaken(s, itinerary))
  if (!left || left.length === s.proposals?.length) return
  s.proposals = left.length > 0 ? left : null
  if (!s.proposals && s.isWayNeeded) searchJourney(s, Infinity)
}

function canBeTaken(s: GuidanceState, itinerary: Itinerary) {
  const ride = itinerary.legs.find(isTransitLeg)
  if (!ride) return true
  if (!beginsAboard(s, itinerary)) return Date.parse(ride.departure) >= s.nowMs
  const { trip_id, from_index } = getLeg(s)
  const { stops, alight, isWhole } = s.tracks[s.legIndex]
  const stop = ride.trip_id === trip_id && ride.to_index !== null ? stops[ride.to_index - (isWhole ? 0 : (from_index ?? 0))] : undefined
  // On the other trip of a train there is only the time.
  if (!stop) return Date.parse(ride.arrival) > s.nowMs
  return stop === stops[alight] || stop.alongM > getRideAlong(s) + set.BUTTON_M
}

/** One of the proposals takes the place of the whole journey. */
function choose(s: GuidanceState, index: number) {
  const itinerary = s.proposals?.[index]
  if (!itinerary) return
  // Who is still on a vehicle, or has just left one, is on the way to the new stop already.
  const isMoving = isAboard(s) || s.phase === 'board'
  const ride = beginsAboard(s, itinerary) ? { ...s, track: s.tracks[s.legIndex], tripId: getLeg(s).trip_id } : null
  const { trail, nowMs, request, timeZone, hasRefresh, rerouteMs } = s
  Object.assign(s, begin({ type: 'start', atMs: nowMs, itinerary: ride ? joinRide(s, itinerary) : itinerary, request, timeZone, isResumed: false }), { trail, hasRefresh, rerouteMs, origin: getFix(s) })
  if (ride) stayOnBoard(s, ride)
  else if (isMoving) enter(s, 'walk')
}

/** The other trip that a train goes on as can start farther ahead: until there the ride under way goes on. */
function joinRide(s: GuidanceState, itinerary: Itinerary): Itinerary {
  const [leg, track] = [getLeg(s), s.tracks[s.legIndex]]
  const [next, ...others] = itinerary.legs
  const alight = track.stops.findIndex((stop, index) => index > track.board && stop.alongM > getRideAlong(s) && haversineMetres(stop, next.from) <= set.SAME_STATION_M)
  if (next.trip_id === leg.trip_id || alight < 0) return itinerary
  // The plan has them leave together, now.
  const departure = formatAtStop({ epochMs: track.stops[alight].departureMs, stopTime: next.departure })
  return { ...itinerary, legs: [cutRide({ leg, track, alight }), { ...next, departure, scheduled_departure: null }, ...others] }
}

/** The new journey begins on the vehicle that the traveller is on: on the same trip its line and the way done so far stay, only the stop to get off at can be another. */
function stayOnBoard(s: GuidanceState, { track, tripId, said, alongM, alongMs, furthestM, besideM, lagMs }: Pick<GuidanceState, 'said' | 'alongM' | 'alongMs' | 'furthestM' | 'besideM' | 'lagMs'> & { track: Track; tripId: string | null }) {
  const { trip_id, from_index: board, to_index: alight } = getLeg(s)
  enter(s, 'ride')
  Object.assign(s, { said, placingMs: null, lagMs })
  if (trip_id !== tripId || !track.isWhole || board == null || alight == null) return
  s.tracks = s.tracks.with(0, { ...track, board, alight })
  Object.assign(s, { alongM, alongMs, furthestM, besideM })
}

// Answers of the core.

function readRefresh(s: GuidanceState, { trips, vehicles, updates, isFailed }: Extract<GuidanceEvent, { type: 'refresh' }>, say: Say) {
  if (!isFailed) s.refreshedMs = s.nowMs
  if (updates) s.hasRefresh = true
  for (const index of s.itinerary.legs.keys()) {
    const trip = trips.find((other) => isOfRide(other, s.itinerary.legs[index]))
    const update = updates?.find((other) => isOfRide(other, s.itinerary.legs[index]))
    const options = { nowMs: s.nowMs, isAboard: isAboard(s) && index === s.legIndex }
    if (trip) renewLeg(s, index, applyTrip({ leg: s.itinerary.legs[index], track: s.tracks[index], trip, ...options }))
    if (update) renewLeg(s, index, applyUpdate({ leg: s.itinerary.legs[index], track: s.tracks[index], update, ...options }))
  }
  const ride = isAboard(s) ? undefined : s.itinerary.legs[getRideIndex(s)]
  const known = [...vehicles, ...(updates ?? []).flatMap(({ vehicle }) => vehicle ?? [])]
  const found = ride && known.find((vehicle) => vehicle.trip_id === ride.trip_id && vehicle.service_date === ride.service_date)
  if (found) s.vehicle = toVehicle(s.tracks[getRideIndex(s)], found)
  if (s.vehicle && s.nowMs - s.vehicle.measuredMs > set.MAX_VEHICLE_AGE_S * 1000) s.vehicle = null
  if (!isFailed) checkChange(s, updates ?? [], say)
}

/** A leg with its new times or its whole line. The progress on it stays where it was. */
function renewLeg(s: GuidanceState, index: number, fresh: { leg: Leg; track: Track } | null) {
  if (!fresh) return
  const track = s.tracks[index]
  setLeg(s, index, fresh.leg, fresh.track)
  if (index !== s.legIndex || s.alongM === null) return
  // The plan knows the line from the traveller's stop, the trip from its first one.
  const shiftM = getBoardM(fresh.track) - getBoardM(track)
  s.alongM += shiftM
  s.furthestM += shiftM
  s.entry &&= { ...s.entry, alongM: s.entry.alongM + shiftM }
  // The part of the delay that the new times have already is not counted twice.
  const laterMs = fresh.track.stops[fresh.track.alight].arrivalMs - track.stops[track.alight].arrivalMs
  if (laterMs * s.lagMs > 0) s.lagMs -= Math.sign(laterMs) * Math.min(Math.abs(laterMs), Math.abs(s.lagMs))
}

/** The vehicle on its line, near where it is due; `null` when it is somewhere else. */
function toVehicle(track: Track, { lat, lon, measured_at: measuredAt }: VehiclePosition): Vehicle | null {
  const measuredMs = Date.parse(measuredAt)
  const fromM = getAlongAt(track, measuredMs - set.VEHICLE_LATE_S * 1000)
  const toM = getAlongAt(track, measuredMs + set.VEHICLE_EARLY_S * 1000) + set.FOLLOW_M
  const part = { path: track.path, point: { lat, lon }, fromM, toM }
  const { alongM, besideM } = projectOn({ ...part, nearM: getAlongAt(track, measuredMs) })
  if (track.isExact && besideM > set.VEHICLE_BESIDE_M) return null
  return { lat, lon, measuredMs, alongM, leastM: listPasses(part)[0].alongM }
}

// The traveller corrects the app.

function correct(s: GuidanceState, tap: Tap, say: Say) {
  s.question = null
  if (tap === 'confirm') return
  s.placingMs = null
  if (tap === 'search') return searchJourney(s, Infinity)
  if (tap === 'got_off') {
    const fix = getFix(s)
    const isBefore = s.phase === 'ride' || (s.phase === 'off' && s.since.at_alight === undefined)
    const isElsewhere = s.lost?.reason === 'passed' || (isBefore && fix !== null && hasSignal(s) && haversineMetres(fix, getLeg(s).to) > set.LEFT_EARLY_STOP_M)
    if (!isElsewhere) return getOff(s, say)
    // Tapped by mistake on the alert, the ride goes on once the vehicle does.
    if (isBefore) enter(s, 'ride')
    lose(s, 'early', null)
    return searchJourney(s, Infinity)
  }
  const next = getRideIndex(s)
  // On the last walk, they are still on the ride before it.
  const index = tap !== 'boarded' ? next : s.phase === 'ready' ? findRideHere(s) : next < 0 ? s.legIndex - 1 : next
  if (index < 0) return
  if (tap === 'at_stop') {
    const isGone = isRideUnknown(s)
    arriveAtStop(s, index, getFix(s) ?? s.itinerary.legs[index].from, say)
    return isGone ? replaceRide(s, index, 'gone', say) : undefined
  }
  if (index !== s.legIndex) enter(s, 'board', index)
  s.alongM = null
  getOnBoard(s, say)
}

// Finding the traveller from nothing: only the journey, one position and the time.

function comeBack(s: GuidanceState) {
  const hiddenMs = s.nowMs - (s.hiddenMs ?? s.nowMs)
  const isLong = hiddenMs >= set.HIDDEN_S * 1000
  // Nobody asked in the meantime: only time with answers makes a prediction old.
  const pauseMs = Math.min(hiddenMs, set.KEEP_HIDDEN_S * 1000)
  s.tracks = s.tracks.map((track) => ({ ...track, predictedMs: track.predictedMs && track.predictedMs + pauseMs }))
  s.hiddenMs = null
  if (isLong && s.phase !== 'done') Object.assign(s, { placingMs: s.nowMs, trail: [], doubtful: [] })
}

function place(s: GuidanceState, sinceMs: number) {
  if (!hasSignal(s) && s.nowMs - sinceMs < set.PLACE_WITHOUT_POSITION_S * 1000) return
  const placements = listPlacements(s)
  const bestScore = Math.min(...placements.map(({ score }) => score))
  const likely = placements.filter(({ score }) => score - bestScore < set.PLACE_CLEAR)
  // The earlier one leads to the later by itself. Only that they got off shows late: a ride must be about as likely as what follows it.
  const chosen = likely.find(({ phase, score }) => phase !== 'ride' || score - bestScore < set.PLACE_SAME)
  // Phases that follow each other sort themselves out. Whether they got off a ride only the traveller knows.
  const isClear = chosen === likely[0] && likely.every(({ order }, at) => order === likely[0].order + at)
  if (!chosen) return
  const { phase, legIndex, alongM, alongMs, furthestM, lagMs } = s
  settle(s, chosen, null)
  if (!hasSignal(s)) s.guessedFrom ??= { phase, legIndex, alongM, alongMs, furthestM, lagMs }
  // Still where the journey starts: there is nothing to ask.
  if (chosen.phase === 'ready' && isClear) return
  s.question = { atMs: s.nowMs, options: likely.map(({ phase, legIndex }) => ({ phase, legIndex })), isClear }
}

/** Nobody corrected a likely guess, or the way since then has answered. */
function isAnswered(s: GuidanceState, { isClear, atMs }: NonNullable<GuidanceState['question']>) {
  const wayM = s.alongM !== null && s.entry ? s.alongM - s.entry.alongM : 0
  return wayM >= set.BOARDED_M || (isClear && s.nowMs - atMs > set.QUESTION_S * 1000)
}

function settle(s: GuidanceState, { phase, legIndex }: Placement, waitingAt: LatLon | null) {
  // Still on the same vehicle: how far it was and how late tell two passes on the same road apart.
  const isSameRide = phase === 'ride' && isAboard(s) && legIndex === s.legIndex && s.alongM !== null
  const { alongM, alongMs, furthestM, lagMs, lost, search, proposals } = s
  enter(s, phase, legIndex)
  Object.assign(s, NEW_LEG, { placingMs: null }, isSameRide && { alongM, alongMs, furthestM, lagMs })
  if (phase === 'wait') Object.assign(s, { waitingAt: waitingAt ?? getLeg(s).from, atStopMs: s.nowMs })
  if (phase === 'ride') getOnBoard(s, null)
  else startHere(s)
  if (isSameRide && !lost) Object.assign(s, { search, proposals })
}

/** Every phase of every leg to come, in order. One point for each `PLACE_POINT_M` from its line and `PLACE_POINT_S` from its time. */
function listPlacements(s: GuidanceState) {
  const { legs } = s.itinerary
  const fix = hasSignal(s) ? getFix(s) : null
  const placements: (Placement & { score: number; order: number })[] = []
  const add = (phase: Phase, legIndex: number, distanceM: number, fromMs: number, untilMs: number) => {
    const gapS = Math.max(0, fromMs - s.nowMs, s.nowMs - untilMs) / 1000
    placements.push({ phase, legIndex, order: placements.length, score: distanceM / set.PLACE_POINT_M + gapS / set.PLACE_POINT_S })
  }
  if (s.phase === 'ready' && getRideIndex(s) >= 0) add('ready', 0, fix ? haversineMetres(fix, getLeg(s).from) : 0, -Infinity, getLeaveMs(s))
  for (const [index, leg] of legs.entries()) {
    if (index < s.legIndex) continue
    const track = s.tracks[index]
    const before = legs.findLastIndex((other, at) => at < index && isTransitLeg(other))
    const fromMs = before < 0 ? -Infinity : getAlightMs(s, before)
    if (leg.mode === 'walk') {
      const next = legs.slice(index + 1).find(isTransitLeg)
      add('walk', index, fix ? projectOn({ path: track.path, point: fix }).besideM : 0, fromMs, next ? Date.parse(next.departure) : Infinity)
      continue
    }
    if ((index > s.legIndex || !isAboard(s)) && !goesOn(s, index - 1)) add('wait', index, fix ? haversineMetres(fix, leg.from) : 0, fromMs, Date.parse(leg.departure))
    if (!fix) {
      add('ride', index, 0, Date.parse(leg.departure), getAlightMs(s, index))
      continue
    }
    const { alongM, besideM } = projectOn({ path: track.path, point: fix, fromM: getBoardM(track), toM: getAlightM(track), nearM: getAlongAt(track, s.nowMs) })
    // How late the vehicle under way is was measured before the page went.
    const dueMs = getTimeAt(track, alongM) + (isAboard(s) && index === s.legIndex ? s.lagMs : 0)
    add('ride', index, track.isExact ? besideM : 0, dueMs, dueMs)
  }
  return placements
}

/** «Sono già a bordo»: of the rides, the one that fits best. */
function findRideHere(s: GuidanceState) {
  const rides = listPlacements(s).filter(({ phase }) => phase === 'ride')
  return rides.sort((a, b) => a.score - b.score)[0]?.legIndex ?? -1
}
