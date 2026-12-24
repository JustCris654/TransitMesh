import { afterEach, expect, it, vi } from 'vitest'
import { deleteJourney, loadJourney, saveJourney } from './guided-journey.ts'

afterEach(() => vi.unstubAllGlobals())

function stubStorage(value: string | null) {
  const stored = new Map(value === null ? [] : [['tm-guided-journey', value]])
  vi.stubGlobal('localStorage', { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, text: string) => stored.set(key, text), removeItem: (key: string) => stored.delete(key) })
  return stored
}

it.each(['{"itinerary":{"le', 'null', '[]', '{"itinerary":{"legs":[{}]},"request":{},"timeZone":"Europe/Rome","savedMs":9e15}', '{"version":3,"itinerary":{"legs":[]}}'])(
  'drops a saved journey that cannot be read: %s',
  (saved) => {
    const stored = stubStorage(saved)
    expect(loadJourney()).toBeNull()
    expect(stored.size).toBe(0)
  },
)

it('goes on without the storage of the browser', () => {
  const refuse = () => {
    throw new Error('denied')
  }
  vi.stubGlobal('localStorage', { getItem: refuse, setItem: refuse, removeItem: refuse })
  expect(loadJourney()).toBeNull()
  expect(() => saveJourney({ itinerary: { legs: [] }, request: {}, timeZone: 'Europe/Rome' } as never)).not.toThrow()
  expect(deleteJourney).not.toThrow()
})
