import { useId, useState } from 'react'
import { MODE_LABELS } from '../lib/legs.ts'
import { getOperatorName, type CoverageEntry } from '../lib/networks.ts'

/** A switch for a layer that only some cores have data for. */
export interface LayerSwitch {
  label: string
  /** Set when the layer, as the stops, shows only from zoom 14: `i mezzi condivisi`. */
  closeUpName?: string
  isVisible: boolean
  onToggle: (isVisible: boolean) => void
}

export interface CoverageLegendProps {
  compact?: boolean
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
  liveLayers: LayerSwitch[]
  onToggleStopFeed: (options: { feedId: string; isVisible: boolean }) => void
}

/**
 * Map legend of the regional networks, with the switches for their coverage
 * outlines, for their stops (all of them, and network by network) and for the
 * live layers.
 */
export function CoverageLegend({
  compact = false,
  coverage,
  unavailableGraphs,
  isVisible,
  onToggle,
  isStopsVisible,
  visibleStopFeeds,
  isStopsZoom,
  onToggleStops,
  liveLayers,
  onToggleStopFeed,
}: CoverageLegendProps) {
  // On a phone the open list would cover a good part of the map.
  const [isListOpen, setIsListOpen] = useState(() => !compact && (typeof window === 'undefined' || window.innerWidth >= 1024))
  const [wasCompact, setWasCompact] = useState(compact)
  if (compact !== wasCompact) {
    setWasCompact(compact)
    if (compact) setIsListOpen(false)
  }
  const listId = useId()
  const networkCount = coverage.length + unavailableGraphs.length
  if (networkCount === 0) return null
  const closeUps = [...(isStopsVisible ? ['le fermate'] : []), ...liveLayers.flatMap((layer) => (layer.isVisible && layer.closeUpName ? [layer.closeUpName] : []))]
  return (
    <section className={compact && !isListOpen ? 'legend legend--compact' : 'legend'} aria-label="Reti di trasporto">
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
      <div className="legend__body">
        <label className="legend__toggle">
          <input type="checkbox" checked={isVisible} onChange={(event) => onToggle(event.target.checked)} />
          <span>Aree delle reti</span>
        </label>
        <label className="legend__toggle">
          <input type="checkbox" checked={isStopsVisible} onChange={(event) => onToggleStops(event.target.checked)} />
          <span>Fermate</span>
        </label>
        {liveLayers.map((layer) => (
          <label key={layer.label} className="legend__toggle">
            <input type="checkbox" checked={layer.isVisible} onChange={(event) => layer.onToggle(event.target.checked)} />
            <span>{layer.label}</span>
          </label>
        ))}
        {!isStopsZoom && closeUps.length > 0 && <p className="legend__hint">Avvicina la mappa per vedere {closeUps.join(' e ')}</p>}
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
                {/* A core newer than this page can have a mode without a label here. */}
                <span className="legend__modes">{entry.modes.map((mode) => MODE_LABELS[mode]?.toLowerCase()).join(', ')}</span>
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
      </div>
    </section>
  )
}
