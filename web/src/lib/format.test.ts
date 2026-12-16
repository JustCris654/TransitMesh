import { describe, expect, it } from 'vitest'
import {
  formatChanges,
  formatClock,
  formatDate,
  formatDistance,
  formatDuration,
  formatGraphTimings,
  formatNetworkChange,
  formatNetworkChangeWalk,
  formatPoint,
  formatStopCount,
  formatTiming,
  formatTransfers,
  formatWeekdayDate,
  getDayOffset,
} from './format.ts'

describe('formatClock', () => {
  it('keeps the wall-clock time written in the RFC 3339 string', () => {
    expect(formatClock('2026-11-30T06:19:10+01:00')).toBe('06:19')
    expect(formatClock('2026-11-30T23:59:59-05:00')).toBe('23:59')
  })

  it('falls back for malformed input', () => {
    expect(formatClock('not a time')).toBe('--:--')
  })
})

describe('getDayOffset', () => {
  it('counts calendar days between the written dates', () => {
    expect(getDayOffset({ from: '2026-11-30T23:50:00+01:00', to: '2026-12-01T00:20:00+01:00' })).toBe(1)
    expect(getDayOffset({ from: '2026-11-30T06:00:00+01:00', to: '2026-11-30T07:00:00+01:00' })).toBe(0)
    expect(getDayOffset({ from: 'x', to: '2026-11-30T07:00:00+01:00' })).toBe(0)
  })

  it('accepts a bare service date as the base (a 23:50 search with results after midnight)', () => {
    expect(getDayOffset({ from: '2026-11-30', to: '2026-12-01T00:06:00+01:00' })).toBe(1)
    expect(getDayOffset({ from: '2026-11-30', to: '2026-11-30T23:55:00+01:00' })).toBe(0)
    expect(getDayOffset({ from: '2026-12-31', to: '2027-01-01T00:10:00+01:00' })).toBe(1)
  })
})

describe('dates', () => {
  it('formats calendar dates in Italian whatever the time part', () => {
    expect(formatDate('2026-11-16')).toBe('16 novembre 2026')
    expect(formatDate('2027-01-15T23:59:00+01:00')).toBe('15 gennaio 2027')
    expect(formatDate('soon')).toBe('soon')
    expect(formatWeekdayDate('2026-11-30')).toBe('lun 30 nov')
    expect(formatWeekdayDate('2026-12-01T00:30')).toBe('mar 1 dic')
    expect(formatWeekdayDate('')).toBe('')
  })
})

describe('formatDuration', () => {
  it.each([
    [0, '0 min'],
    [-5, '0 min'],
    [20, '1 min'],
    [200, '3 min'],
    [1610, '27 min'],
    [3600, '1 h'],
    [3900, '1 h 05 min'],
    [8100, '2 h 15 min'],
    [8660, '2 h 24 min'],
    [11, '1 min'],
  ])('%i s → %s', (seconds, expected) => {
    expect(formatDuration(seconds)).toBe(expected)
  })
})

describe('formatDistance', () => {
  it.each([
    [0, '0 m'],
    [234.4, '234 m'],
    [999, '999 m'],
    [1000, '1 km'],
    [1234, '1,2 km'],
    [8350, '8,4 km'],
  ])('%f m → %s', (metres, expected) => {
    expect(formatDistance(metres)).toBe(expected)
  })
})

describe('small labels', () => {
  it('formats transfers and stop counts in Italian', () => {
    expect(formatTransfers(0)).toBe('diretto')
    expect(formatTransfers(1)).toBe('1 cambio')
    expect(formatTransfers(3)).toBe('3 cambi')
    expect(formatStopCount(1)).toBe('1 fermata')
    expect(formatStopCount(9)).toBe('9 fermate')
  })

  it('formats the timing line', () => {
    const single = { graph_wall_ms: 31, rounds: 4, graphs: [] }
    expect(formatTiming({ total_ms: 84, graph_ms: 31, graph_calls: 6, ...single })).toBe('84 ms totali · grafo 31 ms · 6 chiamate')
    expect(formatTiming({ total_ms: 5, graph_ms: 2, graph_calls: 1, ...single })).toBe('5 ms totali · grafo 2 ms · 1 chiamata')
  })

  it('formats the timing of a multi-graph plan, overall and per graph', () => {
    const timing = {
      total_ms: 42,
      graph_ms: 14,
      graph_calls: 14,
      graph_wall_ms: 11,
      rounds: 4,
      graphs: [
        { graph_id: 'actv-aut', role: 'endpoint' as const, status: 'used' as const, calls: 6, ms: 6 },
        { graph_id: 'mom-treviso', role: 'endpoint' as const, status: 'out_of_range' as const, calls: 0, ms: 0 },
        { graph_id: 'trenitalia-veneto', role: 'bridge' as const, status: 'used' as const, calls: 1, ms: 3 },
        { graph_id: 'atv-verona', role: 'bridge' as const, status: 'failed' as const, calls: 2, ms: 5000 },
      ],
    }
    expect(formatTiming(timing)).toBe('42 ms totali · 4 grafi 14 ms (11 ms in parallelo) · 14 chiamate')
    expect(formatGraphTimings(timing)).toEqual([
      'ACTV: 6 chiamate, 6 ms',
      'MOM: 0 chiamate, 0 ms (fuori calendario)',
      'Trenitalia: 1 chiamata, 3 ms',
      'atv-verona: 2 chiamate, 5000 ms (errore)',
    ])
    expect(formatGraphTimings({ ...timing, graphs: [] })).toEqual([])
  })

  it('formats network changes', () => {
    expect(formatChanges({ transfers: 0, networkChanges: 0 })).toBe('diretto')
    expect(formatChanges({ transfers: 2, networkChanges: 0 })).toBe('2 cambi')
    expect(formatChanges({ transfers: 2, networkChanges: 1 })).toBe('2 cambi (1 di rete)')
    expect(formatNetworkChange({ fromOperator: 'ACTV', toOperator: 'Trenitalia' })).toBe('Cambio rete ACTV → Trenitalia')
    expect(formatNetworkChangeWalk({ walkDistanceM: 161, walkDurationS: 124 })).toBe('161 m a piedi · 2 min')
    expect(formatNetworkChangeWalk({ walkDistanceM: 0, walkDurationS: 0 })).toBe('stessa fermata')
  })

  it('formats points with 5 decimals', () => {
    expect(formatPoint({ lat: 45.4915, lon: 12.243 })).toBe('45.49150, 12.24300')
  })
})
