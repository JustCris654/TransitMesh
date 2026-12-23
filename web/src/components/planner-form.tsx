import type { FormEvent } from 'react'
import type { FeedSummary, SharingMode } from '../api/contract.ts'
import type { Endpoint, EndpointRole } from '../lib/endpoints.ts'
import { getFeedsWithoutTimetable, isDateInValidity, type Validity } from '../lib/feeds.ts'
import { formatDate } from '../lib/format.ts'
import { MODE_LABELS } from '../lib/legs.ts'
import { formatOperatorList, getOperatorName } from '../lib/networks.ts'
import { describeSampleTrip, type SampleTrip } from '../lib/sample-trips.ts'
import { MAX_ACCESS_OPTIONS, SEARCH_WINDOW_OPTIONS } from '../lib/search-options.ts'
import { ModeIcon } from './mode-icon.tsx'

export interface PlannerFormProps {
  origin: Endpoint | null
  destination: Endpoint | null
  nextRole: EndpointRole
  departureInput: string
  isDepartureNow: boolean
  /** The time is the latest arrival, not the earliest departure. */
  isArriveBy: boolean
  searchWindowS: number
  maxAccessM: number
  /** What the sharing systems of the core rent; `[]` hides the choice. */
  availableSharingModes: SharingMode[]
  sharingModes: SharingMode[]
  isSearching: boolean
  /** Ready-made searches inside the plannable area. */
  sampleTrips: SampleTrip[]
  /** The regional graphs of `GetInfo`, to say which has no timetable on the chosen date. */
  feeds: FeedSummary[]
  /** Dates the core accepts, from `GetInfo`; `null` while unknown. */
  validity: Validity | null
  /** Warn under the time input when its date has no timetable. */
  showValidityWarning: boolean
  onPickTrip: (trip: SampleTrip) => void
  onClear: (role: EndpointRole | 'all') => void
  onSwap: () => void
  onDepartureChange: (value: string) => void
  onDepartureNow: () => void
  onArriveByChange: (isArriveBy: boolean) => void
  onSearchWindowChange: (value: number) => void
  onMaxAccessChange: (value: number) => void
  onSharingModesChange: (modes: SharingMode[]) => void
  onSubmit: () => void
}

/** How to open the map's «Parti da qui» / «Arriva qui» menu: touch screens have no right click. */
const POINT_MENU_HINT =
  typeof window !== 'undefined' && window.matchMedia?.('(pointer: coarse)').matches
    ? 'tieni premuto sulla mappa'
    : 'tasto destro sulla mappa'

const TIME_KINDS: [label: string, isArriveBy: boolean][] = [
  ['Parti alle', false],
  ['Arriva entro', true],
]

/** Origin/destination slots, sample trips, departure or arrival time, search options, shared vehicles and "Cerca". */
export function PlannerForm({
  origin,
  destination,
  nextRole,
  departureInput,
  isDepartureNow,
  isArriveBy,
  searchWindowS,
  maxAccessM,
  availableSharingModes,
  sharingModes,
  isSearching,
  sampleTrips,
  feeds,
  validity,
  showValidityWarning,
  onPickTrip,
  onClear,
  onSwap,
  onDepartureChange,
  onDepartureNow,
  onArriveByChange,
  onSearchWindowChange,
  onMaxAccessChange,
  onSharingModesChange,
  onSubmit,
}: PlannerFormProps) {
  const canSearch = origin !== null && destination !== null && departureInput !== ''
  const hasAnyEndpoint = origin !== null || destination !== null
  const isDateWarned = showValidityWarning && validity !== null && !isDateInValidity({ dateTime: departureInput, validity })
  // Inside the accepted dates a network without a timetable is only left out of the plan.
  const missingOperators = isDateWarned
    ? []
    : getFeedsWithoutTimetable({ feeds, dateTime: departureInput }).map((feed) => getOperatorName({ feedId: feed.feed_id }) ?? feed.name)

  function handleSubmit(event: FormEvent) {
    event.preventDefault()
    if (canSearch) onSubmit()
  }

  return (
    <form className="planner" onSubmit={handleSubmit} aria-label="Cerca un itinerario">
      <div className="endpoints">
        <EndpointRow role="origin" endpoint={origin} isNext={nextRole === 'origin' && !origin} onClear={onClear} />
        <EndpointRow role="destination" endpoint={destination} isNext={nextRole === 'destination'} onClear={onClear} />
        <button
          type="button"
          className="icon-button endpoints__swap"
          onClick={onSwap}
          disabled={!hasAnyEndpoint}
          title="Inverti partenza e arrivo"
          aria-label="Inverti partenza e arrivo"
        >
          ⇅
        </button>
      </div>

      <div className="samples">
        {sampleTrips.length > 0 && <span className="samples__label">Esempi</span>}
        {sampleTrips.map((trip) => (
          <button key={trip.id} type="button" className="button button--chip" onClick={() => onPickTrip(trip)} title={describeSampleTrip(trip)}>
            {trip.label}
          </button>
        ))}
        <button type="button" className="button button--ghost samples__clear" onClick={() => onClear('all')} disabled={!hasAnyEndpoint}>
          Cancella
        </button>
      </div>

      <div className="departure">
        <div className="departure__header">
          <fieldset className="segmented">
            <legend className="visually-hidden">Che orario indichi</legend>
            {TIME_KINDS.map(([label, value]) => (
              <label key={label} className="segmented__option">
                <input
                  type="radio"
                  name="time-kind"
                  className="visually-hidden"
                  checked={isArriveBy === value}
                  onChange={() => onArriveByChange(value)}
                />
                <span>{label}</span>
              </label>
            ))}
          </fieldset>
          {!isArriveBy && (
            <button
              type="button"
              className={`button button--chip button--small${isDepartureNow ? ' is-active' : ''}`}
              onClick={onDepartureNow}
              aria-pressed={isDepartureNow}
            >
              Adesso
            </button>
          )}
        </div>
        <div className="departure__controls">
          <input
            type="datetime-local"
            aria-label={isArriveBy ? 'Arriva entro' : 'Parti alle'}
            value={departureInput}
            onChange={(event) => onDepartureChange(event.target.value)}
            aria-describedby={isDateWarned || missingOperators.length > 0 ? 'departure-validity' : undefined}
            required
          />
          <button type="submit" className="button button--primary" disabled={!canSearch || isSearching}>
            {isSearching ? 'Cerco…' : 'Cerca'}
          </button>
        </div>
        {isDateWarned && (
          <p id="departure-validity" className="departure__warning">
            Orari disponibili dal {formatDate(validity.from)} al {formatDate(validity.to)}.
          </p>
        )}
        {missingOperators.length > 0 && (
          <p id="departure-validity" className="departure__warning departure__warning--soft">
            Per questa data mancano gli orari di {formatOperatorList(missingOperators)}: itinerari senza{' '}
            {missingOperators.length === 1 ? 'questa rete' : 'queste reti'}.
          </p>
        )}
      </div>

      <div className="search-options">
        <div className="search-option">
          <label className="departure__label" htmlFor="search-window-select">
            Finestra di ricerca
          </label>
          <select
            id="search-window-select"
            value={searchWindowS}
            onChange={(event) => onSearchWindowChange(Number(event.target.value))}
          >
            {SEARCH_WINDOW_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </div>
        <div className="search-option">
          <label className="departure__label" htmlFor="max-access-select">
            A piedi da e verso le fermate
          </label>
          <select
            id="max-access-select"
            value={maxAccessM}
            onChange={(event) => onMaxAccessChange(Number(event.target.value))}
          >
            {MAX_ACCESS_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </div>
      </div>

      {availableSharingModes.length > 0 && (
        <fieldset className="sharing-choice">
          <legend className="departure__label">Mezzi condivisi</legend>
          {availableSharingModes.map((mode) => (
            <label key={mode} className="sharing-choice__option">
              <input
                type="checkbox"
                className="visually-hidden"
                checked={sharingModes.includes(mode)}
                onChange={(event) =>
                  onSharingModesChange(event.target.checked ? [...sharingModes, mode] : sharingModes.filter((other) => other !== mode))
                }
              />
              <span>
                <ModeIcon mode={mode} />
                {MODE_LABELS[mode]}
              </span>
            </label>
          ))}
        </fieldset>
      )}
    </form>
  )
}

function EndpointRow({
  role,
  endpoint,
  isNext,
  onClear,
}: {
  role: EndpointRole
  endpoint: Endpoint | null
  isNext: boolean
  onClear: (role: EndpointRole) => void
}) {
  const title = role === 'origin' ? 'Partenza' : 'Arrivo'
  return (
    <div className={`endpoint${isNext ? ' is-next' : ''}`}>
      <span className={`endpoint__badge endpoint__badge--${role}`} aria-hidden="true">
        {role === 'origin' ? 'A' : 'B'}
      </span>
      <div className="endpoint__text">
        <span className="endpoint__title">{title}</span>
        {endpoint ? (
          <span className="endpoint__value">
            <span className="endpoint__label">{endpoint.label}</span>
            <span className="endpoint__detail">{endpoint.detail}</span>
          </span>
        ) : (
          <span className="endpoint__placeholder">{isNext ? 'Clicca sulla mappa o scegli un esempio' : `Da scegliere, o ${POINT_MENU_HINT}`}</span>
        )}
      </div>
      {endpoint && (
        <button type="button" className="icon-button" onClick={() => onClear(role)} aria-label={`Cancella ${title.toLowerCase()}`}>
          ×
        </button>
      )}
    </div>
  )
}
