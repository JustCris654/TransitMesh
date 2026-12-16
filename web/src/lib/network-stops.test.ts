import { describe, expect, it } from 'vitest'
import type { Bbox, MapStop } from '../api/contract.ts'
import { MOCK_INFO } from '../api/mock/mock-network.ts'
import {
  FALLBACK_STOP_COLOR,
  STOPS_MIN_ZOOM,
  containsBbox,
  formatBboxParam,
  getStopColors,
  getStopOperator,
  getVisibleStopFeeds,
  padBbox,
  shouldShowStops,
  toMapStop,
  toNetworkStopFeatures,
  toStopFeedFilter,
  toStopsQuery,
  toggleHiddenFeed,
} from './network-stops.ts'
import { getCoverageEntries } from './networks.ts'

const tram: MapStop = { stop_id: '6027', name: 'MESTRE CENTRO A1', lat: 45.49316, lon: 12.245396, feed_id: 'actv-aut' }
const train: MapStop = { stop_id: '830002589', name: 'VENEZIA MESTRE', lat: 45.482031, lon: 12.23208, feed_id: 'trenitalia-veneto' }
const FEEDS = ['actv-aut', 'mom-treviso', 'trenitalia-veneto']

describe('zoom', () => {
  it('shows the stops from zoom 14 only', () => {
    expect(STOPS_MIN_ZOOM).toBe(14)
    expect(shouldShowStops(13.99)).toBe(false)
    expect(shouldShowStops(14)).toBe(true)
    expect(shouldShowStops(18)).toBe(true)
  })
})

describe('bbox', () => {
  const view: Bbox = [12.24, 45.49, 12.25, 45.5]

  it('formats the core bbox parameter and the /stops query', () => {
    expect(formatBboxParam(view)).toBe('12.24,45.49,12.25,45.5')
    expect(formatBboxParam([12.2400004, 45.4899996, 12.25, 45.5])).toBe('12.24,45.49,12.25,45.5')
    expect(toStopsQuery({ bbox: view })).toBe('bbox=12.24,45.49,12.25,45.5')
    expect(toStopsQuery({ bbox: view, graphId: 'actv aut' })).toBe('bbox=12.24,45.49,12.25,45.5&graph_id=actv%20aut')
  })

  it('pads the view and knows when a view is already covered', () => {
    const padded = padBbox({ bbox: [12, 45, 13, 46], ratio: 0.25 })
    expect(padded).toEqual([11.75, 44.75, 13.25, 46.25])
    expect(padBbox({ bbox: [-179, -89, 179, 89], ratio: 1 })).toEqual([-180, -90, 180, 90])
    expect(containsBbox({ outer: padded, inner: [12, 45, 13, 46] })).toBe(true)
    expect(containsBbox({ outer: padded, inner: padded })).toBe(true)
    expect(containsBbox({ outer: padded, inner: [11.7, 45, 13, 46] })).toBe(false)
    expect(containsBbox({ outer: padded, inner: [12, 45, 13, 46.3] })).toBe(false)
  })
})

describe('stop features', () => {
  it('maps stops to GeoJSON points coloured as the legend', () => {
    const colors = getStopColors(getCoverageEntries(MOCK_INFO.feeds))
    expect(colors).toEqual({ 'actv-aut': '#C62828', 'mom-treviso': '#2E7D32', 'trenitalia-veneto': '#8E24AA' })
    const { type, features } = toNetworkStopFeatures({ stops: [tram, train], colors })
    expect(type).toBe('FeatureCollection')
    expect(features[0]).toEqual({
      type: 'Feature',
      geometry: { type: 'Point', coordinates: [12.245396, 45.49316] },
      properties: { stopId: '6027', name: 'MESTRE CENTRO A1', feedId: 'actv-aut', lat: 45.49316, lon: 12.245396, color: '#C62828' },
    })
    expect(features[1].properties.color).toBe('#8E24AA')
  })

  it('falls back to the known network colour, then to a neutral one', () => {
    const other = { ...tram, feed_id: 'atv-verona' }
    const colours = toNetworkStopFeatures({ stops: [tram, other] }).features.map((feature) => feature.properties.color)
    expect(colours).toEqual(['#C62828', FALLBACK_STOP_COLOR])
    expect(toNetworkStopFeatures({ stops: [other], colors: { 'atv-verona': '#EF6C00' } }).features[0].properties.color).toBe('#EF6C00')
    expect(toNetworkStopFeatures({ stops: [] }).features).toEqual([])
  })

  it('reads a rendered feature back into its stop', () => {
    const [feature] = toNetworkStopFeatures({ stops: [tram] }).features
    expect(toMapStop(feature.properties)).toEqual(tram)
    expect(toMapStop({ kind: 'board', name: 'MESTRE CENTRO A1' })).toBeNull()
    expect(toMapStop({ stopId: '6027', feedId: 'actv-aut', lat: '45.4', lon: 12.2 })).toBeNull()
    expect(toMapStop(null)).toBeNull()
  })

  it('names the network of a stop', () => {
    expect(getStopOperator(tram)).toBe('ACTV')
    expect(getStopOperator(train)).toBe('Trenitalia')
    expect(getStopOperator({ feed_id: 'atv-verona' })).toBe('atv-verona')
  })
})

describe('legend visibility', () => {
  it('shows every network by default and none with the master switch off', () => {
    expect(getVisibleStopFeeds({ feedIds: FEEDS, isStopsVisible: true, hiddenFeedIds: [] })).toEqual(FEEDS)
    expect(getVisibleStopFeeds({ feedIds: FEEDS, isStopsVisible: false, hiddenFeedIds: [] })).toEqual([])
  })

  it('hides the networks switched off on their own and remembers them across the master switch', () => {
    const hidden = toggleHiddenFeed({ hiddenFeedIds: [], feedId: 'mom-treviso', isVisible: false })
    expect(hidden).toEqual(['mom-treviso'])
    expect(toggleHiddenFeed({ hiddenFeedIds: hidden, feedId: 'mom-treviso', isVisible: false })).toEqual(['mom-treviso'])
    expect(getVisibleStopFeeds({ feedIds: FEEDS, isStopsVisible: true, hiddenFeedIds: hidden })).toEqual(['actv-aut', 'trenitalia-veneto'])
    expect(getVisibleStopFeeds({ feedIds: FEEDS, isStopsVisible: false, hiddenFeedIds: hidden })).toEqual([])
    expect(toggleHiddenFeed({ hiddenFeedIds: hidden, feedId: 'mom-treviso', isVisible: true })).toEqual([])
    expect(getVisibleStopFeeds({ feedIds: [], isStopsVisible: true, hiddenFeedIds: hidden })).toEqual([])
  })

  it('filters the layer on feedId', () => {
    expect(toStopFeedFilter(['actv-aut', 'mom-treviso'])).toEqual(['in', ['get', 'feedId'], ['literal', ['actv-aut', 'mom-treviso']]])
    expect(toStopFeedFilter([])).toEqual(['in', ['get', 'feedId'], ['literal', []]])
  })
})
