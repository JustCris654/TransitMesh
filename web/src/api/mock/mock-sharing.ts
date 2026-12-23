import { haversineMetres } from '../../lib/geo.ts'
import type { LatLon, RentalVehicle, SharingMode } from '../contract.ts'

/**
 * Shared vehicles around Mestre and Treviso, all invented: one system with
 * stations, two without, and a car sharing with both and no links.
 */

export interface MockStation extends LatLon {
  system_id: string
  station_id: string
  name: string
  /** What stands here now. */
  counts: Partial<Record<SharingMode, number>>
  free_docks: number | null
  is_renting: boolean
  is_returning: boolean
}

export interface MockVehicle extends LatLon {
  rental: RentalVehicle
}

interface MockSystem {
  system_id: string
  name: string
  /** What it rents, with the details of one vehicle of each kind. */
  kinds: Partial<Record<SharingMode, Pick<RentalVehicle, 'type_name' | 'motorized' | 'price'>>>
  hasLinks: boolean
}

const BICI: MockSystem = {
  system_id: 'bici-in-comune',
  name: 'Bici in Comune',
  kinds: {
    bicycle: { type_name: 'Bici da città', motorized: false, price: '30 min gratis, poi 0,80 € ogni 30 min' },
  },
  hasLinks: true,
}

const SAETTA: MockSystem = {
  system_id: 'saetta',
  name: 'Saetta',
  kinds: {
    scooter: { type_name: 'Monopattino S2', motorized: true, price: '1 € + 0,25 €/min' },
    bicycle: { type_name: 'E-bike', motorized: true, price: '1 € + 0,29 €/min' },
  },
  hasLinks: true,
}

const RONZINO: MockSystem = {
  system_id: 'ronzino',
  name: 'Ronzino',
  kinds: { moped: { type_name: 'Scooter elettrico, 2 posti', motorized: true, price: '0,33 €/min' } },
  hasLinks: true,
}

/** Says neither price nor links, like many small systems. */
const AUTO: MockSystem = {
  system_id: 'auto-insieme',
  name: 'Auto Insieme',
  kinds: { car: { type_name: null, motorized: true, price: null } },
  hasLinks: false,
}

export const MOCK_SYSTEMS: MockSystem[] = [AUTO, BICI, RONZINO, SAETTA]

const toStation = (
  system: MockSystem,
  [station_id, name, lat, lon]: [string, string, number, number],
  counts: MockStation['counts'],
  overrides: Partial<MockStation> = {},
): MockStation => ({ system_id: system.system_id, station_id, name, lat, lon, counts, free_docks: 8, is_renting: true, is_returning: true, ...overrides })

export const MOCK_STATIONS: MockStation[] = [
  toStation(BICI, ['01', 'Stazione FS Mestre', 45.48285, 12.23305], { bicycle: 9 }, { free_docks: 3 }),
  toStation(BICI, ['02', 'Piazza Ferretto', 45.49125, 12.24225], { bicycle: 5 }),
  toStation(BICI, ['03', 'Piazzale Candiani', 45.4936, 12.24055], { bicycle: 0 }, { free_docks: 14 }),
  toStation(BICI, ['04', 'Piazza Barche', 45.49095, 12.24705], { bicycle: 2 }, { free_docks: 0 }),
  toStation(BICI, ['05', 'Via Piave', 45.4868, 12.2357], { bicycle: 4 }),
  toStation(BICI, ['06', 'Corso del Popolo', 45.4861, 12.2436], { bicycle: 7 }, { free_docks: 5 }),
  toStation(BICI, ['07', 'Parco San Giuliano', 45.4728, 12.2737], { bicycle: 6 }),
  toStation(BICI, ['08', 'Forte Marghera', 45.4767, 12.2607], { bicycle: 3 }, { is_renting: false }),
  toStation(BICI, ['21', 'Stazione FS Treviso', 45.66015, 12.2455], { bicycle: 8 }),
  toStation(BICI, ['22', 'Piazza dei Signori', 45.66545, 12.24505], { bicycle: 1 }, { free_docks: 11 }),
  toStation(AUTO, ['p1', 'Parcheggio Cappuccina', 45.4858, 12.2392], { car: 2 }, { free_docks: null }),
  toStation(AUTO, ['p2', 'Parcheggio Piazzale Leonardo da Vinci', 45.4951, 12.2394], { car: 1 }, { free_docks: null }),
]

export const MOCK_VEHICLES: MockVehicle[] = [
  ...scatter({ system: SAETTA, mode: 'scooter', count: 130, seed: 11 }),
  ...scatter({ system: SAETTA, mode: 'bicycle', count: 45, seed: 23 }),
  ...scatter({ system: RONZINO, mode: 'moped', count: 40, seed: 37 }),
  ...scatter({ system: AUTO, mode: 'car', count: 14, seed: 53 }),
]

/** `count` vehicles around the centre of Mestre, denser in the middle; the same ones at every call. */
function scatter({ system, mode, count, seed }: { system: MockSystem; mode: SharingMode; count: number; seed: number }): MockVehicle[] {
  let state = seed
  // Park and Miller's generator: enough to look random.
  const random = () => (state = (state * 48271) % 2147483647) / 2147483647
  return Array.from({ length: count }, (_, index) => {
    const distance = 0.022 * random() * random()
    const angle = 2 * Math.PI * random()
    const vehicleId = `${system.system_id}-${mode}-${index + 1}`
    return {
      lat: 45.4885 + distance * Math.sin(angle),
      lon: 12.2415 + 1.4 * distance * Math.cos(angle),
      rental: toRental({ system, mode, vehicleId, rangeM: 2000 + 500 * Math.floor(random() * (mode === 'scooter' ? 50 : 120)) }),
    }
  })
}

function toRental({ system, mode, vehicleId, rangeM }: { system: MockSystem; mode: SharingMode; vehicleId: string | null; rangeM: number | null }): RentalVehicle {
  const kind = system.kinds[mode]
  const url = `https://example.org/${system.system_id}`
  const query = vehicleId ? `?mezzo=${vehicleId}` : ''
  return {
    system_id: system.system_id,
    system_name: system.name,
    mode,
    vehicle_id: vehicleId,
    type_name: kind?.type_name ?? null,
    motorized: kind?.motorized ?? false,
    range_m: kind?.motorized ? rangeM : null,
    android_url: system.hasLinks ? `${url}/android${query}` : null,
    ios_url: system.hasLinks ? `${url}/ios${query}` : null,
    web_url: system.hasLinks ? url : null,
    price: kind?.price ?? null,
  }
}

const NEAR_STATION_M = 400

export interface MockRental {
  rental: RentalVehicle
  pickUp: LatLon & { station: MockStation | null }
  /** `null`: the vehicle is left at the destination. */
  dropOff: MockStation | null
}

/** A `mode` vehicle for a ride from `from` to `to`: at a station when one is near, else the nearest in the street. */
export function findMockRental({ mode, from, to }: { mode: SharingMode; from: LatLon; to: LatLon }): MockRental | null {
  const stations = MOCK_STATIONS.filter((station) => station.is_renting && (station.counts[mode] ?? 0) > 0)
  const station = nearest(stations, from)
  const vehicle = nearest(MOCK_VEHICLES.filter(({ rental }) => rental.mode === mode), from)
  if (!station || (vehicle && haversineMetres(station, from) > NEAR_STATION_M)) return vehicle && { rental: vehicle.rental, pickUp: { lat: vehicle.lat, lon: vehicle.lon, station: null }, dropOff: null }
  const returns = MOCK_STATIONS.filter(
    ({ system_id, station_id, is_returning, free_docks }) =>
      system_id === station.system_id && station_id !== station.station_id && is_returning && free_docks !== 0,
  )
  const dropOff = nearest(returns, to)
  const system = MOCK_SYSTEMS.find(({ system_id }) => system_id === station.system_id)
  if (!dropOff || !system) return null
  return { rental: toRental({ system, mode, vehicleId: null, rangeM: null }), pickUp: { lat: station.lat, lon: station.lon, station }, dropOff }
}

function nearest<T extends LatLon>(points: T[], target: LatLon): T | null {
  let best: T | null = null
  for (const point of points) if (!best || haversineMetres(point, target) < haversineMetres(best, target)) best = point
  return best
}
