import { afterEach, describe, expect, it, vi } from 'vitest'
import type { RentalVehicle } from '../api/contract.ts'
import { detectPlatform, getRentalUrl, loadSharingModes, saveSharingModes } from './sharing.ts'

const rental: RentalVehicle = {
  system_id: 'saetta',
  system_name: 'Saetta',
  mode: 'scooter',
  vehicle_id: 'v1',
  type_name: null,
  motorized: true,
  range_m: null,
  android_url: 'https://example.org/android',
  ios_url: 'saetta://unlock/v1',
  web_url: 'https://example.org',
  price: null,
}

describe('getRentalUrl', () => {
  it('opens the app link of the device, else the web page', () => {
    expect(getRentalUrl({ rental, platform: 'android' })).toBe('https://example.org/android')
    expect(getRentalUrl({ rental, platform: 'ios' })).toBe('saetta://unlock/v1')
    expect(getRentalUrl({ rental, platform: 'web' })).toBe('https://example.org')
    expect(getRentalUrl({ rental: { ...rental, android_url: null }, platform: 'android' })).toBe('https://example.org')
    expect(getRentalUrl({ rental: { ...rental, web_url: null }, platform: 'web' })).toBeNull()
  })

  it('refuses links that would run code in the page', () => {
    const hostile = { ...rental, android_url: ' JavaScript:alert(1)', ios_url: 'data:text/html,x', web_url: 'javascript:alert(1)' }
    for (const platform of ['android', 'ios', 'web'] as const) expect(getRentalUrl({ rental: hostile, platform })).toBeNull()
  })
})

describe('the remembered choice', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('comes back at the next visit, without modes that no longer exist', () => {
    const stored = new Map<string, string>()
    vi.stubGlobal('localStorage', { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, value: string) => stored.set(key, value) })
    expect(loadSharingModes()).toEqual([])
    saveSharingModes(['car', 'bicycle'])
    expect(loadSharingModes()).toEqual(['bicycle', 'car'])
    for (const key of stored.keys()) stored.set(key, 'hoverboard,moped')
    expect(loadSharingModes()).toEqual(['moped'])
  })

  it('is empty when the browser refuses its storage', () => {
    vi.stubGlobal('localStorage', { getItem: () => { throw new Error('denied') }, setItem: () => { throw new Error('denied') } })
    saveSharingModes(['car'])
    expect(loadSharingModes()).toEqual([])
  })
})

describe('detectPlatform', () => {
  it('knows phones and the iPad that calls itself a Mac', () => {
    const macintosh = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15'
    expect(detectPlatform({ userAgent: 'Mozilla/5.0 (Linux; Android 16; Pixel 9)', maxTouchPoints: 5 })).toBe('android')
    expect(detectPlatform({ userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 19_0 like Mac OS X)', maxTouchPoints: 5 })).toBe('ios')
    expect(detectPlatform({ userAgent: macintosh, maxTouchPoints: 5 })).toBe('ios')
    expect(detectPlatform({ userAgent: macintosh, maxTouchPoints: 0 })).toBe('web')
  })
})
