import type { SharingMode, TransitMode } from '../api/contract.ts'
import type { OwnVehicleChoice } from './own-vehicle-choice.ts'

/**
 * Options of `Plan` that the form asks for: `search_window_s`, `max_access_m`,
 * `max_transfers`, `walk_speed_mps`, `avoid_modes`, `sharing_modes` and `own_vehicle`.
 */
export interface SearchOptions {
  searchWindowS: number
  maxAccessM: number
  maxTransfers: number
  walkSpeedMps: number
  avoidModes: TransitMode[]
  sharingModes: SharingMode[]
  ownVehicle: OwnVehicleChoice
}

export interface SearchOption {
  value: number
  label: string
}

/** The defaults of the contract for `search_window_s` and `max_access_m`. */
export const DEFAULT_SEARCH_WINDOW_S = 10800
export const DEFAULT_MAX_ACCESS_M = 1000

export const SEARCH_WINDOW_OPTIONS: readonly SearchOption[] = [
  { value: 10800, label: '3 ore' },
  { value: 21600, label: '6 ore' },
  { value: 43200, label: '12 ore' },
]

export const MAX_ACCESS_OPTIONS: readonly SearchOption[] = [
  { value: 500, label: '500 m' },
  { value: 1000, label: '1 km' },
  { value: 2000, label: '2 km' },
  { value: 3000, label: '3 km' },
  { value: 5000, label: '5 km' },
]

/** No `max_transfers` in the request: the core has its own limit. */
export const ANY_TRANSFERS = Infinity

export const MAX_TRANSFERS_OPTIONS: readonly SearchOption[] = [
  { value: ANY_TRANSFERS, label: 'Senza limite' },
  { value: 0, label: 'Nessuno' },
  { value: 1, label: 'Al massimo 1' },
  { value: 2, label: 'Al massimo 2' },
  { value: 3, label: 'Al massimo 3' },
  { value: 5, label: 'Al massimo 5' },
  { value: 7, label: 'Al massimo 7' },
  { value: 9, label: 'Al massimo 9' },
]

/** The default of the contract for `walk_speed_mps`. */
export const DEFAULT_WALK_SPEED_MPS = 1.3

export const WALK_SPEED_OPTIONS: readonly SearchOption[] = [
  { value: 0.9, label: 'Lento (3 km/h)' },
  { value: DEFAULT_WALK_SPEED_MPS, label: 'Normale (5 km/h)' },
  { value: 1.7, label: 'Veloce (6 km/h)' },
]

/** In the order of the form. */
export const TRANSIT_MODES: readonly TransitMode[] = ['bus', 'tram', 'rail', 'ferry']

export const MAX_SEARCH_WINDOW_OPTION_S = Math.max(...SEARCH_WINDOW_OPTIONS.map((option) => option.value))
const MAX_ACCESS_OPTION_M = Math.max(...MAX_ACCESS_OPTIONS.map((option) => option.value))

/**
 * Italian hint shown when `Plan` returns no itineraries. Suggests
 * widening the search window and/or access walk only when they are not already
 * at their maximum option. With `isArriveBy` the window lies before the chosen
 * time; with `isLimited` the search had fewer changes or modes than it could.
 */
export function describeEmptyResultsHint({
  searchWindowS = DEFAULT_SEARCH_WINDOW_S,
  maxAccessM = DEFAULT_MAX_ACCESS_M,
  isArriveBy = false,
  isLimited = false,
}: {
  searchWindowS?: number
  maxAccessM?: number
  isArriveBy?: boolean
  isLimited?: boolean
}): string {
  const nothing = `Nessuna corsa utile nelle ore ${isArriveBy ? 'prima dell' : 'dopo l'}'orario scelto.`
  if (isLimited) return `${nothing} Prova a permettere più cambi e tutti i mezzi pubblici, oppure scegli un altro orario.`
  const canWidenWindow = searchWindowS < MAX_SEARCH_WINDOW_OPTION_S
  const canWidenAccess = maxAccessM < MAX_ACCESS_OPTION_M
  if (canWidenWindow && canWidenAccess)
    return `${nothing} Prova ad ampliare «Finestra di ricerca» o la distanza a piedi, oppure scegli un altro orario o punti più vicini a una fermata o a una stazione.`
  if (canWidenWindow)
    return `${nothing} Prova ad ampliare «Finestra di ricerca», oppure scegli un altro orario o punti più vicini a una fermata o a una stazione.`
  if (canWidenAccess)
    return `${nothing} Prova ad aumentare la distanza a piedi, oppure scegli un altro orario o punti più vicini a una fermata o a una stazione.`
  return `${nothing} Prova un altro orario, o punti più vicini a una fermata o a una stazione.`
}
