import type { Itinerary, Leg, Place } from '../api/contract.ts'
import type { Endpoint } from '../lib/endpoints.ts'
import { formatClock, formatDistance, formatDuration, formatNetworkChangeWalk, formatStopCount } from '../lib/format.ts'
import {
  describeTransitLeg,
  getLegOperator,
  getNetworkChange,
  getWaitSeconds,
  getWalkDescription,
  isSharedLeg,
  MODE_LABELS,
  resolveLegColors,
  type NetworkChange,
} from '../lib/legs.ts'
import { getArrivalTime, getDepartureTime, getLiveStatus, type LiveTime } from '../lib/realtime.ts'
import { describeRental, detectPlatform, getRentalUrl } from '../lib/sharing.ts'
import { AlertList } from './alert-list.tsx'
import { ItinerarySummary } from './itinerary-list.tsx'
import { LegChip, LegChips } from './leg-chips.tsx'
import { LiveBadge } from './live-badge.tsx'
import { ModeIcon } from './mode-icon.tsx'

const MIN_WAIT_SHOWN_S = 60

export interface ItineraryDetailProps {
  itinerary: Itinerary
  origin: Endpoint | null
  destination: Endpoint | null
  /** Service date the search started from, see `ItinerarySummary`. */
  referenceDate: string | null
  onBack: () => void
}

/** Step-by-step list of the selected itinerary. */
export function ItineraryDetail({ itinerary, origin, destination, referenceDate, onBack }: ItineraryDetailProps) {
  const placeName = (place: Place) => getPlaceName({ place, origin, destination })
  const lastLeg = itinerary.legs[itinerary.legs.length - 1]

  return (
    <section className="detail" aria-label="Dettaglio itinerario">
      <button type="button" className="button button--ghost detail__back" onClick={onBack}>
        ← Tutti i risultati
      </button>
      <div className="detail__header">
        <ItinerarySummary itinerary={itinerary} referenceDate={referenceDate} />
        <LegChips legs={itinerary.legs} />
      </div>
      <ol className="steps">
        {itinerary.legs.map((leg, index) => {
          const previous = itinerary.legs[index - 1]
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
                change={getNetworkChange({ legs: itinerary.legs, index })}
                fromName={placeName(leg.from)}
                toName={placeName(leg.to)}
              />
            </li>
          )
        })}
        <li className="step step--end">
          <span className="step__time">{formatClock(lastLeg.arrival)}</span>
          <span className="step__dot step__dot--destination" aria-hidden="true" />
          <span className="step__body">
            <span>
              <strong>Arrivo</strong> · {placeName(lastLeg.to)}
            </span>
          </span>
        </li>
      </ol>
    </section>
  )
}

function LegSteps({ leg, change, fromName, toName }: { leg: Leg; change: NetworkChange | null; fromName: string; toName: string }) {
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
        <StepTime time={getDepartureTime(leg)} />
        <span className="step__time-end">
          <StepTime time={getArrivalTime(leg)} />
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

/** The best known time, under the timetable's when they differ; struck through when the trip does not run. */
function StepTime({ time: { state, time, scheduled } }: { time: LiveTime }) {
  const clock = formatClock(time)
  if (state === 'canceled') return <s>{clock}</s>
  const isMoved = scheduled !== null && formatClock(scheduled) !== clock
  return (
    <span>
      {isMoved && (
        <s className="step__time-scheduled" title="Orario previsto">
          <span className="visually-hidden">Orario previsto </span>
          {formatClock(scheduled)}
        </s>
      )}
      {clock}
    </span>
  )
}

/** Ride on a shared vehicle: what it is, where to take and leave it, range, price and the operator's link. */
function SharedLegStep({ leg }: { leg: Leg }) {
  const { rental } = leg
  const facts = rental ? describeRental(rental) : ''
  const url = rental && getRentalUrl({ rental, platform: detectPlatform(navigator) })
  // An app link must not leave an empty tab behind.
  const linkTarget = url?.startsWith('http') ? { target: '_blank', rel: 'noopener noreferrer' } : {}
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
        {rental && url && (
          <a className="button button--chip button--small step__rental-link" href={url} {...linkTarget}>
            Apri {rental.system_name || 'il sito'} <span aria-hidden="true">↗</span>
          </a>
        )}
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
 * The core names request points `Origin`/`Destination`: show the sample's name
 * when the user picked one, else "Partenza" / "Destinazione".
 */
function getPlaceName({ place, origin, destination }: { place: Place; origin: Endpoint | null; destination: Endpoint | null }) {
  if (place.stop_id !== null || place.station_id !== null) return place.name
  if (place.name === 'Origin') return origin?.isNamed ? origin.label : 'Partenza'
  if (place.name === 'Destination') return destination?.isNamed ? destination.label : 'Destinazione'
  return place.name || 'Mezzo condiviso'
}
