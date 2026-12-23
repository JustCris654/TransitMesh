import { Popup, type GeoJSONSource, type MapLibreMap, type Point as ScreenPoint } from 'maplibre-gl'
import { useEffect, useRef, type RefObject } from 'react'
import { apiClient, isAbortError } from '../api/client.ts'
import type { Bbox, MapStop } from '../api/contract.ts'
import type { EndpointRole } from '../lib/endpoints.ts'
import { collectStopsFeedIds } from '../lib/feeds.ts'
import {
  STOPS_MIN_ZOOM,
  containsBbox,
  getStopColors,
  getStopOperator,
  padBbox,
  shouldShowStops,
  toMapStop,
  toNetworkStopFeatures,
  toStopFeedFilter,
} from '../lib/network-stops.ts'
import type { CoverageEntry } from '../lib/networks.ts'
import { createEndpointActions } from './endpoint-actions.ts'

/**
 * The stops of every loaded graph (`ListStopsInBbox`), as one GeoJSON source and
 * one WebGL circle layer: no DOM marker per stop. Fetched by viewport from
 * zoom 14, coloured as the legend; a click opens a popup that fills the form.
 */

const NETWORK_STOPS_SOURCE = 'network-stops'
export const NETWORK_STOPS_LAYER = 'network-stops'
/** Wait for the map to settle before asking for the stops of the new view. */
const FETCH_DEBOUNCE_MS = 250
/** Half side, in pixels, of the square searched around a click (the circles are small). */
const CLICK_TOLERANCE_PX = 6

/**
 * Adds the (empty) source and its circle layer. Call it after the coverage
 * layers and before the itinerary ones: stops sit above the coverage outlines
 * and below the selected itinerary. `minzoom` hides the layer under zoom 14.
 */
export function addNetworkStopsLayer(map: MapLibreMap) {
  map.addSource(NETWORK_STOPS_SOURCE, { type: 'geojson', data: toNetworkStopFeatures({ stops: [] }) })
  map.addLayer({
    id: NETWORK_STOPS_LAYER,
    type: 'circle',
    source: NETWORK_STOPS_SOURCE,
    minzoom: STOPS_MIN_ZOOM,
    paint: {
      'circle-radius': ['interpolate', ['linear'], ['zoom'], STOPS_MIN_ZOOM, 3.5, 16, 5, 18, 6.5],
      'circle-color': ['get', 'color'],
      'circle-opacity': 0.9,
      'circle-stroke-width': 1.5,
      'circle-stroke-color': '#FFFFFF',
    },
  })
  map.on('mouseenter', NETWORK_STOPS_LAYER, () => {
    map.getCanvas().style.cursor = 'pointer'
  })
  map.on('mouseleave', NETWORK_STOPS_LAYER, () => {
    map.getCanvas().style.cursor = ''
  })
}

/** The network stop drawn at (or within a few pixels of) a screen point, the nearest one when several are. */
export function findNetworkStop({ map, point }: { map: MapLibreMap; point: ScreenPoint }): MapStop | null {
  if (!map.getLayer(NETWORK_STOPS_LAYER)) return null
  const features = map.queryRenderedFeatures(
    [
      [point.x - CLICK_TOLERANCE_PX, point.y - CLICK_TOLERANCE_PX],
      [point.x + CLICK_TOLERANCE_PX, point.y + CLICK_TOLERANCE_PX],
    ],
    { layers: [NETWORK_STOPS_LAYER] },
  )
  let nearest: MapStop | null = null
  let nearestDistance = Infinity
  for (const feature of features) {
    const stop = toMapStop(feature.properties)
    if (!stop) continue
    const distance = map.project([stop.lon, stop.lat]).dist(point)
    if (distance < nearestDistance) {
      nearest = stop
      nearestDistance = distance
    }
  }
  return nearest
}

/**
 * Popup of a network stop: name, network, stop id and the two buttons that
 * set it as origin or destination. Built with `textContent`, so GTFS names
 * are never parsed as HTML. Closes itself after a button click.
 */
export function createNetworkStopPopup({
  stop,
  onUse,
}: {
  stop: MapStop
  onUse: (options: { role: EndpointRole; stop: MapStop }) => void
}) {
  const popup = new Popup({ closeOnClick: false, offset: 10, maxWidth: '280px', className: 'network-stop-popup' })

  const name = document.createElement('strong')
  name.className = 'network-stop-popup__name'
  name.textContent = stop.name || 'Fermata senza nome'

  const meta = document.createElement('dl')
  meta.className = 'network-stop-popup__meta'
  meta.append(...createMetaRow('Rete', getStopOperator(stop)), ...createMetaRow('Fermata', stop.stop_id))

  const actions = createEndpointActions((role) => {
    onUse({ role, stop })
    popup.remove()
  })

  const content = document.createElement('div')
  content.className = 'network-stop-popup__body'
  content.append(name, meta, actions)
  return popup.setLngLat([stop.lon, stop.lat]).setDOMContent(content)
}

function createMetaRow(term: string, value: string) {
  const dt = document.createElement('dt')
  dt.textContent = term
  const dd = document.createElement('dd')
  dd.textContent = value
  return [dt, dd]
}

/**
 * Keeps the layer in step with the map and the legend:
 * - from zoom 14, fetches the stops of the (padded) view on `moveend` /
 *   `zoomend`, debounced, aborting the request it replaces; a view still
 *   inside the last fetched bbox needs no request. Below zoom 14 nothing is
 *   fetched and the layer's `minzoom` hides the stale stops;
 * - filters by network with `setFilter`, without refetching;
 * - reports whether the zoom shows stops (for the legend hint).
 */
export function useNetworkStops({
  mapRef,
  isStyleReady,
  coverage,
  visibleFeedIds,
  onZoomVisibilityChange,
  onStopsFeedIds,
}: {
  mapRef: RefObject<MapLibreMap | null>
  isStyleReady: boolean
  coverage: CoverageEntry[]
  /** Networks whose stops are drawn; `[]` switches the layer (and its requests) off. */
  visibleFeedIds: string[]
  onZoomVisibilityChange?: (isZoomedIn: boolean) => void
  /** Called with the `feed_id`s of each `ListStopsInBbox` response so `GetInfo` can refresh on a new graph. */
  onStopsFeedIds?: (feedIds: string[]) => void
}) {
  const stopsRef = useRef<MapStop[]>([])
  const loadedBboxRef = useRef<Bbox | null>(null)
  const coverageRef = useRef(coverage)
  const onZoomVisibilityChangeRef = useRef(onZoomVisibilityChange)
  const onStopsFeedIdsRef = useRef(onStopsFeedIds)
  const isEnabled = visibleFeedIds.length > 0

  useEffect(() => {
    onZoomVisibilityChangeRef.current = onZoomVisibilityChange
    onStopsFeedIdsRef.current = onStopsFeedIds
  })

  // Legend colours arrive with `GetInfo`: repaint the stops already loaded.
  useEffect(() => {
    coverageRef.current = coverage
    const map = mapRef.current
    if (!map || !isStyleReady) return
    setStopsData({ map, stops: stopsRef.current, coverage })
  }, [mapRef, coverage, isStyleReady])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady) return
    map.setFilter(NETWORK_STOPS_LAYER, toStopFeedFilter(visibleFeedIds))
  }, [mapRef, visibleFeedIds, isStyleReady])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady) return
    let wasZoomedIn: boolean | null = null
    const report = () => {
      const isZoomedIn = shouldShowStops(map.getZoom())
      if (isZoomedIn === wasZoomedIn) return
      wasZoomedIn = isZoomedIn
      onZoomVisibilityChangeRef.current?.(isZoomedIn)
    }
    report()
    map.on('zoom', report)
    return () => {
      map.off('zoom', report)
    }
  }, [mapRef, isStyleReady])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady || !isEnabled) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let controller: AbortController | null = null
    let hasLoggedFailure = false

    function load(target: MapLibreMap) {
      const view = toBbox(target)
      if (loadedBboxRef.current && containsBbox({ outer: loadedBboxRef.current, inner: view })) return
      const bbox = padBbox({ bbox: view })
      const request = new AbortController()
      controller = request
      apiClient
        .fetchStops({ bbox, signal: request.signal })
        .then((response) => {
          if (request.signal.aborted) return
          const stops = response.stops
          hasLoggedFailure = false
          stopsRef.current = stops
          loadedBboxRef.current = bbox
          setStopsData({ map: target, stops, coverage: coverageRef.current })
          onStopsFeedIdsRef.current?.(collectStopsFeedIds(response))
        })
        .catch((reason: unknown) => {
          if (isAbortError(reason) || request.signal.aborted) return
          // The stops stay as they were; the next move asks again.
          if (!hasLoggedFailure) console.error('ListStopsInBbox failed', reason)
          hasLoggedFailure = true
        })
    }

    function schedule() {
      clearTimeout(timer)
      controller?.abort()
      controller = null
      const target = mapRef.current
      if (!target || !shouldShowStops(target.getZoom())) return
      timer = setTimeout(() => load(target), FETCH_DEBOUNCE_MS)
    }

    schedule()
    map.on('moveend', schedule)
    map.on('zoomend', schedule)
    return () => {
      map.off('moveend', schedule)
      map.off('zoomend', schedule)
      clearTimeout(timer)
      controller?.abort()
    }
  }, [mapRef, isStyleReady, isEnabled])
}

function setStopsData({ map, stops, coverage }: { map: MapLibreMap; stops: MapStop[]; coverage: CoverageEntry[] }) {
  map.getSource<GeoJSONSource>(NETWORK_STOPS_SOURCE)?.setData(toNetworkStopFeatures({ stops, colors: getStopColors(coverage) }))
}

/** The visible area as `[min_lon, min_lat, max_lon, max_lat]`. */
function toBbox(map: MapLibreMap): Bbox {
  const bounds = map.getBounds()
  return [bounds.getWest(), bounds.getSouth(), bounds.getEast(), bounds.getNorth()]
}
