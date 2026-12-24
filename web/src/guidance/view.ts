import type { Direction, LatLon } from '../api/contract.ts'
import { formatAge, formatClock, formatDistance, formatDuration, formatStopCount } from '../lib/format.ts'
import { getBearing, haversineMetres } from '../lib/geo.ts'
import { isTransitLeg } from '../lib/legs.ts'
import { nameStop } from './messages.ts'
import * as set from './settings.ts'
import {
  countStopsLeft,
  getAlightMs,
  getArrivalMs,
  getChangeTime,
  getDepartureClock,
  getDepartureMs,
  getExit,
  getFix,
  getLeaveMs,
  getLeg,
  getMarginS,
  getRideAlong,
  getRideIndex,
  getWalkLeft,
  hasSignal,
  isAboard,
  isForgotten,
  isOnLine,
  isQuiet,
  isRideUnknown,
  isTurningBack,
  nameVehicle,
  toClock,
  type GuidanceState,
  type Placement,
  type Tap,
} from './state.ts'
import { getBoardM, getTrackPoint } from './track.ts'
import { describeArrival, describeFirstTurns, describeJoined, describeTurn, getNextTurns, getWayName } from './turns.ts'

/** What stands on the screen: one instruction, and what helps to follow it. */
export interface View {
  /** Small, above the instruction. */
  context: string | null
  /** The one thing to do now. */
  title: string
  /** The number or the name that counts, larger than the rest. */
  figure: string | null
  details: string[]
  /** Where the next corner turns to. */
  arrow: Direction | null
  /** The ride whose line and headsign are shown as they are written on the vehicle. */
  rideIndex: number | null
  /** The traveller has to act now. */
  isAlert: boolean
  taps: { tap: Tap; label: string }[]
}

type Parts = Partial<View> & Pick<View, 'title'>

export function describe(s: GuidanceState): View {
  return { context: null, figure: null, details: [], arrow: null, rideIndex: null, isAlert: false, taps: [], ...describeParts(s) }
}

function describeParts(s: GuidanceState): Parts {
  if (s.placingMs !== null) return { title: 'Cerco dove sei…' }
  if (s.lost) return describeLost(s)
  if (s.phase === 'done') return { title: 'Sei arrivato' }
  if (s.phase === 'board' && s.since.told !== undefined) return { ...describeOff(s), taps: [ABOARD, STILL_AT_STOP] }
  if (isRideUnknown(s) || (s.phase === 'board' && isOnLine(s) && (s.alongM ?? 0) - getBoardM(s.tracks[s.legIndex]) >= set.BOARDED_M)) return describeUnknown(s)
  if (s.phase === 'ready' && getRideIndex(s) >= 0) return describeReady(s)
  if (s.phase === 'wait' || s.phase === 'board') return describeWait(s)
  if (s.phase === 'ride') return describeRide(s)
  if (s.phase === 'off') return describeOff(s)
  return describeWalk(s)
}

const ALREADY_ABOARD = { tap: 'boarded', label: 'Sono già a bordo' } as const
const ABOARD = { tap: 'boarded', label: 'Sono a bordo' } as const
const AT_STOP = { tap: 'at_stop', label: 'Sono alla fermata' } as const
const STILL_AT_STOP = { tap: 'at_stop', label: 'Sono ancora alla fermata' } as const
const GOT_OFF = { tap: 'got_off', label: 'Sono sceso' } as const
const SEARCH = { tap: 'search', label: 'Cerca da qui' } as const

/** Past the stop but not on the move yet, or long after the departure without a position: only the traveller knows. */
function describeUnknown(s: GuidanceState): Parts {
  const index = getRideIndex(s)
  return {
    title: `Sei a bordo del ${nameVehicle(s, index)}?`,
    details: [`Doveva passare alle ${getDepartureClock(s, index)}.`],
    taps: [ABOARD, { ...AT_STOP, label: 'Aspetto il prossimo' }],
  }
}

function describeReady(s: GuidanceState): Parts {
  const index = getRideIndex(s)
  const leftS = Math.max(0, (getLeaveMs(s) - s.nowMs) / 1000)
  const walkS = s.itinerary.legs.slice(0, index).reduce((sum, leg) => sum + leg.duration_s, 0)
  const spareS = (getDepartureMs(s, index) - s.nowMs) / 1000 - walkS
  const walk = walkS > 0 ? `, la fermata è a ${formatDuration(walkS)} a piedi` : ''
  const [turn] = getNextTurns(s)
  return {
    context: `Arrivo alle ${toClock(getArrivalMs(s), s.itinerary.arrival)}`,
    title: leftS > 0 ? 'Parti tra' : 'Parti ora',
    figure: leftS > 0 ? formatDuration(leftS) : null,
    details: [`Il ${nameVehicle(s, index)} passa alle ${getDepartureClock(s, index)}${walk}.`, ...(spareS < set.LATE_RISK_S ? ['Arrivi giusto in tempo.'] : []), ...(leftS === 0 && turn && turn.step.maneuver !== 'arrive' ? [`${describeTurn(s, turn)}.`] : [])],
    taps: [ALREADY_ABOARD, AT_STOP],
  }
}

function describeWalk(s: GuidanceState): Parts {
  const index = getRideIndex(s)
  const leg = getLeg(s)
  const distance = formatDistance(Math.round(getWalkLeft(s) / 10) * 10)
  if (index < 0) {
    const taps = s.legIndex > 0 ? [{ ...ABOARD, label: 'Sono ancora a bordo' }] : []
    return { ...describeWay(s, { goal: 'Vai a destinazione', place: 'Destinazione', distance, context: null, details: [`Arrivo alle ${toClock(getArrivalMs(s), s.itinerary.arrival)}`] }), taps }
  }
  const ride = s.itinerary.legs[index]
  const departureMs = getDepartureMs(s, index)
  if (leg.mode !== 'walk') {
    const backMs = departureMs - set.BUS_MARGIN_S * 1000
    return { title: backMs > s.nowMs ? `Torna entro le ${toClock(backMs, ride.departure)}` : 'Torna alla fermata', figure: distance, details: [`${ride.from.name} · il ${nameVehicle(s, index)} passa alle ${getDepartureClock(s, index)}`], taps: [AT_STOP, ABOARD] }
  }
  const marginS = s.shownMarginS ?? getMarginS(s)
  const spare = marginS >= set.LATE_RISK_S ? `arrivi con ${formatDuration(marginS)} di anticipo` : marginS >= 0 ? 'arrivi giusto in tempo' : 'rischi di perderlo'
  const isChange = s.itinerary.legs.slice(0, s.legIndex).some(isTransitLeg)
  return {
    ...describeWay(s, {
      goal: `Vai alla ${nameStop(ride.from.name)}`,
      place: capitalize(nameStop(ride.from.name)),
      distance,
      context: isChange ? `Cambio: hai ${formatDuration((departureMs - s.nowMs) / 1000)}` : null,
      details: [`${capitalize(nameVehicle(s, index))} tra ${formatDuration((departureMs - s.nowMs) / 1000)}, ${spare}`, ...describeBoards(s, index)],
    }),
    taps: [AT_STOP, ABOARD],
  }
}

/** The next corner, and below it where the walk goes. On the last stretch, off the path and without the steps only that. */
function describeWay(s: GuidanceState, { goal, place, distance, context, details }: { goal: string; place: string; distance: string; context: string | null; details: string[] }): Parts {
  const turns = isOnLine(s) ? getNextTurns(s) : []
  const [turn] = turns
  const quiet = isQuiet(s) ? ['Ti seguo in silenzio.'] : []
  if (isTurningBack(s)) return { context: context ?? 'A piedi', title: 'Torna indietro', details: [`${place} a ${distance}`, ...details, ...quiet] }
  if (!turn || turn.step.maneuver === 'arrive') {
    return { context: context ?? 'A piedi', title: goal, figure: distance, details: [...(turn ? describeArrival(s, turn.step) : []), ...details, ...quiet] }
  }
  const leftM = turn.alongM - (s.alongM ?? 0)
  const joined = describeJoined(turns)
  return {
    context: context ?? getWayName(s) ?? 'A piedi',
    title: describeTurn(s, turn, turn.alongM),
    figure: leftM < set.TURN_NOW_M ? 'ora' : `tra ${formatDistance(Math.round(leftM / 10) * 10)}`,
    details: [...(joined ? [capitalize(joined)] : []), `${place} a ${distance}`, ...details, ...quiet],
    arrow: turn.step.direction,
  }
}

function describeWait(s: GuidanceState): Parts {
  const { legIndex: index } = s
  const leg = getLeg(s)
  const departureMs = getDepartureMs(s, index)
  const waitS = (departureMs - s.nowMs) / 1000
  const others = leg.alternatives.filter((other) => Date.parse(other.departure) > departureMs).slice(0, 3)
  const before = countStopsToVehicle(s)
  return {
    context: capitalize(nameStop(leg.from.name)),
    title: 'Aspetta',
    figure: waitS >= 45 ? `tra ${formatDuration(waitS)}` : 'in arrivo',
    details: [
      `Passa alle ${getDepartureClock(s, index)}`,
      ...(s.vehicle && before !== null ? [`È ${before === 0 ? "all'ultima fermata prima di questa" : `a ${formatStopCount(before)} da qui`} · posizione di ${formatAge({ dateTime: new Date(s.vehicle.measuredMs).toISOString(), nowMs: s.nowMs })}`] : []),
      ...describeBoards(s, index),
      ...(others.length > 0 ? [`Dopo: ${others.map((other) => `${formatClock(other.departure)}${other.route.short_name === leg.route?.short_name ? '' : ` (${other.route.short_name})`}`).join(', ')}`] : []),
    ],
    rideIndex: index,
    taps: s.phase === 'board' ? [ABOARD, STILL_AT_STOP] : [ABOARD],
  }
}

/** Stops between the vehicle and the traveller's; `null` once it is there, or unknown. */
function countStopsToVehicle(s: GuidanceState) {
  const { vehicle } = s
  const { stops, board } = s.tracks[s.legIndex]
  if (!vehicle || vehicle.alongM >= stops[board].alongM - set.PASSED_STOP_M) return null
  return stops.slice(0, board).filter((stop) => stop.alongM > vehicle.alongM + set.PASSED_STOP_M).length
}

/** No feed says where a train stops. An underground has no number, and no boards. */
function describeBoards(s: GuidanceState, index: number) {
  return s.itinerary.legs[index].mode === 'rail' && s.tracks[index].number !== null ? ['Il binario è sui tabelloni.'] : []
}

function describeRide(s: GuidanceState): Parts {
  const { index, name, stopsLeft } = getExit(s)
  return {
    context: `A bordo del ${nameVehicle(s, s.legIndex)}`,
    title: `Scendi a ${name}`,
    figure: `tra ${formatStopCount(stopsLeft)}`,
    details: [`Arrivo alla fermata alle ${toClock(getAlightMs(s, index), s.itinerary.legs[index].arrival)}`, ...describeChange(s)],
    taps: [GOT_OFF, ...(isChangeLost(s) && s.proposals?.length === 0 ? [SEARCH] : [])],
  }
}

function describeOff(s: GuidanceState): Parts {
  const stopsLeft = countStopsLeft(s)
  const fix = getFix(s)
  const isReached = s.since.at_alight !== undefined
  const isHere = isReached && fix !== null && haversineMetres(fix, getLeg(s).to) <= set.HERE_MAX_M
  if (isReached && !isHere) {
    // The signal comes back after the stop, or nobody got off: on the move, the engine knows.
    return { context: `A bordo del ${nameVehicle(s, s.legIndex)}`, title: 'Hai passato la tua fermata?', figure: getLeg(s).to.name, details: ['Se sei ancora a bordo, scendi alla prossima.'], isAlert: true, taps: [GOT_OFF] }
  }
  const isSure = isHere || isOnLine(s)
  const next = stopsLeft > 1 ? `tra ${stopsLeft} fermate` : 'alla prossima'
  return {
    context: `A bordo del ${nameVehicle(s, s.legIndex)}`,
    title: isHere ? 'Scendi qui' : isSure ? `Scendi ${next}` : `La tua fermata dovrebbe essere ${stopsLeft > 1 ? next : 'la prossima'}`,
    figure: getLeg(s).to.name,
    details: [...(isSure ? [] : ['Controlla il nome della fermata.']), ...(isChangeLost(s) ? [] : describeAfter(s)), ...describeChange(s)],
    isAlert: true,
    taps: [GOT_OFF],
  }
}

function isChangeLost(s: GuidanceState) {
  return s.change !== null && s.change.kind !== 'tight' && s.change.seen >= set.AGREEING_REFRESHES
}

/** What is wrong with the next change. When its ride is lost, what to do instead. */
function describeChange(s: GuidanceState): string[] {
  if (!s.change || s.change.seen < set.AGREEING_REFRESHES) return []
  const { index, kind } = s.change
  if (kind === 'tight') {
    const { time, walk } = getChangeTime(s, index)
    return [`Al cambio hai ${time}${walk ? `, ${walk} di cammino` : ''}.`]
  }
  const ride = `${nameVehicle(s, index)} delle ${getDepartureClock(s, index)}`
  return [kind === 'canceled' ? `Il ${ride} è soppresso.` : `Perdi il ${ride}.`, ...describeSearch(s)]
}

/** How the search of another way stands. */
function describeSearch(s: GuidanceState): string[] {
  if (s.search) return ['Cerco un percorso…']
  if (!s.proposals) return []
  return [s.proposals.length === 0 ? 'Nessun percorso trovato da qui.' : 'Scegli come proseguire:']
}

/** What follows the ride. */
function describeAfter(s: GuidanceState) {
  const next = s.itinerary.legs[s.legIndex + 1]
  const index = s.itinerary.legs.findIndex((leg, at) => at > s.legIndex && isTransitLeg(leg))
  const walk = next?.mode === 'walk' && next.distance_m > set.SAME_STOP_M ? `cammina ${formatDistance(next.distance_m)}` : null
  const ride = index > 0 ? `prendi il ${nameVehicle(s, index)} delle ${getDepartureClock(s, index)}` : null
  const after = [walk, ride].filter(Boolean).join(' e ')
  const turns = describeFirstTurns(s)
  return [after ? `Poi ${after}.` : 'Poi sei arrivato.', ...(turns ? [`Dalla fermata ${turns}.`] : [])]
}

function describeLost(s: GuidanceState): Parts {
  const reason = s.lost?.reason
  const found = describeSearch(s)
  if (reason === 'passed') return { context: 'Hai passato la tua fermata', title: s.lost?.nextStop ? 'Scendi a' : 'Scendi alla prossima', figure: s.lost?.nextStop ?? null, details: found, isAlert: true, taps: [GOT_OFF] }
  if (reason === 'early') return { title: 'Sei sceso prima della tua fermata?', details: found, taps: [SEARCH, { ...ABOARD, label: 'Sono ancora a bordo' }] }
  if (reason === 'off_route') return { title: 'Non sei più sul percorso previsto', details: found.length > 0 ? found : ['Se il mezzo torna sul percorso, continuo da lì.'], taps: [SEARCH, GOT_OFF, ABOARD] }
  return { title: 'Serve un altro percorso', details: found, taps: [SEARCH, ABOARD] }
}

/** The question after a time without the page. */
export function describePlacement(s: GuidanceState, { phase, legIndex }: Placement): { question: string; answer: string } {
  if (phase === 'ride' || phase === 'off') return { question: `Sei a bordo del ${nameVehicle(s, legIndex)}?`, answer: `Sono a bordo del ${nameVehicle(s, legIndex)}` }
  const { from, to } = s.itinerary.legs[legIndex]
  if (phase === 'wait' || phase === 'board') return { question: `Sei alla ${nameStop(from.name)}?`, answer: `Sono alla ${nameStop(from.name)}` }
  if (phase === 'ready') return { question: 'Devi ancora partire?', answer: 'Devo ancora partire' }
  const goal = to.stop_id === null ? 'verso la destinazione' : `verso la ${nameStop(to.name)}`
  return { question: `Stai andando a piedi ${goal}?`, answer: `Vado a piedi ${goal}` }
}

/** What the app does not know, or cannot do now. */
export function listNotes(s: GuidanceState, isPositionAllowed: boolean): string[] {
  const fix = getFix(s)
  const staleS = (s.nowMs - s.refreshedMs) / 1000
  const isDataUsed = s.phase !== 'done' && !isForgotten(s) && getRideIndex(s) >= 0
  const isCoarse = s.coarseMs !== null && s.nowMs - s.coarseMs <= set.NO_SIGNAL_S * 1000
  const noSignal = isCoarse
    ? 'Posizione troppo imprecisa per seguirti: attiva la posizione esatta per il browser.'
    : isAboard(s)
      ? "Senza segnale: seguo l'orario."
      : fix
        ? "Senza segnale: la mappa mostra l'ultima posizione."
        : isPositionAllowed
          ? 'Cerco la tua posizione…'
          : 'Consenti la posizione: serve per seguirti e per dirti dove scendere.'
  return [
    ...(hasSignal(s) || s.phase === 'done' || s.placingMs !== null ? [] : [noSignal]),
    ...(hasSignal(s) && fix && fix.accuracyM > set.GOOD_ACCURACY_M ? ['Posizione incerta.'] : []),
    ...(isDataUsed && staleS > set.STALE_DATA_S ? [`Senza connessione: orari di ${formatDuration(staleS)} fa.`] : []),
  ]
}

/** Where the next corner is, for the map. */
export function getTurnPoint(s: GuidanceState): LatLon | null {
  if (getLeg(s).mode !== 'walk' || (s.phase !== 'ready' && s.phase !== 'walk')) return null
  const [turn] = getNextTurns(s)
  return turn && turn.step.maneuver !== 'arrive' ? getTrackPoint(s.tracks[s.legIndex], turn.alongM) : null
}

export interface Mark extends LatLon {
  accuracyM: number
  /** Degrees clockwise from north, from the movement. */
  course: number | null
  /** The last known position, not where the traveller is. */
  isOld: boolean
}

const COURSE_WINDOW_MS = 15_000
const COURSE_MIN_M = 10
/** On foot, of these so many must be along the path, or there must be more of them. */
const COURSE_ALONG_M = 8
const COURSE_SURE_M = 15

/** The traveller on the map; `null` before the first position. On board, a good position sits on the line. */
export function getMark(s: GuidanceState): Mark | null {
  const fix = getFix(s)
  if (!fix) return null
  const isGood = fix.accuracyM <= set.GOOD_ACCURACY_M
  const place = isAboard(s) && isGood && isOnLine(s) && s.tracks[s.legIndex].isExact ? getTrackPoint(s.tracks[s.legIndex], getRideAlong(s)) : fix
  const from = s.trail.find(({ atMs }) => fix.atMs - atMs <= COURSE_WINDOW_MS)
  // The positions of who stands still wander too. Off the path nothing tells them from those of a walker.
  const isOnWay = isAboard(s) || fix.alongM === undefined || fix.alongM - (from?.alongM ?? Infinity) >= COURSE_ALONG_M
  const isMoving = from !== undefined && haversineMetres(from, fix) >= (isOnWay ? Math.max(COURSE_MIN_M, fix.accuracyM / 2) : Math.max(COURSE_SURE_M, 2 * fix.accuracyM))
  return { lat: place.lat, lon: place.lon, accuracyM: fix.accuracyM, course: isMoving ? getBearing(from, fix) : null, isOld: !hasSignal(s) }
}

export interface RideStop {
  name: string
  time: string
  isPassed: boolean
  isSkipped: boolean
}

/** The stop that was left last and those to come, and how far between the first two the vehicle is (0 to 1). */
export function listRideStops(s: GuidanceState): { stops: RideStop[]; share: number } {
  const track = s.tracks[s.legIndex]
  const alongM = Math.max(getRideAlong(s), getBoardM(track))
  const ridden = track.stops.slice(track.board, track.alight + 1)
  const passed = Math.max(0, ridden.findLastIndex((stop) => stop.alongM <= alongM))
  const [last, next] = ridden.slice(passed)
  const shiftMs = getAlightMs(s, s.legIndex) - Date.parse(getLeg(s).arrival)
  // Of a train that goes on as other rides, the stops of those too.
  const onward = s.tracks.slice(s.legIndex + 1, getExit(s).index + 1).flatMap(({ stops, board, alight }) => stops.slice(board + 1, alight + 1))
  return {
    stops: [...ridden.slice(passed), ...onward].map(({ name, arrivalMs, stopTime, isSkipped }, index) => ({ name, time: toClock(arrivalMs + shiftMs, stopTime), isPassed: index === 0, isSkipped })),
    share: next ? Math.min(1, (alongM - last.alongM) / Math.max(1, next.alongM - last.alongM)) : 0,
  }
}

function capitalize(text: string) {
  return text.charAt(0).toUpperCase() + text.slice(1)
}
