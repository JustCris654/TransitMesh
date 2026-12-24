import { describe, expect, it } from 'vitest'
import { buildMockPlan } from '../api/mock/mock-core.ts'
import type { PlanRequest } from '../api/contract.ts'
import { getListedUses, mergeItineraries, toMoreRequest, type Direction } from './more-itineraries.ts'

const TIME_ZONE = 'Europe/Rome'
/** Mestre station to Piazza Ferretto, close enough to walk. */
const request: PlanRequest = {
  from: { lat: 45.48245, lon: 12.23175 }, to: { lat: 45.49065, lon: 12.24245 }, departure: '2026-11-30T08:02:00+01:00', arrive_by: false, max_itineraries: 5,
}
const plan = (options: PlanRequest) => buildMockPlan({ request: options, nowMs: Date.parse('2026-11-01T07:00:00Z'), latencyMs: 0 })

describe('earlier and later itineraries', () => {
  const known = plan(request)
  const extend = (direction: Direction) => {
    const next = toMoreRequest({ request, itineraries: known.itineraries, use: null, direction, timeZone: TIME_ZONE })
    return { next, merged: mergeItineraries({ known, more: plan(next), use: null, direction, isArriveBy: false }) }
  }
  const isWalk = ({ legs }: { legs: unknown[] }) => legs.length === 1
  const rides = known.itineraries.filter((itinerary) => !isWalk(itinerary))

  it('goes on from the last departure and back from the first arrival, whatever the walk says', () => {
    expect(rides.length).toBeLessThan(known.itineraries.length)
    const lastMs = Math.max(...rides.map(({ departure }) => Date.parse(departure)))
    const firstMs = Math.min(...rides.map(({ arrival }) => Date.parse(arrival)))
    expect(extend('later').next).toMatchObject({ arrive_by: false, max_itineraries: 5 })
    expect(Date.parse(extend('later').next.departure!)).toBe(lastMs + 1000)
    expect(extend('earlier').next).toMatchObject({ arrive_by: true })
    expect(Date.parse(extend('earlier').next.departure!)).toBe(firstMs - 1000)
  })

  it('adds only new ways, in order of arrival', () => {
    for (const direction of ['earlier', 'later'] as const) {
      const { itineraries } = extend(direction).merged
      expect(itineraries.length).toBeGreaterThan(known.itineraries.length)
      expect(itineraries.filter(isWalk)).toHaveLength(1)
      expect(itineraries).toEqual(expect.arrayContaining(known.itineraries))
      const arrivals = itineraries.map(({ arrival }) => Date.parse(arrival))
      expect(arrivals).toEqual([...arrivals].sort((a, b) => a - b))
    }
  })

  it('keeps the latest departure first after a search by arrival time', () => {
    const byArrival = { ...request, arrive_by: true }
    const first = plan(byArrival)
    for (const direction of ['earlier', 'later'] as const) {
      const more = plan(toMoreRequest({ request: byArrival, itineraries: first.itineraries, use: null, direction, timeZone: TIME_ZONE }))
      const { itineraries } = mergeItineraries({ known: first, more, use: null, direction, isArriveBy: true })
      expect(itineraries.length).toBeGreaterThan(first.itineraries.length)
      const departures = itineraries.map(({ departure }) => Date.parse(departure))
      expect(departures).toEqual([...departures].sort((a, b) => b - a))
    }
  })

  it('goes on with the own vehicle from the end of its own list', () => {
    const [first] = rides
    const parked = { ...first, vehicle_use: 'park' as const, departure: '2026-11-30T07:50:00+01:00', arrival: '2026-11-30T08:12:00+01:00' }
    const later = { ...parked, legs: parked.legs.map((leg) => ({ ...leg, trip_id: leg.trip_id && 'later' })), departure: '2026-11-30T07:55:00+01:00' }
    const own: PlanRequest = { ...request, own_vehicle: { mode: 'bicycle', uses: ['whole_way', 'park'] } }
    expect(getListedUses(own)).toEqual([null, 'park'])
    const both = { ...known, itineraries: [...known.itineraries, parked] }
    const next = (use: null | 'park') => toMoreRequest({ request: own, itineraries: both.itineraries, use, direction: 'later', timeZone: TIME_ZONE })
    expect(next('park')).toMatchObject({ departure: '2026-11-30T07:50:01+01:00', own_vehicle: own.own_vehicle })
    expect(next(null)).toEqual({ ...extend('later').next, own_vehicle: undefined })
    // The usual itineraries of that answer come from the other search.
    const more = { ...known, itineraries: [parked, later, { ...later, vehicle_use: null }] }
    const merged = mergeItineraries({ known: both, more, use: 'park', direction: 'later', isArriveBy: false })
    expect(merged.itineraries.filter((itinerary) => !both.itineraries.includes(itinerary))).toEqual([later])
  })

  it('takes nothing from a core that ignores arrive_by', () => {
    const more = plan({ ...extend('earlier').next, arrive_by: false })
    expect(mergeItineraries({ known, more, use: null, direction: 'earlier', isArriveBy: false }).itineraries).toEqual(known.itineraries)
  })
})
