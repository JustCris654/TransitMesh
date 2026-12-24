import type { Itinerary, PlanRequest, PlanResponse, VehicleUse } from '../api/contract.ts'
import { formatRfc3339 } from './time.ts'

export type Direction = 'earlier' | 'later'

/** A use of the own vehicle, or `null` without it. */
type ListedUse = VehicleUse | null

/** The answer has a list for each of them, which ends where it is full. The whole way is there once. */
export function getListedUses({ own_vehicle }: PlanRequest): ListedUse[] {
  return [null, ...(own_vehicle?.uses.filter((use) => use !== 'whole_way') ?? [])]
}

/** The search that goes on from one list of the itineraries found so far, on one side of it. */
export function toMoreRequest({ request, itineraries, use, direction, timeZone }: { request: PlanRequest; itineraries: Itinerary[]; use: ListedUse; direction: Direction; timeZone: string }): PlanRequest {
  const isEarlier = direction === 'earlier'
  const boundMs = isEarlier ? getFirstArrival(itineraries, use) - 1000 : getLastDeparture(itineraries, use) + 1000
  const own = use === null ? undefined : request.own_vehicle
  return {
    ...request,
    departure: formatRfc3339({ epochMs: boundMs, timeZone }),
    arrive_by: isEarlier,
    // With the whole way, or the way back on foot to the vehicle would come as another use.
    own_vehicle: own && { ...own, uses: own.uses.filter((asked) => asked === use || asked === 'whole_way') },
  }
}

/**
 * Adds what `more` has of new in the list of `use`: the same trips, or the same way without
 * any, are not listed twice. `isArriveBy` is that of the first search: the list keeps its order.
 */
export function mergeItineraries({ known, more, use, direction, isArriveBy }: { known: PlanResponse; more: PlanResponse; use: ListedUse; direction: Direction; isArriveBy: boolean }): PlanResponse {
  const keys = new Set(known.itineraries.map(getTripsKey))
  const added = more.itineraries.filter((itinerary) => {
    if (itinerary.vehicle_use !== use) return false
    // A core that does not know `arrive_by` answers with journeys that leave after that time.
    if (direction === 'earlier' && Date.parse(itinerary.arrival) >= getFirstArrival(known.itineraries, use)) return false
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

function getFirstArrival(itineraries: Itinerary[], use: ListedUse) {
  return Math.min(...withTrips(itineraries, use).map(({ arrival }) => Date.parse(arrival)))
}

function getLastDeparture(itineraries: Itinerary[], use: ListedUse) {
  return Math.max(...withTrips(itineraries, use).map(({ departure }) => Date.parse(departure)))
}

/**
 * The itineraries of a list. A walk or a vehicle leaves at any time: it says nothing about
 * where the list ends. One that is empty goes on from the usual one.
 */
function withTrips(itineraries: Itinerary[], use: ListedUse) {
  const timed = itineraries.filter(({ legs }) => legs.some((leg) => leg.trip_id !== null))
  const [own, usual] = [use, null].map((listed) => timed.filter(({ vehicle_use }) => vehicle_use === listed))
  return [own, usual, timed, itineraries].find((list) => list.length > 0) ?? []
}

function getTripsKey({ legs, vehicle_use }: Itinerary) {
  // The day tells the runs of one trip apart; a time could have a new prediction.
  return `${vehicle_use}|` + legs.map((leg) => (leg.trip_id === null ? leg.mode : `${leg.feed_id} ${leg.trip_id} ${(leg.scheduled_departure ?? leg.departure).slice(0, 10)}`)).join('|')
}
