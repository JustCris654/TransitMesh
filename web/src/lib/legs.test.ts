import { describe, expect, it } from 'vitest'
import type { Leg } from '../api/contract.ts'
import {
  countNetworkChanges,
  describeTransitLeg,
  getItineraryKey,
  getItineraryOperators,
  getLegLabel,
  getLegOperator,
  getNetworkChange,
  getWaitSeconds,
  getWalkDescription,
  resolveLegColors,
} from './legs.ts'
import { getItineraryBbox, toItineraryFeatures } from './map-features.ts'

function makeLeg(overrides: Partial<Leg>): Leg {
  return {
    mode: 'walk',
    feed_id: null,
    from: { name: 'Origin', lat: 45.4915, lon: 12.243, stop_id: null, feed_id: null, station_id: null, parking: null },
    to: { name: 'MESTRE CENTRO A1', lat: 45.49316, lon: 12.245396, stop_id: '6027', feed_id: 'actv-aut', station_id: null, parking: null },
    departure: '2026-11-30T06:19:10+01:00',
    arrival: '2026-11-30T06:22:30+01:00',
    duration_s: 200,
    distance_m: 260,
    route: null,
    trip_id: null,
    service_date: null,
    trip_short_name: null,
    from_index: null,
    to_index: null,
    headsign: null,
    intermediate_stops: [],
    geometry: { type: 'LineString', coordinates: [[12.243, 45.4915], [12.245396, 45.49316]] },
    realtime_state: null,
    scheduled_departure: null,
    scheduled_arrival: null,
    alerts: [],
    rental: null,
    own_vehicle: null,
    bicycles: false,
    alternatives: [],
    tight_change: false,
    steps: [],
    ...overrides,
  }
}

const tram = makeLeg({
  mode: 'tram',
  feed_id: 'actv-aut',
  departure: '2026-11-30T06:23:00+01:00',
  arrival: '2026-11-30T06:43:00+01:00',
  route: { route_id: 'T1_UM', agency_name: 'ACTVs.p.a', short_name: 'T1', long_name: 'Monte Celo Favaro - VENEZIA CORSIA C', color: '#E31E24', text_color: '#FFFFFF' },
  trip_id: 'AUT_ACTV_798_2534',
  intermediate_stops: [
    { stop_id: '6055', name: 'San Marco Manuzio', lat: 45.492332, lon: 12.24823, arrival: '2026-11-30T06:25:00+01:00', departure: '2026-11-30T06:25:00+01:00', is_skipped: false },
  ],
})

describe('resolveLegColors', () => {
  it('uses the route colours when valid', () => {
    expect(resolveLegColors(tram)).toEqual({ color: '#E31E24', textColor: '#FFFFFF' })
  })

  it('falls back per mode and picks a readable text colour', () => {
    const bus = makeLeg({ mode: 'bus', route: { route_id: '7', agency_name: null, short_name: '7', long_name: null, color: null, text_color: null } })
    expect(resolveLegColors(bus)).toEqual({ color: '#1B5E9E', textColor: '#FFFFFF' })
    const yellow = makeLeg({ mode: 'bus', route: { route_id: 'Y', agency_name: null, short_name: 'Y', long_name: null, color: '#FFE000', text_color: 'nope' } })
    expect(resolveLegColors(yellow)).toEqual({ color: '#FFE000', textColor: '#1D2433' })
  })

  it('gives a line that is white in the feed the colour of its mode', () => {
    const line = (color: string) => resolveLegColors(makeLeg({ mode: 'ferry', feed_id: 'actv-nav', route: { route_id: '1', agency_name: null, short_name: '1', long_name: null, color, text_color: '#000000' } }))
    expect(line('#FFFFFF')).toEqual({ color: '#00838F', textColor: '#FFFFFF' })
    expect(line('#F8F8FF').color).toBe('#00838F')
    expect(line('#FCFF01')).toEqual({ color: '#FCFF01', textColor: '#000000' })
  })
})

describe('getLegLabel', () => {
  it('prefers short name, then long name, then the mode', () => {
    expect(getLegLabel(tram)).toBe('T1')
    expect(getLegLabel(makeLeg({ mode: 'bus', route: { route_id: 'x', agency_name: null, short_name: ' ', long_name: 'Notturno', color: null, text_color: null } }))).toBe('Notturno')
    expect(getLegLabel(makeLeg({ mode: 'rail', route: null }))).toBe('Treno')
    expect(getLegLabel(makeLeg({}))).toBe('A piedi')
  })
})

describe('getWaitSeconds', () => {
  it('measures the gap between legs', () => {
    expect(getWaitSeconds({ previous: makeLeg({}), next: tram })).toBe(30)
    expect(getWaitSeconds({ previous: tram, next: makeLeg({ departure: tram.arrival }) })).toBe(0)
  })
})

describe('getWalkDescription', () => {
  const stop = (name: string, stop_id: string) => ({ name, lat: 45.49, lon: 12.24, stop_id, feed_id: 'actv-aut', station_id: null, parking: null })

  it('describes access and egress walks as from → to', () => {
    expect(getWalkDescription({ leg: makeLeg({}), fromName: 'Partenza', toName: 'MESTRE CENTRO A1' })).toBe('Partenza → MESTRE CENTRO A1')
  })

  it('calls a walk between two stops a change of stop', () => {
    const leg = makeLeg({ from: stop('27 Ottobre D2', '1'), to: stop('27 Ottobre D3', '2') })
    expect(getWalkDescription({ leg, fromName: leg.from.name, toName: leg.to.name })).toBe('Cambio fermata: 27 Ottobre D2 → 27 Ottobre D3')
  })

  it('names the stop once when both sides of the street share a name', () => {
    const leg = makeLeg({ from: stop('Carducci Pascoli', '1'), to: stop('Carducci Pascoli', '2') })
    expect(getWalkDescription({ leg, fromName: leg.from.name, toName: leg.to.name })).toBe('Cambio fermata: Carducci Pascoli')
  })
})

describe('getItineraryKey', () => {
  it('tells apart itineraries with the same times but different trips', () => {
    const base = { departure: tram.departure, arrival: tram.arrival, duration_s: 1200, transfers: 0, walk_distance_m: 0, vehicle_use: null }
    const first = getItineraryKey({ ...base, legs: [tram] })
    const second = getItineraryKey({ ...base, legs: [{ ...tram, trip_id: 'AUT_ACTV_798_9999' }] })
    expect(first).not.toBe(second)
    expect(getItineraryKey({ ...base, legs: [tram] })).toBe(first)
  })
})

describe('map features', () => {
  const itinerary = {
    departure: '2026-11-30T06:19:10+01:00',
    arrival: '2026-11-30T06:43:00+01:00',
    duration_s: 1430,
    transfers: 0,
    walk_distance_m: 260, vehicle_use: null,
    legs: [makeLeg({}), tram],
  }

  it('emits one line per leg and stops for transit legs only', () => {
    const { legs, stops } = toItineraryFeatures(itinerary)
    expect(legs.features.map((feature) => [feature.properties.mode, feature.properties.isWalk])).toEqual([
      ['walk', true],
      ['tram', false],
    ])
    expect(stops.features.map((feature) => feature.properties.kind)).toEqual(['intermediate', 'board', 'alight'])
    expect(stops.features[0].properties.color).toBe('#E31E24')
  })

  it('draws real-sized legs: hundreds of points, a dozen stops, a loop stop twice', () => {
    const coordinates = Array.from({ length: 412 }, (_, i): [number, number] => [12.24 + i * 0.0002, 45.49 - i * 0.0001])
    const calls = Array.from({ length: 12 }, (_, i) => ({
      stop_id: i === 11 ? 'S0' : `S${i}`,
      name: `Fermata ${i}`,
      lat: 45.49 - i * 0.003,
      lon: 12.24 + i * 0.006,
      arrival: '2026-12-01T00:10:00+01:00',
      departure: '2026-12-01T00:10:00+01:00',
      is_skipped: false,
    }))
    const bus = makeLeg({
      mode: 'bus',
      route: { route_id: '2_UM', agency_name: null, short_name: '2', long_name: null, color: null, text_color: null },
      intermediate_stops: calls,
      geometry: { type: 'LineString', coordinates },
    })
    const long = { ...itinerary, legs: [bus] }
    const { legs, stops } = toItineraryFeatures(long)
    expect(legs.features[0].geometry.coordinates).toHaveLength(412)
    expect(legs.features[0].properties.color).toBe('#1B5E9E')
    expect(stops.features).toHaveLength(14)
    const bbox = getItineraryBbox(long)
    expect(bbox?.[2]).toBeCloseTo(12.24 + 411 * 0.0002, 6)
    expect(bbox?.[1]).toBeCloseTo(45.49 - 411 * 0.0001, 6)
  })

  it('returns empty collections without an itinerary', () => {
    expect(toItineraryFeatures(null).legs.features).toHaveLength(0)
  })

  it('computes the bbox over geometry and endpoints', () => {
    expect(getItineraryBbox(itinerary)).toEqual([12.243, 45.4915, 12.245396, 45.49316])
  })
})

describe('interregional legs', () => {
  const railStop = (name: string) => ({ name, lat: 45.482031, lon: 12.23208, stop_id: `rail-${name}`, feed_id: 'trenitalia-veneto', station_id: null, parking: null })
  const bus = makeLeg({
    mode: 'bus',
    feed_id: 'actv-aut',
    route: { route_id: '15_UM', agency_name: 'ACTVs.p.a', short_name: '15', long_name: 'Aeroporto - Stazione MESTRE FS', color: '#E31E24', text_color: '#FFFFFF' },
    trip_id: 'b1',
  })
  const interchange = makeLeg({
    from: { name: 'Stazione MESTRE FS C3', lat: 45.4826, lon: 12.2318, stop_id: '6080', feed_id: 'actv-aut', station_id: null, parking: null },
    to: railStop('VENEZIA MESTRE'),
    distance_m: 161,
    duration_s: 124,
    geometry: { type: 'LineString', coordinates: [[12.2318, 45.4826], [12.232, 45.4822], [12.23208, 45.482031]] },
  })
  const train = makeLeg({
    mode: 'rail',
    feed_id: 'trenitalia-veneto',
    from: railStop('VENEZIA MESTRE'),
    to: railStop('TREVISO CENTRALE'),
    route: { route_id: 'IT::Line:railTRENITALIA:0083_620083', agency_name: 'TRENITALIA', short_name: '0083_RV', long_name: 'Regionale Veloce', color: null, text_color: null },
    trip_id: 't1',
  })
  const momBus = makeLeg({
    mode: 'bus',
    feed_id: 'mom-treviso',
    route: { route_id: '1', agency_name: 'Mobilità di Marca', short_name: '1', long_name: 'Carità-Ospedale', color: null, text_color: null },
    trip_id: 'm1',
  })
  const legs = [makeLeg({}), bus, interchange, train, makeLeg({}), momBus, makeLeg({})]
  const itinerary = { departure: bus.departure, arrival: train.arrival, duration_s: 3000, transfers: 2, walk_distance_m: 700, vehicle_use: null, legs }

  it('names the operator of each transit leg, from the graph or the agency', () => {
    expect(legs.map(getLegOperator)).toEqual([null, 'ACTV', null, 'Trenitalia', null, 'MOM', null])
    expect(getLegOperator(makeLeg({ mode: 'bus', feed_id: 'atv-verona', route: { ...bus.route!, agency_name: 'ATV S.p.A.' } }))).toBe('ATV')
    expect(getLegOperator(makeLeg({ mode: 'bus', feed_id: null, route: { ...bus.route!, agency_name: null } }))).toBeNull()
    expect(getItineraryOperators(itinerary)).toEqual(['ACTV', 'Trenitalia', 'MOM'])
  })

  it('labels rail legs by train category, without the feed code prefix', () => {
    expect(getLegLabel(train)).toBe('RV')
    expect(describeTransitLeg(train)).toBe('Treno Trenitalia RV (Regionale Veloce)')
    expect(describeTransitLeg(bus)).toBe('Bus ACTV 15')
    expect(describeTransitLeg(makeLeg({ mode: 'rail', feed_id: 'trenitalia-veneto', route: null }))).toBe('Treno Trenitalia')
    // Only rail short names lose a numeric prefix.
    expect(getLegLabel({ ...bus, route: { ...bus.route!, short_name: '12_A' } })).toBe('12_A')
  })

  it('colours rail by mode and a colourless bus by operator', () => {
    expect(resolveLegColors(train)).toEqual({ color: '#8E24AA', textColor: '#FFFFFF' })
    expect(resolveLegColors(momBus).color).toBe('#2E7D32')
    expect(resolveLegColors(bus).color).toBe('#E31E24')
  })

  it('finds the network change on the walk between two graphs, with its distance and time', () => {
    expect(legs.map((_, index) => getNetworkChange({ legs, index }) !== null)).toEqual([false, false, true, false, true, false, false])
    expect(getNetworkChange({ legs, index: 2 })).toEqual({
      fromFeedId: 'actv-aut',
      toFeedId: 'trenitalia-veneto',
      fromOperator: 'ACTV',
      toOperator: 'Trenitalia',
      walkDistanceM: 161,
      walkDurationS: 124,
    })
    expect(countNetworkChanges(itinerary)).toBe(2)
  })

  it('sees no network change inside one graph, on access walks or without feed ids', () => {
    expect(countNetworkChanges({ ...itinerary, legs: [makeLeg({}), bus, interchange, tram, makeLeg({})] })).toBe(0)
    const legacy = [bus, interchange, train].map((leg) => ({ ...leg, feed_id: null }))
    expect(countNetworkChanges({ ...itinerary, legs: legacy })).toBe(0)
    expect(getNetworkChange({ legs, index: 0 })).toBeNull()
    expect(getNetworkChange({ legs, index: 99 })).toBeNull()
  })

  it('marks a change without a walk leg on the next transit leg', () => {
    const direct = [bus, train]
    expect(getNetworkChange({ legs: direct, index: 1 })).toMatchObject({ fromOperator: 'ACTV', toOperator: 'Trenitalia', walkDistanceM: 0 })
  })

  it('tells apart trips with the same id in different graphs', () => {
    const base = { departure: bus.departure, arrival: bus.arrival, duration_s: 1, transfers: 0, walk_distance_m: 0, vehicle_use: null }
    expect(getItineraryKey({ ...base, legs: [{ ...bus, trip_id: '1' }] })).not.toBe(getItineraryKey({ ...base, legs: [{ ...momBus, trip_id: '1' }] }))
  })

  it('gives the map operators, rail legs and an interchange marker mid-walk', () => {
    const features = toItineraryFeatures(itinerary)
    expect(features.legs.features.map((feature) => feature.properties.operator)).toEqual(['', 'ACTV', '', 'Trenitalia', '', 'MOM', ''])
    expect(features.legs.features.map((feature) => feature.properties.isNetworkChange)).toEqual([false, false, true, false, true, false, false])
    expect(features.legs.features[3].properties).toMatchObject({ mode: 'rail', color: '#8E24AA', isWalk: false })
    expect(features.interchanges).toHaveLength(2)
    expect(features.interchanges[0]).toEqual({ point: [12.232, 45.4822], label: 'Cambio rete ACTV → Trenitalia · 161 m a piedi · 2 min' })
    expect(toItineraryFeatures(null).interchanges).toEqual([])
  })
})
