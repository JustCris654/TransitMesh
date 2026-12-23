import { afterEach, expect, it, vi } from 'vitest'
import { createGeocoder } from './geocoder.ts'

const config = { baseUrl: '', isMockEnabled: false, mockLatencyMs: 0, geocoderUrl: '/geocoder' }
const geocoder = createGeocoder(config)!
const { signal } = new AbortController()
const viaPiave = {
  geometry: { coordinates: [12.235401, 45.490723] },
  properties: { layer: 'address', name: 'Via Piave 12', locality: 'Mestre', localadmin: 'Venezia', region_a: 'VE', match_type: 'exact' },
}

/** The geocoder answers `body` to every call. */
function answer(body: string, init?: ResponseInit) {
  const fetch = vi.fn(async (_url: string) => new Response(body, init))
  vi.stubGlobal('fetch', fetch)
  return fetch
}

function search() {
  return geocoder.search({ text: 'via piave 12', near: { lat: 45.49316, lon: 12.245396 }, area: [10, 44, 13.5, 47], limit: 10, signal })
}

afterEach(() => vi.unstubAllGlobals())

it('is off without an address', () => {
  expect(createGeocoder({ ...config, geocoderUrl: '' })).toBeNull()
})

it('asks for the area of the core, and does not say exactly where the map is', async () => {
  const fetch = answer(JSON.stringify({ features: [] }))
  await search()
  expect(fetch.mock.calls[0][0]).toBe('/geocoder/v1/autocomplete?text=via+piave+12&size=10&focus.point.lat=45.49&focus.point.lon=12.25&boundary.rect.min_lon=10&boundary.rect.min_lat=44&boundary.rect.max_lon=13.5&boundary.rect.max_lat=47')
})

it('reads what a feature is and where, and says when only the street was found', async () => {
  const feature = (properties: object) => ({ ...viaPiave, properties })
  const features = [
    viaPiave,
    feature({ layer: 'street', name: 'Via Piave', localadmin: 'Spinea', region_a: 'VE', match_type: 'fallback' }),
    feature({ layer: 'venue', name: 'MUSE', localadmin: 'Trento', region_a: 'TN' }),
    feature({ layer: 'locality', name: 'Rovereto', locality: 'Rovereto', localadmin: 'Rovereto', region_a: 'TN' }),
    feature({ layer: 'locality', name: 'Rovereto', locality: 'Rovereto', localadmin: 'Ostellato', region_a: 'FE' }),
  ]
  answer(JSON.stringify({ features }))
  const found = await search()
  expect(found[0]).toEqual({ lat: 45.490723, lon: 12.235401, kind: 'address', name: 'Via Piave 12', town: 'Mestre (VE)', isStreetOnly: false })
  expect(found.slice(1).map(({ kind, name, town, isStreetOnly }) => [kind, name, town, isStreetOnly])).toEqual([
    ['address', 'Via Piave', 'Spinea (VE)', true],
    ['place', 'MUSE', 'Trento (TN)', false],
    ['town', 'Rovereto', 'Rovereto (TN)', false],
    ['town', 'Rovereto', 'Ostellato (FE)', false],
  ])
})

it('skips a feature that has no name or no position, or is a region', async () => {
  const at = (coordinates: unknown) => ({ ...viaPiave, geometry: { coordinates } })
  const features = [null, 'x', {}, { ...viaPiave, geometry: null }, { ...viaPiave, properties: { name: 7 } }, at(['12', '45']), at([12, 95]), at(5), at([]), { ...viaPiave, properties: { layer: 'macroregion', name: 'Veneto' } }, viaPiave]
  answer(JSON.stringify({ features }))
  expect(await search()).toHaveLength(1)
})

it('fails on an answer that is not of a geocoder', async () => {
  for (const [body, status] of [['<!doctype html>', 200], ['null', 200], ['{}', 200], ['{"features":[]}', 500]] as const) {
    answer(body, { status })
    await expect(search()).rejects.toMatchObject({ code: 'network' })
  }
})
