import type { LatLon } from '../api/contract.ts'
import type { EndpointRole } from '../lib/endpoints.ts'
import { formatPoint } from '../lib/format.ts'
import { EndpointActions } from './endpoint-actions.tsx'
import { createReactPopup } from './react-popup.ts'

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
  const { popup } = createReactPopup({
    point: [point.lon, point.lat],
    options: { closeButton: false, closeOnMove: true, offset: 6, className: 'network-stop-popup point-menu-popup' },
    content: (
      <div
        className="network-stop-popup__body"
        role="dialog"
        aria-label="Usa questo punto come partenza o arrivo"
        onKeyDown={(event) => {
          if (event.key === 'Escape') popup.remove()
        }}
      >
        <strong className="network-stop-popup__name">Punto sulla mappa</strong>
        <span className="point-menu-popup__coordinates">{formatPoint(point)}</span>
        <EndpointActions
          onUse={(role) => {
            onUse({ role, point })
            popup.remove()
          }}
        />
      </div>
    ),
  })
  return popup
}
