import type { Leg, Mode, RentalVehicle, SharingMode, SharingSystem } from '../api/contract.ts'
import { formatDistance } from './format.ts'
import { toAppUrl, toWebUrl } from './links.ts'

/** Shared vehicles: bicycles, kick scooters, mopeds and cars. */

export const SHARING_MODES: readonly SharingMode[] = ['bicycle', 'scooter', 'moped', 'car']

export const SHARING_MODE_LABELS: Record<SharingMode, string> = {
  bicycle: 'Bici',
  scooter: 'Monopattino',
  moped: 'Scooter',
  car: 'Auto',
}

/** An assisted bicycle is the only shared vehicle whose motor is news. */
export function getSharedModeLabel({ mode, motorized }: Pick<RentalVehicle, 'mode' | 'motorized'>) {
  return mode === 'bicycle' && motorized ? 'Bici elettrica' : SHARING_MODE_LABELS[mode]
}

/** One colour for every shared vehicle, whoever rents it; the icon tells the kind. */
export const SHARING_COLOR = '#C2185B'

export type Platform = 'android' | 'ios' | 'web'

export function isSharingMode(mode: Mode): mode is SharingMode {
  return (SHARING_MODES as readonly Mode[]).includes(mode)
}

/** What at least one system rents, in the order of the form. */
export function getAvailableSharingModes(systems: SharingSystem[]) {
  return SHARING_MODES.filter((mode) => systems.some((system) => system.modes.includes(mode)))
}

const STORAGE_KEY = 'transitmesh.sharing-modes'

/** The shared vehicles chosen at the last visit; none at the first one, or when the browser stores nothing. */
export function loadSharingModes(): SharingMode[] {
  try {
    const stored = (localStorage.getItem(STORAGE_KEY) ?? '').split(',')
    return SHARING_MODES.filter((mode) => stored.includes(mode))
  } catch {
    return []
  }
}

export function saveSharingModes(modes: SharingMode[]) {
  try {
    localStorage.setItem(STORAGE_KEY, modes.join(','))
  } catch {
    // Storage can be off (private browsing): the choice then lasts for this visit.
  }
}

/** Which of the operator's links fits this device. */
export function detectPlatform({ userAgent, maxTouchPoints }: Pick<Navigator, 'userAgent' | 'maxTouchPoints'>): Platform {
  if (/android/i.test(userAgent)) return 'android'
  // An iPad says it is a Mac, but no Mac has a touch screen.
  if (/iphone|ipad|ipod/i.test(userAgent) || (/macintosh/i.test(userAgent) && maxTouchPoints > 1)) return 'ios'
  return 'web'
}

/** The link that opens the rental on this device; `null` when the operator gives none that works here. */
export function getRentalUrl({ rental, platform }: { rental: RentalVehicle; platform: Platform }) {
  const appUrl = platform === 'android' ? rental.android_url : platform === 'ios' ? rental.ios_url : null
  return toAppUrl(appUrl) ?? toWebUrl(rental.web_url)
}

/** `autonomia 12 km · 1 € + 0,25 €/min`, with what the operator says; `''` when it says nothing. */
export function describeRental({ range_m: rangeM, price }: Pick<RentalVehicle, 'range_m' | 'price'>) {
  return [rangeM === null ? null : `autonomia ${formatDistance(rangeM)}`, price].filter(Boolean).join(' · ')
}

export const RIDE_LABELS: Record<SharingMode, string> = {
  bicycle: 'in bici',
  scooter: 'in monopattino',
  moped: 'in scooter',
  car: 'in auto',
}

/** Distance on each shared vehicle, or on the own one: `['1,4 km in bici']`. No itinerary has both. */
export function describeRides(legs: Leg[]) {
  return SHARING_MODES.flatMap((mode) => {
    const metres = legs.reduce((sum, leg) => (leg.mode === mode ? sum + leg.distance_m : sum), 0)
    return metres > 0 ? [`${formatDistance(metres)} ${RIDE_LABELS[mode]}`] : []
  })
}
