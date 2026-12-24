import { useRef, type FormEvent } from 'react'
import type { FeedSummary, Mode, OwnVehicleUses, SharingMode, TransitMode } from '../api/contract.ts'
import { geocoder } from '../api/geocoder.ts'
import type { SearchScope } from '../hooks/use-place-search.ts'
import type { Endpoint, EndpointRole } from '../lib/endpoints.ts'
import { getFeedsWithoutTimetable, isDateInValidity, type Validity } from '../lib/feeds.ts'
import { formatDate } from '../lib/format.ts'
import { MODE_LABELS } from '../lib/legs.ts'
import { formatOperatorList, getOperatorName } from '../lib/networks.ts'
import type { OwnVehicleChoice } from '../lib/own-vehicle-choice.ts'
import { describeSampleTrip, type SampleTrip } from '../lib/sample-trips.ts'
import { MAX_ACCESS_OPTIONS, MAX_TRANSFERS_OPTIONS, SEARCH_WINDOW_OPTIONS, WALK_SPEED_OPTIONS } from '../lib/search-options.ts'
import { EndpointSearch } from './endpoint-search.tsx'
import { ModeIcon } from './mode-icon.tsx'
import { OptionSelect } from './option-select.tsx'
import { OwnVehicleOptions } from './own-vehicle-options.tsx'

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
  maxTransfers: number
  walkSpeedMps: number
  /** What the feeds run; the choice is hidden with one mode or none. */
  availableTransitModes: TransitMode[]
  avoidModes: TransitMode[]
  /** What the sharing systems of the core rent; `[]` hides the choice. */
  availableSharingModes: SharingMode[]
  sharingModes: SharingMode[]
  /** What the core can do with a vehicle of the traveller; `[]` hides the choice. */
  ownVehicles: OwnVehicleUses[]
  ownVehicle: OwnVehicleChoice
  isSearching: boolean
  /** Ready-made searches inside the plannable area. */
  sampleTrips: SampleTrip[]
  /** The regional graphs of `GetInfo`, to say which has no timetable on the chosen date. */
  feeds: FeedSummary[]
  /** Dates the core accepts, from `GetInfo`; `null` while unknown. */
  validity: Validity | null
  /** Warn under the time input when its date has no timetable. */
  showValidityWarning: boolean
  /** Name the networks without a timetable on the chosen date. */
  showMissingNetworks: boolean
  getSearchScope: () => SearchScope
  onPickPlace: (options: { role: EndpointRole; endpoint: Endpoint }) => void
  onPickTrip: (trip: SampleTrip) => void
  onClear: (role: EndpointRole | 'all') => void
  onSwap: () => void
  onDepartureChange: (value: string) => void
  onDepartureNow: () => void
  onArriveByChange: (isArriveBy: boolean) => void
  onSearchWindowChange: (value: number) => void
  onMaxAccessChange: (value: number) => void
  onMaxTransfersChange: (value: number) => void
  onWalkSpeedChange: (value: number) => void
  onAvoidModesChange: (modes: TransitMode[]) => void
  onSharingModesChange: (modes: SharingMode[]) => void
  onOwnVehicleChange: (choice: OwnVehicleChoice) => void
  onSubmit: () => void
}

/** How to open the map's «Parti da qui» / «Arriva qui» menu: touch screens have no right click. */
const POINT_MENU_HINT =
  typeof window !== 'undefined' && window.matchMedia?.('(pointer: coarse)').matches
    ? 'tieni premuto sulla mappa'
    : 'tasto destro sulla mappa'

const SEARCH_LABEL = geocoder ? 'cerca una fermata o un indirizzo' : 'cerca una fermata'
const SEARCH_HINT = geocoder ? 'Fermata, indirizzo o punto sulla mappa' : 'Cerca una fermata o clicca la mappa'

const TIME_KINDS: [label: string, isArriveBy: boolean][] = [
  ['Parti alle', false],
  ['Arriva entro', true],
]

/** Origin/destination slots, sample trips, departure or arrival time, search options, transit modes, shared vehicles, the own vehicle and "Cerca". */
export function PlannerForm({
  origin,
  destination,
  nextRole,
  departureInput,
  isDepartureNow,
  isArriveBy,
  searchWindowS,
  maxAccessM,
  maxTransfers,
  walkSpeedMps,
  availableTransitModes,
  avoidModes,
  availableSharingModes,
  sharingModes,
  ownVehicles,
  ownVehicle,
  isSearching,
  sampleTrips,
  feeds,
  validity,
  showValidityWarning,
  showMissingNetworks,
  getSearchScope,
  onPickPlace,
  onPickTrip,
  onClear,
  onSwap,
  onDepartureChange,
  onDepartureNow,
  onArriveByChange,
  onSearchWindowChange,
  onMaxAccessChange,
  onMaxTransfersChange,
  onWalkSpeedChange,
  onAvoidModesChange,
  onSharingModesChange,
  onOwnVehicleChange,
  onSubmit,
}: PlannerFormProps) {
  const formRef = useRef<HTMLFormElement>(null)
  const canSearch = origin !== null && destination !== null && departureInput !== ''
  const hasAnyEndpoint = origin !== null || destination !== null
  const isDateWarned = showValidityWarning && validity !== null && !isDateInValidity({ dateTime: departureInput, validity })
  // Inside the accepted dates a network without a timetable is only left out of the plan.
  const missingOperators = isDateWarned || !showMissingNetworks
    ? []
    : getFeedsWithoutTimetable({ feeds, dateTime: departureInput }).map((feed) => getOperatorName({ feedId: feed.feed_id }) ?? feed.name)

  function handleSubmit(event: FormEvent) {
    event.preventDefault()
    if (canSearch) onSubmit()
  }

  /** The field just used is gone: go on with the other end, or with the search. */
  function focusNext() {
    requestAnimationFrame(() => formRef.current?.querySelector<HTMLElement>('.endpoint__input, [type="submit"]')?.focus())
  }

  function handlePickPlace(options: { role: EndpointRole; endpoint: Endpoint }) {
    onPickPlace(options)
    focusNext()
  }

  function handleClear(options: { role: EndpointRole; isKeyboard: boolean }) {
    onClear(options.role)
    if (options.isKeyboard) focusNext()
  }

  return (
    <form ref={formRef} className="planner" onSubmit={handleSubmit} aria-label="Cerca un itinerario">
      <div className="endpoints">
        <EndpointRow role="origin" endpoint={origin} isNext={nextRole === 'origin' && !origin} getSearchScope={getSearchScope} onPick={handlePickPlace} onClear={handleClear} />
        <EndpointRow role="destination" endpoint={destination} isNext={nextRole === 'destination'} getSearchScope={getSearchScope} onPick={handlePickPlace} onClear={handleClear} />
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
        <OptionSelect id="search-window-select" label="Finestra di ricerca" options={SEARCH_WINDOW_OPTIONS} value={searchWindowS} onChange={onSearchWindowChange} />
        <OptionSelect id="max-access-select" label="A piedi da e verso le fermate" options={MAX_ACCESS_OPTIONS} value={maxAccessM} onChange={onMaxAccessChange} />
        <OptionSelect id="max-transfers-select" label="Cambi" options={MAX_TRANSFERS_OPTIONS} value={maxTransfers} onChange={onMaxTransfersChange} />
        <OptionSelect id="walk-speed-select" label="Passo" options={WALK_SPEED_OPTIONS} value={walkSpeedMps} onChange={onWalkSpeedChange} />
      </div>

      {availableTransitModes.length > 1 && (
        <ModeChoice
          title="Mezzi pubblici"
          modes={availableTransitModes}
          chosen={availableTransitModes.filter((mode) => !avoidModes.includes(mode))}
          onChange={(chosen) => onAvoidModesChange(availableTransitModes.filter((mode) => !chosen.includes(mode)))}
        />
      )}
      {availableSharingModes.length > 0 && (
        <ModeChoice title="Mezzi condivisi" className="mode-choice--shared" modes={availableSharingModes} chosen={sharingModes} onChange={onSharingModesChange} />
      )}
      {(ownVehicles.length > 0 || ownVehicle.parked) && <OwnVehicleOptions ownVehicles={ownVehicles} feeds={feeds} choice={ownVehicle} onChange={onOwnVehicleChange} />}
    </form>
  )
}

/** One switch per mode. */
function ModeChoice<M extends Mode>({
  title,
  className = '',
  modes,
  chosen,
  onChange,
}: {
  title: string
  className?: string
  modes: M[]
  chosen: M[]
  onChange: (chosen: M[]) => void
}) {
  return (
    <fieldset className={`mode-choice ${className}`}>
      <legend className="departure__label">{title}</legend>
      {modes.map((mode) => (
        <label key={mode} className="mode-choice__option">
          <input
            type="checkbox"
            className="visually-hidden"
            checked={chosen.includes(mode)}
            onChange={(event) => onChange(event.target.checked ? [...chosen, mode] : chosen.filter((other) => other !== mode))}
          />
          <span>
            <ModeIcon mode={mode} />
            {MODE_LABELS[mode]}
          </span>
        </label>
      ))}
    </fieldset>
  )
}

function EndpointRow({
  role,
  endpoint,
  isNext,
  getSearchScope,
  onPick,
  onClear,
}: {
  role: EndpointRole
  endpoint: Endpoint | null
  isNext: boolean
  getSearchScope: () => SearchScope
  onPick: (options: { role: EndpointRole; endpoint: Endpoint }) => void
  onClear: (options: { role: EndpointRole; isKeyboard: boolean }) => void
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
          <EndpointSearch
            label={`${title}: ${SEARCH_LABEL}`}
            placeholder={isNext ? SEARCH_HINT : `Cerca, o ${POINT_MENU_HINT}`}
            getScope={getSearchScope}
            onPick={(found) => onPick({ role, endpoint: found })}
          />
        )}
      </div>
      {endpoint && (
        <button type="button" className="icon-button" onClick={(event) => onClear({ role, isKeyboard: event.detail === 0 })} aria-label={`Cancella ${title.toLowerCase()}`}>
          ×
        </button>
      )}
    </div>
  )
}
