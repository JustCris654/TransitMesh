import type { DateString, FeedSummary, PlanResponse, StopsResponse } from '../api/contract.ts'

/** Inclusive service-date range (`YYYY-MM-DD`) in which at least one feed can have a timetable. */
export interface Validity {
  from: DateString
  to: DateString
}

const DATE_PREFIX = /^\d{4}-\d{2}-\d{2}/

/**
 * The dates on which one of the feeds can have a timetable: the span from the
 * earliest `valid_from` to the latest `valid_to`. `null` without feeds. `Plan`
 * refuses a date outside that of all feeds (`date_out_of_range`), or of all that are
 * at one end of a journey that it does not find. Any other feed without a timetable
 * is only left out of the plan, see `getFeedsWithoutTimetable`.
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

/** Unique `feed_id` values of a plan (legs and their `from` / `to` places), in encounter order. */
export function collectPlanFeedIds({ itineraries }: Pick<PlanResponse, 'itineraries'>): string[] {
  const legs = itineraries.flatMap((itinerary) => itinerary.legs)
  return collectFeedIds(legs.flatMap((leg) => [leg.feed_id, leg.from.feed_id, leg.to.feed_id]))
}

/** Unique `feed_id` values of a stop list, in encounter order. */
export function collectStopsFeedIds({ stops }: StopsResponse): string[] {
  return collectFeedIds(stops.map((stop) => stop.feed_id))
}

function collectFeedIds(feedIds: (string | null)[]) {
  return [...new Set(feedIds.filter((feedId) => feedId !== null))]
}
