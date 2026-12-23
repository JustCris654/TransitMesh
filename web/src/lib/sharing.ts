import type { Leg, Mode, RentalVehicle, SharingMode } from '../api/contract.ts'
import { formatDistance } from './format.ts'
import { toAppUrl, toWebUrl } from './links.ts'

/** Shared vehicles: bicycles, kick scooters, mopeds and cars. */

export const SHARING_MODES: readonly SharingMode[] = ['bicycle', 'scooter', 'moped', 'car']

/** One colour for every shared vehicle, whoever rents it; the icon tells the kind. */
export const SHARING_COLOR = '#C2185B'

export type Platform = 'android' | 'ios' | 'web'

export function isSharingMode(mode: Mode): mode is SharingMode {
  return (SHARING_MODES as readonly Mode[]).includes(mode)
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

const RIDE_LABELS: Record<SharingMode, string> = {
  bicycle: 'in bici',
  scooter: 'in monopattino',
  moped: 'in scooter',
  car: 'in auto',
}

/** Distance ridden per shared mode: `['1,4 km in bici']`. */
export function describeSharedRides(legs: Leg[]) {
  return SHARING_MODES.flatMap((mode) => {
    const metres = legs.reduce((sum, leg) => (leg.mode === mode ? sum + leg.distance_m : sum), 0)
    return metres > 0 ? [`${formatDistance(metres)} ${RIDE_LABELS[mode]}`] : []
  })
}
