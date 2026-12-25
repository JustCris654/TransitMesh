import type { AddressKind } from '../api/geocoder.ts'
import type { Mode } from '../api/contract.ts'
import type { Endpoint } from './endpoints.ts'

/** Who answers: the core finds the stops, the geocoder the addresses. */
export type Source = 'stops' | 'addresses'

export interface FoundPlace {
  endpoint: Endpoint
  /** What stops there: the icons of a stop. */
  modes: Mode[]
  /** `null` for a stop. */
  kind: AddressKind | null
  /** From the centre of the map, for rows that say the same; `null` for the others. */
  distanceM: number | null
}

/** The last answer of a source: it stays while the next one loads. `query` is what was asked for, which the field may no longer say. */
export type PlaceSearch =
  | { status: 'idle' }
  | { status: 'success'; query: string; places: FoundPlace[] }
  /** `isMissing`: this core has no search. */
  | { status: 'error'; query: string; isMissing: boolean }

/** `addresses` is `null` without a geocoder. */
export interface PlaceSearches {
  stops: PlaceSearch
  addresses: PlaceSearch | null
}

export interface Row {
  id: string
  source: Source
  /** `null` is "Mostra altri". */
  place: FoundPlace | null
}

export interface Section {
  source: Source
  /** `null` without a geocoder: the list has only stops. */
  title: string | null
  rows: Row[]
  stale: boolean
  /** What a section without rows says. */
  note: string | null
}

/** How many rows a section has before "Mostra altri". */
const FIRST_ROWS = 5

const TITLES: Record<Source, string> = { stops: 'Fermate e stazioni', addresses: 'Indirizzi e luoghi' }
const FAILED: Record<Source, string> = { stops: 'Fermate non disponibili', addresses: 'Indirizzi non disponibili' }
const NOTHING: Record<Source, string> = { stops: 'Nessuna fermata con questo nome', addresses: 'Nessun indirizzo con questo nome' }

const STREET_KIND = /^(?:(?:via|viale|vicolo|piazza|piazzale|largo|corso|strada|lungomare|calle|campo|fondamenta)\s|v\.le|v\.|p\.zza|p\.le|c\.so|l\.go)\s*\S/i
/** `rosmini 12`, `piave 12/b mestre`: not a postcode, nor the `A1` of a platform. */
const HOUSE_NUMBER = /\p{L}{3}.*[\s,]\d{1,4}(?:\/?[a-z])?(?=[\s,]|$)/iu

/** Decides alone which section comes first, so that no answer moves them. */
export function looksLikeAddress(text: string) {
  return STREET_KIND.test(text.trim()) || HOUSE_NUMBER.test(text)
}

/** The list below the field, and what is said instead of it. */
export function toSections({ query, searches, expanded }: { query: string; searches: PlaceSearches; expanded: Source[] }): {
  sections: Section[]
  message: string | null
} {
  const current = (result: PlaceSearch) => result.status !== 'idle' && result.query === query.trim() ? result : IDLE
  const stops = current(searches.stops)
  const addresses = searches.addresses && current(searches.addresses)
  if (addresses === null) {
    const rows = toRows('stops', searches.stops, true)
    return { sections: [{ source: 'stops', title: null, rows, stale: stops !== searches.stops, note: null }], message: describeStops(stops) }
  }
  if (searches.stops.status === 'idle' && searches.addresses?.status === 'idle') return { sections: [], message: null }
  if (isEmpty(stops) && isEmpty(addresses)) return { sections: [], message: 'Nessuna fermata e nessun indirizzo con questo nome' }
  const sections = getSources(query, searches).map((source) => {
    const search = source === 'stops' ? stops : addresses
    const other = source === 'stops' ? addresses : stops
    const previous = searches[source] ?? IDLE
    return { source, title: TITLES[source], rows: toRows(source, previous, expanded.includes(source)), stale: previous !== search, note: describe({ source, search, other }) }
  })
  return { sections: sections.filter(({ rows, note }) => rows.length > 0 || note !== null), message: null }
}

/**
 * The row that Enter takes: the marked one, else the first. None while the
 * list answers an older text: for the first row, also in a section above it,
 * which can still put its own row first.
 */
export function findRowToPick({ query, searches, rows, markedId }: { query: string; searches: PlaceSearches; rows: Row[]; markedId: string | null }) {
  const text = query.trim()
  const marked = rows.find(({ id }) => id === markedId)
  const row = marked ?? rows[0]
  if (!row) return null
  const sources = getSources(query, searches)
  const awaited = marked ? [marked.source] : sources.slice(0, sources.indexOf(row.source) + 1)
  const isCurrent = awaited.every((source) => {
    const search = searches[source]
    return search !== null && search.status !== 'idle' && search.query === text
  })
  return isCurrent ? row : null
}

const IDLE: PlaceSearch = { status: 'idle' }

function getSources(query: string, { addresses }: PlaceSearches): Source[] {
  if (addresses === null) return ['stops']
  return looksLikeAddress(query) ? ['addresses', 'stops'] : ['stops', 'addresses']
}

function toRows(source: Source, search: PlaceSearch, isExpanded: boolean): Row[] {
  if (search.status !== 'success') return []
  const shown = isExpanded ? search.places : search.places.slice(0, FIRST_ROWS)
  const rows: Row[] = shown.map((place, index) => ({ id: `${source}-${index}`, source, place }))
  return shown.length < search.places.length ? [...rows, { id: `${source}-more`, source, place: null }] : rows
}

function isEmpty(search: PlaceSearch) {
  return search.status === 'success' && search.places.length === 0
}

/** An empty section is left out, unless the other one could not answer. */
function describe({ source, search, other }: { source: Source; search: PlaceSearch; other: PlaceSearch }) {
  if (search.status === 'idle') return 'Cerco…'
  if (search.status === 'error') return FAILED[source]
  return isEmpty(search) && other.status === 'error' ? NOTHING[source] : null
}

function describeStops(search: PlaceSearch) {
  if (search.status === 'error') return search.isMissing ? 'Ricerca non disponibile: scegli il punto sulla mappa' : 'Ricerca non riuscita, riprova'
  return isEmpty(search) ? NOTHING.stops : null
}
