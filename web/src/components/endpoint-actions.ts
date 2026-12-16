import type { EndpointRole } from '../lib/endpoints.ts'

const USE_BUTTONS: [EndpointRole, string][] = [
  ['origin', 'Parti da qui'],
  ['destination', 'Arriva qui'],
]

/**
 * The «Parti da qui» / «Arriva qui» row shared by the map's popups (a network
 * stop, a right-clicked point): each button calls `onUse` with its role.
 */
export function createEndpointActions(onUse: (role: EndpointRole) => void) {
  const actions = document.createElement('div')
  actions.className = 'network-stop-popup__actions'
  for (const [role, label] of USE_BUTTONS) {
    const button = document.createElement('button')
    button.type = 'button'
    button.className = `button button--chip button--small endpoint-action endpoint-action--${role}`
    button.textContent = label
    button.addEventListener('click', () => onUse(role))
    actions.append(button)
  }
  return actions
}
