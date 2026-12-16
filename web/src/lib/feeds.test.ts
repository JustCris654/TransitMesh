import { describe, expect, it } from 'vitest'
import type { PlanResponse, StopsResponse } from '../api/contract.ts'
import { collectPlanFeedIds, collectStopsFeedIds, getFeedValidity, getFeedsWithoutTimetable, isDateInValidity } from './feeds.ts'

describe('getFeedValidity', () => {
  it('returns the range of the single MVP feed', () => {
    expect(getFeedValidity([{ valid_from: '2026-11-16', valid_to: '2027-01-15' }])).toEqual({ from: '2026-11-16', to: '2027-01-15' })
  })

  const feeds = [
    { feed_id: 'actv-aut', valid_from: '2026-11-16', valid_to: '2027-01-15' },
    { feed_id: 'mom-treviso', valid_from: '2026-11-29', valid_to: '2027-03-31' },
  ]

  it('spans several feeds: the core only refuses a date outside all of them', () => {
    expect(getFeedValidity(feeds)).toEqual({ from: '2026-11-16', to: '2027-03-31' })
  })

  it('lists the feeds without a timetable on a date', () => {
    expect(getFeedsWithoutTimetable({ feeds, dateTime: '2026-12-01T08:00' })).toEqual([])
    expect(getFeedsWithoutTimetable({ feeds, dateTime: '2026-11-28T08:00' }).map((feed) => feed.feed_id)).toEqual(['mom-treviso'])
    expect(getFeedsWithoutTimetable({ feeds, dateTime: '2027-02-01T08:00' }).map((feed) => feed.feed_id)).toEqual(['actv-aut'])
    expect(getFeedsWithoutTimetable({ feeds, dateTime: '' })).toEqual([])
    expect(getFeedsWithoutTimetable({ feeds: undefined, dateTime: '2026-12-01T08:00' })).toEqual([])
  })

  it('is unknown without feeds', () => {
    expect(getFeedValidity([])).toBeNull()
    expect(getFeedValidity(undefined)).toBeNull()
  })
})

describe('isDateInValidity', () => {
  const validity = { from: '2026-11-16', to: '2027-01-15' }

  it('checks the date part of a datetime-local value, bounds included', () => {
    expect(isDateInValidity({ dateTime: '2026-11-16T00:00', validity })).toBe(true)
    expect(isDateInValidity({ dateTime: '2027-01-15T23:59', validity })).toBe(true)
    expect(isDateInValidity({ dateTime: '2026-11-15T23:59', validity })).toBe(false)
    expect(isDateInValidity({ dateTime: '2027-03-01T08:00', validity })).toBe(false)
  })

  it('leaves the decision to the core when it cannot tell', () => {
    expect(isDateInValidity({ dateTime: '2027-03-01T08:00', validity: null })).toBe(true)
    expect(isDateInValidity({ dateTime: '', validity })).toBe(true)
  })
})

describe('collectPlanFeedIds and collectStopsFeedIds', () => {
  it('collects unique feed_ids from legs and places defensively', () => {
    const plan = {
      itineraries: [
        {
          legs: [
            {
              mode: 'walk',
              feed_id: null,
              from: { name: 'Origin', lat: 45, lon: 12, stop_id: null, feed_id: null },
              to: { name: 'Stop A', lat: 45, lon: 12, stop_id: '1', feed_id: 'actv-aut' },
            },
            {
              mode: 'rail',
              feed_id: 'trenitalia-veneto',
              from: { name: 'Stazione', lat: 45, lon: 12, stop_id: '2', feed_id: 'trenitalia-veneto' },
              to: { name: 'Treviso', lat: 45.6, lon: 12.2, stop_id: '3', feed_id: 'mom-treviso' },
            },
            { mode: 'bus' },
          ],
        },
      ],
    } as unknown as PlanResponse

    expect(collectPlanFeedIds(plan)).toEqual(['actv-aut', 'trenitalia-veneto', 'mom-treviso'])
    expect(collectPlanFeedIds(null)).toEqual([])
    expect(collectPlanFeedIds({ itineraries: [] })).toEqual([])
  })

  it('collects unique feed_ids from /stops defensively', () => {
    const stops = {
      stops: [
        { stop_id: '1', name: 'A', lat: 45, lon: 12, feed_id: 'actv-aut' },
        { stop_id: '2', name: 'B', lat: 45, lon: 12, feed_id: 'mom-treviso' },
        { stop_id: '3', name: 'C', lat: 45, lon: 12, feed_id: 'actv-aut' },
        { stop_id: '4', name: 'D', lat: 45, lon: 12, feed_id: '' },
      ],
    } as unknown as StopsResponse

    expect(collectStopsFeedIds(stops)).toEqual(['actv-aut', 'mom-treviso'])
    expect(collectStopsFeedIds(undefined)).toEqual([])
    expect(collectStopsFeedIds({ stops: [] })).toEqual([])
  })
})
