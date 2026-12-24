import type { GeoJSONSource, MapLibreMap, Point as ScreenPoint } from 'maplibre-gl'
import { useEffect, useRef, useState, type RefObject } from 'react'
import { apiClient } from '../api/client.ts'
import type { Bbox, MapStop } from '../api/contract.ts'
import { collectStopsFeedIds } from '../lib/feeds.ts'
import { getMapBbox } from '../lib/map-features.ts'
import {
  containsBbox,
  getStopColors,
  padBbox,
  shouldShowStops,
  STOPS_MIN_ZOOM,
  toNetworkStopFeatures,
  toStopFeedFilter,
} from '../lib/network-stops.ts'
import type { CoverageEntry } from '../lib/networks.ts'
import { addPointer } from './live-layers.tsx'

/**
 * The stops of every loaded graph (`ListStopsInBbox`), as one GeoJSON source and
 * one WebGL circle layer: no DOM marker per stop. Fetched by viewport from
 * zoom 14, coloured as the legend; a click opens a popup that fills the form.
 */

const NETWORK_STOPS_SOURCE = 'network-stops'
const NETWORK_STOPS_LAYER = 'network-stops'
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
  addPointer(map, [NETWORK_STOPS_LAYER])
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
  const getDistance = ({ lon, lat }: MapStop) => map.project([lon, lat]).dist(point)
  const stops = features.map((feature) => feature.properties as MapStop)
  return stops.sort((a, b) => getDistance(a) - getDistance(b))[0] ?? null
}

/**
 * Keeps the layer in step with the map and the legend:
 * - from zoom 14, fetches the stops of the (padded) view once the map has
 *   settled, aborting the request it replaces; a view still inside the last
 *   fetched bbox needs no request. Below zoom 14 nothing is fetched and the
 *   layer's `minzoom` hides the stale stops;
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
  /** This and the next one must stay the same function from render to render. */
  onZoomVisibilityChange: (isZoomedIn: boolean) => void
  /** Called with the `feed_id`s of each `ListStopsInBbox` response so `GetInfo` can refresh on a new graph. */
  onStopsFeedIds: (feedIds: string[]) => void
}) {
  const [stops, setStops] = useState<MapStop[]>([])
  const loadedBboxRef = useRef<Bbox | null>(null)
  const isEnabled = visibleFeedIds.length > 0

  useEffect(() => {
    if (!isStyleReady) return
    const data = toNetworkStopFeatures({ stops, colors: getStopColors(coverage) })
    mapRef.current?.getSource<GeoJSONSource>(NETWORK_STOPS_SOURCE)?.setData(data)
  }, [mapRef, stops, coverage, isStyleReady])

  useEffect(() => {
    if (!isStyleReady) return
    mapRef.current?.setFilter(NETWORK_STOPS_LAYER, toStopFeedFilter(visibleFeedIds))
  }, [mapRef, visibleFeedIds, isStyleReady])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady) return
    const report = () => onZoomVisibilityChange(shouldShowStops(map.getZoom()))
    report()
    map.on('zoom', report)
    return () => {
      map.off('zoom', report)
    }
  }, [mapRef, isStyleReady, onZoomVisibilityChange])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady || !isEnabled) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let controller: AbortController | null = null
    let hasLoggedFailure = false

    const load = async () => {
      const view = getMapBbox(map)
      if (loadedBboxRef.current && containsBbox({ outer: loadedBboxRef.current, inner: view })) return
      const bbox = padBbox(view)
      controller = new AbortController()
      const { signal } = controller
      try {
        const response = await apiClient.fetchStops({ bbox, signal })
        if (signal.aborted) return
        hasLoggedFailure = false
        loadedBboxRef.current = bbox
        setStops(response.stops)
        onStopsFeedIds(collectStopsFeedIds(response))
      } catch (error) {
        if (signal.aborted) return
        // The stops stay as they were; the next move asks again.
        if (!hasLoggedFailure) console.error('ListStopsInBbox failed', error)
        hasLoggedFailure = true
      }
    }

    const cancel = () => {
      clearTimeout(timer)
      controller?.abort()
    }
    const schedule = () => {
      cancel()
      if (shouldShowStops(map.getZoom())) timer = setTimeout(load, FETCH_DEBOUNCE_MS)
    }

    schedule()
    map.on('moveend', schedule)
    // The wheel can zoom while a button still holds the map: that move has not ended.
    map.on('zoomend', schedule)
    return () => {
      map.off('moveend', schedule)
      map.off('zoomend', schedule)
      cancel()
    }
  }, [mapRef, isStyleReady, isEnabled, onStopsFeedIds])
}
