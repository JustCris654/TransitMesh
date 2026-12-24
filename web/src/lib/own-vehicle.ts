import type { BicycleRule, BicycleState, Leg, OwnVehicleMode, Parking, ParkingKind, Place } from '../api/contract.ts'
import { lineLengthMetres } from './geo.ts'

/** The ways on the traveller's own vehicle, the places to leave it, and bicycles on board. */

/** Of no operator and no kind of transport; the shared vehicles have a colour of their own. */
export const OWN_COLOR = '#4B6A00'

/** To say of every time with a car: it can look better than it is. */
export const NO_TRAFFIC = 'tempi senza traffico'

/** `end` goes after `legarl`, `lasciat`: a bicycle and a car are feminine. */
export const OWN_VEHICLE_WORDS: Record<OwnVehicleMode, { name: string; the: string; mine: string; end: 'a' | 'o' }> = {
  bicycle: { name: 'Bicicletta', the: 'la bici', mine: 'La tua bici', end: 'a' },
  scooter: { name: 'Monopattino', the: 'il monopattino', mine: 'Il tuo monopattino', end: 'o' },
  car: { name: 'Auto', the: "l'auto", mine: 'La tua auto', end: 'a' },
}

/** The words for the vehicle of a leg; `null` when it is not on one of the traveller's own. */
export function getOwnWords({ mode, own_vehicle }: Leg) {
  return own_vehicle ? OWN_VEHICLE_WORDS[mode as OwnVehicleMode] : null
}

/** The end of a way on the own vehicle where it stands while the traveller is elsewhere. Without a name and without a `parking` nothing is known of it. */
export function isParkingPlace({ name, parking }: Place) {
  return parking !== null || name === ''
}

/** The way in pieces, each ridden or pushed. */
export function splitPushed({ geometry: { coordinates }, own_vehicle }: Leg) {
  const pieces: { coordinates: [number, number][]; isPushed: boolean }[] = []
  let at = 0
  const add = (end: number, isPushed: boolean) => {
    if (end > at) pieces.push({ coordinates: coordinates.slice(at, end + 1), isPushed })
    at = end
  }
  for (const [start, end] of own_vehicle?.pushed ?? []) {
    add(start, false)
    add(end, true)
  }
  add(coordinates.length - 1, false)
  return pieces
}

export function getPushedMetres(leg: Leg) {
  return splitPushed(leg).reduce((sum, { coordinates, isPushed }) => (isPushed ? sum + lineLengthMetres(coordinates) : sum), 0)
}

const PARKING_LABELS: Record<Exclude<ParkingKind, 'none_known'>, string> = {
  bicycle_parking: 'Parcheggio bici',
  park_and_ride: 'Parcheggio di interscambio',
  car_park: 'Parcheggio pubblico vicino alla stazione',
}

export function getParkingLabel({ kind }: Parking) {
  if (kind === 'none_known') return 'Nessun parcheggio bici noto'
  return kind === null ? 'Parcheggio' : PARKING_LABELS[kind]
}

/** `Parcheggio bici · coperto · a pagamento · 807 posti in tutto · lun-sab 06:00-23:00`: nothing about what is not known. */
export function describeParking({ parking, end }: { parking: Parking; end: 'a' | 'o' }) {
  if (parking.kind === 'none_known') return `${getParkingLabel(parking)}: cerca dove legarl${end}`
  const { covered, supervised, fee, capacity, opening_hours: hours } = parking
  const choose = (value: boolean | null, yes: string, no: string) => (value === null ? null : value ? yes : no)
  return [
    getParkingLabel(parking),
    choose(covered, 'coperto', 'scoperto'),
    choose(supervised, 'custodito', 'non custodito'),
    choose(fee, 'a pagamento', 'gratuito'),
    capacity === null ? null : capacity === 1 ? '1 posto' : `${capacity} posti in tutto`,
    hours && translateHours(hours),
  ]
    .filter(Boolean)
    .join(' · ')
}

const HOURS_WORDS: Record<string, string> = { Mo: 'lun', Tu: 'mar', We: 'mer', Th: 'gio', Fr: 'ven', Sa: 'sab', Su: 'dom', PH: 'festivi', off: 'chiuso', '24/7': 'sempre aperto' }

/** The days in Italian. The rest of the syntax of OpenStreetMap stays as it is. */
function translateHours(hours: string) {
  return hours.replace(/\b(Mo|Tu|We|Th|Fr|Sa|Su|PH|off|24\/7)\b/g, (word) => HOURS_WORDS[word])
}

export const BICYCLE_STATE_LABELS: Record<BicycleState, string> = {
  allowed: 'Bici ammessa',
  not_allowed: 'Bici non ammessa',
  unknown: 'Non sappiamo se la bici è ammessa',
}

/** `Bici ammessa. 6 posti per treno.`; what nobody knows sends to the operator. */
export function describeBicycleRule({ rule: { state, note }, operator }: { rule: BicycleRule; operator: string | null }) {
  const ask = state === 'unknown' ? ` Chiedi a ${operator ?? 'chi gestisce la corsa'}.` : ''
  return `${BICYCLE_STATE_LABELS[state]}.${ask}${note ? ` ${note}` : ''}`
}
