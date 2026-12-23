import type { Alert } from '../api/contract.ts'
import { toWebUrl } from '../lib/links.ts'
import { describeAlertScope, getAlertTitle } from '../lib/realtime.ts'

/** Service alerts: one line each, the rest on demand. */
export function AlertList({ alerts }: { alerts: Alert[] }) {
  if (alerts.length === 0) return null
  return (
    <ul className="alerts" aria-label="Avvisi">
      {alerts.map((alert) => {
        const url = toWebUrl(alert.url)
        return (
          <li key={`${alert.feed_id}/${alert.alert_id}`}>
            <details className="alert">
              <summary>
                <span aria-hidden="true">⚠</span> {getAlertTitle(alert)}
              </summary>
              <p className="alert__scope">{describeAlertScope(alert)}</p>
              {alert.description && <p>{alert.description}</p>}
              {url && (
                <a href={url} target="_blank" rel="noopener noreferrer">
                  Maggiori informazioni
                </a>
              )}
            </details>
          </li>
        )
      })}
    </ul>
  )
}
