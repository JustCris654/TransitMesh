import type { Feature, FeatureCollection } from 'geojson'
import { LngLatBounds, Marker, type GeoJSONSource, type MapLibreMap } from 'maplibre-gl'
import { useEffect, useRef, useState } from 'react'
import type { LatLon } from '../api/contract.ts'
import { slicePath } from '../guidance/path.ts'
import * as set from '../guidance/settings.ts'
import { isAboard, type GuidanceState } from '../guidance/state.ts'
import { getBoardM } from '../guidance/track.ts'
import { getMark, getTurnPoint, type Mark } from '../guidance/view.ts'
import { toLonLat } from '../lib/geo.ts'
import { isTransitLeg, lineCasing, resolveLegColors } from '../lib/legs.ts'

/**
 * The map during guidance: the way with the part already covered, the stops of
 * the ride, the next corner, the vehicle that comes and the traveller, whom the
 * map follows.
 */

const WAY_SOURCE = 'guide-way'
const STOPS_SOURCE = 'guide-stops'
const VEHICLE_SOURCE = 'guide-vehicle'
const TURN_SOURCE = 'guide-turn'
const ME_SOURCE = 'guide-me'
const SOURCES = [WAY_SOURCE, STOPS_SOURCE, VEHICLE_SOURCE, TURN_SOURCE, ME_SOURCE]
const LAYERS = ['guide-covered', 'guide-walk', 'guide-ride-casing', 'guide-ride', 'guide-stop', 'guide-target', 'guide-target-name', 'guide-turn', 'guide-vehicle', 'guide-vehicle-glyph', 'guide-accuracy', 'guide-course', 'guide-me']

const ME_COLOR = '#0B6BCB'
const OLD_COLOR = '#7B8494'
const COVERED_COLOR = '#9AA3B2'

/** On foot the next corner is what matters, and never closer than this to a stop. */
const WALK_ZOOM = 17.5
const CLOSE_ZOOM = 17
const RIDE_ZOOM = 16
/** A course that changes less than this turns nothing. */
const TURN_DEGREES = 12
/** As long as between two positions: the mark arrives when the next one comes. */
const MOVE_MS = 1000
const EMPTY = { type: 'FeatureCollection' as const, features: [] }

export function useGuidanceMap({ map, state }: { map: MapLibreMap | null; state: GuidanceState | null }) {
  const [isFollowing, setIsFollowing] = useState(true)
  const shownRef = useRef<LatLon | null>(null)
  const bearingRef = useRef(0)
  const mark = state && getMark(state)
  const place = mark && `${mark.lat} ${mark.lon} ${mark.accuracyM} ${mark.isOld}`
  const latestRef = useRef({ state, mark })
  useEffect(() => {
    latestRef.current = { state, mark }
  })

  useEffect(() => {
    if (!map) return
    addLayers(map)
    const stopFollowing = (event: { originalEvent?: unknown }) => {
      // Only a move made by hand has the event of the browser.
      if (event.originalEvent) setIsFollowing(false)
    }
    map.on('movestart', stopFollowing)
    return () => {
      map.off('movestart', stopFollowing)
      for (const layer of LAYERS) if (map.getLayer(layer)) map.removeLayer(layer)
      for (const source of SOURCES) if (map.getSource(source)) map.removeSource(source)
      map.jumpTo({ bearing: 0 })
    }
  }, [map])

  const itinerary = state?.itinerary
  const destination = itinerary?.legs[itinerary.legs.length - 1].to
  useEffect(() => {
    if (!map || !destination) return
    const pin = new Marker({ color: '#D93025' }).setLngLat([destination.lon, destination.lat]).addTo(map)
    return () => {
      pin.remove()
    }
  }, [map, destination])

  // The way changes with the progress, the vehicle and the stops with the answers of the core.
  useEffect(() => {
    if (!map || !state) return
    setData(map, WAY_SOURCE, toWay(state))
    setData(map, STOPS_SOURCE, toStops(state))
    setData(map, VEHICLE_SOURCE, toVehicle(state))
    const turn = getTurnPoint(state)
    setData(map, TURN_SOURCE, turn ? { type: 'Feature', geometry: { type: 'Point', coordinates: toLonLat(turn) }, properties: {} } : EMPTY)
  }, [map, state])

  // The mark goes smoothly from one position to the next.
  useEffect(() => {
    const target = latestRef.current.mark
    if (!map || !target) return
    const from = shownRef.current ?? target
    const startMs = performance.now()
    const durationMs = isMotionReduced() || shownRef.current === null ? 0 : MOVE_MS
    let frame = 0
    const move = () => {
      const share = durationMs === 0 ? 1 : Math.min(1, (performance.now() - startMs) / durationMs)
      const shown = { lat: from.lat + (target.lat - from.lat) * share, lon: from.lon + (target.lon - from.lon) * share }
      shownRef.current = shown
      setData(map, ME_SOURCE, toMe({ ...target, ...shown }))
      if (share < 1) frame = requestAnimationFrame(move)
    }
    move()
    return () => cancelAnimationFrame(frame)
  }, [map, place])

  // The camera follows until the traveller moves the map, and again on request.
  const phase = state?.phase
  const vehicleMs = state?.vehicle?.measuredMs
  useEffect(() => {
    const { state: latest, mark: target } = latestRef.current
    if (!map || !latest || !isFollowing) return
    const isTurned = target?.course != null && getTurn(target.course, bearingRef.current) > TURN_DEGREES
    if (isTurned && target?.course != null) bearingRef.current = target.course
    moveCamera({ map, state: latest, mark: target, bearing: bearingRef.current })
  }, [map, place, phase, vehicleMs, isFollowing])

  return { isFollowing, follow: () => setIsFollowing(true) }
}

/** On foot close and turned to the way ahead, else north up with what is to come. */
function moveCamera({ map, state, mark, bearing }: { map: MapLibreMap; state: GuidanceState; mark: Mark | null; bearing: number }) {
  const options = { duration: isMotionReduced() ? 0 : MOVE_MS, easing: (share: number) => share }
  const padding = getPadding()
  if (state.phase === 'walk' && mark) {
    // The padding of `easeTo` would stay on the map, an offset does not.
    map.easeTo({ ...options, center: [mark.lon, mark.lat], zoom: WALK_ZOOM, bearing, offset: [(padding.left - padding.right) / 2, (padding.top - padding.bottom) / 2] })
    return
  }
  const bounds = new LngLatBounds()
  if (mark) bounds.extend([mark.lon, mark.lat])
  for (const point of listPointsToShow(state)) bounds.extend(point)
  if (!bounds.isEmpty()) map.fitBounds(bounds, { ...options, padding, bearing: 0, maxZoom: state.phase === 'ride' ? RIDE_ZOOM : CLOSE_ZOOM })
}

function listPointsToShow(s: GuidanceState): [number, number][] {
  const leg = s.itinerary.legs[s.legIndex]
  const { path, stops, alight } = s.tracks[s.legIndex]
  if (isAboard(s)) return slicePath({ path, fromM: getMeasuredAlong(s), toM: stops[alight].alongM })
  if (s.phase === 'wait' || s.phase === 'board') return [toLonLat(leg.from), ...(s.vehicle ? [toLonLat(s.vehicle)] : [])]
  return s.phase === 'done' ? [toLonLat(leg.to)] : path.points
}

/** Progress on the ride. Without a signal it stays: the map shows only what was measured. */
function getMeasuredAlong(s: GuidanceState) {
  return s.alongM ?? getBoardM(s.tracks[s.legIndex])
}

function toWay(s: GuidanceState): FeatureCollection {
  const { legs } = s.itinerary
  const add = (coordinates: [number, number][], properties: { kind: 'covered' | 'walk' | 'ride'; color: string; casing?: string }): Feature[] =>
    coordinates.length < 2 ? [] : [{ type: 'Feature', geometry: { type: 'LineString', coordinates }, properties }]
  const features = legs.flatMap((leg, index) => {
    const { path, stops, board, alight } = s.tracks[index]
    const isRide = isTransitLeg(leg)
    const [startM, endM] = isRide ? [stops[board].alongM, stops[alight].alongM] : [0, Infinity]
    const kind = isRide ? 'ride' : 'walk'
    const { color } = resolveLegColors(leg)
    const isCurrent = index === s.legIndex && s.phase !== 'done'
    const coveredM = index < s.legIndex || s.phase === 'done' ? endM : !isCurrent ? startM : isAboard(s) ? getMeasuredAlong(s) : s.phase === 'walk' && !isRide ? (s.alongM ?? 0) : startM
    return [
      ...add(slicePath({ path, fromM: startM, toM: Math.min(coveredM, endM) }), { kind: 'covered', color: COVERED_COLOR }),
      ...add(slicePath({ path, fromM: Math.max(startM, coveredM), toM: endM }), { kind, color, casing: lineCasing(color) }),
    ]
  })
  return { type: 'FeatureCollection', features }
}

/** The stops still to come of every ride, the last one of each with its name. */
function toStops(s: GuidanceState): FeatureCollection {
  const features = s.itinerary.legs.flatMap((leg, index): Feature[] => {
    if (!isTransitLeg(leg) || index < s.legIndex) return []
    const { stops, board, alight } = s.tracks[index]
    const { color } = resolveLegColors(leg)
    const passedM = index === s.legIndex && isAboard(s) ? getMeasuredAlong(s) - set.PASSED_STOP_M : -1
    return stops.slice(board, alight + 1).flatMap((stop, at): Feature[] => {
      if (stop.alongM < passedM || stop.isSkipped) return []
      const isTarget = at === alight - board || (at === 0 && !isAboard(s))
      return [{ type: 'Feature', geometry: { type: 'Point', coordinates: toLonLat(stop) }, properties: { color, isTarget, name: isTarget ? stop.name : '' } }]
    })
  })
  return { type: 'FeatureCollection', features }
}

function toVehicle(s: GuidanceState): FeatureCollection {
  const leg = s.itinerary.legs.find((candidate, index) => index >= s.legIndex && isTransitLeg(candidate))
  if (!s.vehicle || !leg) return EMPTY
  const { color, textColor } = resolveLegColors(leg)
  const icon = `glyph-${parseInt(textColor.slice(1, 3), 16) > 127 ? 'light' : 'dark'}-${leg.mode}`
  return { type: 'FeatureCollection', features: [{ type: 'Feature', geometry: { type: 'Point', coordinates: toLonLat(s.vehicle) }, properties: { color, icon } }] }
}

function toMe({ lat, lon, accuracyM, course, isOld }: Mark): FeatureCollection {
  // The radius on the map at zoom 0, where a pixel is 78 km at the equator; every zoom level doubles it.
  const pixels = accuracyM / (78_271.5 * Math.cos((lat * Math.PI) / 180))
  return { type: 'FeatureCollection', features: [{ type: 'Feature', geometry: { type: 'Point', coordinates: [lon, lat] }, properties: { pixels, course: isOld ? null : course, color: isOld ? OLD_COLOR : ME_COLOR } }] }
}

function addLayers(map: MapLibreMap) {
  for (const source of SOURCES) map.addSource(source, { type: 'geojson', data: EMPTY })
  const isKind = (kind: string) => ['==', ['get', 'kind'], kind] as ['==', ['get', string], string]
  const round = { 'line-join': 'round', 'line-cap': 'round' } as const
  map.addLayer({ id: 'guide-covered', type: 'line', source: WAY_SOURCE, filter: isKind('covered'), layout: round, paint: { 'line-color': COVERED_COLOR, 'line-width': 5, 'line-opacity': 0.75 } })
  map.addLayer({ id: 'guide-walk', type: 'line', source: WAY_SOURCE, filter: isKind('walk'), layout: { 'line-join': 'round' }, paint: { 'line-color': ME_COLOR, 'line-width': 6, 'line-dasharray': [1.2, 0.8] } })
  map.addLayer({ id: 'guide-ride-casing', type: 'line', source: WAY_SOURCE, filter: isKind('ride'), layout: round, paint: { 'line-color': ['get', 'casing'], 'line-width': 10 } })
  map.addLayer({ id: 'guide-ride', type: 'line', source: WAY_SOURCE, filter: isKind('ride'), layout: round, paint: { 'line-color': ['get', 'color'], 'line-width': 6 } })
  map.addLayer({ id: 'guide-stop', type: 'circle', source: STOPS_SOURCE, filter: ['!', ['get', 'isTarget']], paint: { 'circle-radius': 4, 'circle-color': '#FFFFFF', 'circle-stroke-width': 2, 'circle-stroke-color': ['get', 'color'] } })
  map.addLayer({ id: 'guide-target', type: 'circle', source: STOPS_SOURCE, filter: ['get', 'isTarget'], paint: { 'circle-radius': 8, 'circle-color': '#FFFFFF', 'circle-stroke-width': 4, 'circle-stroke-color': ['get', 'color'] } })
  map.addLayer({
    id: 'guide-target-name',
    type: 'symbol',
    source: STOPS_SOURCE,
    filter: ['get', 'isTarget'],
    layout: { 'text-field': ['get', 'name'], 'text-font': ['Arial Bold'], 'text-size': 13, 'text-anchor': 'top', 'text-offset': [0, 0.9], 'text-max-width': 9 },
    paint: { 'text-color': '#1D2433', 'text-halo-color': '#FFFFFF', 'text-halo-width': 2 },
  })
  map.addLayer({ id: 'guide-turn', type: 'circle', source: TURN_SOURCE, paint: { 'circle-radius': 7, 'circle-color': '#FFFFFF', 'circle-stroke-width': 4, 'circle-stroke-color': '#1D2433' } })
  map.addLayer({ id: 'guide-vehicle', type: 'circle', source: VEHICLE_SOURCE, paint: { 'circle-radius': 13, 'circle-color': ['get', 'color'], 'circle-stroke-width': 2.5, 'circle-stroke-color': '#FFFFFF' } })
  map.addLayer({ id: 'guide-vehicle-glyph', type: 'symbol', source: VEHICLE_SOURCE, layout: { 'icon-image': ['get', 'icon'], 'icon-size': 1.3, 'icon-allow-overlap': true } })
  map.addLayer({
    id: 'guide-accuracy',
    type: 'circle',
    source: ME_SOURCE,
    paint: {
      'circle-radius': ['interpolate', ['exponential', 2], ['zoom'], 0, ['get', 'pixels'], 22, ['*', ['get', 'pixels'], 2 ** 22]],
      'circle-color': ['get', 'color'],
      'circle-opacity': 0.14,
      'circle-stroke-width': 1,
      'circle-stroke-color': ['get', 'color'],
      'circle-stroke-opacity': 0.5,
      'circle-pitch-alignment': 'map',
    },
  })
  map.addLayer({
    id: 'guide-course',
    type: 'symbol',
    source: ME_SOURCE,
    filter: ['!=', ['get', 'course'], null],
    layout: { 'icon-image': 'heading', 'icon-size': 1.15, 'icon-rotate': ['get', 'course'], 'icon-rotation-alignment': 'map', 'icon-allow-overlap': true, 'icon-ignore-placement': true },
  })
  map.addLayer({ id: 'guide-me', type: 'circle', source: ME_SOURCE, paint: { 'circle-radius': 9, 'circle-color': ['get', 'color'], 'circle-stroke-width': 3, 'circle-stroke-color': '#FFFFFF' } })
}

function setData(map: MapLibreMap, source: string, data: Feature | FeatureCollection) {
  map.getSource<GeoJSONSource>(source)?.setData(data)
}

/** Degrees between two directions. */
function getTurn(a: number, b: number) {
  return Math.abs(((a - b + 540) % 360) - 180)
}

/** The part of the map that the instruction leaves free. */
function getPadding() {
  const sheet = document.querySelector('.guidance')?.getBoundingClientRect()
  if (window.innerWidth >= 768) return { top: 64, right: 64, bottom: 64, left: (sheet?.right ?? 400) + 48 }
  const freePx = sheet?.top ?? window.innerHeight / 2
  // The name of a stop stands below it. A large text leaves little of the map: the margins must fit in it.
  const share = Math.min(1, freePx / 200)
  return { top: 56 * share, right: 60, bottom: window.innerHeight - freePx + 48 * share, left: 60 }
}

function isMotionReduced() {
  return matchMedia('(prefers-reduced-motion: reduce)').matches
}
