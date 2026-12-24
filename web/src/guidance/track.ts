import type { LatLon, Leg, LegAlternative, RealtimeState, RideUpdate, StopCall, TripDetail, TripStop } from '../api/contract.ts'
import { toLonLat } from '../lib/geo.ts'
import { formatAtStop } from '../lib/time.ts'
import { getLength, getPointAt, placeStops, toPath, type Path } from './path.ts'
import { KEEP_PREDICTION_S, SKETCH_M, STANDING_M } from './settings.ts'

export interface TrackStop extends LatLon {
  stopId: string | null
  name: string
  arrivalMs: number
  departureMs: number
  /** Its arrival when the core last sent it: with the offset there. */
  stopTime: string
  isSkipped: boolean
  alongM: number
}

/** The line of a leg. That of a ride goes on before and after the traveller's own stops, once its trip is known. */
export interface Track {
  path: Path
  /** `false`: only straight lines between the stops, so nobody can be beside the line. */
  isExact: boolean
  /** `[]` for a walk. */
  stops: TrackStop[]
  /** From the first to the last stop of the trip, not only those of the ride. */
  isWhole: boolean
  /** Where the traveller gets on and off, in `stops`. */
  board: number
  alight: number
  /** Public number of the trip, such as that of a train. */
  number: string | null
  /** When an answer last had predictions. */
  predictedMs: number | null
}

/** The track as far as the plan knows it. */
export function toTrack(leg: Leg): Track {
  const path = toPath(leg.geometry.coordinates)
  if (leg.trip_id === null) return { path, isExact: true, stops: [], isWhole: false, board: 0, alight: 0, number: null, predictedMs: null }
  const calls = [
    { ...leg.from, arrival: leg.departure, departure: leg.departure, is_skipped: false },
    ...leg.intermediate_stops,
    { ...leg.to, arrival: leg.arrival, departure: leg.arrival, is_skipped: false },
  ]
  return { ...toRide({ path, calls }), isWhole: false, board: 0, alight: calls.length - 1, number: leg.trip_short_name ?? null, predictedMs: null }
}

/** A leg and its track with what `GetTrip` says now; `null` when it has nothing better than what is known. */
export function applyTrip({ leg, track, trip, nowMs, isAboard = false }: { leg: Leg; track: Track; trip: TripDetail; nowMs: number; isAboard?: boolean }): { leg: Leg; track: Track } | null {
  if (trip.realtime_state === null && isPredictionKept({ track, nowMs, isAboard })) return null
  const calls = findCalls({ leg, stops: trip.stops })
  // It does not call at both stops.
  if (!calls) return null
  const ride = toRide({ path: toPath(trip.geometry.coordinates), calls: trip.stops })
  const known = track.stops.length === trip.stops.length ? track.stops : []
  const stops = keepLastPredictions({ stops: ride.stops, states: trip.stops.map((stop) => stop.realtime_state), known })
  const { board, alight } = calls
  const last = trip.stops[trip.stops.length - 1]
  return {
    leg: {
      ...leg,
      // A kept prediction is the one that the leg has.
      departure: stops[board] === ride.stops[board] ? trip.stops[board].departure : leg.departure,
      arrival: trip.stops[alight].arrival,
      // Trains have no headsign, and their boards show where they end.
      headsign: leg.headsign ?? trip.headsign ?? last.name,
      realtime_state: trip.realtime_state,
      // Until the first prediction the times of the leg are those of the timetable.
      scheduled_departure: leg.scheduled_departure ?? (leg.realtime_state === null ? leg.departure : null),
      scheduled_arrival: leg.scheduled_arrival ?? (leg.realtime_state === null ? leg.arrival : null),
      intermediate_stops: trip.stops.slice(board + 1, alight),
    },
    track: { ...ride, stops, isWhole: true, board, alight, number: trip.short_name ?? track.number, predictedMs: trip.realtime_state === null ? track.predictedMs : nowMs },
  }
}

/** A leg and its track with the times of a refresh; `null` when it has nothing better than what is known. */
export function applyUpdate({ leg, track, update, nowMs, isAboard }: { leg: Leg; track: Track; update: RideUpdate; nowMs: number; isAboard: boolean }): { leg: Leg; track: Track } | null {
  const { board, alight } = track
  if (update.stops.length !== alight - board + 1) return null
  if (update.state === 'scheduled' && isPredictionKept({ track, nowMs, isAboard })) return null
  const known = track.stops.slice(board, alight + 1)
  const fresh = known.map((stop, index) => {
    const { arrival, departure, is_skipped: isSkipped } = update.stops[index]
    return { ...stop, arrivalMs: Date.parse(arrival), departureMs: Date.parse(departure), stopTime: arrival, isSkipped }
  })
  const ridden = keepLastPredictions({ stops: fresh, states: update.stops.map((stop) => stop.realtime_state), known })
  // Nothing is said of the stops before and after the ride: the vehicle is there as much later as at the ends of it.
  const shift = (stops: TrackStop[], byMs: number) => stops.map((stop) => ({ ...stop, arrivalMs: stop.arrivalMs + byMs, departureMs: stop.departureMs + byMs }))
  const stops = [
    ...shift(track.stops.slice(0, board), ridden[0].departureMs - known[0].departureMs),
    ...ridden,
    ...shift(track.stops.slice(alight + 1), ridden[alight - board].arrivalMs - known[alight - board].arrivalMs),
  ]
  const isLive = update.state === 'live'
  return {
    leg: {
      ...leg,
      departure: ridden[0] === fresh[0] ? update.stops[0].departure : leg.departure,
      arrival: update.stops[alight - board].arrival,
      realtime_state: isLive ? (leg.realtime_state === 'added' ? 'added' : 'updated') : update.state === 'canceled' ? 'canceled' : null,
      scheduled_departure: update.scheduled_departure,
      scheduled_arrival: update.scheduled_arrival,
      intermediate_stops: leg.intermediate_stops.map((stop, index) => ({ ...stop, ...toCall(update.stops[index + 1]) })),
      alternatives: update.alternatives ?? leg.alternatives,
    },
    track: { ...track, stops, predictedMs: isLive ? nowMs : track.predictedMs },
  }
}

function toCall({ arrival, departure, is_skipped }: RideUpdate['stops'][number]) {
  return { arrival, departure, is_skipped }
}

/**
 * A source can lose a trip for a moment, as ACTV does around the departure: a
 * late bus would be on time again, and so gone. On board, the timetable is never
 * better than the last predictions.
 */
function isPredictionKept({ track, nowMs, isAboard }: { track: Track; nowMs: number; isAboard: boolean }) {
  return track.predictedMs !== null && (isAboard || nowMs - track.predictedMs <= KEEP_PREDICTION_S * 1000)
}

/** The ride replaced by another departure, until its own trip is known: the same stops, later. */
export function takeAlternative({ leg, alternative }: { leg: Leg; alternative: LegAlternative }): Leg {
  const { from, to, departure, arrival, route, trip_id, service_date, trip_short_name, from_index, to_index, headsign, mode, feed_id } = alternative
  const laterMs = Date.parse(departure) - Date.parse(leg.departure)
  const shift = (stopTime: string) => formatAtStop({ epochMs: Date.parse(stopTime) + laterMs, stopTime })
  return {
    ...leg,
    ...{ from, to, departure, arrival, route, trip_id, service_date, trip_short_name, from_index, to_index, headsign, mode, feed_id },
    intermediate_stops: leg.intermediate_stops.map((stop) => ({ ...stop, arrival: shift(stop.arrival), departure: shift(stop.departure) })),
    realtime_state: null,
    scheduled_departure: null,
    scheduled_arrival: null,
    alerts: [],
    alternatives: leg.alternatives.filter((other) => Date.parse(other.departure) > Date.parse(departure)),
    tight_change: false,
  }
}

/** The part of a ride up to another stop of its line. */
export function cutRide({ leg, track, alight }: { leg: Leg; track: Track; alight: number }): Leg {
  const stops = track.stops.slice(track.board, alight + 1).map(({ stopId, name, lat, lon, arrivalMs, departureMs, stopTime, isSkipped }) => ({
    ...{ stop_id: stopId ?? '', name, lat, lon, is_skipped: isSkipped },
    ...{ arrival: formatAtStop({ epochMs: arrivalMs, stopTime }), departure: formatAtStop({ epochMs: departureMs, stopTime }) },
  }))
  const { stop_id, name, lat, lon, arrival } = stops[stops.length - 1]
  const to_index = leg.from_index === null ? null : leg.from_index + alight - track.board
  return { ...leg, to: { ...leg.to, stop_id, name, lat, lon }, to_index, arrival, scheduled_arrival: null, intermediate_stops: stops.slice(1, -1) }
}

export function getBoardM({ stops, board }: Track) {
  return stops[board].alongM
}

export function getAlightM({ stops, alight }: Track) {
  return stops[alight].alongM
}

/** When the vehicle is due at a point of its line. */
export function getTimeAt({ stops }: Track, alongM: number) {
  const next = stops.findIndex((stop) => stop.alongM >= alongM)
  if (next === 0) return stops[0].departureMs
  if (next < 0) return stops[stops.length - 1].arrivalMs
  const [from, to] = [stops[next - 1], stops[next]]
  return from.departureMs + ((to.arrivalMs - from.departureMs) * (alongM - from.alongM)) / (to.alongM - from.alongM)
}

/** How late a vehicle is that is at a point of its line. One that stands at a stop as long as planned is not. */
export function getLag(track: Track, alongM: number, atMs: number) {
  const stop = track.stops.find(({ alongM: stopM, arrivalMs, departureMs }) => departureMs > arrivalMs && atMs >= arrivalMs && Math.abs(stopM - alongM) <= STANDING_M)
  return stop ? Math.max(0, atMs - stop.departureMs) : atMs - getTimeAt(track, alongM)
}

/** Where on its line the vehicle is due at a time. */
export function getAlongAt({ stops }: Track, timeMs: number) {
  const next = stops.findIndex((stop) => stop.arrivalMs > timeMs)
  if (next === 0) return stops[0].alongM
  if (next < 0) return stops[stops.length - 1].alongM
  const [from, to] = [stops[next - 1], stops[next]]
  const share = Math.max(0, timeMs - from.departureMs) / Math.max(1, to.arrivalMs - from.departureMs)
  return from.alongM + (to.alongM - from.alongM) * share
}

export function getTrackPoint({ path }: Track, alongM: number): LatLon {
  const [lon, lat] = getPointAt({ path, alongM })
  return { lat, lon }
}

/** A trip can call at a stop twice. An older core names the two stops of the leg only by id, and a new timetable can count them anew: then the times tell the calls apart. */
function findCalls({ leg, stops }: { leg: Leg; stops: TripStop[] }) {
  const { from_index: from, to_index: to } = leg
  if (from != null && to != null && stops[from]?.stop_id === leg.from.stop_id && stops[to]?.stop_id === leg.to.stop_id) return { board: from, alight: to }
  const gapMs = (a: string, b: string) => Math.abs(Date.parse(a) - Date.parse(b))
  let best: { board: number; alight: number; costMs: number } | null = null
  for (const [board, from] of stops.entries()) {
    if (from.stop_id !== leg.from.stop_id) continue
    for (let alight = board + 1; alight < stops.length; alight++) {
      if (stops[alight].stop_id !== leg.to.stop_id) continue
      const costMs = gapMs(from.departure, leg.departure) + gapMs(stops[alight].arrival, leg.arrival)
      if (!best || costMs < best.costMs) best = { board, alight, costMs }
    }
  }
  return best
}

/** Some feeds give a few points for a whole railway, also kilometres away from it: straight from stop to stop is better. */
function toRide({ path: given, calls }: { path: Path; calls: (Omit<StopCall, 'stop_id'> & { stop_id: string | null })[] }) {
  const isSketch = getLength(given) / given.points.length > SKETCH_M
  const path = isSketch ? toPath(calls.map(toLonLat)) : given
  const alongM = placeStops({ path, stops: calls })
  const stops = calls.map(({ stop_id: stopId, name, lat, lon, arrival, departure, is_skipped }, index): TrackStop => ({
    stopId,
    name,
    lat,
    lon,
    arrivalMs: Date.parse(arrival),
    departureMs: Date.parse(departure),
    stopTime: arrival,
    isSkipped: is_skipped,
    alongM: alongM[index],
  }))
  return { path, stops, isExact: !isSketch && path.points.length > calls.length }
}

/** A source drops the prediction of a stop once the vehicle has left it, and the timetable's time comes back. */
function keepLastPredictions({ stops, states, known }: { stops: TrackStop[]; states: (RealtimeState | null)[]; known: TrackStop[] }) {
  const lastPredicted = states.lastIndexOf('updated')
  return stops.map((stop, index) => {
    const isLeft = states[index] === null && index < lastPredicted
    if (!known[index] || !isLeft || known[index].departureMs <= stop.departureMs) return stop
    return { ...stop, arrivalMs: known[index].arrivalMs, departureMs: known[index].departureMs }
  })
}
