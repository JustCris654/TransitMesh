import { Popup, type PopupOptions } from 'maplibre-gl'
import type { ReactNode } from 'react'
import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'

/** A map popup with React content. `render` replaces the content. */
export function createReactPopup({ point, content, options }: { point: [number, number]; content: ReactNode; options?: PopupOptions }) {
  const container = document.createElement('div')
  const root = createRoot(container)
  // MapLibre measures the popup, and focuses its first control, when it opens.
  flushSync(() => root.render(content))
  const popup = new Popup({ closeOnClick: false, offset: 14, maxWidth: '290px', className: 'network-stop-popup', ...options })
    .setLngLat(point)
    .setDOMContent(container)
  // One of its own buttons may close the popup: React must be done with the click first.
  popup.on('close', () => queueMicrotask(() => root.unmount()))
  return { popup, render: (next: ReactNode) => root.render(next) }
}
