import type { AddressKind } from '../api/geocoder.ts'

/** 24×24 glyphs, as those of `ModeIcon`: a house, a pin, the houses of a town. */
const PATHS: Record<AddressKind, string> = {
  address: 'M12 3 22 11.6 20.7 13.1 19 11.7V21H14V15H10V21H5V11.7L3.3 13.1 2 11.6Z',
  place: 'M12 2a7 7 0 0 1 7 7c0 5-7 13-7 13S5 14 5 9a7 7 0 0 1 7-7Zm0 4.4a2.6 2.6 0 1 0 0 5.2 2.6 2.6 0 0 0 0-5.2Z',
  town: 'M9 3h7v7h5v11H3V8h6V3Zm2.5 2.5v2h2v-2h-2Zm0 4.5v2h2v-2h-2Zm0 4.5v2h2v-2h-2ZM5.5 10.5v2h2v-2h-2Zm0 4.5v2h2v-2h-2Zm11 -2.5v2h2v-2h-2Zm0 4v2h2v-2h-2Z',
}

const LABELS: Record<AddressKind, string> = { address: 'Indirizzo', place: 'Luogo', town: 'Località' }

export function AddressIcon({ kind }: { kind: AddressKind }) {
  return (
    <span title={LABELS[kind]}>
      <svg width={16} height={16} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
        <path fill="currentColor" d={PATHS[kind]} />
      </svg>
    </span>
  )
}
