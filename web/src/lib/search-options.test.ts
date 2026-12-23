import { describe, expect, it } from 'vitest'
import {
  DEFAULT_MAX_ACCESS_M,
  DEFAULT_SEARCH_WINDOW_S,
  MAX_ACCESS_MAX_M,
  MAX_ACCESS_MIN_M,
  MAX_ACCESS_OPTIONS,
  SEARCH_WINDOW_MAX_S,
  SEARCH_WINDOW_MIN_S,
  SEARCH_WINDOW_OPTIONS,
  describeEmptyResultsHint,
} from './search-options.ts'

describe('search-options', () => {
  it('keeps search window options inside the contract range and includes the default', () => {
    const values = SEARCH_WINDOW_OPTIONS.map((option) => option.value)
    expect(values).toContain(DEFAULT_SEARCH_WINDOW_S)
    for (const value of values) {
      expect(Number.isInteger(value)).toBe(true)
      expect(value).toBeGreaterThanOrEqual(SEARCH_WINDOW_MIN_S)
      expect(value).toBeLessThanOrEqual(SEARCH_WINDOW_MAX_S)
    }
    expect(values).toEqual([...values].sort((a, b) => a - b))
  })

  it('keeps max access options inside the contract range and includes the default', () => {
    const values = MAX_ACCESS_OPTIONS.map((option) => option.value)
    expect(values).toContain(DEFAULT_MAX_ACCESS_M)
    for (const value of values) {
      expect(Number.isInteger(value)).toBe(true)
      expect(value).toBeGreaterThanOrEqual(MAX_ACCESS_MIN_M)
      expect(value).toBeLessThanOrEqual(MAX_ACCESS_MAX_M)
    }
    expect(values).toEqual([...values].sort((a, b) => a - b))
  })
})

describe('describeEmptyResultsHint', () => {
  it('suggests widening both controls when neither is at its maximum', () => {
    const hint = describeEmptyResultsHint({ searchWindowS: DEFAULT_SEARCH_WINDOW_S, maxAccessM: DEFAULT_MAX_ACCESS_M })
    expect(hint).toContain('Finestra di ricerca')
    expect(hint).toContain('distanza a piedi')
    expect(describeEmptyResultsHint()).toBe(hint)
  })

  it('suggests widening only the search window when access walk is already at its maximum', () => {
    const hint = describeEmptyResultsHint({ searchWindowS: DEFAULT_SEARCH_WINDOW_S, maxAccessM: MAX_ACCESS_MAX_M })
    expect(hint).toContain('Finestra di ricerca')
    expect(hint).not.toContain('distanza a piedi')
  })

  it('suggests widening only the walk distance when search window is already at its maximum', () => {
    const hint = describeEmptyResultsHint({ searchWindowS: SEARCH_WINDOW_MAX_S, maxAccessM: DEFAULT_MAX_ACCESS_M })
    expect(hint).not.toContain('Finestra di ricerca')
    expect(hint).toContain('distanza a piedi')
  })

  it('looks before the chosen time when that is the latest arrival', () => {
    expect(describeEmptyResultsHint({ isArriveBy: true })).toMatch(/^Nessuna corsa utile nelle ore prima dell'orario scelto\. Prova/)
  })

  it('suggests lifting the limits on changes and modes first', () => {
    const hint = describeEmptyResultsHint({ isLimited: true })
    expect(hint).toContain('più cambi e tutti i mezzi pubblici')
    expect(hint).not.toContain('Finestra di ricerca')
  })

  it('omits both suggestions when both controls are already at their maximum', () => {
    const hint = describeEmptyResultsHint({ searchWindowS: SEARCH_WINDOW_MAX_S, maxAccessM: MAX_ACCESS_MAX_M })
    expect(hint).not.toContain('Finestra di ricerca')
    expect(hint).not.toContain('distanza a piedi')
    expect(hint).toBe(
      "Nessuna corsa utile nelle ore dopo l'orario scelto. Prova un altro orario, o punti più vicini a una fermata o a una stazione.",
    )
  })
})
