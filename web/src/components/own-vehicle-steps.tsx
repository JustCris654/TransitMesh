import type { BicycleRule, Leg, OwnVehicleMode, Place } from '../api/contract.ts'
import { formatClock, formatDistance, formatDuration } from '../lib/format.ts'
import { toWebUrl } from '../lib/links.ts'
import type { ParkedVehicle } from '../lib/own-vehicle-choice.ts'
import { describeBicycleRule, describeParking, getParkingLabel, getPushedMetres, isParkingPlace, NO_TRAFFIC, OWN_VEHICLE_WORDS } from '../lib/own-vehicle.ts'
import { LegChip } from './leg-chips.tsx'
import { ModeIcon } from './mode-icon.tsx'

/** A way on the own vehicle, with the place where it is left or taken again. */
export function OwnLegStep({ leg, fromName, toName, onGoBack }: { leg: Leg; fromName: string; toName: string; onGoBack: (parked: ParkedVehicle) => void }) {
  const mode = leg.mode as OwnVehicleMode
  const { the, end } = OWN_VEHICLE_WORDS[mode]
  const [isTaken, isLeft] = [leg.from, leg.to].map(isParkingPlace)
  const { lat, lon, name, parking } = leg.to
  const pushedM = getPushedMetres(leg)
  const facts = [
    formatDistance(leg.distance_m),
    formatDuration(leg.duration_s) + describeStandstill(leg),
    pushedM > 0 && `${formatDistance(pushedM)} con ${the} a mano`,
    mode === 'car' && NO_TRAFFIC,
  ]
  return (
    <div className="step">
      <span className="step__time">
        {formatClock(leg.departure)}
        <span className="step__time-end">{formatClock(leg.arrival)}</span>
      </span>
      <span className="step__rail step__rail--own" aria-hidden="true" />
      <span className="step__body">
        <span className="step__mode">
          <LegChip leg={leg} />
        </span>
        {isTaken && <ParkingPlace verb="Riprendi" mode={mode} place={leg.from} />}
        {!isTaken && !isLeft && (
          <span>
            {fromName} → {toName}
          </span>
        )}
        <span className="step__sub">{facts.filter(Boolean).join(' · ')}</span>
        {isLeft && <ParkingPlace verb="Lascia" mode={mode} place={leg.to} />}
        {parking && (
          <button
            type="button"
            className="button button--chip button--small step__action"
            onClick={() => onGoBack({ mode, lat, lon, label: name || getParkingLabel(parking), parking_id: parking.parking_id })}
          >
            Torna a riprenderl{end}
          </button>
        )}
      </span>
    </div>
  )
}

/** `Lascia la bici a Bici Park Mestre`, and what is known of the place. */
function ParkingPlace({ verb, mode, place: { name, parking } }: { verb: 'Lascia' | 'Riprendi'; mode: OwnVehicleMode; place: Place }) {
  const { the, end } = OWN_VEHICLE_WORDS[mode]
  return (
    <>
      <span>
        {verb} {the} {name ? <>a <strong>{name}</strong></> : parking ? 'nel parcheggio' : `dove l'hai lasciat${end}`}
      </span>
      {parking && <span className="step__sub">{describeParking({ parking, end })}</span>}
    </>
  )
}

/** The part of the time in which the vehicle does not move: `, di cui 1 min per parcheggiare`. */
function describeStandstill({ own_vehicle, from, to }: Leg) {
  const { take_s: takeS, leave_s: leaveS } = own_vehicle ?? { take_s: 0, leave_s: 0 }
  if (takeS + leaveS === 0) return ''
  // At a stop where it does not stay, it goes on board or comes from there.
  const isStop = ({ stop_id, parking }: Place) => stop_id !== null && parking === null
  const reasons = [takeS > 0 && (isStop(from) ? 'scendere' : 'partire'), leaveS > 0 && (isStop(to) ? 'salire' : 'parcheggiare')]
  return `, di cui ${formatDuration(takeS + leaveS)} per ${reasons.filter(Boolean).join(' e ')}`
}

/** Whether a ride takes a bicycle, with the rule of the operator. The colour is for who has it along: for the others it is only good to know. */
export function BicycleNote({ rule, operator, isWithBicycle }: { rule: BicycleRule; operator: string | null; isWithBicycle: boolean }) {
  const url = toWebUrl(rule.source_url)
  return (
    <span className={isWithBicycle ? `bicycle-note bicycle-note--${rule.state}` : 'bicycle-note'}>
      <ModeIcon mode="bicycle" />
      <span>
        {describeBicycleRule({ rule, operator })}{' '}
        {url && (
          <a href={url} target="_blank" rel="noopener noreferrer">
            Regole dell'operatore <span aria-hidden="true">↗</span>
          </a>
        )}
      </span>
    </span>
  )
}
