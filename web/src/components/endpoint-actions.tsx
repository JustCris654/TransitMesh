import type { EndpointRole } from '../lib/endpoints.ts'

const USE_BUTTONS: [EndpointRole, string][] = [
  ['origin', 'Parti da qui'],
  ['destination', 'Arriva qui'],
]

/**
 * The «Parti da qui» / «Arriva qui» row shared by the map's popups (a network
 * stop, a right-clicked point): each button calls `onUse` with its role.
 */
export function EndpointActions({ onUse }: { onUse: (role: EndpointRole) => void }) {
  return (
    <div className="network-stop-popup__actions">
      {USE_BUTTONS.map(([role, label]) => (
        <button key={role} type="button" className={`button button--chip button--small endpoint-action endpoint-action--${role}`} onClick={() => onUse(role)}>
          {label}
        </button>
      ))}
    </div>
  )
}
