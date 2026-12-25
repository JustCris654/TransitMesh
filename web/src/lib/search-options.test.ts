import { expect, it } from 'vitest'
import { DEFAULT_MAX_RIDE_S, MAX_RIDE_MAX_S, MAX_RIDE_OPTIONS } from './own-vehicle-choice.ts'
import {
  DEFAULT_MAX_ACCESS_M,
  DEFAULT_SEARCH_WINDOW_S,
  DEFAULT_WALK_SPEED_MPS,
  describeEmptyResultsHint,
  MAX_ACCESS_OPTIONS,
  SEARCH_WINDOW_OPTIONS,
  WALK_SPEED_OPTIONS,
} from './search-options.ts'

it('offers the default and nothing that the core refuses', () => {
  for (const [options, byDefault, min, max] of [
    [SEARCH_WINDOW_OPTIONS, DEFAULT_SEARCH_WINDOW_S, 1800, 43_200],
    [MAX_ACCESS_OPTIONS, DEFAULT_MAX_ACCESS_M, 100, 5000],
    [WALK_SPEED_OPTIONS, DEFAULT_WALK_SPEED_MPS, 0.5, 2],
    ...Object.values(DEFAULT_MAX_RIDE_S).map((byDefault) => [MAX_RIDE_OPTIONS, byDefault, 300, MAX_RIDE_MAX_S] as const),
  ] as const) {
    const values = options.map(({ value }) => value)
    expect(values).toContain(byDefault)
    expect(Math.min(...values)).toBeGreaterThanOrEqual(min)
    expect(Math.max(...values)).toBeLessThanOrEqual(max)
  }
})

it('suggests to widen what is not yet at its widest', () => {
  const near = 'scegli un altro orario o punti più vicini a una fermata o a una stazione.'
  for (const [searchWindowS, maxAccessM, advice] of [
    [10_800, 1000, `Prova ad ampliare «Finestra di ricerca» o la distanza a piedi, oppure ${near}`],
    [10_800, 5000, `Prova ad ampliare «Finestra di ricerca», oppure ${near}`],
    [43_200, 1000, `Prova ad aumentare la distanza a piedi, oppure ${near}`],
    [43_200, 5000, 'Prova un altro orario, o punti più vicini a una fermata o a una stazione.'],
  ] as const)
    expect(describeEmptyResultsHint({ searchWindowS, maxAccessM })).toBe(`Nessuna corsa utile nelle ore dopo l'orario scelto. ${advice}`)
  expect(describeEmptyResultsHint({ isArriveBy: true })).toMatch(/^Nessuna corsa utile nelle ore prima dell'orario scelto\. Prova ad ampliare «Finestra/)
  // Fewer changes or modes than there could be come first.
  expect(describeEmptyResultsHint({ isLimited: true })).toContain('Prova a permettere più cambi e tutti i mezzi pubblici')
})
