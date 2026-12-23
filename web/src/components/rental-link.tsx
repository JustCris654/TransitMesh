import type { RentalVehicle } from '../api/contract.ts'
import { detectPlatform, getRentalUrl } from '../lib/sharing.ts'

/** Opens the rental in the operator's app or site; nothing when the operator gives no link for this device. */
export function RentalLink({ rental }: { rental: RentalVehicle }) {
  const url = getRentalUrl({ rental, platform: detectPlatform(navigator) })
  if (!url) return null
  // An app link must not leave an empty tab behind.
  const target = url.startsWith('http') ? { target: '_blank', rel: 'noopener noreferrer' } : {}
  return (
    <a className="button button--chip button--small rental-link" href={url} {...target}>
      Apri {rental.system_name || 'il sito'} <span aria-hidden="true">↗</span>
    </a>
  )
}
