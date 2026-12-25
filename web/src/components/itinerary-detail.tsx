import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import type { Itinerary, Leg, LegAlternative, Place } from '../api/contract.ts'
import type { Endpoint } from '../lib/endpoints.ts'
import { canGuide } from '../lib/guided-journey.ts'
import { formatClock, formatDistance, formatDuration, formatNetworkChangeWalk, formatStopCount, getDayOffset } from '../lib/format.ts'
import {
  describeOtherStop,
  describeTransitLeg,
  getLegLabel,
  getLegOperator,
  getLineLabel,
  getNetworkChange,
  getWaitSeconds,
  getWalkDescription,
  isSharedLeg,
  listShownLegs,
  MODE_LABELS,
  resolveLegColors,
  resolveLineColors,
  type NetworkChange,
} from '../lib/legs.ts'
import type { ParkedVehicle } from '../lib/own-vehicle-choice.ts'
import { getParkingLabel } from '../lib/own-vehicle.ts'
import { getArrivalTime, getDepartureTime, getLiveStatus } from '../lib/realtime.ts'
import { describeRental } from '../lib/sharing.ts'
import { AlertList } from './alert-list.tsx'
import { ItinerarySummary } from './itinerary-list.tsx'
import { LegChip, LegChips, LineChip } from './leg-chips.tsx'
import { LiveBadge } from './live-badge.tsx'
import { LiveClock } from './live-clock.tsx'
import { ModeIcon } from './mode-icon.tsx'
import { OwnLegStep } from './own-vehicle-steps.tsx'
import { RentalLink } from './rental-link.tsx'

const MIN_WAIT_SHOWN_S = 60

export interface ItineraryDetailProps {
  itinerary: Itinerary
  origin: Endpoint | null
  destination: Endpoint | null
  /** Service date the search started from, see `ItinerarySummary`. */
  referenceDate: string | null
  onBack: () => void
  guidanceError?: ReactNode
  /** Start the guidance. */
  onStart: (itinerary: Itinerary) => void
  /** Look for the way back to the own vehicle, where this itinerary leaves it. */
  onGoBack: (parked: ParkedVehicle) => void
}

/** Step-by-step list of the selected itinerary. */
export function ItineraryDetail({ itinerary, origin, destination, referenceDate, onBack, guidanceError, onStart, onGoBack }: ItineraryDetailProps) {
  const placeName = (place: Place, neighbour: Leg) => getPlaceName({ place, neighbour, origin, destination })
  const legs = listShownLegs(itinerary.legs)
  const lastLeg = itinerary.legs[itinerary.legs.length - 1]
  const [openedMs] = useState(Date.now)
  const backRef = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => {
    backRef.current?.focus({ preventScroll: true })
    backRef.current?.closest('.detail')?.scrollIntoView({ block: 'start' })
  }, [])

  return (
    <section className="detail" aria-label="Dettaglio itinerario">
      <button ref={backRef} type="button" className="button button--ghost detail__back" onClick={onBack}>
        ← Tutti i risultati
      </button>
      <div className="detail__header">
        <ItinerarySummary itinerary={itinerary} referenceDate={referenceDate} />
        <LegChips legs={itinerary.legs} />
        {guidanceError}
        {canGuide(itinerary, openedMs) && (
          <button type="button" className="button button--primary detail__start" onClick={() => onStart(itinerary)}>
            Avvia
          </button>
        )}
      </div>
      <ol className="steps">
        {legs.map((leg, index) => {
          const previous = legs[index - 1]
          const waitS = previous ? getWaitSeconds({ previous, next: leg }) : 0
          return (
            <li key={`${index}-${leg.mode}`} className="steps__group">
              {waitS >= MIN_WAIT_SHOWN_S && (
                <div className="step step--wait">
                  <span className="step__time" />
                  <span className="step__rail step__rail--wait" aria-hidden="true" />
                  <span className="step__body">Attesa {formatDuration(waitS)}</span>
                </div>
              )}
              <LegSteps
                leg={leg}
                next={legs[index + 1]}
                change={getNetworkChange({ legs, index })}
                fromName={placeName(leg.from, previous ?? leg)}
                toName={placeName(leg.to, legs[index + 1] ?? leg)}
                isWithBicycle={itinerary.vehicle_use === 'on_board'}
                onGoBack={onGoBack}
              />
            </li>
          )
        })}
        <li className="step step--end">
          <span className="step__time">{formatClock(lastLeg.arrival)}</span>
          <span className="step__dot step__dot--destination" aria-hidden="true" />
          <span className="step__body">
            <span>
              <strong>Arrivo</strong> · {placeName(lastLeg.to, lastLeg)}
            </span>
          </span>
        </li>
      </ol>
    </section>
  )
}

interface LegStepsProps {
  leg: Leg
  next: Leg | undefined
  change: NetworkChange | null
  fromName: string
  toName: string
  /** The traveller has it with them on the whole journey, in hand where they walk. */
  isWithBicycle: boolean
  onGoBack: (parked: ParkedVehicle) => void
}

function LegSteps({ leg, next, change, fromName, toName, isWithBicycle, onGoBack }: LegStepsProps) {
  if (leg.own_vehicle) return <OwnLegStep leg={leg} next={next} fromName={fromName} toName={toName} onGoBack={onGoBack} />
  if (isSharedLeg(leg)) return <SharedLegStep leg={leg} />
  if (leg.mode === 'walk')
    return (
      <div className={`step step--walk${change ? ' step--network-change' : ''}`}>
        <span className="step__time">{formatClock(leg.departure)}</span>
        <span className="step__rail step__rail--walk" aria-hidden="true" />
        <span className="step__body">
          {/* The badge of a network change already gives the walk's distance and time. */}
          {change ? (
            <NetworkChangeBadge change={change} />
          ) : (
            <span className="step__mode">
              <ModeIcon mode="walk" />
              {MODE_LABELS.walk} {formatDistance(leg.distance_m)} · {formatDuration(leg.duration_s)}
            </span>
          )}
          {isWithBicycle && <span className="step__sub">Con la bici a mano</span>}
          <span className="step__sub">{getWalkDescription({ leg, fromName, toName })}</span>
        </span>
      </div>
    )

  const { color } = resolveLegColors(leg)
  const stopsRidden = leg.intermediate_stops.length + 1
  const operator = getLegOperator(leg)
  const departure = getLiveStatus(getDepartureTime(leg))
  const arrival = getLiveStatus(getArrivalTime(leg))
  const transit = (
    <div className="step step--transit">
      <span className="step__time">
        <LiveClock time={getDepartureTime(leg)} />
        <span className="step__time-end">
          <LiveClock time={getArrivalTime(leg)} />
        </span>
      </span>
      <span className="step__rail" style={{ background: color }} aria-hidden="true" />
      <span className="step__body">
        <span className="step__mode">
          <LegChip leg={leg} />
          <LiveBadge status={departure} />
          {leg.headsign && <span className="step__headsign">direzione {leg.headsign}</span>}
        </span>
        {operator && (
          <span className="step__operator">
            Operatore: <strong>{operator}</strong>
            {leg.mode === 'rail' && leg.route?.long_name ? ` · ${leg.route.long_name}` : ''}
          </span>
        )}
        {leg.tight_change && <span className="step__tight-change">{describeTightChange(leg)}</span>}
        {leg.bicycles && <span className="step__sub">Bici ammessa</span>}
        <span className="step__stop">
          Sali a <strong>{fromName}</strong>
        </span>
        <details className="step__intermediate">
          <summary>
            {formatStopCount(stopsRidden)} · {formatDuration(leg.duration_s)} · {describeTransitLeg(leg)}
          </summary>
          {leg.intermediate_stops.length > 0 ? (
            <ul>
              {leg.intermediate_stops.map((stop, index) => (
                // A loop line can call at the same stop twice, so the id alone is not a key.
                <li key={`${index}-${stop.stop_id}`}>
                  {stop.is_skipped ? (
                    <>
                      <s>{stop.name}</s> <LiveBadge status={{ kind: 'canceled', text: 'non ferma qui' }} />
                    </>
                  ) : (
                    <>
                      <span className="step__intermediate-time">{formatClock(stop.departure)}</span> {stop.name}
                    </>
                  )}
                </li>
              ))}
            </ul>
          ) : (
            <p>Nessuna fermata intermedia.</p>
          )}
        </details>
        <span className="step__stop">
          Scendi a <strong>{toName}</strong> {arrival?.text !== departure?.text && <LiveBadge status={arrival} />}
        </span>
        <Alternatives leg={leg} />
        <AlertList alerts={leg.alerts} />
      </span>
    </div>
  )
  if (!change) return transit
  // Two networks meeting at one place: the change has no walk leg of its own.
  return (
    <>
      <div className="step step--network-change">
        <span className="step__time" />
        <span className="step__rail step__rail--walk" aria-hidden="true" />
        <span className="step__body">
          <NetworkChangeBadge change={change} />
        </span>
      </div>
      {transit}
    </>
  )
}

/** The other departures between the two stops of a ride: `Altre partenze: 08:12, 08:41`, each with its line when open. */
function Alternatives({ leg }: { leg: Leg }) {
  if (leg.alternatives.length === 0) return null
  const clock = (time: string) => formatClockFrom({ from: leg.departure, time })
  return (
    <details className="step__intermediate step__alternatives">
      <summary>Altre partenze: {leg.alternatives.map(({ departure }) => clock(departure)).join(', ')}</summary>
      <ul>
        {leg.alternatives.map((other) => {
          const line = { feedId: other.feed_id, mode: other.mode, route: other.route }
          const stop = describeOtherStop({ leg, other })
          return (
            <li key={`${other.trip_id}-${other.departure}`}>
              <span className="step__intermediate-time">
                {clock(other.departure)} → {clock(other.arrival)}
              </span>
              <LineChip mode={other.mode} label={getLineLabel(line)} colors={resolveLineColors(line)} />
              <LiveBadge status={getLiveStatus(getDepartureTime(other))} />
              {other.headsign && <span>direzione {other.headsign}</span>}
              {stop && <span>{stop}</span>}
              {other.to.name !== leg.to.name && <span>fino a {other.to.name}</span>}
              {!other.keeps_connections && <em>non arriva in tempo per il resto del viaggio</em>}
            </li>
          )
        })}
      </ul>
    </details>
  )
}

/** What a missed connection costs, as far as the core knows. */
function describeTightChange(leg: Leg) {
  const next = getNextDeparture(leg)
  if (!next) return 'Cambio stretto: se lo perdi, non risultano altre corse tra queste fermate.'
  const stop = describeOtherStop({ leg, other: next })
  const when = formatClockFrom({ from: leg.departure, time: next.departure })
  const at = `alle ${when}${stop ? ` ${stop}` : ''}.`
  return next.keeps_connections
    ? `Cambio stretto: se lo perdi, la prossima corsa utile parte ${at}`
    : `Cambio stretto: se lo perdi, la prossima corsa parte ${at} Cerca di nuovo il resto del viaggio.`
}

/** Prefer a ride that keeps the connections. Otherwise give the next departure. */
function getNextDeparture({ departure, alternatives }: Leg): LegAlternative | undefined {
  const later = alternatives.filter((other) => Date.parse(other.departure) > Date.parse(departure))
  return later.filter((ride) => ride.keeps_connections).sort((a, b) => Date.parse(a.arrival) - Date.parse(b.arrival))[0] ?? later[0]
}

/** `08:41`, or `08:41 (+1)` on the day after `from` and `23:41 (−1)` on the one before. */
function formatClockFrom({ from, time }: { from: string; time: string }) {
  const days = getDayOffset({ from, to: time })
  return days === 0 ? formatClock(time) : `${formatClock(time)} (${days > 0 ? '+' : '−'}${Math.abs(days)})`
}

/** Ride on a shared vehicle: what it is, where to take and leave it, range, price and the operator's link. */
function SharedLegStep({ leg }: { leg: Leg }) {
  const { rental } = leg
  const facts = rental ? describeRental(rental) : ''
  return (
    <div className="step step--shared">
      <span className="step__time">
        {formatClock(leg.departure)}
        <span className="step__time-end">{formatClock(leg.arrival)}</span>
      </span>
      <span className="step__rail step__rail--shared" aria-hidden="true" />
      <span className="step__body">
        <span className="step__mode">
          <LegChip leg={leg} />
          {rental?.type_name && <span className="step__headsign">{rental.type_name}</span>}
        </span>
        {leg.from.station_id === null ? (
          <span>Prendi il mezzo in strada</span>
        ) : (
          <span>
            Ritira alla stazione <strong>{leg.from.name}</strong>
          </span>
        )}
        <span className="step__sub">
          {formatDistance(leg.distance_m)} · {formatDuration(leg.duration_s)}
          {facts && ` · ${facts}`}
        </span>
        {leg.to.station_id === null ? (
          <span>Lascia il mezzo dove l'operatore lo consente</span>
        ) : (
          <span>
            Riconsegna alla stazione <strong>{leg.to.name}</strong>
          </span>
        )}
        {rental && <RentalLink rental={rental} />}
      </span>
    </div>
  )
}

/** `⇄ Cambio rete  ACTV → Trenitalia · 161 m a piedi · 2 min` */
function NetworkChangeBadge({ change }: { change: NetworkChange }) {
  return (
    <span className="network-change">
      <span className="network-change__badge">
        <span aria-hidden="true">⇄</span> Cambio rete
      </span>
      <span className="network-change__text">
        <strong>
          {change.fromOperator} → {change.toOperator}
        </strong>{' '}
        · {formatNetworkChangeWalk(change)}
      </span>
    </span>
  )
}

/**
 * The core names request points `Origin`/`Destination`: show the name of
 * the chosen place or address, else "Partenza" / "Destinazione". It has no name for a
 * vehicle in the street: show its kind, that of the `neighbour` leg. Some parking places
 * have none either.
 */
function getPlaceName({ place, neighbour, origin, destination }: { place: Place; neighbour: Leg; origin: Endpoint | null; destination: Endpoint | null }) {
  if (place.stop_id !== null || place.station_id !== null) return place.name
  if (place.name === 'Origin') return origin?.isNamed ? origin.label : 'Partenza'
  if (place.name === 'Destination') return destination?.isNamed ? destination.label : 'Destinazione'
  return place.name || (place.parking ? getParkingLabel(place.parking) : getLegLabel(neighbour))
}
