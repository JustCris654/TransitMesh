import type { RentalVehicle, SharingStation, VehiclePosition } from '../api/contract.ts'
import { getLineLabel, MODE_LABELS, resolveLineColors, type Line } from '../lib/legs.ts'
import { getOperatorName } from '../lib/networks.ts'
import { describeRental, getSharedModeLabel } from '../lib/sharing.ts'
import { LineChip } from './leg-chips.tsx'
import { ModeIcon } from './mode-icon.tsx'
import { RentalLink } from './rental-link.tsx'

/** Content of the popups of the live layers. */

export function TransitVehiclePopup({ vehicle, line, age }: { vehicle: VehiclePosition; line: Line; age: string }) {
  const operator = getOperatorName({ feedId: vehicle.feed_id, agencyName: line.route?.agency_name })
  return (
    <div className="network-stop-popup__body">
      <span className="map-popup__title">
        <LineChip mode={line.mode} label={getLineLabel(line)} colors={resolveLineColors(line)} />
        <strong>{operator}</strong>
      </span>
      {vehicle.label && <p className="map-popup__text">Mezzo: {vehicle.label}</p>}
      <p className="map-popup__muted">Posizione di {age}</p>
    </div>
  )
}

export function SharedVehiclePopup({ rental }: { rental: RentalVehicle }) {
  const facts = describeRental(rental)
  return (
    <div className="network-stop-popup__body">
      <span className="map-popup__title">
        <ModeIcon mode={rental.mode} />
        <strong>{getSharedModeLabel(rental)}</strong>
      </span>
      <p className="map-popup__text">{[rental.system_name, rental.type_name].filter(Boolean).join(' · ')}</p>
      {facts && <p className="map-popup__text">{facts}</p>}
      <RentalLink rental={rental} />
    </div>
  )
}

export function SharingStationPopup({ station, operator }: { station: SharingStation; operator: string | null }) {
  const vehicles = station.vehicles.filter(({ count }) => count > 0)
  return (
    <div className="network-stop-popup__body">
      <strong className="network-stop-popup__name">{station.name}</strong>
      {operator && <p className="map-popup__muted">{operator}</p>}
      {!station.is_renting ? (
        <p className="map-popup__text">Al momento non noleggia</p>
      ) : vehicles.length === 0 ? (
        <p className="map-popup__text">Nessun mezzo disponibile</p>
      ) : (
        vehicles.map(({ mode, count }) => (
          <span key={mode} className="map-popup__title">
            <ModeIcon mode={mode} />
            {MODE_LABELS[mode]}: {count === 1 ? '1 disponibile' : `${count} disponibili`}
          </span>
        ))
      )}
      {!station.is_returning ? (
        <p className="map-popup__text">Al momento non accetta riconsegne</p>
      ) : (
        station.free_docks !== null && <p className="map-popup__text">Posti liberi per la riconsegna: {station.free_docks}</p>
      )}
    </div>
  )
}
