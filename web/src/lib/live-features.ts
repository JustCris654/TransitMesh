import type { Feature, FeatureCollection, Point } from 'geojson'
import type { Mode, SharedVehicle, SharingMode, SharingStation, SharingSystem, TransitRoute, VehiclePosition } from '../api/contract.ts'
import { getLineLabel, resolveLineColors } from './legs.ts'

/** GeoJSON of the live layers. A rendered feature leads back to its data through `key`. */

export interface TransitVehicleProperties {
  key: string
  color: string
  icon: string
  /** `T1`; `''` while the route is unknown. */
  line: string
  /** Degrees; `null` when the feed does not say. */
  bearing: number | null
}

/** The routes of each feed by id, and the mode most of them have. */
export type RouteIndex = Map<string, { byId: Map<string, TransitRoute>; mainMode: Mode }>

export function indexRoutes(routes: TransitRoute[]) {
  const counts = new Map<Mode, number>()
  for (const { mode } of routes) counts.set(mode, (counts.get(mode) ?? 0) + 1)
  const [mainMode = 'bus'] = [...counts].sort((a, b) => b[1] - a[1])[0] ?? []
  return { byId: new Map(routes.map((route) => [route.route_id, route])), mainMode }
}

export function getTransitVehicleKey(vehicle: VehiclePosition) {
  return `${vehicle.feed_id}\u0000${vehicle.vehicle_id}`
}

/** The line a vehicle runs on. Without a route, as for one out of service, it is of the usual kind of its feed. */
export function getVehicleLine({ vehicle, routes }: { vehicle: VehiclePosition; routes: RouteIndex }) {
  const feed = routes.get(vehicle.feed_id)
  const route = (vehicle.route_id !== null && feed?.byId.get(vehicle.route_id)) || null
  return { feedId: vehicle.feed_id, mode: route?.mode ?? feed?.mainMode ?? ('bus' as Mode), route }
}

export function toTransitVehicleFeatures({ vehicles, routes }: { vehicles: VehiclePosition[]; routes: RouteIndex }): FeatureCollection<Point, TransitVehicleProperties> {
  return toCollection(vehicles, (vehicle) => {
    const line = getVehicleLine({ vehicle, routes })
    const { color, textColor } = resolveLineColors(line)
    return {
      key: getTransitVehicleKey(vehicle),
      color,
      icon: `glyph-${parseInt(textColor.slice(1, 3), 16) > 127 ? 'light' : 'dark'}-${line.mode}`,
      line: line.route ? getLineLabel(line) : '',
      bearing: vehicle.bearing,
    }
  })
}

export function toSharedVehicleFeatures(vehicles: SharedVehicle[]): FeatureCollection<Point, { key: number; icon: string }> {
  return toCollection(vehicles, ({ rental }, key) => ({ key, icon: `glyph-light-${rental.mode}` }))
}

export function countAvailable(station: SharingStation) {
  return station.is_renting ? station.vehicles.reduce((sum, { count }) => sum + count, 0) : 0
}

/** What a station is for: what stands there now, else what its system rents. */
export function getStationMode({ station, systems }: { station: SharingStation; systems: SharingSystem[] }): SharingMode {
  return station.vehicles[0]?.mode ?? systems.find((system) => system.system_id === station.system_id)?.modes[0] ?? 'bicycle'
}

export function toSharingStationFeatures({ stations, systems }: { stations: SharingStation[]; systems: SharingSystem[] }): FeatureCollection<Point, { key: number; icon: string; count: string }> {
  return toCollection(stations, (station, key) => {
    const available = countAvailable(station)
    return { key, icon: `station${available > 0 ? '' : '-empty'}-${getStationMode({ station, systems })}`, count: String(available) }
  })
}

function toCollection<T extends { lat: number; lon: number }, P extends object>(points: T[], toProperties: (point: T, index: number) => P): FeatureCollection<Point, P> {
  const features = points.map(
    (point, index): Feature<Point, P> => ({
      type: 'Feature',
      geometry: { type: 'Point', coordinates: [point.lon, point.lat] },
      properties: toProperties(point, index) as P,
    }),
  )
  return { type: 'FeatureCollection', features }
}
