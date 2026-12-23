import type { Credit } from '../lib/networks.ts'

/** More sources than these start folded. */
const MAX_OPEN = 5

/** Who the data comes from, each with a link to its licence. */
export function Credits({ credits }: { credits: Credit[] }) {
  return (
    <footer className="panel__footer">
      <details className="panel__credits" open={credits.length <= MAX_OPEN}>
        <summary>Dati e licenze ({credits.length} fonti)</summary>
        <ul>
          {credits.map(({ text, url }) => (
            <li key={text}>
              {url === null ? (
                text
              ) : (
                <a href={url} target="_blank" rel="noreferrer">
                  {text}
                </a>
              )}
            </li>
          ))}
        </ul>
        <p>Gli orari sono adattati: ritagliati per zona e uniti tra loro.</p>
      </details>
    </footer>
  )
}
