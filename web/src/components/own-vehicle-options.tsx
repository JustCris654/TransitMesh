import type { FeedSummary, OwnVehicleMode, OwnVehicleUses, VehicleUse } from '../api/contract.ts'
import { formatClock, formatWeekdayDate } from '../lib/format.ts'
import { formatOperatorList, getFeedLabel } from '../lib/networks.ts'
import { DEFAULT_MAX_RIDE_S, getParked, getUses, MAX_RIDE_OPTIONS, OWN_VEHICLE_MODES, type OwnVehicleChoice } from '../lib/own-vehicle-choice.ts'
import { OWN_VEHICLE_WORDS } from '../lib/own-vehicle.ts'
import { RIDE_LABELS } from '../lib/sharing.ts'
import { ModeIcon } from './mode-icon.tsx'
import { OptionSelect } from './option-select.tsx'

/** «Il tuo mezzo»: which one, what to do with it, where it is and how far to go with it. */
export function OwnVehicleOptions({
  ownVehicles,
  feeds,
  choice,
  onChange,
}: {
  /** What this core can do; not empty. */
  ownVehicles: OwnVehicleUses[]
  feeds: FeedSummary[]
  choice: OwnVehicleChoice
  onChange: (choice: OwnVehicleChoice) => void
}) {
  const { possible, chosen } = getUses({ choice, ownVehicles })
  const mode = possible.length > 0 ? choice.mode : null
  const modes = [null, ...OWN_VEHICLE_MODES.filter((known) => ownVehicles.some((vehicle) => vehicle.mode === known))]
  const parked = getParked(choice)
  const isOnBoard = chosen.includes('on_board')
  const bicycleFeeds = feeds.filter(({ bicycles }) => bicycles).map(getFeedLabel)
  return (
    <fieldset className="own-vehicle">
      <legend className="departure__label">Il tuo mezzo</legend>
      <div className="mode-choice mode-choice--own">
        {modes.map((known) => (
          <label key={known} className="mode-choice__option">
            {/* The limit is that of another vehicle. */}
            <input type="radio" name="own-vehicle" className="visually-hidden" checked={mode === known} onChange={() => onChange({ ...choice, mode: known, maxRideS: null })} />
            <span>
              {known && <ModeIcon mode={known} />}
              {known ? OWN_VEHICLE_WORDS[known].name : 'Nessuno'}
            </span>
          </label>
        ))}
      </div>
      {mode && (
        <>
          <fieldset className="own-vehicle__uses">
            <legend className="visually-hidden">Come usarlo</legend>
            {possible.map((use) => {
              const text = describeUse({ use, mode, isParked: parked !== null })
              if (possible.length === 1) return <p key={use} className="own-vehicle__only">{text}</p>
              return (
                <label key={use} className="own-vehicle__check">
                  <input
                    type="checkbox"
                    checked={chosen.includes(use)}
                    // One has to stay.
                    disabled={chosen.length === 1 && chosen[0] === use}
                    onChange={(event) => onChange({ ...choice, uses: event.target.checked ? [...chosen, use] : chosen.filter((other) => other !== use) })}
                  />
                  {text}
                </label>
              )
            })}
            {isOnBoard && <p className="own-vehicle__note">Almeno su alcune corse di {formatOperatorList(bicycleFeeds)}.</p>}
          </fieldset>
          {choice.parked?.mode === mode && (
            <fieldset className="own-vehicle__place">
              <legend className="departure__label">Dov'è il mezzo</legend>
              <div className="segmented">
                {[false, true].map((isParked) => (
                  <label key={String(isParked)} className="segmented__option">
                    <input type="radio" name="own-vehicle-place" className="visually-hidden" checked={choice.isParked === isParked} onChange={() => onChange({ ...choice, isParked })} />
                    <span>{isParked ? "Dove l'ho lasciato" : 'Con me'}</span>
                  </label>
                ))}
              </div>
              {parked && (
                <span className="own-vehicle__note">
                  {parked.label}, lasciat{OWN_VEHICLE_WORDS[mode].end} {formatWeekdayDate(parked.left_at)} alle {formatClock(parked.left_at)}
                </span>
              )}
            </fieldset>
          )}
          {!parked && (isOnBoard || chosen.includes('park')) && (
            <OptionSelect
              id="max-ride-select"
              label={`Tempo massimo ${RIDE_LABELS[mode]}`}
              options={MAX_RIDE_OPTIONS}
              value={choice.maxRideS ?? DEFAULT_MAX_RIDE_S[mode]}
              onChange={(maxRideS) => onChange({ ...choice, maxRideS })}
            />
          )}
        </>
      )}
      {choice.parked && (
        <p className="own-vehicle__note">
          Il posto dove hai lasciato {OWN_VEHICLE_WORDS[choice.parked.mode].the} resta solo in questo browser.{' '}
          <button type="button" className="button button--chip button--small" onClick={() => onChange({ ...choice, parked: null, isParked: false })}>
            Cancellalo
          </button>
        </p>
      )}
    </fieldset>
  )
}

function describeUse({ use, mode, isParked }: { use: VehicleUse; mode: OwnVehicleMode; isParked: boolean }) {
  if (use === 'whole_way') return 'Per tutto il tragitto'
  if (use === 'on_board') return 'A bordo dei mezzi che la accettano'
  if (isParked) return `Mezzi pubblici, poi ${RIDE_LABELS[mode]}`
  return mode === 'car' ? 'Fino a un parcheggio, poi mezzi pubblici' : 'Fino alla fermata, poi parcheggio'
}
