import { expect, it } from 'vitest'
import type { StopPlace } from '../api/contract.ts'
import { findPlaceToPick, type StopSearchState } from './use-stop-search.ts'

it('takes a place only from the answer to what the field says', () => {
  const mestre: StopPlace = { name: 'VENEZIA MESTRE', locality: 'Venezia', lat: 45.48, lon: 12.23, modes: ['rail'], stops: [] }
  const search: StopSearchState = { status: 'success', query: 'venezia', places: [mestre] }
  expect(findPlaceToPick({ search, query: ' venezia ', index: 0 })).toBe(mestre)
  expect(findPlaceToPick({ search, query: 'padova', index: 0 })).toBeNull()
  expect(findPlaceToPick({ search, query: '', index: 0 })).toBeNull()
  expect(findPlaceToPick({ search: { ...search, places: [] }, query: 'venezia', index: -1 })).toBeNull()
})
