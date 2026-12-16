import type { DateString, FeedSummary, PlanResponse, StopsResponse } from '../api/contract.ts'

/** Inclusive service-date range (`YYYY-MM-DD`) in which at least one feed can have a timetable. */
export interface Validity {
  from: DateString
  to: DateString
}

const DATE_PREFIX = /^\d{4}-\d{2}-\d{2}/

/**
 * Dates the core accepts: with several graphs `/plan` only refuses a date
 * outside every feed (`date_out_of_range`), so this is the span from the
 * earliest `valid_from` to the latest `valid_to`. `null` without feeds.
 * A feed without a timetable on a date inside the span is only left out of
 * the plan, see `getFeedsWithoutTimetable`.
 */
export function getFeedValidity(feeds: Pick<FeedSummary, 'valid_from' | 'valid_to'>[] | undefined): Validity | null {
  if (!feeds || feeds.length === 0) return null
  // ISO dates sort as strings.
  const from = feeds.map((feed) => feed.valid_from).reduce((a, b) => (a < b ? a : b))
  const to = feeds.map((feed) => feed.valid_to).reduce((a, b) => (a > b ? a : b))
  return { from, to }
}

/** The feeds whose validity does not include the date part of `dateTime`. */
export function getFeedsWithoutTimetable<T extends Pick<FeedSummary, 'valid_from' | 'valid_to'>>({
  feeds,
  dateTime,
}: {
  feeds: T[] | undefined
  dateTime: string
}): T[] {
  const date = DATE_PREFIX.exec(dateTime)?.[0]
  if (!feeds || !date) return []
  return feeds.filter((feed) => date < feed.valid_from || date > feed.valid_to)
}

/**
 * Whether the date part of `dateTime` (`YYYY-MM-DD...`) is inside `validity`.
 * Unknown validity or an unparseable value counts as inside: the core decides.
 */
export function isDateInValidity({ dateTime, validity }: { dateTime: string; validity: Validity | null }) {
  const date = DATE_PREFIX.exec(dateTime)?.[0]
  if (!validity || !date) return true
  return date >= validity.from && date <= validity.to
}

/**
 * Unique `feed_id` values present in a `/plan` response (legs and their
 * `from` / `to` places), in encounter order. Reads fields defensively for
 * cores older than M4a.
 */
export function collectPlanFeedIds(response: Pick<PlanResponse, 'itineraries'> | null | undefined): string[] {
  const ids = new Set<string>()
  for (const itinerary of response?.itineraries ?? []) {
    for (const leg of itinerary?.legs ?? []) {
      addFeedId(ids, leg?.feed_id ?? null)
      addFeedId(ids, leg?.from?.feed_id ?? null)
      addFeedId(ids, leg?.to?.feed_id ?? null)
    }
  }
  return [...ids]
}

/** Unique `feed_id` values present in a `/stops` response, in encounter order. */
export function collectStopsFeedIds(response: Pick<StopsResponse, 'stops'> | null | undefined): string[] {
  const ids = new Set<string>()
  for (const stop of response?.stops ?? []) {
    addFeedId(ids, stop?.feed_id ?? null)
  }
  return [...ids]
}

function addFeedId(target: Set<string>, feedId: string | null | undefined) {
  if (typeof feedId === 'string' && feedId.length > 0) target.add(feedId)
}
