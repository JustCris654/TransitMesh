import { describe, expect, it } from 'vitest'
import type { StopDeparture, StopTimetable } from '../api/contract.ts'
import { findNextDepartures } from './next-departures.ts'

const toDeparture = (departure: string): StopDeparture => ({
  trip_id: departure, route: null, feed_id: 'f', headsign: null, departure, scheduled_departure: null, realtime_state: null,
})

/** A stop with a night bus: its trips after midnight, until 29:42, belong to the service day before. */
const DAYS: Record<string, string[]> = {
  '2026-10-25': ['2026-10-25T06:10:00+01:00'],
  '2026-12-08': ['2026-12-08T22:00:00+01:00', '2026-12-09T00:40:00+01:00', '2026-12-09T05:42:00+01:00'],
  '2026-12-09': ['2026-12-09T06:10:00+01:00', '2026-12-09T22:00:00+01:00', '2026-12-10T00:40:00+01:00'],
  '2026-12-10': ['2026-12-10T06:10:00+01:00'],
}

async function findAt(now: string, count: number) {
  const asked: string[] = []
  const fetchDay = async (date: string): Promise<StopTimetable> => {
    asked.push(date)
    if (!DAYS[date]) throw new Error('out of range')
    return { departures: DAYS[date].map(toDeparture), alerts: [] }
  }
  const { departures } = await findNextDepartures({ fetchDay, count, nowMs: Date.parse(now), timeZone: 'Europe/Rome' })
  return { asked, times: departures.map(({ departure }) => departure.slice(5, 16)) }
}

describe('findNextDepartures', () => {
  it('does not ask for tomorrow when enough departures are left', async () => {
    expect(await findAt('2026-12-09T06:10:40+01:00', 2)).toEqual({ asked: ['2026-12-09', '2026-12-08'], times: ['12-09T06:10', '12-09T22:00'] })
  })

  it('finds the last trips of the day before until the morning, and the first of tomorrow in the evening', async () => {
    expect(await findAt('2026-12-09T00:30:00+01:00', 2)).toEqual({ asked: ['2026-12-09', '2026-12-08'], times: ['12-09T00:40', '12-09T05:42'] })
    expect((await findAt('2026-12-09T05:00:00+01:00', 2)).times).toEqual(['12-09T05:42', '12-09T06:10'])
    expect((await findAt('2026-12-09T21:00:00+01:00', 3)).times).toEqual(['12-09T22:00', '12-10T00:40', '12-10T06:10'])
  })

  it('asks for the days next to one of 25 hours', async () => {
    expect(await findAt('2026-10-25T00:30:00+02:00', 2)).toEqual({ asked: ['2026-10-25', '2026-10-24', '2026-10-26'], times: ['10-25T06:10'] })
  })

  it('does without tomorrow at the end of the timetable', async () => {
    expect((await findAt('2026-12-10T05:00:00+01:00', 3)).times).toEqual(['12-10T06:10'])
  })
})
