import { describe, expect, it } from 'vitest'
import {
  formatAtStop,
  formatRfc3339,
  getZoneOffsetMinutes,
  parseDeparture,
  parseLocalDateTime,
  toDatePart,
  toDateTimeInputValue,
  toDepartureParam,
  toServiceDate,
} from './time.ts'

const ROME = 'Europe/Rome'

describe('zone offsets', () => {
  it('knows CET and CEST', () => {
    expect(getZoneOffsetMinutes({ epochMs: Date.parse('2026-11-30T05:15:00Z'), timeZone: ROME })).toBe(60)
    expect(getZoneOffsetMinutes({ epochMs: Date.parse('2026-07-01T05:15:00Z'), timeZone: ROME })).toBe(120)
  })
})

describe('formatRfc3339', () => {
  it('writes the feed-zone wall clock with its offset', () => {
    const epochMs = Date.parse('2026-11-30T05:19:10Z')
    expect(formatRfc3339({ epochMs, timeZone: ROME })).toBe('2026-11-30T06:19:10+01:00')
    expect(formatRfc3339({ epochMs, timeZone: 'UTC' })).toBe('2026-11-30T05:19:10+00:00')
  })

  it('round-trips through parseDeparture', () => {
    const value = '2026-12-31T23:59:00+01:00'
    const epochMs = parseDeparture({ value, timeZone: ROME })
    expect(epochMs).not.toBeNull()
    expect(formatRfc3339({ epochMs: epochMs!, timeZone: ROME })).toBe(value)
  })
})

describe('formatAtStop', () => {
  it('keeps the clock of the stop, on another day too', () => {
    const at = (stopTime: string) => formatAtStop({ epochMs: Date.parse('2026-12-23T23:30:00Z'), stopTime })
    expect(at('2026-12-23T22:30:00+01:00')).toBe('2026-12-24T00:30:00+01:00')
    expect(at('2026-12-23T22:30:00Z')).toBe('2026-12-23T23:30:00Z')
    expect(at('2026-12-23T12:00:00-03:30')).toBe('2026-12-23T20:00:00-03:30')
  })
})

describe('parseDeparture', () => {
  it('reads offset-less times in the given zone', () => {
    expect(parseDeparture({ value: '2026-11-30T06:15:00', timeZone: ROME })).toBe(Date.parse('2026-11-30T05:15:00Z'))
    expect(parseDeparture({ value: '2026-07-01T06:15', timeZone: ROME })).toBe(Date.parse('2026-07-01T04:15:00Z'))
  })

  it('honours explicit offsets and Z', () => {
    expect(parseDeparture({ value: '2026-11-30T06:15:00+01:00', timeZone: 'UTC' })).toBe(Date.parse('2026-11-30T05:15:00Z'))
    expect(parseDeparture({ value: '2026-11-30T05:15:00Z', timeZone: ROME })).toBe(Date.parse('2026-11-30T05:15:00Z'))
  })

  it('rejects garbage', () => {
    expect(parseDeparture({ value: 'tomorrow', timeZone: ROME })).toBeNull()
    expect(parseDeparture({ value: '2026-13-01T06:15', timeZone: ROME })).toBeNull()
  })
})

describe('datetime-local helpers', () => {
  it('parses and validates local values', () => {
    expect(parseLocalDateTime('2026-11-30T06:15')).toEqual({ year: 2026, month: 11, day: 30, hour: 6, minute: 15, second: 0 })
    expect(parseLocalDateTime('2026-11-30 06:15')).toBeNull()
    expect(parseLocalDateTime('2026-11-30T24:00')).toBeNull()
  })

  it('builds the offset-less departure parameter', () => {
    expect(toDepartureParam('2026-11-30T06:15')).toBe('2026-11-30T06:15:00')
    expect(toDepartureParam('2026-11-30T06:15:30')).toBe('2026-11-30T06:15:30')
    expect(toDepartureParam('')).toBeNull()
  })

  it('extracts the service date of an input value', () => {
    expect(toDatePart('2026-11-30T23:50')).toBe('2026-11-30')
    expect(toDatePart('2026-11-30')).toBe('2026-11-30')
    expect(toDatePart('2026-11-30T06:19:10+01:00')).toBe('2026-11-30')
    expect(toDatePart('')).toBeNull()
    expect(toDatePart('30/11/2026')).toBeNull()
  })

  it('formats an instant for the input in the feed zone', () => {
    const epochMs = Date.parse('2026-11-30T23:30:00Z')
    expect(toDateTimeInputValue({ epochMs, timeZone: ROME })).toBe('2026-12-01T00:30')
    expect(toServiceDate({ epochMs, timeZone: ROME })).toBe('2026-12-01')
  })
})
