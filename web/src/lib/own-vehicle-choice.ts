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
  /** `Bici Park Mestre, VENEZIA MESTRE`: its name, or what kind of place it is, and the stop. */
  label: string
  /** RFC 3339. */
  left_at: string
  parking_id: string | null
}

export interface OwnVehicleChoice {
  mode: OwnVehicleMode | null
  /** `[]`: all that the vehicle has. */
  uses: VehicleUse[]
  /** `null`: the default of the vehicle. */
  maxRideS: number | null
  parked: ParkedVehicle | null
  /** The vehicle still stands there. Else the traveller has it. */
  isParked: boolean
}

const NO_CHOICE: OwnVehicleChoice = { mode: null, uses: [], maxRideS: null, parked: null, isParked: false }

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
    // From where it stands there is one way home, however long.
    max_ride_s: (parked ? null : choice.maxRideS) ?? undefined,
  }
}

const KEY = 'transitmesh.own-vehicle'

/** The place is only in this browser, until the traveller deletes it, and goes to the core only within a search. */
export function saveOwnVehicle(choice: OwnVehicleChoice) {
  writeStored(KEY, JSON.stringify(choice))
}

/** The choice of the last visit, without what cannot be read. Who left the vehicle before `today` (`YYYY-MM-DD`) has it at home by now. */
export function loadOwnVehicle(today: string): OwnVehicleChoice {
  const { mode, uses, maxRideS, parked, isParked } = parse(readStored(KEY))
  const isPlace = OWN_VEHICLE_MODES.includes(parked?.mode) && Number.isFinite(parked.lat) && Number.isFinite(parked.lon) && typeof parked.left_at === 'string'
  return {
    mode: OWN_VEHICLE_MODES.includes(mode) ? mode : null,
    uses: VEHICLE_USES.filter((use) => Array.isArray(uses) && uses.includes(use)),
    maxRideS: MAX_RIDE_OPTIONS.some(({ value }) => value === maxRideS) ? maxRideS : null,
    parked: isPlace ? parked : null,
    isParked: isPlace && isParked === true && parked.left_at.slice(0, 10) >= today,
  }
}

function parse(text: string | null) {
  try {
    return JSON.parse(text ?? 'null') ?? NO_CHOICE
  } catch {
    return NO_CHOICE
  }
}
