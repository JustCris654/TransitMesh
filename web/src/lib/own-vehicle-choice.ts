import type { LatLon, OwnVehicle, OwnVehicleMode, OwnVehicleUses, VehicleUse } from '../api/contract.ts'
import type { SearchOption } from './search-options.ts'
import { readStored, writeStored } from './storage.ts'

/** What the form asks for with the traveller's own vehicle, and what the browser remembers of it. */

/** In the order of the form. */
export const OWN_VEHICLE_MODES: readonly OwnVehicleMode[] = ['bicycle', 'scooter', 'car']
const VEHICLE_USES: readonly VehicleUse[] = ['whole_way', 'park', 'on_board']

/** Contract bounds and defaults for `OwnVehicle.max_ride_s` (seconds). */
export const MAX_RIDE_MIN_S = 300
export const MAX_RIDE_MAX_S = 3600
export const DEFAULT_MAX_RIDE_S: Record<OwnVehicleMode, number> = { bicycle: 1200, scooter: 900, car: 1800 }

export const MAX_RIDE_OPTIONS: readonly SearchOption[] = [5, 10, 15, 20, 30, 45, 60].map((minutes) => ({ value: minutes * 60, label: `${minutes} min` }))

/** Where the traveller left a vehicle. */
export interface ParkedVehicle extends LatLon {
  mode: OwnVehicleMode
  /** `Bici Park Mestre`, or what kind of place it is. */
  label: string
  parking_id: string | null
}

export interface OwnVehicleChoice {
  mode: OwnVehicleMode | null
  /** `[]`: all that the vehicle has. */
  uses: VehicleUse[]
  /** `null`: the default of the vehicle. */
  maxRideS: number | null
  includeUnknown: boolean
  parked: ParkedVehicle | null
  /** The vehicle still stands there. Else the traveller has it. */
  isParked: boolean
}

const NO_CHOICE: OwnVehicleChoice = { mode: null, uses: [], maxRideS: null, includeUnknown: false, parked: null, isParked: false }

/** The place where the vehicle chosen now stands, `null` when the traveller has it. */
export function getParked({ mode, parked, isParked }: OwnVehicleChoice) {
  return isParked && parked?.mode === mode ? parked : null
}

/** What the core can do with the vehicle, and what of it is chosen: at least one. */
export function getUses({ choice, ownVehicles }: { choice: OwnVehicleChoice; ownVehicles: OwnVehicleUses[] }) {
  const known = ownVehicles.find(({ mode }) => mode === choice.mode)?.uses ?? []
  // A bicycle that stands somewhere else cannot be taken on board.
  const possible = VEHICLE_USES.filter((use) => known.includes(use) && !(use === 'on_board' && getParked(choice)))
  const chosen = possible.filter((use) => choice.uses.includes(use))
  return { possible, chosen: chosen.length > 0 ? chosen : possible }
}

/** `PlanRequest.own_vehicle`. */
export function toOwnVehicle({ choice, ownVehicles }: { choice: OwnVehicleChoice; ownVehicles: OwnVehicleUses[] }): OwnVehicle | undefined {
  const { chosen } = getUses({ choice, ownVehicles })
  if (choice.mode === null || chosen.length === 0) return undefined
  const parked = getParked(choice)
  return {
    mode: choice.mode,
    uses: chosen,
    parked_at: parked ? { lat: parked.lat, lon: parked.lon } : undefined,
    parking_id: parked?.parking_id ?? undefined,
    max_ride_s: choice.maxRideS ?? undefined,
    include_unknown: choice.includeUnknown && chosen.includes('on_board'),
  }
}

const KEY = 'transitmesh.own-vehicle'

/** A place is kept as long as the vehicle stands there. It is only in this browser, and goes to the core only within a search. */
export function saveOwnVehicle(choice: OwnVehicleChoice) {
  writeStored(KEY, JSON.stringify(choice.isParked ? choice : { ...choice, parked: null }))
}

/** The choice of the last visit, without what cannot be read. */
export function loadOwnVehicle(): OwnVehicleChoice {
  const { mode, uses, maxRideS, includeUnknown, parked } = parse(readStored(KEY))
  const isPlace = OWN_VEHICLE_MODES.includes(parked?.mode) && Number.isFinite(parked.lat) && Number.isFinite(parked.lon)
  return {
    mode: OWN_VEHICLE_MODES.includes(mode) ? mode : null,
    uses: VEHICLE_USES.filter((use) => Array.isArray(uses) && uses.includes(use)),
    maxRideS: MAX_RIDE_OPTIONS.some(({ value }) => value === maxRideS) ? maxRideS : null,
    includeUnknown: includeUnknown === true,
    parked: isPlace ? parked : null,
    isParked: isPlace,
  }
}

function parse(text: string | null) {
  try {
    return JSON.parse(text ?? 'null') ?? NO_CHOICE
  } catch {
    return NO_CHOICE
  }
}
