import { useId, useState } from 'react'
import type { CoverageEntry } from '../lib/networks.ts'
import { getOperatorName } from '../lib/networks.ts'

export interface CoverageLegendProps {
  coverage: CoverageEntry[]
  /** Optional graphs that did not answer when the core started. */
  unavailableGraphs: string[]
  isVisible: boolean
  onToggle: (isVisible: boolean) => void
  /** Master switch of the stops layer. */
  isStopsVisible: boolean
  /** Networks whose stops are drawn (`[]` with the master switch off). */
  visibleStopFeeds: string[]
  /** `false` while the map is too far out for the stops layer (below zoom 14). */
  isStopsZoom: boolean
  onToggleStops: (isVisible: boolean) => void
  onToggleStopFeed: (options: { feedId: string; isVisible: boolean }) => void
}

/**
 * Map legend of the regional networks, with the switches for their coverage
 * outlines and for their stops (all of them, and network by network).
 */
export function CoverageLegend({
  coverage,
  unavailableGraphs,
  isVisible,
  onToggle,
  isStopsVisible,
  visibleStopFeeds,
  isStopsZoom,
  onToggleStops,
  onToggleStopFeed,
}: CoverageLegendProps) {
  const [isListOpen, setIsListOpen] = useState(true)
  const listId = useId()
  const networkCount = coverage.length + unavailableGraphs.length
  if (networkCount === 0) return null
  return (
    <section className="legend" aria-label="Reti di trasporto">
      <button
        type="button"
        className="legend__header"
        aria-expanded={isListOpen}
        aria-controls={listId}
        onClick={() => setIsListOpen(!isListOpen)}
      >
        <span>{networkCount === 1 ? '1 rete' : `${networkCount} reti`}</span>
        <span className="legend__chevron" aria-hidden="true">
          {isListOpen ? '▴' : '▾'}
        </span>
      </button>
      <label className="legend__toggle">
        <input type="checkbox" checked={isVisible} onChange={(event) => onToggle(event.target.checked)} />
        <span>Aree delle reti</span>
      </label>
      <label className="legend__toggle">
        <input type="checkbox" checked={isStopsVisible} onChange={(event) => onToggleStops(event.target.checked)} />
        <span>Fermate</span>
      </label>
      {isStopsVisible && !isStopsZoom && <p className="legend__hint">Avvicina la mappa per vedere le fermate</p>}
      <ul id={listId} className="legend__list" hidden={!isListOpen}>
        {coverage.map((entry) => (
          <li key={entry.feedId} title={`${entry.name}: ${entry.stopCount} fermate`}>
            <label className="legend__network">
              <input
                type="checkbox"
                checked={visibleStopFeeds.includes(entry.feedId)}
                disabled={!isStopsVisible}
                aria-label={`Fermate ${entry.operator}`}
                onChange={(event) => onToggleStopFeed({ feedId: entry.feedId, isVisible: event.target.checked })}
              />
              <span className="legend__swatch" style={{ borderColor: entry.color, background: `${entry.color}14` }} aria-hidden="true" />
              <span className="legend__name">{entry.operator}</span>
              <span className="legend__modes">{entry.modes}</span>
            </label>
          </li>
        ))}
        {unavailableGraphs.map((graphId) => (
          <li key={graphId} className="legend__unavailable">
            <span className="legend__swatch" aria-hidden="true" />
            <span className="legend__name">{getOperatorName({ feedId: graphId }) ?? graphId}</span>
            <span className="legend__modes">non disponibile</span>
          </li>
        ))}
      </ul>
    </section>
  )
}
