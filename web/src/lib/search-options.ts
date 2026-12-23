/**
 * Search-window and access-walk options for `Plan` (`search_window_s`,
 * `max_access_m`), shared by the planner form, the empty-result hint and the
 * mock core validation.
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

const MAX_SEARCH_WINDOW_OPTION_S = Math.max(...SEARCH_WINDOW_OPTIONS.map((option) => option.value))
const MAX_ACCESS_OPTION_M = Math.max(...MAX_ACCESS_OPTIONS.map((option) => option.value))

/**
 * Italian hint shown when `Plan` returns no itineraries. Suggests
 * widening the search window and/or access walk only when they are not already
 * at their maximum option. With `isArriveBy` the window lies before the chosen time.
 */
export function describeEmptyResultsHint({
  searchWindowS = DEFAULT_SEARCH_WINDOW_S,
  maxAccessM = DEFAULT_MAX_ACCESS_M,
  isArriveBy = false,
}: {
  searchWindowS?: number
  maxAccessM?: number
  isArriveBy?: boolean
} = {}): string {
  const nothing = `Nessuna corsa utile nelle ore ${isArriveBy ? 'prima dell' : 'dopo l'}'orario scelto.`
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
