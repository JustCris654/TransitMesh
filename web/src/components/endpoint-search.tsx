import { useId, useState, type KeyboardEvent } from 'react'
import type { LatLon, StopPlace } from '../api/contract.ts'
import { findPlaceToPick, useStopSearch, type StopSearchState } from '../hooks/use-stop-search.ts'
import { formatPlaceOperators } from '../lib/endpoints.ts'
import { MODE_LABELS } from '../lib/legs.ts'
import { ModeIcon } from './mode-icon.tsx'

/**
 * Text field that finds a station or a stop by name: a combobox, so arrows
 * move in the list, Enter takes the marked place (the first one at first) and
 * Escape closes the list.
 */
export function EndpointSearch({
  label,
  placeholder,
  getNear,
  onPick,
}: {
  label: string
  placeholder: string
  /** Of places alike, the nearest one to this point comes first. */
  getNear: () => LatLon | null
  onPick: (place: StopPlace) => void
}) {
  const id = useId()
  const [query, setQuery] = useState('')
  const [isOpen, setIsOpen] = useState(false)
  const [activeIndex, setActiveIndex] = useState(0)
  const search = useStopSearch({ query, getNear })
  const places = search.status === 'success' ? search.places : []
  const active = Math.min(activeIndex, places.length - 1)
  const isListOpen = isOpen && places.length > 0
  const message = isOpen ? describeSearch(search) : null

  function handleKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape') setIsOpen(false)
    if (event.key === 'Enter') {
      // Enter must not send a form that is still missing this place.
      event.preventDefault()
      const place = isOpen ? findPlaceToPick({ search, query, index: active }) : null
      if (place) onPick(place)
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    event.preventDefault()
    setIsOpen(true)
    if (!isListOpen) return
    const next = (active + (event.key === 'ArrowDown' ? 1 : places.length - 1)) % places.length
    setActiveIndex(next)
    document.getElementById(`${id}-${next}`)?.scrollIntoView({ block: 'nearest' })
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
        aria-activedescendant={isListOpen ? `${id}-${active}` : undefined}
        autoComplete="off"
        spellCheck={false}
        enterKeyHint="search"
        maxLength={200}
        placeholder={placeholder}
        value={query}
        onChange={(event) => {
          setQuery(event.target.value)
          setActiveIndex(0)
          setIsOpen(true)
        }}
        onFocus={() => setIsOpen(true)}
        onBlur={() => setIsOpen(false)}
        onKeyDown={handleKeyDown}
      />
      <ul id={`${id}-list`} className="places" role="listbox" aria-label="Stazioni e fermate" hidden={!isListOpen}>
        {places.map((place, index) => (
          // The pointer must not take the focus away before the click.
          <li
            key={`${place.stops[0]?.feed_id} ${place.stops[0]?.stop_id}`}
            id={`${id}-${index}`}
            role="option"
            aria-selected={index === active}
            className="places__item"
            onPointerDown={(event) => event.preventDefault()}
            onPointerMove={() => setActiveIndex(index)}
            onClick={() => onPick(place)}
          >
            <span className="places__modes">
              {place.modes.map((mode) => (
                <span key={mode} title={MODE_LABELS[mode]}>
                  <ModeIcon mode={mode} size={16} />
                </span>
              ))}
            </span>
            <span className="places__name">{place.name}</span>
            <span className="places__operators">{formatPlaceOperators(place)}</span>
          </li>
        ))}
      </ul>
      <span role="status" className={message ? 'places places__message' : 'visually-hidden'}>
        {message}
      </span>
    </>
  )
}

function describeSearch(search: StopSearchState) {
  if (search.status === 'error') return search.isMissing ? 'Ricerca non disponibile: scegli il punto sulla mappa' : 'Ricerca non riuscita, riprova'
  return search.status === 'success' && search.places.length === 0 ? 'Nessuna fermata con questo nome' : null
}
