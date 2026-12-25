import type { MapStop, RentalVehicle, SharingStation, StopDeparture, StopTimetable, VehiclePosition } from '../api/contract.ts'
import type { EndpointRole } from '../lib/endpoints.ts'
import { formatWeekdayDate, getDayOffset } from '../lib/format.ts'
import { getLineLabel, MODE_LABELS, resolveLineColors, type Line } from '../lib/legs.ts'
import { getStopOperator } from '../lib/network-stops.ts'
import { getOperatorName } from '../lib/networks.ts'
import { getLiveStatus, type LiveTime } from '../lib/realtime.ts'
import { describeRental, getSharedModeLabel } from '../lib/sharing.ts'
import { formatAtStop } from '../lib/time.ts'
import { AlertList } from './alert-list.tsx'
import { EndpointActions } from './endpoint-actions.tsx'
import { LineChip } from './leg-chips.tsx'
import { LiveBadge } from './live-badge.tsx'
import { LiveClock } from './live-clock.tsx'
import { ModeIcon } from './mode-icon.tsx'
import { RentalLink } from './rental-link.tsx'

/** Content of the popups of the map. */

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

/** `now` is an RFC 3339 time: departures of a later day show their date. */
export function StopPopup({ stop, timetable, status, now, onUse }: { stop: MapStop; status?: string; timetable: StopTimetable | null; now: string; onUse: (role: EndpointRole) => void }) {
  return (
    <div className="network-stop-popup__body">
      <strong className="network-stop-popup__name">{stop.name || 'Fermata senza nome'}</strong>
      <dl className="network-stop-popup__meta">
        <dt>Rete</dt>
        <dd>{getStopOperator(stop)}</dd>
        <dt>Fermata</dt>
        <dd>{stop.stop_id}</dd>
      </dl>
      <EndpointActions onUse={onUse} />
      {status && <p className="map-popup__muted" role="status">{status}</p>}
      {timetable && (
        <section className="departures" tabIndex={0} aria-label="Prossime partenze">
          <h3>Prossime partenze</h3>
          <AlertList alerts={timetable.alerts} />
          {timetable.departures.length === 0 ? (
            <p className="map-popup__muted">Nessuna partenza fino a domani</p>
          ) : (
            <ul>
              {timetable.departures.map((departure) => (
                <DepartureRow key={`${departure.trip_id} ${departure.scheduled_departure ?? departure.departure}`} departure={departure} now={now} />
              ))}
            </ul>
          )}
        </section>
      )}
    </div>
  )
}

function DepartureRow({ departure: { route, feed_id: feedId, headsign, departure, scheduled_departure: scheduled, realtime_state: state }, now }: { departure: StopDeparture; now: string }) {
  const time: LiveTime = { state, time: departure, scheduled }
  const line = { feedId, mode: route?.mode ?? 'bus', route }
  return (
    <li>
      <span className="departures__time">
        <LiveClock time={time} />
        {getDayOffset({ from: formatAtStop({ epochMs: Date.parse(now), stopTime: departure }), to: departure }) > 0 && <small>{formatWeekdayDate(departure)}</small>}
      </span>
      <span className="departures__line">
        <LineChip mode={line.mode} label={getLineLabel(line)} colors={resolveLineColors(line)} />
        <span>{headsign ?? route?.long_name}</span>
        <LiveBadge status={getLiveStatus(time)} />
      </span>
    </li>
  )
}
