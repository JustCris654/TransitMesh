import { describe, expect, it } from 'vitest'
import type { FeedSummary } from '../api/contract.ts'
import { MOCK_INFO } from '../api/mock/mock-network.ts'
import {
  describeWarning,
  formatAttribution,
  formatDataCredits,
  formatNetworksSubtitle,
  formatOperatorList,
  getCoverageEntries,
  getDataCredits,
  getFeedLabel,
  getNetworkColor,
  getOperatorName,
  getRegionBbox,
  isCompactCredits,
  shortenFeedName,
  tidyAgencyName,
  toCoverageFeatures,
} from './networks.ts'

const { feeds } = MOCK_INFO

describe('operators', () => {
  it('names the known graphs and tidies unknown agencies', () => {
    expect(getOperatorName({ feedId: 'actv-aut', agencyName: 'ACTVs.p.a' })).toBe('ACTV')
    expect(getOperatorName({ feedId: 'mom-treviso', agencyName: 'Mobilità di Marca' })).toBe('MOM')
    expect(getOperatorName({ feedId: 'trenitalia-veneto', agencyName: 'TRENITALIA' })).toBe('Trenitalia')
    expect(getOperatorName({ feedId: 'other', agencyName: 'ACTVs.p.a' })).toBe('ACTV')
    expect(getOperatorName({ feedId: 'other', agencyName: null })).toBe('other')
    expect(getOperatorName({ feedId: null, agencyName: ' ' })).toBeNull()
    expect(getOperatorName({ feedId: undefined })).toBeNull()
  })

  it('strips company suffixes without eating names', () => {
    expect(tidyAgencyName('MOM S.p.A.')).toBe('MOM')
    expect(tidyAgencyName('Autolinee Toscane SpA')).toBe('Autolinee Toscane')
    expect(tidyAgencyName('TRENITALIA')).toBe('Trenitalia')
    expect(tidyAgencyName('Vespa')).toBe('Vespa')
    expect(tidyAgencyName(null)).toBeNull()
  })

  it('joins operator lists in Italian', () => {
    expect(formatOperatorList(['ACTV', 'MOM', 'Trenitalia'])).toBe('ACTV, MOM e Trenitalia')
    expect(formatOperatorList(['MOM'])).toBe('MOM')
    expect(formatOperatorList([])).toBe('')
  })
})

/** A multi-network stack: the 3 originals plus a few open catalog feeds. */
const NORTHEAST_FEEDS: FeedSummary[] = [
  ...feeds,
  { ...feeds[0], feed_id: 'actv-nav', name: 'ACTV navigazione (vaporetti)', modes: ['ferry'] },
  { ...feeds[0], feed_id: 'sta', name: 'Alto Adige / Suedtirol public transport (STA)' },
  {
    ...feeds[1],
    feed_id: 'tper-bo',
    name: 'TPER Bologna (bus)',
    licence: { ...feeds[1].licence, attribution: 'Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)' },
  },
  { ...feeds[1], feed_id: 'brand-new', name: 'Nuova Rete Bus (urbano)' },
]

describe('feed labels', () => {
  it('keeps the hand-written operators and names every catalog feed', () => {
    expect(NORTHEAST_FEEDS.map(getFeedLabel)).toEqual(['ACTV', 'MOM', 'Trenitalia', 'ACTV navigazione', 'STA Alto Adige', 'TPER Bologna', 'Nuova Rete Bus'])
    expect(getOperatorName({ feedId: 'tt-urbano' })).toBe('Trentino trasporti urbano')
    expect(getOperatorName({ feedId: 'tt-urbano', agencyName: 'Trentino Trasporti S.p.A.' })).toBe('Trentino Trasporti')
  })

  it('strips trailing notes from feed names, else falls back to the id', () => {
    expect(shortenFeedName('Italo (high-speed rail, clipped to the extract)')).toBe('Italo')
    expect(shortenFeedName('Trenord (Lombardy rail) [regional]')).toBe('Trenord')
    expect(shortenFeedName('Rete (centro) urbana')).toBe('Rete (centro) urbana')
    expect(getFeedLabel({ feed_id: 'x-1', name: '' })).toBe('x-1')
  })
})

describe('subtitle', () => {
  it('lists up to three networks and counts more', () => {
    expect(formatNetworksSubtitle(['ACTV'])).toBe('Venezia · Mestre: bus e tram ACTV')
    expect(formatNetworksSubtitle(['ACTV', 'MOM', 'Trenitalia'])).toBe('Veneto: ACTV, MOM e Trenitalia')
    expect(formatNetworksSubtitle(getCoverageEntries(NORTHEAST_FEEDS).map((entry) => entry.operator))).toBe('Nord-est: 7 reti')
    expect(formatNetworksSubtitle(['A', 'B', 'C', 'D'], 'Italia')).toBe('Italia: 4 reti')
  })
})

describe('coverage', () => {
  it('builds one legend row and one outline per graph', () => {
    const entries = getCoverageEntries(feeds)
    expect(entries.map(({ operator, modes, stopCount }) => [operator, modes, stopCount])).toEqual([
      ['ACTV', 'bus, tram', 2230],
      ['MOM', 'bus', 4358],
      ['Trenitalia', 'bus, treno', 150],
    ])
    expect(new Set(entries.map((entry) => entry.color)).size).toBe(3)
    expect(entries[0].color).toBe(getNetworkColor('actv-aut'))
    const { features } = toCoverageFeatures(entries)
    expect(features.map((feature) => feature.properties.operator)).toEqual(['ACTV', 'MOM', 'Trenitalia'])
    const ring = features[0].geometry.coordinates[0]
    expect(ring).toHaveLength(5)
    expect(ring[0]).toEqual(ring[4])
    expect(ring[0]).toEqual([11.882432, 45.044678])
    expect(ring[2]).toEqual([12.384969, 45.661823])
  })

  it('copes with graphs without coverage, unknown graphs and a pre-M4a core', () => {
    const bare = { feed_id: 'atv-verona', name: 'ATV Verona', valid_from: '2026-01-01', valid_to: '2026-12-31', licence: feeds[0].licence }
    const entries = getCoverageEntries([{ ...feeds[0], bbox: null }, bare as FeedSummary])
    expect(entries.map(({ operator, modes, stopCount, bbox }) => [operator, modes, stopCount, bbox])).toEqual([
      ['ACTV', 'bus, tram', 2230, null],
      ['ATV Verona', '', 0, null],
    ])
    expect(entries[1].color).toMatch(/^#[0-9A-F]{6}$/)
    expect(toCoverageFeatures(entries).features).toEqual([])
    expect(getCoverageEntries(undefined)).toEqual([])
  })

  it('frames the whole region only when several graphs have a coverage', () => {
    expect(getRegionBbox(feeds)).toEqual([11.514333, 45.006422, 12.877796, 46.200498])
    expect(getRegionBbox([feeds[0]])).toBeNull()
    expect(getRegionBbox([feeds[0], { ...feeds[1], bbox: null }])).toBeNull()
    expect(getRegionBbox(undefined)).toBeNull()
  })
})

describe('attribution', () => {
  it('credits every data source of the three-graph stack', () => {
    expect(formatAttribution(MOCK_INFO)).toBe(
      'Dati: ACTV S.p.A. / Comune di Venezia (CC BY), MOM Mobilità di Marca (CC BY 4.0), Trenitalia via deryclem/trenitalia-gtfs (CC BY 4.0), © OpenStreetMap contributors',
    )
  })

  it('credits only the feeds in use, and OpenStreetMap alone before /info answers', () => {
    expect(formatAttribution({ feeds: [feeds[0]] })).toBe('Dati: ACTV S.p.A. / Comune di Venezia (CC BY), © OpenStreetMap contributors')
    expect(formatAttribution(null)).toBe('© OpenStreetMap contributors')
    expect(formatDataCredits([])).toBe('')
  })

  it('folds the credits away only for long lists, keeping every feed attribution', () => {
    expect(isCompactCredits(feeds)).toBe(false)
    expect(isCompactCredits(undefined)).toBe(false)
    expect(isCompactCredits(NORTHEAST_FEEDS)).toBe(true)
    expect(getDataCredits(NORTHEAST_FEEDS)).toContain('Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)')
  })

  it('falls back to the licence attribution of an unknown feed', () => {
    const unknown = { ...feeds[0], feed_id: 'atv-verona', licence: { ...feeds[0].licence, attribution: 'ATV Verona (CC BY 4.0)' } }
    expect(formatDataCredits([feeds[1], unknown])).toBe('Dati: MOM Mobilità di Marca (CC BY 4.0), ATV Verona (CC BY 4.0)')
  })
})

describe('describeWarning', () => {
  it('explains in Italian which network was left out', () => {
    expect(describeWarning({ code: 'graph_out_of_range', graph_id: 'mom-treviso', message: 'x' })).toBe(
      'Rete MOM: nessun orario per questa data, itinerari calcolati senza.',
    )
    expect(describeWarning({ code: 'graph_unavailable', graph_id: 'trenitalia-veneto', message: 'timeout' })).toBe(
      'Rete Trenitalia non raggiungibile: gli itinerari possono essere incompleti.',
    )
    expect(describeWarning({ code: 'graph_unavailable', graph_id: null, message: 'timeout' })).toContain('Una rete')
  })
})
