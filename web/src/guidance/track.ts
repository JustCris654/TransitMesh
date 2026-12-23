import type { LatLon, Leg, LegAlternative, TripDetail, TripStop } from '../api/contract.ts'
import { toLonLat } from '../lib/geo.ts'
import { formatAtStop } from '../lib/time.ts'
import { getLength, getPointAt, placeStops, toPath, type Path } from './path.ts'
import { KEEP_PREDICTION_S, SKETCH_M } from './settings.ts'

export interface TrackStop extends LatLon {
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
  if (leg.trip_id === null) return { path, isExact: true, stops: [], board: 0, alight: 0, number: null, predictedMs: null }
  const calls = [
    { ...leg.from, arrival: leg.departure, departure: leg.departure, is_skipped: false },
    ...leg.intermediate_stops,
    { ...leg.to, arrival: leg.arrival, departure: leg.arrival, is_skipped: false },
  ]
  return { ...toRide({ path, calls }), board: 0, alight: calls.length - 1, number: null, predictedMs: null }
}

/** A leg and its track with what `GetTrip` says now; `null` when it has nothing better than what is known. */
export function applyTrip({ leg, track, trip, nowMs, isAboard = false }: { leg: Leg; track: Track; trip: TripDetail; nowMs: number; isAboard?: boolean }): { leg: Leg; track: Track } | null {
  // A source can lose a trip for a moment, as ACTV does around the departure: a late bus would be on time again, and so gone.
  // On board, the timetable is never better than the last predictions.
  if (trip.realtime_state === null && track.predictedMs !== null && (isAboard || nowMs - track.predictedMs <= KEEP_PREDICTION_S * 1000)) return null
  const calls = findCalls({ leg, stops: trip.stops })
  // It does not call at both stops.
  if (!calls) return null
  const ride = toRide({ path: toPath(trip.geometry.coordinates), calls: trip.stops })
  const stops = ride.stops.map((stop, index) => keepLastPrediction({ stop, index, trip, track }))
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
    track: { ...ride, stops, board, alight, number: trip.short_name, predictedMs: trip.realtime_state === null ? track.predictedMs : nowMs },
  }
}

/** The ride replaced by another departure, until its own trip is known: the same stops, later. */
export function takeAlternative({ leg, alternative }: { leg: Leg; alternative: LegAlternative }): Leg {
  const { from, to, departure, arrival, route, trip_id, service_date, headsign, mode, feed_id } = alternative
  const laterMs = Date.parse(departure) - Date.parse(leg.departure)
  const shift = (stopTime: string) => formatAtStop({ epochMs: Date.parse(stopTime) + laterMs, stopTime })
  return {
    ...leg,
    ...{ from, to, departure, arrival, route, trip_id, service_date, headsign, mode, feed_id },
    intermediate_stops: leg.intermediate_stops.map((stop) => ({ ...stop, arrival: shift(stop.arrival), departure: shift(stop.departure) })),
    realtime_state: null,
    scheduled_departure: null,
    scheduled_arrival: null,
    alerts: [],
    alternatives: leg.alternatives.filter((other) => Date.parse(other.departure) > Date.parse(departure)),
    tight_change: false,
  }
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

/** The leg names the two stops only by id, and a trip can call at one twice: the times tell the calls apart. */
function findCalls({ leg, stops }: { leg: Leg; stops: TripStop[] }) {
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
function toRide({ path: given, calls }: { path: Path; calls: Omit<TripStop, 'realtime_state' | 'stop_id'>[] }) {
  const isSketch = getLength(given) / given.points.length > SKETCH_M
  const path = isSketch ? toPath(calls.map(toLonLat)) : given
  const alongM = placeStops({ path, stops: calls })
  const stops = calls.map(({ name, lat, lon, arrival, departure, is_skipped }, index): TrackStop => ({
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
function keepLastPrediction({ stop, index, trip, track }: { stop: TrackStop; index: number; trip: TripDetail; track: Track }): TrackStop {
  const known = track.stops.length === trip.stops.length ? track.stops[index] : undefined
  const isLeft = trip.stops[index].realtime_state === null && trip.stops.slice(index + 1).some((later) => later.realtime_state === 'updated')
  if (!known || !isLeft || known.departureMs <= stop.departureMs) return stop
  return { ...stop, arrivalMs: known.arrivalMs, departureMs: known.departureMs }
}
