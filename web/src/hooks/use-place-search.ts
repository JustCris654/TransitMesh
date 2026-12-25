import { useEffect, useState } from 'react'
import { apiClient } from '../api/client.ts'
import type { Bbox, LatLon } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'
import { geocoder, type Geocoder } from '../api/geocoder.ts'
import { toAddressEndpoint, toPlaceEndpoint } from '../lib/endpoints.ts'
import { haversineMetres } from '../lib/geo.ts'
import type { FoundPlace, PlaceSearch, PlaceSearches } from '../lib/place-search.ts'

export interface SearchScope {
  /** Where the map is: of places alike the nearest one comes first. */
  near: LatLon | null
  /** Where a journey can be planned: no address outside it is of use. */
  area: Bbox | null
}

type Find = (options: SearchScope & { text: string; signal: AbortSignal }) => Promise<FoundPlace[]>

export const MIN_LETTERS = 2
/** Wait for a pause in the typing. */
const SETTLE_MS = 180
/** With a section of its own, a source shows the first ones and the others on request. */
const MAX_PLACES = geocoder ? 10 : 8

const findStops: Find = async ({ text, near, signal }) => {
  const places = await apiClient.searchStops({ query: text, near, limit: MAX_PLACES, signal })
  return places.map((place) => ({ endpoint: toPlaceEndpoint(place), modes: place.modes, kind: null, distanceM: null }))
}

const findAddresses = geocoder && withGeocoder(geocoder)

function withGeocoder({ search }: Geocoder): Find {
  return async ({ text, near, area, signal }) => {
    const addresses = await search({ text, near, area, limit: MAX_PLACES, signal })
    return addresses.map((address) => {
      // Two shops of a chain in the same town: only the distance tells them apart.
      const isAlike = addresses.some((other) => other !== address && other.name === address.name && other.town === address.town)
      return { endpoint: toAddressEndpoint(address), modes: [], kind: address.kind, distanceM: near && isAlike ? haversineMetres(near, address) : null }
    })
  }
}

/** What matches the text of a field: stations and stops and, with a geocoder, addresses and places. Neither waits for the other. */
export function usePlaceSearch({ query, getScope }: { query: string; getScope: () => SearchScope }): PlaceSearches {
  const stops = useSearch({ query, getScope, find: findStops })
  const addresses = useSearch({ query, getScope, find: findAddresses })
  return { stops, addresses: findAddresses && addresses }
}

function useSearch({ query, getScope, find }: { query: string; getScope: () => SearchScope; find: Find | null }) {
  const [search, setSearch] = useState<PlaceSearch>(IDLE)
  const text = query.trim()
  const isLongEnough = text.length >= MIN_LETTERS

  useEffect(() => {
    if (!isLongEnough || !find) return
    const controller = new AbortController()
    const timer = setTimeout(async () => {
      try {
        const places = await find({ text, ...getScope(), signal: controller.signal })
        if (!controller.signal.aborted) setSearch({ status: 'success', query: text, places })
      } catch (error) {
        if (controller.signal.aborted) return
        setSearch({ status: 'error', query: text, isMissing: isApiError(error) && error.code === 'not_found' })
      }
    }, SETTLE_MS)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  }, [text, isLongEnough, getScope, find])

  return isLongEnough ? search : IDLE
}

const IDLE: PlaceSearch = { status: 'idle' }
