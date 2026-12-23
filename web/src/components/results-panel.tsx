import type { Itinerary, PlanWarning, Timing } from '../api/contract.ts'
import { describeError } from '../api/errors.ts'
import type { PlanState } from '../hooks/use-plan.ts'
import type { Endpoint } from '../lib/endpoints.ts'
import type { Validity } from '../lib/feeds.ts'
import { formatGraphTimings, formatTiming, formatWeekdayDate } from '../lib/format.ts'
import { describeWarning } from '../lib/networks.ts'
import { describeEmptyResultsHint } from '../lib/search-options.ts'
import { ItineraryDetail } from './itinerary-detail.tsx'
import { ItineraryList } from './itinerary-list.tsx'

export interface ResultsPanelProps {
  planState: PlanState
  selectedItinerary: Itinerary | null
  origin: Endpoint | null
  destination: Endpoint | null
  /** Service date (`YYYY-MM-DD`) the current search started from. */
  referenceDate: string | null
  /** Dates with a timetable, from `GetInfo`. */
  validity: Validity | null
  isMock: boolean
  onSelect: (key: string) => void
  onBack: () => void
  onRetry: () => void
}

/** Idle hint, loading, error, empty, result list or the selected itinerary. */
export function ResultsPanel({
  planState,
  selectedItinerary,
  origin,
  destination,
  referenceDate,
  validity,
  isMock,
  onSelect,
  onBack,
  onRetry,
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
    const { title, hint, technical, isRetryable } = describeError({ error: planState.error, validity })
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
  if (selectedItinerary)
    return (
      <>
        <Warnings warnings={warnings} />
        <ItineraryDetail
          itinerary={selectedItinerary}
          origin={origin}
          destination={destination}
          referenceDate={referenceDate}
          onBack={onBack}
        />
        <TimingNote timing={timing} isMock={isMock} />
      </>
    )

  if (itineraries.length === 0)
    return (
      <>
        <Warnings warnings={warnings} />
        <div className="results__empty" role="status">
          <strong>Nessun itinerario trovato.</strong>
          <span>
            {describeEmptyResultsHint({
              searchWindowS: planState.request.search_window_s,
              maxAccessM: planState.request.max_access_m,
              isArriveBy: planState.request.arrive_by,
            })}
          </span>
        </div>
        <TimingNote timing={timing} isMock={isMock} />
      </>
    )

  const dateLabel = referenceDate ? formatWeekdayDate(referenceDate) : ''
  return (
    <>
      <h2 className="results__title">
        {itineraries.length === 1 ? '1 itinerario' : `${itineraries.length} itinerari`}
        {dateLabel && <span className="results__date"> · {dateLabel}</span>}
      </h2>
      <Warnings warnings={warnings} />
      <ItineraryList itineraries={itineraries} referenceDate={referenceDate} onSelect={onSelect} />
      <TimingNote timing={timing} isMock={isMock} />
    </>
  )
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
