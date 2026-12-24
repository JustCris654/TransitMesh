import type { Itinerary, Leg, LegAlternative, LegRoute, Mode } from '../api/contract.ts'
import { getNetworkColor, getOperatorName } from './networks.ts'
import { getOwnWords, OWN_COLOR } from './own-vehicle.ts'
import { getSharedModeLabel, isSharingMode, SHARING_COLOR, SHARING_MODE_LABELS } from './sharing.ts'

export const MODE_LABELS: Record<Mode, string> = {
  walk: 'A piedi',
  bus: 'Bus',
  tram: 'Tram',
  rail: 'Treno',
  ferry: 'Battello',
  ...SHARING_MODE_LABELS,
}

/** Used when a route has no (valid) GTFS colour. */
export const DEFAULT_MODE_COLORS: Record<Mode, string> = {
  walk: '#3F4A5A',
  bus: '#1B5E9E',
  tram: '#C62828',
  rail: '#8E24AA',
  ferry: '#00838F',
  bicycle: SHARING_COLOR,
  scooter: SHARING_COLOR,
  moped: SHARING_COLOR,
  car: SHARING_COLOR,
}

const HEX_COLOR = /^#[0-9A-F]{6}$/i
const RAIL_CODE_PREFIX = /^\d+_/
/** With every channel above this, a line cannot be seen on white and says nothing. Yellow and light blue are colours. */
const NEAR_WHITE = 200
const DARK_TEXT = '#1D2433'
const LIGHT_TEXT = '#FFFFFF'

export interface LegColors {
  color: string
  textColor: string
}

export function isTransitLeg(leg: Leg) {
  return leg.mode !== 'walk' && !isSharingMode(leg.mode)
}

/** Without the walks of 0 m, which only say that a journey starts or ends at a stop. */
export function listShownLegs(legs: Leg[]) {
  const shown = legs.filter((leg) => leg.mode !== 'walk' || leg.distance_m > 0)
  return shown.length > 0 ? shown : legs
}

/** The ride on a shared vehicle. An own one has the same modes. */
export function isSharedLeg(leg: Leg) {
  return isSharingMode(leg.mode) && !leg.own_vehicle
}

/** A line on its own, as in a leg or at a stop. */
export interface Line {
  feedId: string | null
  mode: Mode
  route: LegRoute | null
}

export function resolveLegColors(leg: Leg): LegColors {
  if (leg.own_vehicle) return { color: OWN_COLOR, textColor: LIGHT_TEXT }
  return resolveLineColors({ feedId: leg.feed_id, mode: leg.mode, route: leg.route })
}

/**
 * Line colour and readable text colour: the route's GTFS colour, else the
 * operator's (known graphs), else the mode's. A white line has that of its mode.
 */
export function resolveLineColors({ feedId, mode, route }: Line): LegColors {
  const routeColor = route?.color
  if (routeColor && isNearWhite(routeColor)) return { color: DEFAULT_MODE_COLORS[mode], textColor: LIGHT_TEXT }
  const color =
    routeColor && HEX_COLOR.test(routeColor)
      ? routeColor.toUpperCase()
      : ((mode !== 'rail' && getNetworkColor(feedId)) || DEFAULT_MODE_COLORS[mode])
  const routeTextColor = route?.text_color
  if (routeTextColor && HEX_COLOR.test(routeTextColor) && routeColor && HEX_COLOR.test(routeColor))
    return { color, textColor: routeTextColor.toUpperCase() }
  return { color, textColor: getRelativeLuminance(color) > 0.45 ? DARK_TEXT : LIGHT_TEXT }
}

export function getLegLabel(leg: Leg) {
  if (leg.rental) return getSharedModeLabel(leg.rental)
  return getOwnWords(leg)?.mine ?? getLineLabel(leg)
}

/**
 * Short line name (`T1`, `2`), else long name, else the mode label. Rail feeds
 * prefix the train category with a numeric code (`0083_RV`): only `RV` is shown.
 */
export function getLineLabel({ mode, route }: Pick<Line, 'mode' | 'route'>) {
  const shortName = route?.short_name?.trim() ?? ''
  const label = mode === 'rail' ? shortName.replace(RAIL_CODE_PREFIX, '') : shortName
  return label || route?.long_name?.trim() || MODE_LABELS[mode]
}

/** Operator of a transit leg (`ACTV`, `MOM`, `Trenitalia`) or of a shared vehicle; `null` for the rest or when unknown. */
export function getLegOperator(leg: Leg) {
  if (!isTransitLeg(leg)) return leg.rental?.system_name || null
  return getOperatorName({ feedId: leg.feed_id, agencyName: leg.route?.agency_name })
}

/** `Treno Trenitalia RV (Regionale Veloce)`, `Bus ACTV 2`: tooltip and detail text of a transit leg. */
export function describeTransitLeg(leg: Leg) {
  const label = getLegLabel(leg)
  const longName = leg.route?.long_name?.trim()
  const operator = getLegOperator(leg)
  const parts = [MODE_LABELS[leg.mode], operator, label === MODE_LABELS[leg.mode] ? null : label].filter(Boolean)
  const isLongNameShown = leg.mode === 'rail' && longName && longName !== label
  return isLongNameShown ? `${parts.join(' ')} (${longName})` : parts.join(' ')
}

/**
 * `da F.te Nove "C"`: where another departure leaves from, `null` when that is the stop of `leg`.
 * Another platform of a station is no other stop: who waits for a train looks at the boards.
 */
export function describeOtherStop({ leg, other }: { leg: Leg; other: LegAlternative }) {
  if (other.from.name !== leg.from.name) return `da ${other.from.name}`
  const isPlatform = leg.mode === 'rail' && other.mode === 'rail'
  return isPlatform || other.from.stop_id === leg.from.stop_id ? null : "da un'altra fermata"
}

/** A change between two regional networks (graphs), with the walk it takes. */
export interface NetworkChange {
  fromFeedId: string
  toFeedId: string
  fromOperator: string
  toOperator: string
  /** 0 when the two legs meet at the same place without a walk leg. */
  walkDistanceM: number
  walkDurationS: number
}

/**
 * The network change that happens at leg `index`, if any: a walk between two
 * transit legs of different graphs (an interchange, `docs/contracts.md` 3.3),
 * or a transit leg that directly follows one of another graph.
 */
export function getNetworkChange({ legs, index }: { legs: Leg[]; index: number }): NetworkChange | null {
  const leg = legs[index]
  const previous = legs[index - 1]
  // A way on a vehicle in between is no change on foot.
  if (!leg || isSharingMode(leg.mode) || !previous || !isTransitLeg(previous)) return null
  const next = isTransitLeg(leg) ? leg : legs[index + 1]
  if (!next || !isTransitLeg(next)) return null
  const fromFeedId = previous.feed_id
  const toFeedId = next.feed_id
  if (!fromFeedId || !toFeedId || fromFeedId === toFeedId) return null
  return {
    fromFeedId,
    toFeedId,
    fromOperator: getLegOperator(previous) ?? fromFeedId,
    toOperator: getLegOperator(next) ?? toFeedId,
    walkDistanceM: isTransitLeg(leg) ? 0 : leg.distance_m,
    walkDurationS: isTransitLeg(leg) ? 0 : leg.duration_s,
  }
}

/** How many times an itinerary switches network. */
export function countNetworkChanges(itinerary: Itinerary) {
  return itinerary.legs.filter((_, index) => getNetworkChange({ legs: itinerary.legs, index }) !== null).length
}

/** The operators an itinerary rides with, in order, without repeats. */
export function getItineraryOperators(itinerary: Itinerary) {
  return [...new Set(itinerary.legs.flatMap((leg) => getLegOperator(leg) ?? []))]
}

/**
 * One-line description of a walk leg. A walk between two stops is a change of
 * stop; real feeds often give both the same name (the two sides of a street).
 */
export function getWalkDescription({ leg, fromName, toName }: { leg: Leg; fromName: string; toName: string }) {
  const isStopChange = leg.from.stop_id !== null && leg.to.stop_id !== null
  if (!isStopChange) return `${fromName} → ${toName}`
  if (fromName.trim().toLowerCase() === toName.trim().toLowerCase()) return `Cambio fermata: ${toName}`
  return `Cambio fermata: ${fromName} → ${toName}`
}

/** Seconds between a leg's arrival and the next leg's departure (waiting time). */
export function getWaitSeconds({ previous, next }: { previous: Leg; next: Leg }) {
  const gap = (Date.parse(next.departure) - Date.parse(previous.arrival)) / 1000
  return Number.isFinite(gap) ? Math.max(0, gap) : 0
}

/** Stable key for React lists and selection. */
export function getItineraryKey(itinerary: Itinerary) {
  const trips = itinerary.legs.map((leg) => leg.trip_id ? `${leg.feed_id ?? ''}:${leg.trip_id}` : leg.mode).join('|')
  // With a bicycle on board the trips can be those of an itinerary without it.
  return `${itinerary.departure}/${itinerary.arrival}/${itinerary.vehicle_use ?? ''}/${trips}`
}

function isNearWhite(hex: string) {
  return HEX_COLOR.test(hex) && [1, 3, 5].every((start) => parseInt(hex.slice(start, start + 2), 16) >= NEAR_WHITE)
}

function getRelativeLuminance(hex: string) {
  const channels = [1, 3, 5].map((start) => {
    const value = parseInt(hex.slice(start, start + 2), 16) / 255
    return value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2]
}
