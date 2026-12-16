import type { Feature, FeatureCollection, Point } from 'geojson'
import type { Bbox, MapStop } from '../api/contract.ts'
import { getNetworkColor, getOperatorName, type CoverageEntry } from './networks.ts'

/**
 * The network stops layer of the map (`GET /stops`): every stop of the loaded
 * graphs, fetched by viewport and drawn as WebGL circles. Pure helpers only;
 * the MapLibre side is in `components/network-stops-layer.ts`.
 */

/** Below this zoom the layer is hidden and nothing is fetched (a region holds thousands of stops). */
export const STOPS_MIN_ZOOM = 14

/** Share of the view added on each side of a fetch, so short pans need no request. */
export const STOPS_BBOX_PADDING = 0.25

/** Stops of a graph the legend has no colour for. */
export const FALLBACK_STOP_COLOR = '#455A64'

export function shouldShowStops(zoom: number) {
  return zoom >= STOPS_MIN_ZOOM
}

/** Grows a bbox by `ratio` of its size on every side, clamped to valid coordinates. */
export function padBbox({ bbox, ratio = STOPS_BBOX_PADDING }: { bbox: Bbox; ratio?: number }): Bbox {
  const [minLon, minLat, maxLon, maxLat] = bbox
  const dLon = (maxLon - minLon) * ratio
  const dLat = (maxLat - minLat) * ratio
  return [Math.max(-180, minLon - dLon), Math.max(-90, minLat - dLat), Math.min(180, maxLon + dLon), Math.min(90, maxLat + dLat)]
}

/** `true` when `inner` lies inside `outer` (bounds included). */
export function containsBbox({ outer, inner }: { outer: Bbox; inner: Bbox }) {
  return inner[0] >= outer[0] && inner[1] >= outer[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

/** `min_lon,min_lat,max_lon,max_lat` with 6 decimals (about 10 cm), as the core's `bbox` parameter. */
export function formatBboxParam(bbox: Bbox) {
  return bbox.map((value) => String(Number(value.toFixed(6)))).join(',')
}

/** Query string of `GET /stops`: `bbox=12.24,45.49,12.25,45.5`, plus `&graph_id=...` when given. */
export function toStopsQuery({ bbox, graphId }: { bbox: Bbox; graphId?: string }) {
  const query = `bbox=${formatBboxParam(bbox)}`
  return graphId ? `${query}&graph_id=${encodeURIComponent(graphId)}` : query
}

/** Stop colour per graph: the legend's (`CoverageEntry.color`). */
export function getStopColors(coverage: CoverageEntry[]): Record<string, string> {
  return Object.fromEntries(coverage.map((entry) => [entry.feedId, entry.color]))
}

/**
 * Flat (MapLibre keeps feature properties as scalars) and complete: a
 * rendered feature turns back into its `MapStop` with `toMapStop`.
 */
export interface NetworkStopProperties {
  stopId: string
  name: string
  feedId: string
  lat: number
  lon: number
  color: string
}

/** The stops as GeoJSON points, coloured as their network in the legend. */
export function toNetworkStopFeatures({
  stops,
  colors = {},
}: {
  stops: MapStop[]
  colors?: Record<string, string>
}): FeatureCollection<Point, NetworkStopProperties> {
  const features = stops.map(
    (stop): Feature<Point, NetworkStopProperties> => ({
      type: 'Feature',
      geometry: { type: 'Point', coordinates: [stop.lon, stop.lat] },
      properties: {
        stopId: stop.stop_id,
        name: stop.name,
        feedId: stop.feed_id,
        lat: stop.lat,
        lon: stop.lon,
        color: colors[stop.feed_id] ?? getNetworkColor(stop.feed_id) ?? FALLBACK_STOP_COLOR,
      },
    }),
  )
  return { type: 'FeatureCollection', features }
}

/** The stop behind a rendered feature's properties; `null` when they are not a network stop's. */
export function toMapStop(properties: object | null | undefined): MapStop | null {
  if (!properties) return null
  const { stopId, name, feedId, lat, lon } = properties as Partial<Record<keyof NetworkStopProperties, unknown>>
  if (typeof stopId !== 'string' || typeof feedId !== 'string') return null
  if (typeof lat !== 'number' || typeof lon !== 'number' || !Number.isFinite(lat) || !Number.isFinite(lon)) return null
  return { stop_id: stopId, name: typeof name === 'string' ? name : '', lat, lon, feed_id: feedId }
}

/** `ACTV` for the known graphs, else the feed id. */
export function getStopOperator(stop: Pick<MapStop, 'feed_id'>) {
  return getOperatorName({ feedId: stop.feed_id }) ?? stop.feed_id
}

/**
 * The networks whose stops are drawn: none with the master switch off, else
 * every legend network not switched off on its own.
 */
export function getVisibleStopFeeds({
  feedIds,
  isStopsVisible,
  hiddenFeedIds,
}: {
  feedIds: string[]
  isStopsVisible: boolean
  hiddenFeedIds: string[]
}) {
  if (!isStopsVisible) return []
  return feedIds.filter((feedId) => !hiddenFeedIds.includes(feedId))
}

/** The per-network switches after one of them changes. */
export function toggleHiddenFeed({ hiddenFeedIds, feedId, isVisible }: { hiddenFeedIds: string[]; feedId: string; isVisible: boolean }) {
  const others = hiddenFeedIds.filter((id) => id !== feedId)
  return isVisible ? others : [...others, feedId]
}

/** MapLibre filter keeping the stops of the visible networks (`feedId` property). */
export function toStopFeedFilter(visibleFeedIds: string[]): ['in', ['get', 'feedId'], ['literal', string[]]] {
  return ['in', ['get', 'feedId'], ['literal', visibleFeedIds]]
}
