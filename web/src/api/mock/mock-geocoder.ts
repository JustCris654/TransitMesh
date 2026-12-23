import { haversineMetres } from '../../lib/geo.ts'
import type { LatLon } from '../contract.ts'
import type { AddressKind, FoundAddress } from '../geocoder.ts'
import { toWords } from './mock-core.ts'

/** A few addresses, streets, places and towns around the mock network. */
const ADDRESSES: FoundAddress[] = (
  [
    ['address', 'Via Piave 12', 'Mestre (VE)', 45.490723, 12.235401],
    ['address', 'Via Paolo Sarpi 5', 'Mestre (VE)', 45.491474, 12.243047],
    ['address', 'Viale Giuseppe Garibaldi 3', 'Mestre (VE)', 45.496674, 12.244348],
    ['address', 'Via Piave', 'Mestre (VE)', 45.487419, 12.234224],
    ['address', 'Via Torino', 'Mestre (VE)', 45.48206, 12.251045],
    ['address', 'Via Roma', 'Mogliano Veneto (TV)', 45.561216, 12.231152],
    ['address', 'Via Roma', 'Spinea (VE)', 45.489427, 12.174707],
    ['address', 'Via Roma', 'Marcon (VE)', 45.55856, 12.279082],
    ['address', 'Via San Nicolò', 'Treviso (TV)', 45.663628, 12.238848],
    ['address', 'Corso del Popolo', 'Mestre (VE)', 45.481482, 12.239529],
    ['address', 'Corso del Popolo', 'Treviso (TV)', 45.663966, 12.245104],
    ['address', 'Piazzale Roma', 'Venezia (VE)', 45.439373, 12.318316],
    ['address', 'Piazza dei Signori', 'Treviso (TV)', 45.665679, 12.245551],
    ['place', 'Piazza San Marco', 'Venezia (VE)', 45.433914, 12.339149],
    ['place', "Ospedale dell'Angelo", 'Mestre (VE)', 45.513323, 12.2255],
    ['place', 'Prato della Valle', 'Padova (PD)', 45.397996, 11.877226],
    ['town', 'Mestre', 'Venezia (VE)', 45.478196, 12.239501],
    ['town', 'Treviso', 'Treviso (TV)', 45.664277, 12.241299],
  ] satisfies [AddressKind, string, string, number, number][]
).map(([kind, name, town, lat, lon]) => ({ kind, name, town, lat, lon, isStreetOnly: false }))

const HOUSE_NUMBER = /\d+$/

/** Every word starts a word of the name or of the town; a street stands for its house numbers that are not in the list. */
export function searchMockAddresses({ text, near, limit }: { text: string; near: LatLon | null; limit: number }) {
  const words = toWords(text)
  const withoutNumber = words.filter((word) => !/^\d/.test(word))
  const exact = findByWords(words)
  const streets =
    withoutNumber.length === words.length
      ? []
      : findByWords(withoutNumber).flatMap((found) => (found.kind === 'address' && !HOUSE_NUMBER.test(found.name) ? { ...found, isStreetOnly: true } : []))
  const distance = (found: FoundAddress) => (near ? haversineMetres(near, found) : 0)
  return [exact, streets].flatMap((found) => found.sort((a, b) => distance(a) - distance(b))).slice(0, limit)
}

export function findNearestMockAddress(point: LatLon): FoundAddress | null {
  const byDistance = ADDRESSES.filter(({ kind }) => kind === 'address').sort((a, b) => haversineMetres(point, a) - haversineMetres(point, b))
  return byDistance[0] ?? null
}

function findByWords(words: string[]) {
  if (words.length === 0) return []
  return ADDRESSES.filter(({ name, town }) => {
    const known = toWords(`${name} ${town}`)
    return words.every((word) => known.some((other) => other.startsWith(word)))
  })
}
