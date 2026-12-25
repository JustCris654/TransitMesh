import { apiClient } from '../api/client.ts'
import type { MapStop, StopTimetable } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'
import type { EndpointRole } from '../lib/endpoints.ts'
import { findNextDepartures } from '../lib/next-departures.ts'
import { formatRfc3339 } from '../lib/time.ts'
import { StopPopup } from './map-popups.tsx'
import { createReactPopup } from './react-popup.ts'

const REFRESH_MS = 30_000

/**
 * Popup of a network stop: name, network, stop id, the two buttons that set it
 * as origin or destination (which close it) and, when the core tells them, the
 * next departures, kept fresh while the popup is open.
 */
export function createStopPopup({
  stop,
  timeZone,
  onUse,
}: {
  stop: MapStop
  timeZone: string
  onUse: (options: { role: EndpointRole; stop: MapStop }) => void
}) {
  const handleUse = (role: EndpointRole) => {
    onUse({ role, stop })
    popup.remove()
  }
  let timetable: StopTimetable | null = null
  const toContent = (status?: string) => (
    <StopPopup stop={stop} timetable={timetable} status={status} now={formatRfc3339({ epochMs: Date.now(), timeZone })} onUse={handleUse} />
  )
  const { popup, render } = createReactPopup({ point: [stop.lon, stop.lat], options: { offset: 10, maxWidth: '330px' }, content: toContent('Cerco le partenze…') })

  const controller = new AbortController()
  let timer: ReturnType<typeof setTimeout> | undefined
  const load = async () => {
    try {
      if (!document.hidden) {
        const fetchDay = (date: string) => apiClient.fetchStopTimetable({ feedId: stop.feed_id, stopId: stop.stop_id, date, signal: controller.signal })
        timetable = await findNextDepartures({ fetchDay, count: window.innerWidth < 768 ? 3 : 5, nowMs: Date.now(), timeZone })
        if (controller.signal.aborted) return
        render(toContent())
      }
    } catch (error) {
      if (controller.signal.aborted) return
      if (isApiError(error) && error.code === 'not_found') {
        timetable = null
        render(toContent())
        return
      }
      render(toContent(timetable ? 'Orari non aggiornati. Riprovo tra poco.' : 'Partenze non disponibili. Riprovo tra poco.'))
    }
    timer = setTimeout(() => void load(), REFRESH_MS)
  }
  void load()
  popup.on('close', () => {
    controller.abort()
    clearTimeout(timer)
  })
  return popup
}
