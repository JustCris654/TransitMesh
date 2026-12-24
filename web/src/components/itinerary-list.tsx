import type { Itinerary } from '../api/contract.ts'
import { formatChanges, formatClock, formatDistance, formatDuration, getDayOffset } from '../lib/format.ts'
import { countNetworkChanges, getItineraryKey, isTransitLeg } from '../lib/legs.ts'
import { NO_TRAFFIC } from '../lib/own-vehicle.ts'
import { collectAlerts } from '../lib/realtime.ts'
import { describeRides } from '../lib/sharing.ts'
import { LegChips } from './leg-chips.tsx'

/** Clickable itinerary cards: times, total duration, changes, walking and leg chips. */
export function ItineraryList({
  itineraries,
  selectedItinerary,
  referenceDate,
  onOpen,
}: {
  itineraries: Itinerary[]
  /** The one drawn on the map. */
  selectedItinerary: Itinerary | null
  referenceDate: string | null
  onOpen: (key: string) => void
}) {
  return (
    <ul className="itineraries">
      {itineraries.map((itinerary) => {
        const key = getItineraryKey(itinerary)
        return (
          <li key={key}>
            <button type="button" className="itinerary-card" aria-current={itinerary === selectedItinerary || undefined} onClick={() => onOpen(key)}>
              <ItinerarySummary itinerary={itinerary} referenceDate={referenceDate} />
              <LegChips legs={itinerary.legs} />
              <CardWarnings itinerary={itinerary} />
            </button>
          </li>
        )
      })}
    </ul>
  )
}

/** The texts are in the detail: a card only says that there is something to read. */
function CardWarnings({ itinerary: { legs, vehicle_use } }: { itinerary: Itinerary }) {
  const alerts = collectAlerts(legs).length
  const isBicycleUnsure = vehicle_use === 'on_board' && legs.some((leg) => leg.bicycles?.state === 'unknown')
  const warnings = [isBicycleUnsure && 'Bici a bordo da verificare', alerts > 0 && (alerts === 1 ? '1 avviso' : `${alerts} avvisi`)].filter(Boolean)
  if (warnings.length === 0) return null
  return (
    <span className="card-warnings">
      <span aria-hidden="true">⚠</span> {warnings.join(' · ')}
    </span>
  )
}

/**
 * Times, duration and changes of one itinerary. `+1` marks a time on the day
 * after `referenceDate` (the service date the search started from, so a
 * 23:50 search shows `00:06+1`), `−1` one on the day before (an early arrival
 * can mean leaving the evening before); without it, after the itinerary's own start.
 */
export function ItinerarySummary({ itinerary, referenceDate }: { itinerary: Itinerary; referenceDate: string | null }) {
  const from = referenceDate ?? itinerary.departure
  return (
    <div className="itinerary-summary">
      <span className="itinerary-summary__times">
        {formatClock(itinerary.departure)}
        <DayOffset days={getDayOffset({ from, to: itinerary.departure })} /> – {formatClock(itinerary.arrival)}
        <DayOffset days={getDayOffset({ from, to: itinerary.arrival })} />
      </span>
      <span className="itinerary-summary__duration">{formatDuration(itinerary.duration_s)}</span>
      <span className="itinerary-summary__meta">
        {describeItinerary(itinerary)}
      </span>
    </div>
  )
}

/** `1 cambio · 2,1 km in bici · 300 m a piedi`, or `solo a piedi · 1,2 km`. */
function describeItinerary(itinerary: Itinerary) {
  const walk = formatDistance(itinerary.walk_distance_m)
  const rides = describeRides(itinerary.legs)
  const hasTransit = itinerary.legs.some(isTransitLeg)
  if (!hasTransit && rides.length === 0) return `solo a piedi · ${walk}`
  const changes = formatChanges({ transfers: itinerary.transfers, networkChanges: countNetworkChanges(itinerary) })
  const isByOwnCar = itinerary.legs.some((leg) => leg.own_vehicle && leg.mode === 'car')
  return [
    ...(hasTransit ? [changes] : []),
    ...rides,
    // With the own vehicle there is often no walk at all.
    ...(itinerary.walk_distance_m > 0 || itinerary.vehicle_use === null ? [`${walk} a piedi`] : []),
    ...(isByOwnCar ? [NO_TRAFFIC] : []),
  ].join(' · ')
}

function DayOffset({ days }: { days: number }) {
  if (days === 0) return null
  const count = Math.abs(days)
  const when = days > 0 ? 'dopo' : 'prima'
  return (
    <sup className="day-offset" title={count === 1 ? `il giorno ${when}` : `${count} giorni ${when}`}>
      {days > 0 ? '+' : '−'}
      {count}
    </sup>
  )
}
