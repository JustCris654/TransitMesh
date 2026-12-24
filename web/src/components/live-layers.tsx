import type { GeoJSONSource, MapLibreMap, Point as ScreenPoint } from 'maplibre-gl'
import { useCallback, useEffect, useRef, type RefObject } from 'react'
import { apiClient } from '../api/client.ts'
import type { Bbox, SharingArea, SharingSystem, VehiclePosition } from '../api/contract.ts'
import { createAreaPoller } from '../lib/area-poller.ts'
import { formatAge } from '../lib/format.ts'
import {
  getTransitVehicleKey,
  getVehicleLine,
  indexRoutes,
  toSharedVehicleFeatures,
  toSharingStationFeatures,
  toTransitVehicleFeatures,
  type RouteIndex,
} from '../lib/live-features.ts'
import { getMapBbox } from '../lib/map-features.ts'
import { STOPS_MIN_ZOOM } from '../lib/network-stops.ts'
import { SHARING_COLOR } from '../lib/sharing.ts'
import { SharedVehiclePopup, SharingStationPopup, TransitVehiclePopup } from './map-popups.tsx'
import { createReactPopup } from './react-popup.ts'

/**
 * The live layers of the map: positions of buses and trains, and shared
 * vehicles with their stations. All WebGL layers fed by `createAreaPoller`;
 * near each other, loose shared vehicles become one circle with their number.
 */

const VEHICLES_MIN_ZOOM = 11
const VEHICLES_INTERVAL_MS = 15_000
/** Operators refresh their data about once a minute. */
const SHARING_INTERVAL_MS = 60_000

const TRANSIT_SOURCE = 'transit-vehicles'
const SHARED_SOURCE = 'shared-vehicles'
const STATIONS_SOURCE = 'sharing-stations'
const TRANSIT_LAYERS = ['transit-heading', 'transit-circle', 'transit-glyph']
const SHARING_LAYERS = ['shared-cluster', 'shared-circle', 'shared-glyph', 'sharing-stations']
/** No glyphs URL in the style: MapLibre draws the text with this local font. */
const TEXT_FONT = ['Arial Bold']
const EMPTY = { type: 'FeatureCollection' as const, features: [] }

/** Below the itinerary: shared vehicles are context for it. */
export function addSharingLayers(map: MapLibreMap) {
  map.addSource(SHARED_SOURCE, { type: 'geojson', data: EMPTY, cluster: true, clusterMaxZoom: 16, clusterRadius: 36 })
  map.addSource(STATIONS_SOURCE, { type: 'geojson', data: EMPTY })
  map.addLayer({
    id: 'shared-circle',
    type: 'circle',
    source: SHARED_SOURCE,
    minzoom: STOPS_MIN_ZOOM,
    filter: ['!', ['has', 'point_count']],
    paint: { 'circle-radius': 9, 'circle-color': SHARING_COLOR, 'circle-stroke-width': 1.5, 'circle-stroke-color': '#FFFFFF' },
  })
  map.addLayer({
    id: 'shared-glyph',
    type: 'symbol',
    source: SHARED_SOURCE,
    minzoom: STOPS_MIN_ZOOM,
    filter: ['!', ['has', 'point_count']],
    layout: { 'icon-image': ['get', 'icon'], 'icon-allow-overlap': true, 'icon-ignore-placement': true },
  })
  map.addLayer({
    id: 'shared-cluster',
    type: 'circle',
    source: SHARED_SOURCE,
    minzoom: STOPS_MIN_ZOOM,
    filter: ['has', 'point_count'],
    paint: {
      'circle-radius': ['interpolate', ['linear'], ['get', 'point_count'], 2, 11, 100, 20],
      'circle-color': '#FCE4EC',
      'circle-stroke-width': 2,
      'circle-stroke-color': SHARING_COLOR,
    },
  })
  map.addLayer({
    id: 'shared-cluster-count',
    type: 'symbol',
    source: SHARED_SOURCE,
    minzoom: STOPS_MIN_ZOOM,
    filter: ['has', 'point_count'],
    layout: { 'text-field': ['get', 'point_count_abbreviated'], 'text-font': TEXT_FONT, 'text-size': 12, 'text-allow-overlap': true },
    paint: { 'text-color': '#880E4F' },
  })
  map.addLayer({
    id: 'sharing-stations',
    type: 'symbol',
    source: STATIONS_SOURCE,
    minzoom: STOPS_MIN_ZOOM,
    layout: {
      'icon-image': ['get', 'icon'],
      'icon-allow-overlap': true,
      'icon-ignore-placement': true,
      'text-field': ['get', 'count'],
      'text-font': TEXT_FONT,
      'text-size': 12,
      'text-offset': [0, 1.5],
      'text-allow-overlap': true,
    },
    paint: { 'text-color': '#1D2433', 'text-halo-color': '#FFFFFF', 'text-halo-width': 2 },
  })
  addPointer(map, SHARING_LAYERS)
}

/** Above everything else: a vehicle moves along the drawn itinerary. */
export function addTransitVehicleLayers(map: MapLibreMap) {
  map.addSource(TRANSIT_SOURCE, { type: 'geojson', data: EMPTY })
  map.addLayer({
    id: 'transit-heading',
    type: 'symbol',
    source: TRANSIT_SOURCE,
    minzoom: VEHICLES_MIN_ZOOM,
    filter: ['!=', ['get', 'bearing'], null],
    layout: {
      'icon-image': 'heading',
      'icon-rotate': ['get', 'bearing'],
      'icon-rotation-alignment': 'map',
      'icon-allow-overlap': true,
      'icon-ignore-placement': true,
    },
  })
  map.addLayer({
    id: 'transit-circle',
    type: 'circle',
    source: TRANSIT_SOURCE,
    minzoom: VEHICLES_MIN_ZOOM,
    paint: { 'circle-radius': 9.5, 'circle-color': ['get', 'color'], 'circle-stroke-width': 2, 'circle-stroke-color': '#FFFFFF' },
  })
  map.addLayer({
    id: 'transit-glyph',
    type: 'symbol',
    source: TRANSIT_SOURCE,
    minzoom: VEHICLES_MIN_ZOOM,
    layout: { 'icon-image': ['get', 'icon'], 'icon-allow-overlap': true, 'icon-ignore-placement': true },
  })
  map.addLayer({
    id: 'transit-line',
    type: 'symbol',
    source: TRANSIT_SOURCE,
    minzoom: 13,
    layout: { 'text-field': ['get', 'line'], 'text-font': TEXT_FONT, 'text-size': 12, 'text-offset': [0, 1.7], 'text-max-width': 6 },
    paint: { 'text-color': '#1D2433', 'text-halo-color': '#FFFFFF', 'text-halo-width': 2 },
  })
  addPointer(map, TRANSIT_LAYERS)
}

/** The hand of a link over what can be clicked. */
export function addPointer(map: MapLibreMap, layers: string[]) {
  map.on('mouseenter', layers, () => {
    map.getCanvas().style.cursor = 'pointer'
  })
  map.on('mouseleave', layers, () => {
    map.getCanvas().style.cursor = ''
  })
}

/** Answers a click on a layer; `null` when nothing of it is there, `'handled'` when it needs no popup. */
export type FindPopup = (point: ScreenPoint) => ReturnType<typeof createReactPopup>['popup'] | 'handled' | null

interface LayerOptions {
  mapRef: RefObject<MapLibreMap | null>
  isStyleReady: boolean
  isEnabled: boolean
}

/** Positions of the transit vehicles in view. An open popup follows its vehicle. */
export function useTransitVehicles({ mapRef, isStyleReady, isEnabled, onSeen }: LayerOptions & { onSeen: () => void }): FindPopup {
  const vehiclesRef = useRef<VehiclePosition[]>([])
  const routesRef = useRef<RouteIndex>(new Map())
  const openRef = useRef<{ key: string; popup: ReturnType<typeof createReactPopup> } | null>(null)
  const onSeenRef = useRef(onSeen)
  useEffect(() => {
    onSeenRef.current = onSeen
  })

  const show = useCallback(
    (vehicles: VehiclePosition[]) => {
      vehiclesRef.current = vehicles
      setData({ map: mapRef.current, source: TRANSIT_SOURCE, data: toTransitVehicleFeatures({ vehicles, routes: routesRef.current }) })
      const open = openRef.current
      if (!open) return
      const vehicle = vehicles.find((candidate) => getTransitVehicleKey(candidate) === open.key)
      if (!vehicle) return open.popup.popup.remove()
      open.popup.popup.setLngLat([vehicle.lon, vehicle.lat])
      open.popup.render(renderVehiclePopup({ vehicle, routes: routesRef.current }))
    },
    [mapRef],
  )

  const fetchArea = useCallback(async (options: { bbox: Bbox; signal: AbortSignal }) => {
    const vehicles = await apiClient.fetchVehiclePositions(options)
    // Line names and colours: once per feed. Without them the vehicles are still worth showing.
    const newFeedIds = [...new Set(vehicles.map((vehicle) => vehicle.feed_id))].filter((feedId) => !routesRef.current.has(feedId))
    await Promise.all(
      newFeedIds.map(async (feedId) => {
        const routes = await apiClient.fetchRoutes({ feedId, signal: options.signal }).catch(() => null)
        if (routes) routesRef.current.set(feedId, indexRoutes(routes))
      }),
    )
    return vehicles
  }, [])

  const handleData = useCallback(
    (vehicles: VehiclePosition[] | null) => {
      if (vehicles?.length) onSeenRef.current()
      show(vehicles ?? [])
    },
    [show],
  )
  useAreaPolling({ mapRef, isStyleReady, isEnabled, minZoom: VEHICLES_MIN_ZOOM, intervalMs: VEHICLES_INTERVAL_MS, fetchArea, onData: handleData })

  return useCallback(
    (point) => {
      const key = findKey({ map: mapRef.current, point, layers: TRANSIT_LAYERS })
      const vehicle = vehiclesRef.current.find((candidate) => getTransitVehicleKey(candidate) === key)
      if (!vehicle) return null
      const popup = createReactPopup({ point: [vehicle.lon, vehicle.lat], content: renderVehiclePopup({ vehicle, routes: routesRef.current }) })
      const open = { key: getTransitVehicleKey(vehicle), popup }
      openRef.current = open
      popup.popup.on('close', () => {
        if (openRef.current === open) openRef.current = null
      })
      return popup.popup
    },
    [mapRef],
  )
}

function renderVehiclePopup({ vehicle, routes }: { vehicle: VehiclePosition; routes: RouteIndex }) {
  const age = formatAge({ dateTime: vehicle.measured_at, nowMs: Date.now() })
  return <TransitVehiclePopup vehicle={vehicle} line={getVehicleLine({ vehicle, routes })} age={age} />
}

/** Shared vehicles and stations in view, when the core reads any system. */
export function useSharing({ mapRef, isStyleReady, isEnabled, systems }: LayerOptions & { systems: SharingSystem[] }): FindPopup {
  const areaRef = useRef<SharingArea>({ vehicles: [], stations: [] })
  const systemsRef = useRef(systems)
  useEffect(() => {
    systemsRef.current = systems
  }, [systems])

  const handleData = useCallback(
    (area: SharingArea | null) => {
      const { vehicles, stations } = (areaRef.current = area ?? { vehicles: [], stations: [] })
      setData({ map: mapRef.current, source: SHARED_SOURCE, data: toSharedVehicleFeatures(vehicles) })
      setData({ map: mapRef.current, source: STATIONS_SOURCE, data: toSharingStationFeatures({ stations, systems: systemsRef.current }) })
    },
    [mapRef],
  )
  useAreaPolling({
    mapRef,
    isStyleReady,
    isEnabled: isEnabled && systems.length > 0,
    minZoom: STOPS_MIN_ZOOM,
    intervalMs: SHARING_INTERVAL_MS,
    fetchArea: apiClient.fetchSharingArea,
    onData: handleData,
  })

  return useCallback(
    (point) => {
      const map = mapRef.current
      const station = areaRef.current.stations[Number(findKey({ map, point, layers: ['sharing-stations'] }) ?? -1)]
      if (station) {
        const system = systemsRef.current.find((candidate) => candidate.system_id === station.system_id)
        return createReactPopup({ point: [station.lon, station.lat], content: <SharingStationPopup station={station} operator={system?.name ?? null} /> }).popup
      }
      const vehicle = areaRef.current.vehicles[Number(findKey({ map, point, layers: ['shared-circle'] }) ?? -1)]
      if (vehicle) return createReactPopup({ point: [vehicle.lon, vehicle.lat], content: <SharedVehiclePopup rental={vehicle.rental} /> }).popup
      return map && openCluster({ map, point }) ? 'handled' : null
    },
    [mapRef],
  )
}

/** A click on a group of vehicles zooms in until it splits. */
function openCluster({ map, point }: { map: MapLibreMap; point: ScreenPoint }) {
  const feature = queryAt({ map, point, layers: ['shared-cluster'] })
  if (feature?.geometry.type !== 'Point') return false
  const center = feature.geometry.coordinates as [number, number]
  void map
    .getSource<GeoJSONSource>(SHARED_SOURCE)
    ?.getClusterExpansionZoom(Number(feature.properties.cluster_id))
    .then((zoom) => map.easeTo({ center, zoom }))
    // The group is gone when new data came in the meantime.
    .catch(() => {})
  return true
}

function findKey({ map, point, layers }: { map: MapLibreMap | null; point: ScreenPoint; layers: string[] }): string | number | null {
  return (map && queryAt({ map, point, layers })?.properties.key) ?? null
}

function queryAt({ map, point, layers }: { map: MapLibreMap; point: ScreenPoint; layers: string[] }) {
  return layers.every((layer) => map.getLayer(layer)) ? map.queryRenderedFeatures(point, { layers })[0] : undefined
}

function setData({ map, source, data }: { map: MapLibreMap | null; source: string; data: GeoJSON.FeatureCollection }) {
  map?.getSource<GeoJSONSource>(source)?.setData(data)
}

/** Runs an area poller while the layer is on, and empties the layer when it is switched off. */
function useAreaPolling<T>({
  mapRef,
  isStyleReady,
  isEnabled,
  minZoom,
  intervalMs,
  fetchArea,
  onData,
}: LayerOptions & {
  minZoom: number
  intervalMs: number
  fetchArea: (options: { bbox: Bbox; signal: AbortSignal }) => Promise<T>
  onData: (data: T | null) => void
}) {
  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady || !isEnabled) return
    const poller = createAreaPoller({
      intervalMs,
      getView: () => (map.getZoom() >= minZoom ? getMapBbox(map) : null),
      fetchArea,
      onData,
    })
    map.on('moveend', poller.refresh)
    return () => {
      map.off('moveend', poller.refresh)
      poller.stop()
      onData(null)
    }
  }, [mapRef, isStyleReady, isEnabled, minZoom, intervalMs, fetchArea, onData])
}
