import { describe, expect, it } from 'vitest'
import type { Bbox } from '../api/contract.ts'
import { buildMockInfo, buildMockPlan } from '../api/mock/mock-core.ts'
import { describeSampleTrip, getAvailableTrips, LOCAL_SAMPLE_TRIPS, SAMPLE_TRIPS } from './sample-trips.ts'
import { MAX_ACCESS_OPTIONS, SEARCH_WINDOW_OPTIONS } from './search-options.ts'
import { parseLocalDateTime, toDepartureParam } from './time.ts'

/** `GetInfo` bbox of the Italy stack. */
const ITALY_BBOX: Bbox = [6.602696, 35.07638, 19.12499, 47.100045]

describe('SAMPLE_TRIPS', () => {
  const allTrips = [...SAMPLE_TRIPS, ...LOCAL_SAMPLE_TRIPS]

  it('offers at least seven long trips across Italy', () => {
    expect(SAMPLE_TRIPS.length).toBeGreaterThanOrEqual(7)
    expect(new Set(allTrips.map((trip) => trip.id)).size).toBe(allTrips.length)
    expect(SAMPLE_TRIPS.map((trip) => trip.label)).toContain('Trento → Napoli')
  })

  it('sets values the form can show: a departure and options of both selects', () => {
    const windows = SEARCH_WINDOW_OPTIONS.map((option) => option.value)
    const walks = MAX_ACCESS_OPTIONS.map((option) => option.value)
    for (const trip of allTrips) {
      expect(parseLocalDateTime(trip.departure), trip.id).not.toBeNull()
      expect(trip.departure, trip.id).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/)
      expect(windows, trip.id).toContain(trip.searchWindowS)
      expect(walks, trip.id).toContain(trip.maxAccessM)
    }
  })

  it('keeps Trento → Napoli at 07:20 with a 12 hour window, the only setting that finds it', () => {
    expect(SAMPLE_TRIPS.find((trip) => trip.id === 'trento-napoli')).toMatchObject({ departure: '2026-12-09T07:20', searchWindowS: 43200 })
  })
})

describe('getAvailableTrips', () => {
  it('offers every long trip on the Italy stack, and while the area is unknown', () => {
    expect(getAvailableTrips(ITALY_BBOX)).toEqual(SAMPLE_TRIPS)
    expect(getAvailableTrips(null)).toEqual(SAMPLE_TRIPS)
    expect(getAvailableTrips(undefined)).toEqual(SAMPLE_TRIPS)
  })

  it('falls back to the local trip on a Veneto stack, and offers nothing where neither fits', () => {
    expect(getAvailableTrips(buildMockInfo().bbox).map((trip) => trip.id)).toEqual(['mestre-treviso'])
    expect(getAvailableTrips([12.1, 45.4, 12.4, 45.55])).toEqual([])
  })
})

describe('describeSampleTrip', () => {
  it('spells out the places and every setting the chip applies', () => {
    expect(describeSampleTrip(SAMPLE_TRIPS[0])).toBe(
      'Piazza del Duomo, Milano → Centro storico, Brindisi · mer 9 dic, 07:00 · finestra 12 ore · a piedi 500 m',
    )
  })
})

describe('local sample trip on the mock core', () => {
  it('finds itineraries with network changes', () => {
    const [trip] = LOCAL_SAMPLE_TRIPS
    const response = buildMockPlan({
      request: {
        from: trip.origin.point,
        to: trip.destination.point,
        departure: toDepartureParam(trip.departure) ?? undefined,
        max_itineraries: 5,
        search_window_s: trip.searchWindowS,
        max_access_m: trip.maxAccessM,
      },
      nowMs: Date.parse('2026-12-09T06:00:00Z'),
    })
    expect(response.itineraries.length).toBeGreaterThan(0)
    expect(response.itineraries.some((itinerary) => itinerary.transfers >= 2)).toBe(true)
  })
})
