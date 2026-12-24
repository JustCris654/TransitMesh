import { describe, expect, it } from 'vitest'
import type { Itinerary, PlanRequest } from '../contract.ts'
import { getRegionBbox } from '../../lib/networks.ts'
import { countNetworkChanges, getItineraryOperators, getNetworkChange } from '../../lib/legs.ts'
import { buildMockInfo, buildMockPlan, buildMockTrip, searchMockStops } from './mock-core.ts'

/** Places on the mock network (`mock-network.ts`). */
const stazione = { point: { lat: 45.48245, lon: 12.23175 } } // Venezia Mestre FS
const centro = { point: { lat: 45.49065, lon: 12.24245 } } // Piazza Ferretto, Mestre
const venezia = { point: { lat: 45.438, lon: 12.3187 } } // Piazzale Roma
const padova = { point: { lat: 45.4177, lon: 11.8806 } } // Padova FS
const treviso = { point: { lat: 45.666, lon: 12.2452 } } // Piazza dei Signori, Treviso
const NOW = Date.parse('2026-11-30T07:02:00Z')
const DEPARTURE = '2026-11-30T08:02:00+01:00'

function plan(request: Partial<PlanRequest> = {}) {
  return buildMockPlan({
    request: { from: stazione.point, to: centro.point, departure: DEPARTURE, max_itineraries: 5, ...request },
    nowMs: NOW,
    latencyMs: 450,
  })
}

/** The `docs/contracts.md` §3.3 rules every itinerary must satisfy. */
function expectContractInvariants(itinerary: Itinerary, requestedMs: number) {
  const { legs } = itinerary
  expect(itinerary.departure).toBe(legs[0].departure)
  expect(itinerary.arrival).toBe(legs[legs.length - 1].arrival)
  expect(itinerary.duration_s).toBe((Date.parse(itinerary.arrival) - Date.parse(itinerary.departure)) / 1000)
  expect(itinerary.transfers).toBe(Math.max(0, legs.filter((leg) => leg.mode !== 'walk').length - 1))
  expect(itinerary.walk_distance_m).toBe(legs.filter((leg) => leg.mode === 'walk').reduce((sum, leg) => sum + leg.distance_m, 0))
  expect(Date.parse(itinerary.departure)).toBeGreaterThanOrEqual(requestedMs)
  expect(legs[0].from).toMatchObject({ name: 'Origin', stop_id: null })
  expect(legs[legs.length - 1].to).toMatchObject({ name: 'Destination', stop_id: null })

  for (const [index, leg] of legs.entries()) {
    expect(leg.departure).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}[+-]\d{2}:\d{2}$/)
    expect(leg.duration_s).toBe((Date.parse(leg.arrival) - Date.parse(leg.departure)) / 1000)
    expect(Number.isInteger(leg.distance_m)).toBe(true)
    expect(leg.geometry.coordinates.length).toBeGreaterThanOrEqual(2)
    if (leg.mode === 'walk') {
      expect(leg).toMatchObject({ feed_id: null, route: null, trip_id: null, headsign: null, intermediate_stops: [] })
    } else {
      expect(leg.route?.route_id).toBeTruthy()
      expect(leg.route?.agency_name).toBeTruthy()
      expect(leg.from.stop_id).toBeTruthy()
      expect(leg.to.stop_id).toBeTruthy()
      // Stops of a transit leg belong to the leg's graph (ids are unique per feed only).
      expect(leg.feed_id).toBeTruthy()
      expect(leg.from.feed_id).toBe(leg.feed_id)
      expect(leg.to.feed_id).toBe(leg.feed_id)
    }
    for (const place of [leg.from, leg.to]) expect(place.feed_id === null).toBe(place.stop_id === null)
    const next = legs[index + 1]
    if (!next) continue
    expect(next.from).toEqual(leg.to)
    expect(Date.parse(next.departure)).toBeGreaterThanOrEqual(Date.parse(leg.arrival))
  }
}

it('says the corners of a walk only when asked', () => {
  const walks = (options: object) => plan(options).itineraries.flatMap(({ legs }) => legs.filter((leg) => leg.mode === 'walk'))
  expect(walks({}).every(({ steps }) => steps.length === 0)).toBe(true)
  for (const { steps, distance_m: distance } of walks({ walk_steps: true })) {
    expect(steps[0].maneuver).toBe('depart')
    expect(steps.at(-1)?.maneuver).toBe('arrive')
    expect(Math.abs(steps.reduce((sum, step) => sum + step.distance_m, 0) - distance)).toBeLessThanOrEqual(2)
  }
})

describe('buildMockTrip', () => {
  it('gives the runs of a plan and of its other departures, at the same times', () => {
    const rides = plan({ leg_alternatives: true }).itineraries.flatMap(({ legs }) => legs.filter((leg) => leg.trip_id !== null))
    expect(rides.length).toBeGreaterThan(0)
    for (const ride of rides.flatMap((leg) => [leg, ...leg.alternatives])) {
      const { stops } = buildMockTrip({ feedId: ride.feed_id ?? '', tripId: ride.trip_id ?? '', date: ride.service_date ?? '', nowMs: NOW })
      expect(stops.find((stop) => stop.stop_id === ride.from.stop_id)?.departure).toBe(ride.departure)
      expect(stops.find((stop) => stop.stop_id === ride.to.stop_id)?.arrival).toBe(ride.arrival)
    }
  })
})

describe('buildMockPlan', () => {
  it('returns 3 to 5 contract-valid itineraries Stazione → Centro, sorted by arrival', () => {
    const { itineraries, timing } = plan()
    expect(itineraries.length).toBeGreaterThanOrEqual(3)
    expect(itineraries.length).toBeLessThanOrEqual(5)
    for (const itinerary of itineraries) expectContractInvariants(itinerary, Date.parse(DEPARTURE))
    const arrivals = itineraries.map((itinerary) => Date.parse(itinerary.arrival))
    expect(arrivals).toEqual([...arrivals].sort((a, b) => a - b))
    expect(timing).toMatchObject({ total_ms: 457, graph_ms: 180, graph_calls: expect.any(Number), rounds: expect.any(Number) })
    expect(timing.graphs.map((graph) => graph.graph_id)).toContain('actv-aut')
    expect(timing.graphs.reduce((sum, graph) => sum + graph.calls, 0)).toBe(timing.graph_calls)
    expect(timing.graph_wall_ms).toBeLessThanOrEqual(timing.graph_ms)
    expect(plan().warnings).toEqual([])
  })

  it('covers walk, bus and tram legs, a change and a walk-only option', () => {
    const { itineraries } = plan()
    const modes = new Set(itineraries.flatMap((itinerary) => itinerary.legs.map((leg) => leg.mode)))
    expect([...modes].sort()).toEqual(['bus', 'tram', 'walk'])
    expect(itineraries.some((itinerary) => itinerary.transfers === 1)).toBe(true)
    expect(itineraries.some((itinerary) => itinerary.legs.length === 1 && itinerary.legs[0].mode === 'walk')).toBe(true)
  })

  it('walks nowhere between the stops of the places that are named', () => {
    const [to, from] = [{ to_place: { feed_id: 'actv-aut', stop_id: '6027' } }, { from_place: { feed_id: 'actv-aut', stop_id: '5001' } }]
    const { itineraries } = plan({ ...to, ...from })
    for (const itinerary of itineraries) expectContractInvariants(itinerary, Date.parse(DEPARTURE))
    const bus = itineraries.find(({ legs }) => legs[1]?.route?.short_name === '2')
    expect(bus).toMatchObject({ walk_distance_m: 0, legs: [{ duration_s: 0 }, { to: { name: 'MESTRE CENTRO B2' } }, { duration_s: 0 }] })
  })

  it('works in reverse and respects max_itineraries', () => {
    const { itineraries } = plan({ from: centro.point, to: stazione.point, max_itineraries: 3 })
    expect(itineraries).toHaveLength(3)
    for (const itinerary of itineraries) expectContractInvariants(itinerary, Date.parse(DEPARTURE))
  })

  it('defaults departure to now and reads offset-less local times', () => {
    const now = plan({ departure: undefined })
    expect(Date.parse(now.itineraries[0].departure)).toBeGreaterThanOrEqual(NOW)
    const local = plan({ departure: '2026-11-30T08:02:00' })
    expect(local.itineraries).toEqual(plan().itineraries)
  })

  it('arrives by the given time, as late as it can', () => {
    const deadline = Date.parse(DEPARTURE)
    const { itineraries } = plan({ arrive_by: true })
    expect(itineraries.length).toBeGreaterThanOrEqual(3)
    for (const itinerary of itineraries) {
      expectContractInvariants(itinerary, deadline - 10800_000)
      expect(Date.parse(itinerary.arrival)).toBeLessThanOrEqual(deadline)
    }
    expect(Math.max(...itineraries.map((itinerary) => Date.parse(itinerary.arrival)))).toBeGreaterThan(deadline - 900_000)
  })

  it('returns an empty list when nothing is reachable', () => {
    const sanMarco = { lat: 45.4341, lon: 12.3388 }
    expect(plan({ from: sanMarco }).itineraries).toEqual([])
  })

  it('reproduces the contract error codes', () => {
    expect(() => plan({ from: { lat: 44.9, lon: 12.6 } })).toThrow(expect.objectContaining({ code: 'outside_coverage' }))
    expect(() => plan({ departure: '2028-01-01T08:00:00' })).toThrow(expect.objectContaining({ code: 'date_out_of_range' }))
    expect(() => plan({ departure: 'soon' })).toThrow(expect.objectContaining({ code: 'invalid_request' }))
    expect(() => plan({ max_itineraries: 9 })).toThrow(expect.objectContaining({ code: 'invalid_request' }))
  })

  it('validates search_window_s and max_access_m against the contract bounds', () => {
    expect(plan({ search_window_s: undefined, max_access_m: undefined }).itineraries.length).toBeGreaterThan(0)
    expect(
      plan({
        search_window_s: null as unknown as number,
        max_access_m: null as unknown as number,
      }).itineraries.length,
    ).toBeGreaterThan(0)
    expect(plan({ search_window_s: 1800, max_access_m: 100 }).itineraries.length).toBeGreaterThan(0)
    expect(plan({ search_window_s: 10800, max_access_m: 1000 }).itineraries.length).toBeGreaterThan(0)
    expect(plan({ search_window_s: 43200, max_access_m: 5000 }).itineraries.length).toBeGreaterThan(0)

    for (const bad of [0, 1799, 43201, 3600.5, Number.NaN]) {
      expect(() => plan({ search_window_s: bad })).toThrow(
        expect.objectContaining({ code: 'invalid_request', message: 'search_window_s must be between 1800 and 43200' }),
      )
    }
    for (const bad of [0, 99, 5001, 1000.5, Number.NaN]) {
      expect(() => plan({ max_access_m: bad })).toThrow(
        expect.objectContaining({ code: 'invalid_request', message: 'max_access_m must be between 100 and 5000' }),
      )
    }
  })
  it('uses only stops within max_access_m of the endpoints', () => {
    const modes = (request: Partial<PlanRequest>) =>
      plan(request).itineraries.map((itinerary) => itinerary.legs.map((leg) => leg.mode).join('>'))
    // The tram stop is 371 m from the origin, the bus stop 81 m.
    expect(modes({})).toContain('walk>tram>walk')
    expect(modes({ max_access_m: 300 })).not.toContain('walk>tram>walk')
    expect(modes({ max_access_m: 300 })).toContain('walk>bus>walk')
    expect(modes({ max_access_m: 100 })).toEqual(['walk'])
  })
})

describe('buildMockPlan, own vehicle', () => {
  const bicycle = { mode: 'bicycle' as const, uses: ['whole_way' as const, 'park' as const, 'on_board' as const] }
  const toTreviso = { from: centro.point, to: treviso.point, departure: '2026-12-01T08:00:00+01:00' }

  it('adds one itinerary for each use and leaves the others alone, also by time of arrival', () => {
    for (const request of [toTreviso, { ...toTreviso, arrive_by: true }]) {
      const usual = plan(request).itineraries
      const { itineraries } = plan({ ...request, own_vehicle: { ...bicycle, include_unknown: true } })
      const uses = itineraries.flatMap(({ vehicle_use }) => vehicle_use ?? [])
      expect(new Set(uses)).toEqual(new Set(['whole_way', 'park', 'on_board']))
      expect(uses.filter((use) => use === 'whole_way')).toHaveLength(1)
      const withoutRules = itineraries.filter(({ vehicle_use }) => vehicle_use === null).map((itinerary) => ({ ...itinerary, legs: itinerary.legs.map((leg) => ({ ...leg, bicycles: null })) }))
      expect(withoutRules).toEqual(usual)
      const states = itineraries.flatMap(({ legs }) => legs.flatMap(({ route, bicycles }) => (route ? [bicycles?.state] : [])))
      expect(new Set(states)).toEqual(new Set(['unknown', 'not_allowed']))
      for (const { legs, walk_distance_m } of itineraries) {
        expect(walk_distance_m).toBe(legs.reduce((sum, leg) => (leg.mode === 'walk' ? sum + leg.distance_m : sum), 0))
        for (const [index, leg] of legs.entries()) {
          expect(leg.own_vehicle !== null).toBe(leg.mode === 'bicycle')
          if (index > 0) expect(leg.from).toEqual(legs[index - 1].to)
          if (index > 0) expect(Date.parse(leg.departure)).toBeGreaterThanOrEqual(Date.parse(legs[index - 1].arrival))
        }
      }
    }
  })

  it('takes a train of which nothing is known only when asked, and refuses what the core refuses', () => {
    const uses = (own_vehicle: PlanRequest['own_vehicle']) => plan({ ...toTreviso, own_vehicle }).itineraries.flatMap(({ vehicle_use }) => vehicle_use ?? [])
    expect(uses({ ...bicycle, uses: ['on_board'] })).toEqual([])
    expect(uses({ ...bicycle, uses: ['park'], max_ride_s: 300 })).toEqual([])
    const parked_at = stazione.point
    for (const bad of [{ ...bicycle, uses: [] }, { ...bicycle, parked_at }, { ...bicycle, parking_id: 'way/1' }, { ...bicycle, mode: 'car' as const }, { ...bicycle, max_ride_s: 60 }])
      expect(() => uses(bad)).toThrow(expect.objectContaining({ code: 'invalid_request' }))
  })
})

describe('buildMockPlan, interregional', () => {
  const DAY = '2026-12-01T08:00:00+01:00'
  const day = (request: Partial<PlanRequest>) => plan({ departure: DAY, ...request })
  const rides = ({ itineraries }: ReturnType<typeof plan>) => itineraries.flatMap(({ legs }) => legs.filter((leg) => leg.route !== null))
  const chain = (itinerary: Itinerary) =>
    itinerary.legs.filter((leg) => leg.mode !== 'walk').map((leg) => `${leg.mode}:${leg.feed_id}`).join(' > ')

  it('describes the three graphs in GetInfo, with coverage and credits', () => {
    const info = buildMockInfo()
    expect(info.feeds.map((feed) => feed.feed_id)).toEqual(['actv-aut', 'mom-treviso', 'trenitalia-veneto'])
    expect(info.feeds.find((feed) => feed.feed_id === 'trenitalia-veneto')?.modes).toContain('rail')
    for (const feed of info.feeds) {
      expect(feed.bbox).toHaveLength(4)
      expect(feed.stop_count).toBeGreaterThan(0)
      expect(feed.connected_feeds.length).toBeGreaterThan(0)
    }
    expect(info.unavailable_graphs).toEqual([])
    expect(getRegionBbox(info.feeds)).not.toBeNull()
  })

  it('boards every ride inside search_window_s', () => {
    const boardings = (request: Partial<PlanRequest>) =>
      day({ from: centro.point, to: treviso.point, ...request }).itineraries.flatMap((itinerary) =>
        itinerary.legs.filter((leg) => leg.mode !== 'walk').map((leg) => (Date.parse(leg.departure) - Date.parse(DAY)) / 1000),
      )
    // The connections of the default plan leave more than 30 minutes after the departure.
    expect(Math.max(...boardings({}))).toBeGreaterThan(1800)
    expect(Math.max(0, ...boardings({ search_window_s: 1800 }))).toBeLessThanOrEqual(1800)
  })

  it('limits the changes, avoids modes and walks at the speed asked for', () => {
    const search = { from: centro.point, to: treviso.point }
    expect(Math.max(...day(search).itineraries.map(({ transfers }) => transfers))).toBe(2)
    expect(Math.max(...day({ ...search, max_transfers: 1, max_access_m: 2000 }).itineraries.map(({ transfers }) => transfers))).toBe(1)
    expect(rides(day(search)).map(({ mode }) => mode)).toContain('tram')
    const withoutTram = rides(day({ ...search, avoid_modes: ['tram'] })).map(({ mode }) => mode)
    expect(new Set(withoutTram)).toEqual(new Set(['bus', 'rail']))
    const [walk] = day({ ...search, walk_speed_mps: 0.65 }).itineraries[0].legs
    expect(walk.duration_s).toBe(Math.round(walk.distance_m / 0.65))
    expect(() => day({ ...search, walk_speed_mps: 3 })).toThrow('walk_speed_mps')
  })

  it('lists other departures of a ride only when asked, and says which keep the connection', () => {
    const search = { from: centro.point, to: treviso.point }
    expect(rides(day(search)).every(({ alternatives }) => alternatives.length === 0)).toBe(true)
    const { itineraries } = day({ ...search, leg_alternatives: true })
    for (const itinerary of itineraries) {
      const ridden = itinerary.legs.filter((leg) => leg.route !== null)
      for (const [index, leg] of ridden.entries()) {
        const [previous, next] = [ridden[index - 1], ridden[index + 1]]
        expect(leg.alternatives.length).toBeGreaterThan(0)
        expect(leg.alternatives.length).toBeLessThanOrEqual(4)
        // One of them leaves later: it says what a missed ride costs.
        expect(leg.alternatives.some((other) => Date.parse(other.departure) > Date.parse(leg.departure))).toBe(true)
        for (const other of leg.alternatives) {
          expect(other.trip_id).not.toBe(leg.trip_id)
          expect([other.from, other.to]).toEqual([leg.from, leg.to])
          if (previous) expect(Date.parse(other.departure)).toBeGreaterThanOrEqual(Date.parse(previous.arrival))
          if (next && Date.parse(other.arrival) > Date.parse(next.departure)) expect(other.keeps_connections).toBe(false)
        }
      }
      expect(ridden[ridden.length - 1].alternatives.every((other) => other.keeps_connections)).toBe(true)
    }
    expect(itineraries.flatMap(({ legs }) => legs).some((leg) => leg.alternatives.some((other) => !other.keeps_connections))).toBe(true)
  })

  it('plans Mestre centro → Treviso centro as bus ACTV, train, bus MOM with two network changes', () => {
    const { itineraries, timing, warnings } = day({ from: centro.point, to: treviso.point })
    for (const itinerary of itineraries) expectContractInvariants(itinerary, Date.parse(DAY))
    const fixture = itineraries.find((itinerary) => chain(itinerary) === 'bus:actv-aut > rail:trenitalia-veneto > bus:mom-treviso')
    expect(fixture).toBeDefined()
    if (!fixture) return
    expect(fixture.transfers).toBe(2)
    expect(getItineraryOperators(fixture)).toEqual(['ACTV', 'Trenitalia', 'MOM'])
    expect(countNetworkChanges(fixture)).toBe(2)
    const changes = fixture.legs.flatMap((_, index) => getNetworkChange({ legs: fixture.legs, index }) ?? [])
    expect(changes.map((change) => `${change.fromOperator}>${change.toOperator}`)).toEqual(['ACTV>Trenitalia', 'Trenitalia>MOM'])
    for (const change of changes) {
      expect(change.walkDistanceM).toBeGreaterThan(0)
      expect(change.walkDistanceM).toBeLessThanOrEqual(600)
      expect(change.walkDurationS).toBeGreaterThan(0)
    }
    const train = fixture.legs.find((leg) => leg.mode === 'rail')
    expect(train?.route).toMatchObject({ agency_name: 'TRENITALIA', short_name: '0083_REG', color: null })
    expect(train?.intermediate_stops.map((stop) => stop.name)).toContain('MOGLIANO VENETO')
    expect(timing.graphs.map((graph) => [graph.graph_id, graph.status])).toEqual([
      ['actv-aut', 'used'],
      ['mom-treviso', 'used'],
      ['trenitalia-veneto', 'used'],
    ])
    expect(timing.rounds).toBeGreaterThanOrEqual(4)
    expect(warnings).toEqual([])
  })

  it('plans Venezia → Padova and Mestre → Treviso by train', () => {
    const toPadova = day({ from: venezia.point, to: padova.point }).itineraries
    expect(toPadova.length).toBeGreaterThan(0)
    for (const itinerary of toPadova) expectContractInvariants(itinerary, Date.parse(DAY))
    expect(toPadova.some((itinerary) => chain(itinerary) === 'rail:trenitalia-veneto')).toBe(true)
    expect(toPadova[0].legs.at(-2)?.to.name).toBe('PADOVA')

    const toTreviso = day({ from: stazione.point, to: treviso.point }).itineraries
    expect(toTreviso.some((itinerary) => chain(itinerary) === 'rail:trenitalia-veneto > bus:mom-treviso')).toBe(true)
    const back = day({ from: treviso.point, to: stazione.point }).itineraries
    // The mock's chains are one-way: the way back is the train alone.
    expect(back.some((itinerary) => chain(itinerary) === 'rail:trenitalia-veneto')).toBe(true)
  })

  it('leaves out a graph outside its validity, with a warning, and refuses a date that no graph at one end has', () => {
    // 2027-03-01: ACTV ended on 2027-01-15, MOM and Trenitalia still run.
    const march = { to: treviso.point, departure: '2027-03-01T08:00:00' }
    expect(() => plan({ ...march, from: centro.point })).toThrow(
      expect.objectContaining({ code: 'date_out_of_range', message: expect.stringMatching(/validity 2026-11-16\.\.2027-01-15$/) }),
    )
    const { itineraries, timing, warnings } = plan({ ...march, from: stazione.point })
    expect(warnings).toEqual([expect.objectContaining({ code: 'graph_out_of_range', graph_id: 'actv-aut' })])
    expect(timing.graphs.find((graph) => graph.graph_id === 'actv-aut')).toMatchObject({ status: 'out_of_range', calls: 0 })
    expect(itineraries.length).toBeGreaterThan(0)
    expect(itineraries.flatMap((itinerary) => itinerary.legs).some((leg) => leg.feed_id === 'actv-aut')).toBe(false)
  })
})

describe('mock stop search', () => {
  it('matches the start of every word, without accents, rail first', () => {
    const search = (query: string) => searchMockStops({ query, near: null, limit: 3 }).map(({ name, stops }) => [name, stops.length])
    expect(search('ven mestre')).toEqual([['VENEZIA MESTRE', 1]])
    expect(search('santa lucia')).toEqual([['VENEZIA S.LUCIA', 1]])
    expect(search('Mèstre Centro')).toEqual([['MESTRE CENTRO', 3]])
    expect(search('mestre')[0]).toEqual(['VENEZIA MESTRE', 1])
    expect(search('entro')).toEqual([])
    expect(search('!')).toEqual([])
  })
})
