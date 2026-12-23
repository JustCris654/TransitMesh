import { afterEach, expect, it, vi } from 'vitest'
import { watchPosition } from './position.ts'

const NOW_MS = Date.parse('2026-12-23T17:00:00+01:00')

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

/** Which positions reach the engine, one given every second, and how old they are for it. */
function follow(agesS: number[]) {
  vi.useFakeTimers({ now: NOW_MS })
  let give: (position: unknown) => void = () => {}
  vi.stubGlobal('navigator', { geolocation: { watchPosition: (onPosition: typeof give) => (give = onPosition), clearWatch: () => {} } })
  const found: string[] = []
  watchPosition({ onPosition: ({ lat, measuredMs }) => found.push(`${lat}: ${(Date.now() - measuredMs) / 1000} s`), onDenied: () => {} })
  for (const [index, ageS] of agesS.entries()) {
    give({ coords: { latitude: index, longitude: 12, accuracy: 10 }, timestamp: Date.now() - ageS * 1000 })
    vi.advanceTimersByTime(1000)
  }
  return found
}

it('does not take an old first position for a new one', () => {
  expect(follow([450, 0, 0])).toEqual(['1: 0 s', '2: 0 s'])
})

it('gets over a clock that is wrong', () => {
  expect(follow([240, 240, 243])).toEqual(['1: 0 s', '2: 3 s'])
  expect(follow([-7200, -7200])).toEqual(['0: 0 s', '1: 0 s'])
})
