import { useEffect, type Dispatch, type SetStateAction } from 'react'
import { geocoder } from '../api/geocoder.ts'
import { nameEndpoint, type Endpoint, type EndpointPair } from '../lib/endpoints.ts'

/** Names the points chosen on the map after the address next to them, once the geocoder has it; a search goes on undisturbed. */
export function useAddressNames({ origin, destination }: EndpointPair, setEndpoints: Dispatch<SetStateAction<EndpointPair>>) {
  useAddressName(origin, setEndpoints)
  useAddressName(destination, setEndpoints)
}

function useAddressName(endpoint: Endpoint | null, setEndpoints: Dispatch<SetStateAction<EndpointPair>>) {
  const point = endpoint?.isNamed === false ? endpoint.point : null
  useEffect(() => {
    if (!geocoder || !point) return
    const controller = new AbortController()
    geocoder.findNearest({ point, signal: controller.signal }).then(
      (address) => {
        if (address && !controller.signal.aborted) setEndpoints((pair) => nameEndpoint({ pair, point, address }))
      },
      () => {
        // The point keeps its coordinates.
      },
    )
    return () => controller.abort()
  }, [point, setEndpoints])
}
