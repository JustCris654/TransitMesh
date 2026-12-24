import type { ReactNode } from 'react'
import type { Credit } from '../lib/networks.ts'

/** More sources than these start folded. */
const MAX_OPEN = 5

const CC_BY = { name: 'CC BY 4.0', url: 'https://creativecommons.org/licenses/by/4.0/' }

/** What the geocoder declares at its `/attribution`, but for OpenStreetMap: another instance can have other sources. */
const ADDRESS_SOURCES: { text: string; url?: string; licence?: { name: string; url: string } }[] = [
  { text: 'ANNCSU, Archivio Nazionale dei Numeri Civici delle Strade Urbane, Istat e Agenzia delle Entrate', url: 'https://www.anncsu.gov.it/', licence: CC_BY },
  { text: 'BDTRE, Regione Piemonte', licence: CC_BY },
  { text: 'Regione autonoma Friuli Venezia Giulia', licence: { name: 'IODL 2.0', url: 'https://www.dati.gov.it/iodl/2.0/' } },
  { text: 'Regione Siciliana', licence: CC_BY },
  { text: "Who's On First, anche con dati di Quattroshapes", url: 'https://whosonfirst.org/docs/licenses/' },
  { text: 'GeoNames', url: 'https://www.geonames.org/', licence: CC_BY },
]

/** Who the data comes from, each with a link to its licence. */
export function Credits({ credits, hasAddresses }: { credits: Credit[]; hasAddresses: boolean }) {
  const count = credits.length + (hasAddresses ? ADDRESS_SOURCES.length : 0)
  return (
    <footer className="panel__footer">
      <details className="panel__credits" open={count <= MAX_OPEN}>
        <summary>Dati e licenze ({count} fonti)</summary>
        <ul>
          {credits.map(({ text, url }) => (
            <li key={text}>{url === null ? text : <CreditLink url={url}>{text}</CreditLink>}</li>
          ))}
        </ul>
        <p>Gli orari sono adattati: ritagliati per zona, uniti tra loro e completati con le linee che accettano le bici.</p>
        {hasAddresses && (
          <>
            <p>
              Indirizzi e luoghi: ricerca con <CreditLink url="https://pelias.io">Pelias</CreditLink> su strade, luoghi e numeri civici di{' '}
              <CreditLink url="https://www.openstreetmap.org/copyright">© OpenStreetMap contributors</CreditLink> (ODbL) e su dati di:
            </p>
            <ul>
              {ADDRESS_SOURCES.map(({ text, url, licence }) => (
                <li key={text}>
                  {url ? <CreditLink url={url}>{text}</CreditLink> : text}
                  {licence && (
                    <>
                      {' '}
                      (<CreditLink url={licence.url}>{licence.name}</CreditLink>)
                    </>
                  )}
                </li>
              ))}
            </ul>
            <p>I numeri civici sono adattati: nomi scritti come in OpenStreetMap, senza doppioni.</p>
          </>
        )}
      </details>
    </footer>
  )
}

function CreditLink({ url, children }: { url: string; children: ReactNode }) {
  return (
    <a href={url} target="_blank" rel="noreferrer">
      {children}
    </a>
  )
}
