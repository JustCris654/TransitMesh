import type { Bbox, LatLon } from '../api/contract.ts'

const EARTH_RADIUS_M = 6_371_008.8

/** Great-circle distance in metres. */
export function haversineMetres(a: LatLon, b: LatLon) {
  const toRad = (deg: number) => (deg * Math.PI) / 180
  const dLat = toRad(b.lat - a.lat)
  const dLon = toRad(b.lon - a.lon)
  const h = Math.sin(dLat / 2) ** 2 + Math.cos(toRad(a.lat)) * Math.cos(toRad(b.lat)) * Math.sin(dLon / 2) ** 2
  return 2 * EARTH_RADIUS_M * Math.asin(Math.min(1, Math.sqrt(h)))
}

/** Degrees clockwise from north, exact enough within a town. */
export function getBearing(from: LatLon, to: LatLon) {
  const east = (to.lon - from.lon) * Math.cos((from.lat * Math.PI) / 180)
  return ((Math.atan2(east, to.lat - from.lat) * 180) / Math.PI + 360) % 360
}

/** Length in metres of GeoJSON `[lon, lat]` coordinates. */
export function lineLengthMetres(coordinates: [number, number][]) {
  let total = 0
  for (let i = 1; i < coordinates.length; i++)
    total += haversineMetres(toLatLon(coordinates[i - 1]), toLatLon(coordinates[i]))
  return total
}

/** Bbox of GeoJSON `[lon, lat]` coordinates, `null` when empty. */
export function boundsOfCoordinates(coordinates: [number, number][]): Bbox | null {
  if (coordinates.length === 0) return null
  const bbox: Bbox = [Infinity, Infinity, -Infinity, -Infinity]
  for (const [lon, lat] of coordinates) {
    bbox[0] = Math.min(bbox[0], lon)
    bbox[1] = Math.min(bbox[1], lat)
    bbox[2] = Math.max(bbox[2], lon)
    bbox[3] = Math.max(bbox[3], lat)
  }
  return bbox
}

export function isInsideBbox({ point, bbox }: { point: LatLon; bbox: Bbox }) {
  return point.lon >= bbox[0] && point.lat >= bbox[1] && point.lon <= bbox[2] && point.lat <= bbox[3]
}

/** Decodes an encoded polyline (precision 5) into GeoJSON `[lon, lat]` coordinates. */
export function decodePolyline(points: string): [number, number][] {
  const coordinates: [number, number][] = []
  let index = 0
  let lat = 0
  let lon = 0
  const nextDelta = () => {
    let bits = 0
    let shift = 0
    let chunk: number
    do {
      chunk = points.charCodeAt(index++) - 63
      bits |= (chunk & 0x1f) << shift
      shift += 5
    } while (chunk >= 0x20)
    return bits & 1 ? ~(bits >> 1) : bits >> 1
  }
  while (index < points.length) {
    lat += nextDelta()
    lon += nextDelta()
    coordinates.push([lon / 1e5, lat / 1e5])
  }
  return coordinates
}

export function toLatLon([lon, lat]: [number, number]): LatLon {
  return { lat, lon }
}

export function toLonLat(point: LatLon): [number, number] {
  return [point.lon, point.lat]
}
