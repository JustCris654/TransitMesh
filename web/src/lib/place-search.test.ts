import { expect, it } from 'vitest'
import { findRowToPick, looksLikeAddress, toSections, type FoundPlace, type PlaceSearch, type PlaceSearches, type Source } from './place-search.ts'

const ADDRESSES_FIRST = ['via p', 'Viale Garibaldi', 'p.zza san marco', 'v. roma', 'V.le Europa', 'c.so italia', 'fondamenta nove', 'rosmini 12', 'piave 12/b mestre', 'piave 12b, mestre', 'dante 3']
const STOPS_FIRST = ['via', 'via ', 'viadotto', 'campolongo', 'mestre', 'mestre centro a1', 'mestre 30172', '12 rosmini', 'da 3', 'c.so', 'linea t1', 'rovereto', 'corsico']

it('tells an address from the name of a stop', () => {
  expect(ADDRESSES_FIRST.filter((text) => !looksLikeAddress(text))).toEqual([])
  expect(STOPS_FIRST.filter(looksLikeAddress)).toEqual([])
})

const places = (count: number) =>
  Array.from({ length: count }, (_, index): FoundPlace => ({ endpoint: { point: { lat: 45, lon: 12 }, label: `${index}`, detail: '', isNamed: true }, modes: [], kind: null, distanceM: null }))
const found = (count: number, query = 'duomo'): PlaceSearch => ({ status: 'success', query, places: places(count) })
const failed: PlaceSearch = { status: 'error', query: 'duomo', isMissing: false }
const idle: PlaceSearch = { status: 'idle' }

/** `stops: 5+` is a section with five rows and "Mostra altri". */
function describeList(searches: PlaceSearches, { query = 'duomo', expanded = [] as Source[] } = {}) {
  const { sections, message } = toSections({ query, searches, expanded })
  const lines = sections.map(({ source, rows, note }) => `${source}: ${note ?? rows.filter((row) => row.place).length}${rows.some((row) => !row.place) ? '+' : ''}`)
  return message ? [...lines, message] : lines
}

it('gives every source its own section, and takes one without results out', () => {
  expect(describeList({ stops: found(7), addresses: found(3) })).toEqual(['stops: 5+', 'addresses: 3'])
  expect(describeList({ stops: found(7), addresses: found(10) }, { expanded: ['addresses'] })).toEqual(['stops: 5+', 'addresses: 10'])
  expect(describeList({ stops: found(2, 'via duomo'), addresses: found(3, 'via duomo') }, { query: 'via duomo' })).toEqual(['addresses: 3', 'stops: 2'])
  expect(describeList({ stops: found(0), addresses: found(3) })).toEqual(['addresses: 3'])
  expect(describeList({ stops: found(0), addresses: found(0) })).toEqual(['Nessuna fermata e nessun indirizzo con questo nome'])
  expect(describeList({ stops: idle, addresses: idle })).toEqual([])
})

it('keeps the answer of a source when the other one fails or is late', () => {
  const waiting = toSections({ query: 'trento', searches: { stops: found(2), addresses: idle }, expanded: [] })
  expect(waiting.sections[0]).toMatchObject({ stale: true, rows: { length: 2 } })
  expect(describeList({ stops: found(2, 'trento'), addresses: found(1) })).toEqual(['stops: Cerco…', 'addresses: 1'])
  expect(describeList({ stops: found(2), addresses: failed })).toEqual(['stops: 2', 'addresses: Indirizzi non disponibili'])
  expect(describeList({ stops: failed, addresses: found(2) })).toEqual(['stops: Fermate non disponibili', 'addresses: 2'])
  expect(describeList({ stops: found(0), addresses: failed })).toEqual(['stops: Nessuna fermata con questo nome', 'addresses: Indirizzi non disponibili'])
  expect(describeList({ stops: found(2), addresses: idle })).toEqual(['stops: 2', 'addresses: Cerco…'])
})

it('says nothing of addresses without a geocoder', () => {
  expect(toSections({ query: 'via duomo', searches: { stops: found(8, 'via duomo'), addresses: null }, expanded: [] })).toMatchObject({ sections: [{ title: null, note: null, rows: { length: 8 } }], message: null })
  expect(describeList({ stops: found(0), addresses: null })).toEqual(['stops: 0', 'Nessuna fermata con questo nome'])
})

it('takes with Enter only a row that answers what the field says', () => {
  const pick = (searches: PlaceSearches, { query = 'duomo', markedId = null as string | null } = {}) =>
    findRowToPick({ query, searches, rows: toSections({ query, searches, expanded: [] }).sections.flatMap((section) => section.rows), markedId })?.id
  expect(pick({ stops: found(2), addresses: null }, { query: ' duomo ' })).toBe('stops-0')
  expect(pick({ stops: found(2), addresses: null }, { query: 'padova' })).toBeUndefined()
  expect(pick({ stops: found(0), addresses: null })).toBeUndefined()
  // The stops come first: the addresses can still be on their way.
  expect(pick({ stops: found(2), addresses: idle })).toBe('stops-0')
  expect(pick({ stops: found(0), addresses: found(1) })).toBe('addresses-0')
  // The addresses come first, and one of them can still take the place of the stop.
  const late = { stops: found(2, 'via duomo'), addresses: found(0, 'via duo') }
  expect(pick(late, { query: 'via duomo' })).toBeUndefined()
  expect(pick(late, { query: 'via duomo', markedId: 'stops-1' })).toBe('stops-1')
  expect(pick({ ...late, addresses: { ...failed, query: 'via duomo' } }, { query: 'via duomo' })).toBe('stops-0')
})
