import type { Itinerary, LatLon, PlanRequest, RefreshRequest, RideUpdate, TripDetail, VehiclePosition } from '../api/contract.ts'
import { isTransitLeg } from '../lib/legs.ts'
import { formatAtStop } from '../lib/time.ts'
import { step } from './engine.ts'
import { getLength, getPointAt, toPath, type Path } from './path.ts'
import { getNeeds, type GuidanceEvent, type GuidanceState, type Phase } from './state.ts'
import { applyTrip, toTrack } from './track.ts'

/** Travellers for the tests: they make the journey of a real answer of the core, second by second. */

export interface Journey {
  request: PlanRequest
  itinerary: Itinerary
  /** `GetTrip` of its rides and of the departures after them. */
  trips: TripDetail[]
}

/** A way along a line, or a stay where it starts. */
interface Move {
  path: Path
  fromM: number
  toM: number
  startMs: number
  endMs: number
}

const WALK_MPS = 1.3
/** The timetable rounds the short hops of a town to zero minutes or one: no vehicle is faster than this there. */
const DWELL_S = 12
/** Boats stand longer at a pier, and are faster between two. */
const PIER_S = 60
const TOWN_MPS = 9
const TOWN_HOP_M = 1000

export class Traveller {
  private moves: Move[] = []
  private journey: Journey
  atMs: number

  constructor({ journey, startMs }: { journey: Journey; startMs: number }) {
    this.journey = journey
    this.atMs = startMs
  }

  /** On foot along the line of a ride, from its stop. */
  walkAlong(legIndex: number, metres: number, mps = WALK_MPS) {
    const { path, stops, board } = this.getRide(legIndex).track
    return this.move({ path, fromM: stops[board].alongM, toM: stops[board].alongM + metres, seconds: metres / mps })
  }

  /** On foot along the walk of a leg, or a part of it. */
  walk(legIndex: number, { mps = WALK_MPS, untilM = Infinity }: { mps?: number; untilM?: number } = {}) {
    const path = toPath(this.journey.itinerary.legs[legIndex].geometry.coordinates)
    const toM = Math.min(untilM, getLength(path))
    return this.move({ path, fromM: 0, toM, seconds: toM / mps })
  }

  walkTo(point: LatLon, mps = WALK_MPS) {
    const from = this.getPosition(this.atMs)
    const path = toPath([[from.lon, from.lat], [point.lon, point.lat]])
    return this.move({ path, fromM: 0, toM: getLength(path), seconds: getLength(path) / mps })
  }

  stay(seconds: number) {
    const { lon, lat } = this.getPosition(this.atMs)
    return this.move({ path: toPath([[lon, lat], [lon, lat]]), fromM: 0, toM: 0, seconds })
  }

  /** Waits for the vehicle of a leg and rides it, to the stop of the plan or to others after it. In a jam it moves at 1 m/s for the last metres before a stop. */
  ride(legIndex: number, { lateS = 0, stopsMore = 0, jam }: { lateS?: number; stopsMore?: number; jam?: { hop: number; metres: number } } = {}) {
    const ride = this.getRide(legIndex)
    const { stops, path, board, alight } = ride.track
    const dwellS = this.journey.itinerary.legs[legIndex].mode === 'ferry' ? PIER_S : DWELL_S
    const departureMs = stops[board].departureMs + lateS * 1000
    if (departureMs > this.atMs) this.stay((departureMs - this.atMs) / 1000)
    for (let index = board; index < alight + stopsMore; index++) {
      const [from, to] = [stops[index], stops[index + 1]]
      const hopM = to.alongM - from.alongM
      const seconds = Math.max((to.arrivalMs - from.departureMs) / 1000, hopM < TOWN_HOP_M ? hopM / TOWN_MPS + dwellS : 0)
      const slowM = index === board + (jam?.hop ?? -1) ? (jam?.metres ?? 0) : 0
      this.move({ path, fromM: from.alongM, toM: to.alongM - slowM, seconds: ((seconds - dwellS) * (hopM - slowM)) / hopM })
      this.move({ path, fromM: to.alongM - slowM, toM: to.alongM, seconds: slowM })
      this.stay(dwellS)
    }
    return this
  }

  /** Drops what was to come after a time: off the vehicle before the right stop. */
  leaveAt(atMs: number) {
    this.moves = this.moves.filter(({ startMs }) => startMs < atMs)
    this.atMs = atMs
    return this
  }

  getPosition(atMs: number): LatLon {
    const move = this.moves.findLast(({ startMs }) => startMs <= atMs) ?? this.moves[0]
    if (!move) return this.journey.itinerary.legs[0].from
    const share = move.endMs === move.startMs ? 1 : Math.min(1, Math.max(0, (atMs - move.startMs) / (move.endMs - move.startMs)))
    const [lon, lat] = getPointAt({ path: move.path, alongM: move.fromM + (move.toM - move.fromM) * share })
    return { lat, lon }
  }

  private getRide(legIndex: number) {
    const leg = this.journey.itinerary.legs[legIndex]
    const trip = this.journey.trips.find((candidate) => candidate.trip_id === leg.trip_id)
    const ride = trip && applyTrip({ leg, track: toTrack(leg), trip, nowMs: 0 })
    if (!ride) throw new Error(`no trip for leg ${legIndex}`)
    return ride
  }

  private move({ seconds, ...way }: Omit<Move, 'startMs' | 'endMs'> & { seconds: number }) {
    const endMs = this.atMs + seconds * 1000
    this.moves.push({ ...way, startMs: this.atMs, endMs })
    this.atMs = endMs
    return this
  }
}

export interface PlayOptions {
  journey: Journey
  traveller: Traveller
  startMs: number
  untilMs: number
  /** Typical error of a position, that lasts some seconds as in a town. The phone says one to two times as much. */
  noiseM?: number
  /** Seconds from a position to the next. */
  everyS?: number
  /** `null`: no signal at that second. */
  distort?: (position: LatLon & { accuracyM: number }, atMs: number) => (LatLon & { accuracyM: number }) | null
  /** What the core knows of the trips then; `null` when it does not answer. */
  answer?: (atMs: number) => { trips: TripDetail[]; vehicles?: VehiclePosition[] } | null
  /** `false`: an older core, without `RefreshItinerary`. */
  hasRefresh?: boolean
  /** The answer to a new search. */
  plan?: (request: PlanRequest) => Itinerary[]
  /** Taps, a page that is hidden or loaded again. */
  events?: GuidanceEvent[]
}

export interface Played {
  /** `17:04:10 on board`-like lines are easier to compare than states: the phase and the message ids, in order. */
  phases: { atMs: number; phase: Phase; legIndex: number }[]
  messages: { atMs: number; id: string; text: string }[]
  events: GuidanceEvent[]
  state: GuidanceState
}

/** Runs the engine as the page does: positions, a tick every second, and the answers it asks for. */
export function play({ journey, traveller, startMs, untilMs, noiseM = 5, everyS = 1, distort = (position) => position, answer = () => ({ trips: journey.trips }), hasRefresh = true, plan = () => [], events = [] }: PlayOptions): Played {
  const phases: Played['phases'] = []
  const messages: Played['messages'] = []
  const all: GuidanceEvent[] = []
  let state: GuidanceState | null = null
  const run = (event: GuidanceEvent) => {
    const next = step(state, event)
    if (event.type !== 'tick') all.push(event)
    if (next.state.phase !== state?.phase || next.state.legIndex !== state.legIndex) phases.push({ atMs: event.atMs, phase: next.state.phase, legIndex: next.state.legIndex })
    messages.push(...next.messages.map((message) => ({ atMs: event.atMs, ...message })))
    state = next.state
    return next.state
  }
  const random = createRandom()
  let error = [0, 0]
  let refreshMs = startMs
  let isHidden = false
  const waiting = [...events]
  let current = run({ type: 'start', atMs: startMs, itinerary: journey.itinerary, request: journey.request, timeZone: 'Europe/Rome', isResumed: false })
  for (let atMs = startMs + 1000; atMs <= untilMs; atMs += 1000) {
    while (waiting[0] && waiting[0].atMs <= atMs) {
      const event = waiting.shift()!
      if (event.type === 'hidden') isHidden = true
      if (event.type === 'visible' || event.type === 'start') isHidden = false
      current = run({ ...event, atMs })
    }
    error = error.map((value) => value * 0.9 + (random() + random() - 1) * noiseM)
    if (isHidden) continue
    const { lat, lon } = traveller.getPosition(atMs)
    const position = distort({ lat: lat + error[0] / 111_195, lon: lon + error[1] / 78_000, accuracyM: noiseM * (1 + random()) }, atMs)
    if (position && (atMs - startMs) % (everyS * 1000) === 0) current = run({ type: 'position', atMs, measuredMs: atMs - 200, ...position })
    current = run({ type: 'tick', atMs })
    const needs = getNeeds(current)
    if (needs.search) current = run({ type: 'plan', atMs, itineraries: plan(needs.search) })
    if (atMs < refreshMs || needs.rides.length === 0) continue
    const found = answer(atMs)
    const { trips = [], vehicles = [] } = found ?? {}
    const pick = (legs: { trip_id: string | null }[]) => trips.filter((trip) => legs.some((leg) => leg.trip_id === trip.trip_id))
    if (hasRefresh && needs.refresh && found) current = run({ type: 'refresh', atMs, trips: pick(needs.lines), vehicles: [], updates: refresh({ request: needs.refresh, trips, vehicles, journey }), isFailed: false })
    else current = run({ type: 'refresh', atMs, trips: pick(needs.rides), vehicles, isFailed: found === null })
    refreshMs = atMs + needs.refreshS * 1000
  }
  return { phases, messages, events: all, state: current }
}

/** `RefreshItinerary` of a core that knows these trips, with the verdicts of its contract but for the rule of rare departures. */
function refresh({ request: { rides, ready_at, alternatives: hasOthers }, trips, vehicles, journey }: { request: RefreshRequest; trips: TripDetail[]; vehicles: VehiclePosition[]; journey: Journey }): RideUpdate[] {
  const others = journey.itinerary.legs.flatMap(({ alternatives }) => alternatives).filter((other) => trips.find((trip) => trip.trip_id === other.trip_id)?.realtime_state !== 'canceled')
  let readyMs = ready_at === null ? null : Date.parse(ready_at)
  return rides.map(({ feed_id, trip_id, service_date, from_index, to_index, from_stop_id: fromId, walk_after_s: walkS }) => {
    const scheduled = journey.trips.find((other) => other.trip_id === trip_id)?.stops
    const trip = trips.find((other) => other.trip_id === trip_id)
    const stops = trip?.stops.slice(from_index, to_index + 1) ?? []
    const canBeTaken = trip && trip.realtime_state !== 'canceled' && !stops[0].is_skipped && !stops[stops.length - 1].is_skipped
    const spareS = canBeTaken && readyMs !== null ? (Date.parse(stops[0].departure) - readyMs) / 1000 : null
    readyMs = canBeTaken ? Date.parse(stops[stops.length - 1].arrival) + walkS * 1000 : null
    return {
      feed_id,
      trip_id,
      service_date,
      alternatives: hasOthers ? others.filter((other) => other.from.stop_id === fromId && other.trip_id !== trip_id) : null,
      scheduled_departure: scheduled?.[from_index].departure ?? null,
      scheduled_arrival: scheduled?.[to_index].arrival ?? null,
      state: !trip ? 'unavailable' : trip.realtime_state === null ? 'scheduled' : trip.realtime_state === 'canceled' ? 'canceled' : 'live',
      stops,
      vehicle: vehicles.find((vehicle) => vehicle.trip_id === trip_id) ?? null,
      change: spareS === null ? null : { spare_s: spareS, verdict: spareS < 0 ? 'lost' : spareS < 60 ? 'tight' : 'safe' },
    }
  })
}

/** A trip with predictions, as many seconds late (negative: early). */
export function predict(trip: TripDetail, lateS: number): TripDetail {
  const shift = (stopTime: string) => formatAtStop({ epochMs: Date.parse(stopTime) + lateS * 1000, stopTime })
  return {
    ...trip,
    realtime_state: 'updated',
    stops: trip.stops.map((stop) => ({ ...stop, arrival: shift(stop.arrival), departure: shift(stop.departure), realtime_state: 'updated' })),
  }
}

/** The same walk of a plan with only its walk: what the core answers when all vehicles are avoided. */
export function toWalk({ from, to }: PlanRequest, like: Itinerary): Itinerary {
  const walk = like.legs.find((leg) => !isTransitLeg(leg))!
  const coordinates: [number, number][] = [[from.lon, from.lat], [to.lon, to.lat]]
  const distance = Math.round(getLength(toPath(coordinates)))
  const leg = { ...walk, distance_m: distance, duration_s: Math.round(distance / WALK_MPS), geometry: { type: 'LineString' as const, coordinates } }
  return { ...like, legs: [leg] }
}

/** The same numbers at every run. */
function createRandom() {
  let seed = 7
  return () => {
    seed = (seed * 48_271) % 2_147_483_647
    return seed / 2_147_483_647
  }
}
