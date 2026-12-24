import type { Itinerary, OwnVehicle, PlanWarning, Timing } from '../api/contract.ts'
import { describeError } from '../api/errors.ts'
import type { MoreState, PlanState } from '../hooks/use-plan.ts'
import type { Endpoint } from '../lib/endpoints.ts'
import { formatGraphTimings, formatTiming, formatWeekdayDate } from '../lib/format.ts'
import type { Direction } from '../lib/more-itineraries.ts'
import { describeWarning } from '../lib/networks.ts'
import { MAX_RIDE_MAX_S, type ParkedVehicle } from '../lib/own-vehicle-choice.ts'
import { OWN_VEHICLE_WORDS } from '../lib/own-vehicle.ts'
import { describeEmptyResultsHint } from '../lib/search-options.ts'
import { ItineraryDetail } from './itinerary-detail.tsx'
import { ItineraryList } from './itinerary-list.tsx'

export interface ResultsPanelProps {
  planState: PlanState
  /** The one drawn on the map. */
  selectedItinerary: Itinerary | null
  /** Show the steps of the selected itinerary instead of the list. */
  isDetailOpen: boolean
  origin: Endpoint | null
  destination: Endpoint | null
  /** Service date (`YYYY-MM-DD`) the current search started from. */
  referenceDate: string | null
  isMock: boolean
  /** Select an itinerary and show its steps. */
  onOpen: (key: string) => void
  onBack: () => void
  onRetry: () => void
  /** Start the guidance of an itinerary. */
  onStart: (itinerary: Itinerary) => void
  /** Look for the way back to the own vehicle, where an itinerary leaves it. */
  onGoBack: (parked: ParkedVehicle) => void
  /** Look for itineraries before or after those in the list. */
  onMore: (direction: Direction) => void
}

/** Idle hint, loading, error, empty, result list or the steps of the selected itinerary. */
export function ResultsPanel({
  planState,
  selectedItinerary,
  isDetailOpen,
  origin,
  destination,
  referenceDate,
  isMock,
  onOpen,
  onBack,
  onRetry,
  onStart,
  onGoBack,
  onMore,
}: ResultsPanelProps) {
  if (planState.status === 'idle')
    return <p className="results__hint">Scegli partenza e arrivo, per nome o sulla mappa, poi premi «Cerca».</p>

  if (planState.status === 'loading')
    return (
      <div className="results__loading" role="status" aria-live="polite">
        <span className="results__loading-label">
          <span className="spinner" aria-hidden="true" />
          Cerco gli itinerari…
        </span>
        <div className="skeleton" aria-hidden="true" />
        <div className="skeleton" aria-hidden="true" />
        <div className="skeleton" aria-hidden="true" />
      </div>
    )

  if (planState.status === 'error') {
    const { title, hint, technical, isRetryable } = describeError({ error: planState.error })
    return (
      <div className="results__error" role="alert">
        <strong>{title}</strong>
        {hint && <span>{hint}</span>}
        {isRetryable && (
          <button type="button" className="button button--ghost" onClick={onRetry}>
            Riprova
          </button>
        )}
        {technical && (
          <details className="results__error-detail">
            <summary>Dettagli tecnici</summary>
            <code>{technical}</code>
          </details>
        )}
      </div>
    )
  }

  const { itineraries, timing, warnings } = planState.response
  if (selectedItinerary && isDetailOpen)
    return (
      <>
        <ItineraryDetail
          itinerary={selectedItinerary}
          origin={origin}
          destination={destination}
          referenceDate={referenceDate}
          onBack={onBack}
          onStart={onStart}
          onGoBack={onGoBack}
        />
        <Warnings warnings={warnings} />
        <TimingNote timing={timing} isMock={isMock} />
      </>
    )

  if (itineraries.length === 0)
    return (
      <>
        <div className="results__empty" role="status">
          <strong>Nessun itinerario trovato.</strong>
          <span>
            {describeEmptyResultsHint({
              searchWindowS: planState.request.search_window_s,
              maxAccessM: planState.request.max_access_m,
              isArriveBy: planState.request.arrive_by,
              isLimited: planState.request.max_transfers !== undefined || (planState.request.avoid_modes ?? []).length > 0,
            })}
          </span>
        </div>
        <Warnings warnings={warnings} />
        <TimingNote timing={timing} isMock={isMock} />
      </>
    )

  const { own_vehicle: ownVehicle } = planState.request
  const dateLabel = referenceDate ? formatWeekdayDate(referenceDate) : ''
  return (
    <>
      <h2 className="results__title">
        {itineraries.length === 1 ? '1 itinerario' : `${itineraries.length} itinerari`}
        {dateLabel && <span className="results__date"> · {dateLabel}</span>}
      </h2>
      {ownVehicle && itineraries.every(({ vehicle_use }) => vehicle_use === null) && <p className="results__hint">{describeMissingOwn(ownVehicle)}</p>}
      <ItineraryList itineraries={itineraries} selectedItinerary={selectedItinerary} referenceDate={referenceDate} onOpen={onOpen} />
      <MoreItineraries more={planState.more} onMore={onMore} />
      <Warnings warnings={warnings} />
      <TimingNote timing={timing} isMock={isMock} />
    </>
  )
}

/** A longer way to a stop is of use only on the way out, and a car often has none that is worth it. */
function describeMissingOwn({ mode, uses, parked_at, max_ride_s = 0 }: OwnVehicle) {
  const isShort = mode !== 'car' && !parked_at && uses.some((use) => use !== 'whole_way') && max_ride_s < MAX_RIDE_MAX_S
  return `Nessun itinerario con ${OWN_VEHICLE_WORDS[mode].the}${isShort ? ': prova con un tempo massimo più lungo' : ''}.`
}

const MORE_BUTTONS: [Direction, string, string][] = [
  ['earlier', '↑ Prima', 'Cerca itinerari prima di questi'],
  ['later', '↓ Dopo', 'Cerca itinerari dopo questi'],
]

function MoreItineraries({ more, onMore }: { more: MoreState | null; onMore: (direction: Direction) => void }) {
  const isLoading = more?.status === 'loading'
  return (
    <div className="results__more">
      {MORE_BUTTONS.map(([direction, label, description]) => (
        // `aria-disabled` keeps the focus on the button while it searches.
        <button
          key={direction}
          type="button"
          className="button button--chip"
          aria-label={description}
          aria-disabled={isLoading}
          onClick={() => !isLoading && onMore(direction)}
        >
          {isLoading && more.direction === direction ? 'Cerco…' : label}
        </button>
      ))}
      <span role="status">{more && describeMore(more)}</span>
    </div>
  )
}

function describeMore(more: MoreState) {
  if (more.status === 'loading') return null
  if (more.status === 'error') return 'Ricerca non riuscita, riprova.'
  const place = more.direction === 'earlier' ? 'prima' : 'dopo'
  if (more.added === 0) return `Niente altro ${place}: prova una finestra di ricerca più ampia.`
  return more.added === 1 ? `1 itinerario in più ${place}` : `${more.added} itinerari in più ${place}`
}

/** Non-fatal `Plan` warnings: a network left out of this plan. */
function Warnings({ warnings }: { warnings: PlanWarning[] }) {
  if (warnings.length === 0) return null
  return (
    <ul className="results__warnings" role="status">
      {warnings.map((warning, index) => (
        <li key={`${index}-${warning.code}-${warning.graph_id ?? ''}`} title={warning.message}>
          {describeWarning(warning)}
        </li>
      ))}
    </ul>
  )
}

function TimingNote({ timing, isMock }: { timing: Timing; isMock: boolean }) {
  const graphs = formatGraphTimings(timing)
  return (
    <p className="timing" title="Tempo di risposta del core, tempo passato nelle chiamate ai grafi e loro numero">
      {formatTiming(timing)}
      {isMock && <span className="timing__mock"> · dati simulati</span>}
      {graphs.length > 1 && <span className="timing__graphs">{graphs.join(' · ')}</span>}
    </p>
  )
}
