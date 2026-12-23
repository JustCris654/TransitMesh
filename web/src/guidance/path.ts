import type { LatLon } from '../api/contract.ts'
import { haversineMetres, toLatLon } from '../lib/geo.ts'

type Coordinates = [number, number][]

/** A line on the map with the distance of each of its points from the start. */
export interface Path {
  points: Coordinates
  alongM: number[]
}

export interface Projection {
  /** Distance from the start of the path. */
  alongM: number
  /** Distance from the path. */
  besideM: number
}

/** A stop this close to the line is on it, and the line comes back to another one only later. */
const STOP_BESIDE_M = 60
const STOP_AGAIN_M = 150

/** Parts of a line whose distances from a point differ by less than this are about as near: the two directions of a road. */
const SAME_ROAD_M = 20
/** Closer than this along the line, they are one part. */
const SAME_PART_M = 100

const METRES_PER_DEGREE = 111_195

export function toPath(points: Coordinates): Path {
  const alongM = [0]
  for (let i = 1; i < points.length; i++) alongM.push(alongM[i - 1] + haversineMetres(toLatLon(points[i - 1]), toLatLon(points[i])))
  return { points, alongM }
}

export function getLength(path: Path) {
  return path.alongM[path.alongM.length - 1]
}

/** Where the part of `path` between `fromM` and `toM` passes a point, in order: more than once on a road that the line uses twice. */
export function listPasses({ path, point, fromM = 0, toM = Infinity }: { path: Path; point: LatLon; fromM?: number; toM?: number }): Projection[] {
  const found: Projection[] = []
  for (let i = 1; i < path.points.length; i++) {
    if (path.alongM[i] < fromM) continue
    if (path.alongM[i - 1] > toM) break
    found.push(projectOnSegment({ path, index: i, point, fromM, toM }))
  }
  const nearestM = found.reduce((least, { besideM }) => Math.min(least, besideM), Infinity)
  const passes: Projection[] = []
  for (const part of found) {
    if (part.besideM > nearestM + SAME_ROAD_M) continue
    const last = passes[passes.length - 1]
    if (!last || part.alongM - last.alongM > SAME_PART_M) passes.push(part)
    else if (part.besideM < last.besideM) passes[passes.length - 1] = part
  }
  return passes
}

/** The nearest point of the part of `path` between `fromM` and `toM`; on a road used twice the pass closest to `nearM`, if given. */
export function projectOn({ nearM, ...part }: { path: Path; point: LatLon; fromM?: number; toM?: number; nearM?: number }): Projection {
  const passes = listPasses(part)
  if (passes.length === 0) return { alongM: part.fromM ?? 0, besideM: Infinity }
  const getCost = ({ alongM, besideM }: Projection) => (nearM === undefined ? besideM : Math.abs(alongM - nearM))
  return passes.reduce((best, pass) => (getCost(pass) < getCost(best) ? pass : best))
}

/** Where the stops of a trip are on its line. A stop can come twice: each one is looked for after the one before it. */
export function placeStops({ path, stops }: { path: Path; stops: LatLon[] }): number[] {
  let fromM = 0
  return stops.map((stop) => {
    let best: Projection = { alongM: fromM, besideM: Infinity }
    for (let i = 1; i < path.points.length; i++) {
      if (path.alongM[i] < fromM) continue
      if (best.besideM <= STOP_BESIDE_M && path.alongM[i - 1] > best.alongM + STOP_AGAIN_M) break
      const found = projectOnSegment({ path, index: i, point: stop, fromM, toM: Infinity })
      if (found.besideM < best.besideM) best = found
    }
    fromM = best.alongM
    return best.alongM
  })
}

export function getPointAt({ path, alongM }: { path: Path; alongM: number }): [number, number] {
  const { points } = path
  const end = path.alongM.findIndex((value) => value >= alongM)
  if (end === 0) return points[0]
  if (end < 0) return points[points.length - 1]
  const share = (alongM - path.alongM[end - 1]) / (path.alongM[end] - path.alongM[end - 1])
  return [0, 1].map((axis) => points[end - 1][axis] + (points[end][axis] - points[end - 1][axis]) * share) as [number, number]
}

/** The part of `path` between two distances from its start. */
export function slicePath({ path, fromM, toM }: { path: Path; fromM: number; toM: number }): Coordinates {
  if (toM <= fromM) return []
  const between = path.points.filter((_, index) => path.alongM[index] > fromM && path.alongM[index] < toM)
  return [getPointAt({ path, alongM: fromM }), ...between, getPointAt({ path, alongM: toM })]
}

/** On a plane around `point`, which is exact enough for one street. */
function projectOnSegment({ path, index, point, fromM, toM }: { path: Path; index: number; point: LatLon; fromM: number; toM: number }): Projection {
  const scale = Math.cos((point.lat * Math.PI) / 180)
  const toPlane = ([lon, lat]: [number, number]) => [(lon - point.lon) * METRES_PER_DEGREE * scale, (lat - point.lat) * METRES_PER_DEGREE]
  const [ax, ay] = toPlane(path.points[index - 1])
  const [bx, by] = toPlane(path.points[index])
  const startM = path.alongM[index - 1]
  const lengthM = path.alongM[index] - startM
  const squared = (bx - ax) ** 2 + (by - ay) ** 2
  const nearest = squared === 0 ? 0 : -(ax * (bx - ax) + ay * (by - ay)) / squared
  const limit = (value: number) => (lengthM === 0 ? 0 : Math.min(1, Math.max(0, value)))
  const share = Math.min(limit((toM - startM) / lengthM), Math.max(limit((fromM - startM) / lengthM), limit(nearest)))
  return { alongM: startM + share * lengthM, besideM: Math.hypot(ax + (bx - ax) * share, ay + (by - ay) * share) }
}
