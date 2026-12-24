import { describe, expect, it } from 'vitest'
import { buildMockPlan } from '../api/mock/mock-core.ts'
import type { PlanRequest } from '../api/contract.ts'
import { mergeItineraries, toMoreRequest, type Direction } from './more-itineraries.ts'

const TIME_ZONE = 'Europe/Rome'
/** Mestre station to Piazza Ferretto, close enough to walk. */
const request: PlanRequest = {
  from: { lat: 45.48245, lon: 12.23175 }, to: { lat: 45.49065, lon: 12.24245 }, departure: '2026-11-30T08:02:00+01:00', arrive_by: false, max_itineraries: 5,
}
const plan = (options: PlanRequest) => buildMockPlan({ request: options, nowMs: Date.parse('2026-11-01T07:00:00Z'), latencyMs: 0 })

describe('earlier and later itineraries', () => {
  const known = plan(request)
  const extend = (direction: Direction) => {
    const next = toMoreRequest({ request, itineraries: known.itineraries, direction, timeZone: TIME_ZONE })
    return { next, merged: mergeItineraries({ known, more: plan(next), direction, isArriveBy: false }) }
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
      const more = plan(toMoreRequest({ request: byArrival, itineraries: first.itineraries, direction, timeZone: TIME_ZONE }))
      const { itineraries } = mergeItineraries({ known: first, more, direction, isArriveBy: true })
      expect(itineraries.length).toBeGreaterThan(first.itineraries.length)
      const departures = itineraries.map(({ departure }) => Date.parse(departure))
      expect(departures).toEqual([...departures].sort((a, b) => b - a))
    }
  })

  it('goes on from the end of the usual list, and keeps the same trips with the bicycle on board', () => {
    const last = rides.at(-1)!
    const onBoard = { ...last, vehicle_use: 'on_board' as const, departure: '2026-11-30T10:30:00+01:00' }
    const itineraries = [...known.itineraries, onBoard]
    const { departure } = toMoreRequest({ request, itineraries, direction: 'later', timeZone: TIME_ZONE })
    expect(Date.parse(departure!)).toBeLessThan(Date.parse(onBoard.departure))
    expect(mergeItineraries({ known, more: { ...known, itineraries }, direction: 'later', isArriveBy: false }).itineraries).toContain(onBoard)
  })

  it('takes nothing from a core that ignores arrive_by', () => {
    const more = plan({ ...extend('earlier').next, arrive_by: false })
    expect(mergeItineraries({ known, more, direction: 'earlier', isArriveBy: false }).itineraries).toEqual(known.itineraries)
  })
})
