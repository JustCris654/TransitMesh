import { Popup } from 'maplibre-gl'
import type { LatLon } from '../api/contract.ts'
import type { EndpointRole } from '../lib/endpoints.ts'
import { formatPoint } from '../lib/format.ts'
import { createEndpointActions } from './endpoint-actions.ts'

/**
 * Right-click (or long-press) menu of a bare map point: its coordinates and
 * «Parti da qui» / «Arriva qui», which set exactly that role. Closes after a
 * choice, on Escape and when the map moves; a click elsewhere is handled by
 * the map, which dismisses it.
 */
export function createPointMenuPopup({
  point,
  onUse,
}: {
  point: LatLon
  onUse: (options: { role: EndpointRole; point: LatLon }) => void
}) {
  const popup = new Popup({
    closeButton: false,
    closeOnClick: false,
    closeOnMove: true,
    offset: 6,
    maxWidth: '280px',
    className: 'network-stop-popup point-menu-popup',
  })

  const title = document.createElement('strong')
  title.className = 'network-stop-popup__name'
  title.textContent = 'Punto sulla mappa'

  const coordinates = document.createElement('span')
  coordinates.className = 'point-menu-popup__coordinates'
  coordinates.textContent = formatPoint(point)

  const actions = createEndpointActions((role) => {
    onUse({ role, point })
    popup.remove()
  })

  const content = document.createElement('div')
  content.className = 'network-stop-popup__body'
  content.setAttribute('role', 'dialog')
  content.setAttribute('aria-label', 'Usa questo punto come partenza o arrivo')
  content.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') popup.remove()
  })
  content.append(title, coordinates, actions)
  return popup.setLngLat([point.lon, point.lat]).setDOMContent(content)
}
