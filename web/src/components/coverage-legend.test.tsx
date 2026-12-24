import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { MOCK_INFO } from '../api/mock/mock-network.ts'
import { getCoverageEntries } from '../lib/networks.ts'
import { CoverageLegend, type CoverageLegendProps } from './coverage-legend.tsx'

const noop = () => {}

function renderLegend(props: Partial<CoverageLegendProps>) {
  return renderToStaticMarkup(
    <CoverageLegend
      coverage={[]}
      unavailableGraphs={[]}
      isVisible
      onToggle={noop}
      isStopsVisible
      visibleStopFeeds={[]}
      isStopsZoom
      onToggleStops={noop}
      liveLayers={[]}
      onToggleStopFeed={noop}
      {...props}
    />,
  )
}

describe('CoverageLegend', () => {
  it('shows readable names and a collapsible list', () => {
    const coverage = getCoverageEntries([
      ...MOCK_INFO.feeds,
      { ...MOCK_INFO.feeds[1], feed_id: 'italo', name: 'Italo (high-speed rail)' },
    ])
    const html = renderLegend({ coverage, unavailableGraphs: ['tper-bo'] })
    expect(html).toContain('5 reti')
    expect(html).toContain('aria-expanded="true"')
    expect(html).toContain('>bus, tram<')
    expect(html).toContain('>bus, treno<')
    expect(html).toContain('>Italo<')
    expect(html).toContain('>TPER Bologna<')
    expect(html).not.toContain('>italo<')
  })

  it('shows a network with a mode that the app does not know', () => {
    const [feed] = MOCK_INFO.feeds
    const coverage = getCoverageEntries([{ ...feed, modes: ['bus', undefined as never] }])
    expect(renderLegend({ coverage })).toContain('>ACTV<')
  })

  it('renders nothing without networks', () => {
    expect(renderLegend({})).toBe('')
  })
})
