import { wait } from './client.ts'
import { readApiConfig, type ApiConfig } from './config.ts'
import type { Bbox, LatLon } from './contract.ts'
import { createApiError } from './errors.ts'

export type AddressKind = 'address' | 'place' | 'town'

/** An address, a street, a place or a town. */
export interface FoundAddress extends LatLon {
  kind: AddressKind
  name: string
  /** Where it is: `Mestre (VE)`. */
  town: string | null
  /** The house number that was typed is not known: this is only its street. */
  isStreetOnly: boolean
}

export interface Geocoder {
  /** What a text that is still being typed can mean inside `area`, the best first; `near` counts, and is sent rounded to about 1 km. */
  search: (options: { text: string; near: LatLon | null; area: Bbox | null; limit: number; signal: AbortSignal }) => Promise<FoundAddress[]>
  /** The address or street nearest to a point, which can be far. */
  findNearest: (options: { point: LatLon; signal: AbortSignal }) => Promise<FoundAddress | null>
}

const TIMEOUT_MS = 5000
/** Of a `Bbox`, in its order. */
const SIDES = ['min_lon', 'min_lat', 'max_lon', 'max_lat']

/**
 * Client of a Pelias geocoder, the only module that knows its answers; `null`
 * when none is configured. With `config.isMockEnabled` the calls are answered by
 * the fixture in `./mock/`.
 */
export function createGeocoder(config: ApiConfig): Geocoder | null {
  if (config.isMockEnabled) return createMockGeocoder(config)
  if (!config.geocoderUrl) return null

  async function fetchAddresses(call: string, params: Record<string, string>, signal: AbortSignal) {
    try {
      const response = await fetch(`${config.geocoderUrl}/v1/${call}?${new URLSearchParams(params)}`, {
        signal: AbortSignal.any([signal, AbortSignal.timeout(TIMEOUT_MS)]),
        // The address of the call holds what was typed: it must not stay in the cache on the disk.
        cache: 'no-store',
      })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const { features } = await response.json()
      return (features as unknown[]).flatMap((feature) => toFoundAddress(feature) ?? [])
    } catch (error) {
      if (signal.aborted) throw error
      throw createApiError({ code: 'network', message: 'no usable answer from the geocoder' })
    }
  }

  return {
    search: ({ text, near, area, limit, signal }) => {
      const focus = near && { 'focus.point.lat': near.lat.toFixed(2), 'focus.point.lon': near.lon.toFixed(2) }
      const bounds = area?.map((side, index) => [`boundary.rect.${SIDES[index]}`, String(side)]) ?? []
      return fetchAddresses('autocomplete', { text, size: String(limit), ...focus, ...Object.fromEntries(bounds) }, signal)
    },
    findNearest: async ({ point, signal }) => {
      const params = { 'point.lat': String(point.lat), 'point.lon': String(point.lon), layers: 'address,street', size: '1' }
      const [nearest] = await fetchAddresses('reverse', params, signal)
      return nearest ?? null
    },
  }
}

function createMockGeocoder({ mockLatencyMs }: ApiConfig): Geocoder {
  const ms = Math.min(mockLatencyMs, 150)
  return {
    search: async ({ signal, ...request }) => {
      const mock = await import('./mock/mock-geocoder.ts')
      await wait({ ms, signal })
      return mock.searchMockAddresses(request)
    },
    findNearest: async ({ point, signal }) => {
      const mock = await import('./mock/mock-geocoder.ts')
      await wait({ ms, signal })
      return mock.findNearestMockAddress(point)
    },
  }
}

/** Nobody travels to the middle of Veneto. */
const TOO_LARGE = ['country', 'macroregion', 'region', 'county']

/** `null` without a name or a position on the Earth: the map does not take another one. */
function toFoundAddress(feature: any): FoundAddress | null {
  const { geometry, properties } = feature ?? {}
  const [lon, lat] = Array.isArray(geometry?.coordinates) ? geometry.coordinates : []
  const name = toText(properties?.name)
  if (!name || !isWithin(lat, 90) || !isWithin(lon, 180)) return null
  const { layer, match_type: matchType } = properties
  if (TOO_LARGE.includes(layer)) return null
  const kind = layer === 'address' || layer === 'street' ? 'address' : layer === 'venue' ? 'place' : 'town'
  // A town is its own locality: the municipality says which `Rovereto` it is.
  const town = (kind !== 'town' && toText(properties.locality)) || toText(properties.localadmin) || toText(properties.locality)
  const province = toText(properties.region_a)
  return {
    lat,
    lon,
    kind,
    name,
    town: town && province ? `${town} (${province})` : town,
    isStreetOnly: layer === 'street' && matchType === 'fallback',
  }
}

function toText(value: unknown) {
  return typeof value === 'string' && value.trim() ? value.trim() : null
}

function isWithin(value: unknown, limit: number) {
  return typeof value === 'number' && Math.abs(value) <= limit
}

export const geocoder = createGeocoder(readApiConfig(import.meta.env))
