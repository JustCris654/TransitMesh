import type { TransitMode } from '../api/contract.ts'

/**
 * Options of `Plan` (`search_window_s`, `max_access_m`, `max_transfers`,
 * `walk_speed_mps`, `avoid_modes`), shared by the planner form, the
 * empty-result hint and the mock core.
 */

export interface SearchOption {
  value: number
  label: string
}

/** Contract bounds and default for `PlanRequest.search_window_s` (seconds). */
export const SEARCH_WINDOW_MIN_S = 1800
export const SEARCH_WINDOW_MAX_S = 43200
export const DEFAULT_SEARCH_WINDOW_S = 10800

/** Contract bounds and default for `PlanRequest.max_access_m` (metres). */
export const MAX_ACCESS_MIN_M = 100
export const MAX_ACCESS_MAX_M = 5000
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

/** Contract bounds and default for `PlanRequest.walk_speed_mps`. */
export const WALK_SPEED_MIN_MPS = 0.5
export const WALK_SPEED_MAX_MPS = 2
export const DEFAULT_WALK_SPEED_MPS = 1.3

export const WALK_SPEED_OPTIONS: readonly SearchOption[] = [
  { value: 0.9, label: 'Lento (3 km/h)' },
  { value: DEFAULT_WALK_SPEED_MPS, label: 'Normale (5 km/h)' },
  { value: 1.7, label: 'Veloce (6 km/h)' },
]

/** In the order of the form. */
export const TRANSIT_MODES: readonly TransitMode[] = ['bus', 'tram', 'rail', 'ferry']

const MAX_SEARCH_WINDOW_OPTION_S = Math.max(...SEARCH_WINDOW_OPTIONS.map((option) => option.value))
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
} = {}): string {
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
