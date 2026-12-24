import { afterEach, expect, it, vi } from 'vitest'
import type { OwnVehicleUses } from '../api/contract.ts'
import { loadOwnVehicle, saveOwnVehicle, toOwnVehicle, type OwnVehicleChoice } from './own-vehicle-choice.ts'

const ownVehicles: OwnVehicleUses[] = [
  { mode: 'bicycle', uses: ['whole_way', 'park', 'on_board'] },
  { mode: 'car', uses: ['park'] },
]
const parked = { mode: 'bicycle' as const, lat: 45.4822, lon: 12.2311, label: 'Bici Park Mestre', parking_id: 'way/88291078' }
const bicycle: OwnVehicleChoice = { mode: 'bicycle', uses: [], maxRideS: null, includeUnknown: true, parked, isParked: false }
const toRequest = (choice: Partial<OwnVehicleChoice>) => toOwnVehicle({ choice: { ...bicycle, ...choice }, ownVehicles })

afterEach(() => vi.unstubAllGlobals())

it('asks only for what the core can do with the vehicle, and where it is', () => {
  expect(toRequest({})).toEqual({ mode: 'bicycle', uses: ['whole_way', 'park', 'on_board'], include_unknown: true })
  expect(toRequest({ uses: ['park'], maxRideS: 600 })).toEqual({ mode: 'bicycle', uses: ['park'], max_ride_s: 600, include_unknown: false })
  // What was chosen for the bicycle, and its place, are not for the car.
  expect(toRequest({ mode: 'car', uses: ['on_board'], isParked: true })).toEqual({ mode: 'car', uses: ['park'], include_unknown: false })
  // The core refuses to take on board a bicycle that stands somewhere else.
  expect(toRequest({ uses: ['on_board'], isParked: true })).toEqual({
    mode: 'bicycle',
    uses: ['whole_way', 'park'],
    parked_at: { lat: 45.4822, lon: 12.2311 },
    parking_id: 'way/88291078',
    include_unknown: false,
  })
  expect(toRequest({ mode: 'scooter' })).toBeUndefined()
  expect(toRequest({ mode: null })).toBeUndefined()
})

it('remembers the place only as long as the vehicle stands there, and nothing that cannot be read', () => {
  const stored = new Map<string, string>()
  vi.stubGlobal('localStorage', { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => stored.set(key, value) })
  expect(loadOwnVehicle().mode).toBeNull()
  saveOwnVehicle({ ...bicycle, isParked: true })
  expect(loadOwnVehicle()).toEqual({ ...bicycle, isParked: true })
  saveOwnVehicle(bicycle)
  expect([...stored.values()].join()).not.toContain('45.48')
  expect(loadOwnVehicle()).toEqual({ ...bicycle, parked: null })
  for (const broken of ['{"mo', '[]', '{"mode":"boat","uses":"all","maxRideS":7,"parked":{"mode":"car"}}']) {
    for (const key of stored.keys()) stored.set(key, broken)
    expect(loadOwnVehicle()).toEqual({ mode: null, uses: [], maxRideS: null, includeUnknown: false, parked: null, isParked: false })
  }
})
