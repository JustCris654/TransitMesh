import { haversineMetres } from '../../lib/geo.ts'
import type { LatLon, OwnVehicleMode, Parking, Place } from '../contract.ts'

/** Places to leave a vehicle near the stations of the mock network: invented, but for Mestre those of the contract. */

const NOTHING_KNOWN = { parking_id: null, covered: null, supervised: null, fee: null, capacity: null, opening_hours: null }

/** A place with what is `known` of it. */
export function toPlace(name: string, { lat, lon }: LatLon, known: Partial<Place> = {}): Place {
  return { name, lat, lon, stop_id: known.stop_id ?? null, feed_id: known.feed_id ?? null, station_id: known.station_id ?? null, parking: known.parking ?? null }
}

function toParkingPlace([name, lat, lon]: [string, number, number], parking: Partial<Parking> & Pick<Parking, 'kind'>) {
  return toPlace(name, { lat, lon }, { parking: { ...NOTHING_KNOWN, ...parking } })
}

/** Padova and Treviso have none for bicycles. */
const PARKING_PLACES: Place[] = [
  toParkingPlace(['Bici Park Mestre', 45.4822, 12.2311], { parking_id: 'way/88291078', kind: 'bicycle_parking', covered: true, fee: true, capacity: 807, opening_hours: 'Mo-Sa 06:00-23:00' }),
  toParkingPlace(['Parcheggio Stazione', 45.4812, 12.2302], { parking_id: 'way/1', kind: 'park_and_ride', covered: false, supervised: false, fee: true, capacity: 420 }),
  toParkingPlace(['', 45.6589, 12.2478], { parking_id: 'way/2', kind: 'car_park' }),
]

const MAX_WALK_M = 500

/** Where the vehicle can be left near a station. As in the core, a bicycle or a kick scooter also where no place is known. */
export function findParkingPlace({ mode, station }: { mode: OwnVehicleMode; station: Place }): Place | null {
  const found = PARKING_PLACES.find((place) => (place.parking?.kind === 'bicycle_parking') === (mode !== 'car') && haversineMetres(place, station) <= MAX_WALK_M)
  if (found || mode === 'car') return found ?? null
  return { ...station, parking: { ...NOTHING_KNOWN, kind: 'none_known' } }
}

/** Where the vehicle waits, with what is known of that place. */
export function toParkedPlace({ at, parkingId }: { at: LatLon; parkingId: string | undefined }): Place {
  const known = PARKING_PLACES.find(({ parking }) => parking?.parking_id === parkingId)
  return toPlace(known?.name ?? '', at, { parking: known?.parking })
}
