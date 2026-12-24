import type { LatLon, MapStop, StopPlace, StopRef } from '../api/contract.ts'
import type { FoundAddress } from '../api/geocoder.ts'
import { formatPoint } from './format.ts'
import { haversineMetres } from './geo.ts'
import { getStopOperator } from './network-stops.ts'

export type EndpointRole = 'origin' | 'destination'

export interface Endpoint {
  point: LatLon
  label: string
  /** Shown next to the label, e.g. coordinates or a full place name. */
  detail: string
  /** `true` when `label` names a place, `false` for a bare map point. */
  isNamed: boolean
  /** Set when a stop or a station was chosen: any of its stops is the end, and not only `point`. */
  place?: StopRef
}

/** A named place of a sample trip (`sample-trips.ts`). */
export interface SamplePlace {
  id: string
  label: string
  detail: string
  point: LatLon
}

/** `[min_lon, min_lat, max_lon, max_lat]` framing Mestre and Venezia at startup. */
export const TEST_AREA_BBOX: [number, number, number, number] = [12.205, 45.43, 12.345, 45.505]

export interface EndpointPair {
  origin: Endpoint | null
  destination: Endpoint | null
}

/** Endpoint created by a map click or drag. */
export function toMapEndpoint(point: LatLon): Endpoint {
  return { point, label: 'Punto scelto', detail: formatPoint(point), isNamed: false }
}

export function toSampleEndpoint(place: SamplePlace): Endpoint {
  return { point: place.point, label: place.label, detail: place.detail, isNamed: true }
}

/** Endpoint set from a network stop of the map: `MESTRE CENTRO A1`, `ACTV · 6027`. */
export function toStopEndpoint(stop: MapStop): Endpoint {
  return {
    point: { lat: stop.lat, lon: stop.lon },
    label: stop.name.trim() || `Fermata ${stop.stop_id}`,
    detail: `${getStopOperator(stop)} · ${stop.stop_id}`,
    isNamed: true,
    place: toStopRef(stop),
  }
}

/** Endpoint found by name: `VENEZIA MESTRE`, `Venezia · Trenitalia`. */
export function toPlaceEndpoint(place: StopPlace): Endpoint {
  return { point: { lat: place.lat, lon: place.lon }, label: place.name, detail: formatPlaceDetail(place), isNamed: true, place: toStopRef(place.stops[0]) }
}

function toStopRef({ feed_id, stop_id }: MapStop): StopRef {
  return { feed_id, stop_id }
}

/** `Venezia · ACTV, Trenitalia`: the town of a place, as many have the same name, and who stops there. */
export function formatPlaceDetail({ locality, stops }: StopPlace) {
  const operators = [...new Set(stops.map(getStopOperator))].join(', ')
  return locality ? `${locality} · ${operators}` : operators
}

/** Endpoint found by the geocoder: `Via Piave 12`, `Mestre (VE)`. */
export function toAddressEndpoint({ lat, lon, name, town, isStreetOnly }: FoundAddress): Endpoint {
  const detail = [town, isStreetOnly && 'senza numero civico'].filter(Boolean).join(' · ')
  return { point: { lat, lon }, label: name, detail, isNamed: true }
}

/** An address farther than this is not where the point is. */
const MAX_NAME_DISTANCE_M = 50

/** Gives `point` the name of the address next to it: neither the point nor the other endpoint changes. */
export function nameEndpoint({ pair, point, address }: { pair: EndpointPair; point: LatLon; address: FoundAddress }): EndpointPair {
  if (haversineMetres(point, address) > MAX_NAME_DISTANCE_M) return pair
  const name = (endpoint: Endpoint | null) => (endpoint?.point === point ? { ...toAddressEndpoint(address), point } : endpoint)
  return { origin: name(pair.origin), destination: name(pair.destination) }
}

/** Which slot the next map click fills. */
export function getNextRole({ origin, destination }: EndpointPair): EndpointRole {
  if (!origin) return 'origin'
  if (!destination) return 'destination'
  return 'origin'
}

/**
 * Sets exactly `role`, whatever is already set: a dragged pin, the
 * «Parti da qui» / «Arriva qui» of a stop popup or of the map's right-click menu.
 */
export function setEndpoint({ pair, role, endpoint }: { pair: EndpointPair; role: EndpointRole; endpoint: Endpoint }): EndpointPair {
  return { ...pair, [role]: endpoint }
}

/**
 * Fills the next empty slot; when both are set, starts a new pair from the
 * origin (so "click, click" always means origin then destination).
 */
export function assignNextEndpoint({ pair, endpoint }: { pair: EndpointPair; endpoint: Endpoint }): EndpointPair {
  if (!pair.origin) return { ...pair, origin: endpoint }
  if (!pair.destination) return { ...pair, destination: endpoint }
  return { origin: endpoint, destination: null }
}
