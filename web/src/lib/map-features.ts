import type { Feature, FeatureCollection, LineString as GeoLineString, Point } from 'geojson'
import type { Bbox, Itinerary, Mode } from '../api/contract.ts'
import { boundsOfCoordinates, toLonLat } from './geo.ts'
import { formatNetworkChange, formatNetworkChangeWalk } from './format.ts'
import { getLegOperator, getNetworkChange, isTransitLeg, resolveLegColors } from './legs.ts'

export type StopKind = 'board' | 'alight' | 'intermediate'

export interface LegFeatureProperties {
  legIndex: number
  mode: Mode
  color: string
  isWalk: boolean
  /** Operator of a transit leg, `''` for walks or when unknown. */
  operator: string
  /** The walk is an interchange between two networks. */
  isNetworkChange: boolean
}

/** Where an itinerary switches network, for a map marker. */
export interface InterchangeMarker {
  point: [number, number]
  /** `Cambio rete ACTV → Trenitalia · 161 m a piedi · 2 min` */
  label: string
}

export interface StopFeatureProperties {
  kind: StopKind
  name: string
  color: string
}

export interface ItineraryFeatures {
  legs: FeatureCollection<GeoLineString, LegFeatureProperties>
  stops: FeatureCollection<Point, StopFeatureProperties>
  interchanges: InterchangeMarker[]
}

export const EMPTY_FEATURES: ItineraryFeatures = {
  legs: { type: 'FeatureCollection', features: [] },
  stops: { type: 'FeatureCollection', features: [] },
  interchanges: [],
}

/**
 * GeoJSON for drawing an itinerary: one line per leg, and stop points for
 * every transit leg (boarding, alighting and intermediate stops).
 */
export function toItineraryFeatures(itinerary: Itinerary | null): ItineraryFeatures {
  if (!itinerary) return EMPTY_FEATURES
  const legFeatures: Feature<GeoLineString, LegFeatureProperties>[] = itinerary.legs.map((leg, legIndex) => ({
    type: 'Feature',
    geometry: { type: 'LineString', coordinates: leg.geometry.coordinates },
    properties: {
      legIndex,
      mode: leg.mode,
      color: resolveLegColors(leg).color,
      isWalk: !isTransitLeg(leg),
      operator: getLegOperator(leg) ?? '',
      isNetworkChange: !isTransitLeg(leg) && getNetworkChange({ legs: itinerary.legs, index: legIndex }) !== null,
    },
  }))

  const interchanges = itinerary.legs.flatMap((leg, index): InterchangeMarker[] => {
    const change = getNetworkChange({ legs: itinerary.legs, index })
    if (!change) return []
    const point = isTransitLeg(leg) ? toLonLat(leg.from) : midpointOf(leg.geometry.coordinates, toLonLat(leg.from))
    return [{ point, label: `${formatNetworkChange(change)} · ${formatNetworkChangeWalk(change)}` }]
  })

  const stopFeatures = itinerary.legs.filter(isTransitLeg).flatMap((leg) => {
    const { color } = resolveLegColors(leg)
    const toStop = (kind: StopKind, stop: { name: string; lat: number; lon: number }): Feature<Point, StopFeatureProperties> => ({
      type: 'Feature',
      geometry: { type: 'Point', coordinates: toLonLat(stop) },
      properties: { kind, name: stop.name, color },
    })
    return [
      ...leg.intermediate_stops.map((stop) => toStop('intermediate', stop)),
      toStop('board', leg.from),
      toStop('alight', leg.to),
    ]
  })

  return {
    legs: { type: 'FeatureCollection', features: legFeatures },
    stops: { type: 'FeatureCollection', features: stopFeatures },
    interchanges,
  }
}

/** The middle vertex pair's midpoint of a line (good enough for a short walk). */
function midpointOf(coordinates: [number, number][], fallback: [number, number]): [number, number] {
  if (coordinates.length === 0) return fallback
  if (coordinates.length === 1) return coordinates[0]
  const a = coordinates[Math.floor((coordinates.length - 1) / 2)]
  const b = coordinates[Math.ceil((coordinates.length - 1) / 2)]
  return a === b ? a : [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2]
}

/** Bbox of every leg geometry and endpoint of an itinerary. */
export function getItineraryBbox(itinerary: Itinerary): Bbox | null {
  const coordinates = itinerary.legs.flatMap((leg) => [
    toLonLat(leg.from),
    ...leg.geometry.coordinates,
    toLonLat(leg.to),
  ])
  return boundsOfCoordinates(coordinates)
}
