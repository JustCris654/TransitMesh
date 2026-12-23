import type { StopTimetable } from '../api/contract.ts'
import { toServiceDate } from './time.ts'

const DAY_MS = 86_400_000

/**
 * The next `count` departures of a stop, canceled ones included, and its
 * alerts. Reads today's service day, the day before, whose last trips can run
 * until the morning, and tomorrow when these have too few left.
 */
export async function findNextDepartures({
  fetchDay,
  count,
  nowMs,
  timeZone,
}: {
  fetchDay: (date: string) => Promise<StopTimetable>
  count: number
  nowMs: number
  timeZone: string
}): Promise<StopTimetable> {
  // Counted on the calendar: a day of a clock change does not last 24 hours.
  const todayMs = Date.parse(toServiceDate({ epochMs: nowMs, timeZone }))
  const toDate = (days: number) => new Date(todayMs + days * DAY_MS).toISOString().slice(0, 10)
  // A day outside the timetable has no departures; only today's failure counts.
  const fetchOther = (days: number) => fetchDay(toDate(days)).catch(() => null)
  const [today, yesterday] = await Promise.all([fetchDay(toDate(0)), fetchOther(-1)])

  const nowMinute = Math.floor(nowMs / 60_000)
  const pickNext = (days: (StopTimetable | null)[]) =>
    days
      .flatMap((day) => day?.departures ?? [])
      .filter(({ departure }) => Math.floor(Date.parse(departure) / 60_000) >= nowMinute)
      .sort((a, b) => Date.parse(a.departure) - Date.parse(b.departure))
      .slice(0, count)
  const departures = pickNext([yesterday, today])
  return { alerts: today.alerts, departures: departures.length < count ? pickNext([yesterday, today, await fetchOther(1)]) : departures }
}
