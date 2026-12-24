import type { Itinerary, PlanRequest, PlanResponse } from '../api/contract.ts'
import { formatRfc3339 } from './time.ts'

export type Direction = 'earlier' | 'later'

/** The search that goes on from the itineraries found so far, on one side of them. */
export function toMoreRequest({ request, itineraries, direction, timeZone }: { request: PlanRequest; itineraries: Itinerary[]; direction: Direction; timeZone: string }): PlanRequest {
  const isEarlier = direction === 'earlier'
  const boundMs = isEarlier ? getFirstArrival(itineraries) - 1000 : getLastDeparture(itineraries) + 1000
  return { ...request, departure: formatRfc3339({ epochMs: boundMs, timeZone }), arrive_by: isEarlier }
}

/**
 * Adds what `more` has of new: the same trips, or the same way without any, are
 * not listed twice. `isArriveBy` is that of the first search: the list keeps its order.
 */
export function mergeItineraries({ known, more, direction, isArriveBy }: { known: PlanResponse; more: PlanResponse; direction: Direction; isArriveBy: boolean }): PlanResponse {
  const keys = new Set(known.itineraries.map(getTripsKey))
  const added = more.itineraries.filter((itinerary) => {
    // A core that does not know `arrive_by` answers with journeys that leave after that time.
    if (direction === 'earlier' && Date.parse(itinerary.arrival) >= getFirstArrival(known.itineraries)) return false
    return !keys.has(getTripsKey(itinerary))
  })
  const warnings = new Map([...known.warnings, ...more.warnings].map((warning) => [`${warning.code} ${warning.graph_id}`, warning]))
  return { itineraries: [...known.itineraries, ...added].sort(isArriveBy ? compareByDeparture : compareByArrival), timing: more.timing, warnings: [...warnings.values()] }
}

/** The order of the core for a search by arrival time: the latest departure, then changes. */
function compareByDeparture(a: Itinerary, b: Itinerary) {
  return Date.parse(b.departure) - Date.parse(a.departure) || a.transfers - b.transfers || Date.parse(a.arrival) - Date.parse(b.arrival)
}

/** The order of the core for a search by departure time: the first arrival, then changes. */
function compareByArrival(a: Itinerary, b: Itinerary) {
  return Date.parse(a.arrival) - Date.parse(b.arrival) || a.transfers - b.transfers || Date.parse(b.departure) - Date.parse(a.departure)
}

function getFirstArrival(itineraries: Itinerary[]) {
  return Math.min(...withTrips(itineraries).map(({ arrival }) => Date.parse(arrival)))
}

function getLastDeparture(itineraries: Itinerary[]) {
  return Math.max(...withTrips(itineraries).map(({ departure }) => Date.parse(departure)))
}

/**
 * A walk or a vehicle leaves at any time: it says nothing about where the list ends.
 * The itineraries with the own vehicle have a list of their own, which can end elsewhere.
 */
function withTrips(itineraries: Itinerary[]) {
  const timed = itineraries.filter(({ legs }) => legs.some((leg) => leg.trip_id !== null))
  const usual = timed.filter(({ vehicle_use }) => vehicle_use === null)
  return [usual, timed, itineraries].find((list) => list.length > 0) ?? []
}

function getTripsKey({ legs, vehicle_use }: Itinerary) {
  // The day tells the runs of one trip apart; a time could have a new prediction.
  return `${vehicle_use}|` + legs.map((leg) => (leg.trip_id === null ? leg.mode : `${leg.feed_id} ${leg.trip_id} ${(leg.scheduled_departure ?? leg.departure).slice(0, 10)}`)).join('|')
}
