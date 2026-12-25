import { useId, useState, type KeyboardEvent, type ReactNode } from 'react'
import { MIN_LETTERS, usePlaceSearch, type SearchScope } from '../hooks/use-place-search.ts'
import type { Endpoint } from '../lib/endpoints.ts'
import { formatDistance } from '../lib/format.ts'
import { MODE_LABELS } from '../lib/legs.ts'
import { findRowToPick, toSections, type FoundPlace, type Row, type Source } from '../lib/place-search.ts'
import { AddressIcon } from './address-icon.tsx'
import { ModeIcon } from './mode-icon.tsx'

/**
 * Text field that finds a station or a stop by name and, with a geocoder, an
 * address or a place: a combobox, so arrows move in the list, Enter takes the
 * marked row (the first one at first) and Escape closes the list.
 */
export function EndpointSearch({
  label,
  placeholder,
  getScope,
  onPick,
}: {
  label: string
  placeholder: string
  getScope: () => SearchScope
  onPick: (endpoint: Endpoint) => void
}) {
  const id = useId()
  const [query, setQuery] = useState('')
  const [isOpen, setIsOpen] = useState(false)
  const [markedId, setMarkedId] = useState<string | null>(null)
  const [expanded, setExpanded] = useState<Source[]>([])
  const searches = usePlaceSearch({ query, getScope })
  const { sections, message } = toSections({ query, searches, expanded })
  const rows = sections.filter((section) => !section.stale).flatMap((section) => section.rows)
  const active = Math.max(0, rows.findIndex((row) => row.id === markedId))
  const isListOpen = isOpen && sections.some((section) => section.rows.length > 0 || section.note !== null)
  const waiting = !isListOpen && query.trim().length >= MIN_LETTERS && !message
  const shownMessage = isOpen ? (waiting ? 'Cerco…' : message) : null
  /** Read aloud: what a section without rows shows. */
  const notes = isOpen ? sections.flatMap((section) => section.note ?? []).join('. ') : ''

  function choose({ source, place }: Row) {
    if (place) return onPick(place.endpoint)
    setExpanded([...expanded, source])
    // The first of the new rows, where "Mostra altri" was.
    setMarkedId(`${source}-${rows.filter((row) => row.source === source).length - 1}`)
  }

  function handleKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') setIsOpen(false)
    if (event.key === 'Enter') {
      // Enter must not send a form that is still missing this place.
      event.preventDefault()
      const row = isOpen ? findRowToPick({ query, searches, rows, markedId }) : null
      if (row) choose(row)
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    event.preventDefault()
    setIsOpen(true)
    if (!isListOpen || rows.length === 0) return
    const next = rows[(active + (event.key === 'ArrowDown' ? 1 : rows.length - 1)) % rows.length]
    setMarkedId(next.id)
    document.getElementById(`${id}-${next.id}`)?.scrollIntoView({ block: 'nearest' })
  }

  return (
    <>
      <input
        className="endpoint__input"
        type="text"
        role="combobox"
        aria-label={label}
        aria-expanded={isListOpen}
        aria-controls={`${id}-list`}
        aria-autocomplete="list"
        aria-activedescendant={isListOpen && rows.length > 0 ? `${id}-${rows[active].id}` : undefined}
        autoComplete="off"
        spellCheck={false}
        enterKeyHint="search"
        maxLength={200}
        placeholder={placeholder}
        value={query}
        onChange={(event) => {
          setQuery(event.target.value)
          setMarkedId(null)
          setExpanded([])
          setIsOpen(true)
        }}
        onFocus={() => setIsOpen(true)}
        onBlur={() => setIsOpen(false)}
        onKeyDown={handleKeyDown}
      />
      {/* A press in the list must not take the focus away: the list would close, and before the click on a row. */}
      <ul
        id={`${id}-list`}
        className="places"
        role="listbox"
        aria-label={searches.addresses ? 'Fermate e indirizzi' : 'Stazioni e fermate'}
        hidden={!isListOpen}
        onMouseDown={(event) => event.preventDefault()}
      >
        {sections.map(({ source, title, rows: sectionRows, note, stale }) => (
          <PlaceGroup key={source} title={title} note={note}>
            {sectionRows.map((row) => (
              <li
                key={`${row.id}-${stale}`}
                id={`${id}-${row.id}`}
                role="option"
                aria-selected={row === rows[active]}
                aria-disabled={stale || undefined}
                className="places__item"
                onPointerMove={() => !stale && setMarkedId(row.id)}
                onClick={() => !stale && choose(row)}
              >
                {row.place ? <PlaceRow place={row.place} /> : <span className="places__more">Mostra altri</span>}
              </li>
            ))}
          </PlaceGroup>
        ))}
      </ul>
      <span role="status" className={shownMessage ? 'places places__message' : 'visually-hidden'}>
        {shownMessage ?? notes}
      </span>
    </>
  )
}

/** The rows of a source: under its title, or alone when it is the only one. */
function PlaceGroup({ title, note, children }: { title: string | null; note: string | null; children: ReactNode }) {
  if (title === null) return children
  return (
    <li role="presentation" className="places__group">
      <div role="group" aria-label={title}>
        <p className="places__title" aria-hidden="true">{title}</p>
        {note && <p className="places__note">{note}</p>}
        <ul role="presentation">{children}</ul>
      </div>
    </li>
  )
}

function PlaceRow({ place: { endpoint, modes, kind, distanceM } }: { place: FoundPlace }) {
  return (
    <>
      <span className="places__modes">
        {modes.map((mode) => (
          <span key={mode} title={MODE_LABELS[mode]}>
            <ModeIcon mode={mode} size={16} />
          </span>
        ))}
        {kind && <AddressIcon kind={kind} />}
      </span>
      <span className="places__name">{endpoint.label}</span>
      <span className="places__detail">{endpoint.detail}</span>
      {distanceM !== null && <span className="places__distance">{formatDistance(distanceM)}</span>}
    </>
  )
}
