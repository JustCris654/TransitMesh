import type { Feature, FeatureCollection, Point } from 'geojson'
import type { FilterSpecification } from 'maplibre-gl'
import type { Bbox, MapStop } from '../api/contract.ts'
import { getNetworkColor, getOperatorName, type CoverageEntry } from './networks.ts'

/**
 * The network stops layer of the map (`ListStopsInBbox`): every stop of the
 * loaded graphs, fetched by viewport and drawn as WebGL circles. Pure helpers only;
 * the MapLibre side is in `components/network-stops-layer.ts`.
 */

/** Below this zoom the layer is hidden and nothing is fetched (a region holds thousands of stops). */
export const STOPS_MIN_ZOOM = 14

export function shouldShowStops(zoom: number) {
  return zoom >= STOPS_MIN_ZOOM
}

/** Share of the view added on each side of a fetch, so short pans need no request. */
const BBOX_PADDING = 0.25

/** Stops of a graph the legend has no colour for. */
export const FALLBACK_STOP_COLOR = '#455A64'

/** The area to ask for: a view and some more on every side, clamped to valid coordinates. */
export function padBbox([minLon, minLat, maxLon, maxLat]: Bbox): Bbox {
  const dLon = (maxLon - minLon) * BBOX_PADDING
  const dLat = (maxLat - minLat) * BBOX_PADDING
  return [Math.max(-180, minLon - dLon), Math.max(-90, minLat - dLat), Math.min(180, maxLon + dLon), Math.min(90, maxLat + dLat)]
}

/** `true` when `inner` lies inside `outer` (bounds included). */
export function containsBbox({ outer, inner }: { outer: Bbox; inner: Bbox }) {
  return inner[0] >= outer[0] && inner[1] >= outer[1] && inner[2] <= outer[2] && inner[3] <= outer[3]
}

/** Stop colour per graph: the legend's (`CoverageEntry.color`). */
export function getStopColors(coverage: CoverageEntry[]): Record<string, string> {
  return Object.fromEntries(coverage.map((entry) => [entry.feedId, entry.color]))
}

/** The whole stop: a rendered feature leads back to it. */
export type NetworkStopProperties = MapStop & { color: string }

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
      properties: { ...stop, color: colors[stop.feed_id] ?? getNetworkColor(stop.feed_id) ?? FALLBACK_STOP_COLOR },
    }),
  )
  return { type: 'FeatureCollection', features }
}

/** MapLibre filter that keeps the stops of the given networks. */
export function toStopFeedFilter(feedIds: string[]): FilterSpecification {
  return ['in', ['get', 'feed_id'], ['literal', feedIds]]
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
