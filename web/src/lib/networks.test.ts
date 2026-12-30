import { describe, expect, it } from 'vitest'
import type { FeedSummary } from '../api/contract.ts'
import { MOCK_INFO } from '../api/mock/mock-network.ts'
import {
  describeWarning,
  directSources,
  formatNetworksSubtitle,
  formatOperatorList,
  getCoverageEntries,
  getCredits,
  getFeedLabel,
  getNetworkColor,
  getOperatorName,
  getRegionBbox,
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
    expect(formatNetworksSubtitle([])).toBe('')
    expect(formatNetworksSubtitle(['ACTV'])).toBe('ACTV')
    expect(formatNetworksSubtitle(['ACTV', 'MOM', 'Trenitalia'], 'Veneto')).toBe('Veneto: ACTV, MOM e Trenitalia')
    expect(formatNetworksSubtitle(getCoverageEntries(NORTHEAST_FEEDS).map((entry) => entry.operator))).toBe('7 reti')
    expect(formatNetworksSubtitle(['A', 'B', 'C', 'D'], 'Italia')).toBe('Italia: 4 reti')
  })
})

describe('coverage', () => {
  it('builds one legend row and one outline per graph', () => {
    const entries = getCoverageEntries(feeds)
    expect(entries.map(({ operator, stopCount }) => [operator, stopCount])).toEqual([
      ['ACTV', 2230],
      ['MOM', 4358],
      ['Trenitalia', 150],
    ])
    expect(new Set(entries.map((entry) => entry.color)).size).toBe(3)
    expect(entries[0].color).toBe(getNetworkColor('actv-aut'))
    const { features } = toCoverageFeatures(entries)
    expect(features.map((feature) => feature.properties.color)).toEqual(entries.map((entry) => entry.color))
    const [west, south, east, north] = [11.882432, 45.044678, 12.384969, 45.661823]
    expect(features[0].geometry.coordinates).toEqual([[[west, south], [east, south], [east, north], [west, north], [west, south]]])
  })

  it('copes with unknown graphs and graphs without coverage', () => {
    const unknown = { ...feeds[0], feed_id: 'atv-verona', name: 'ATV Verona', bbox: null, stop_count: 0, modes: [] }
    const entries = getCoverageEntries([{ ...feeds[0], bbox: null }, unknown])
    expect(entries[1].operator).toBe('ATV Verona')
    expect(entries[1].color).toMatch(/^#[0-9A-F]{6}$/)
    expect(toCoverageFeatures(entries).features).toEqual([])
  })

  it('frames all the networks that have a coverage', () => {
    expect(getRegionBbox(feeds)).toEqual([11.514333, 45.006422, 12.877796, 46.200498])
    expect(getRegionBbox([feeds[0], { ...feeds[1], bbox: null }])).toEqual(feeds[0].bbox)
    expect(getRegionBbox([])).toBeNull()
  })
})

describe('credits', () => {
  it('credits every source once with its licence, and OpenStreetMap last', () => {
    const credits = getCredits(NORTHEAST_FEEDS)
    expect(credits[0]).toEqual({ text: feeds[0].licence.attribution, url: feeds[0].licence.url })
    expect(credits.map(({ text }) => text)).toContain('Dati trasporto pubblico: TPER S.p.A. (CC BY 3.0 IT)')
    expect(new Set(credits.map(({ text }) => text)).size).toBe(credits.length)
    expect(credits[credits.length - 1].text).toBe('© OpenStreetMap contributors')
  })

  it('shows direct sources once and keeps distinct licences for the same credit', () => {
    const source = 'https://timetables.example/'
    const credit = (attribution: string, url: string) => ({ ...feeds[0], licence: { name: 'Terms', attribution, url } })
    const a = credit(source + ' · Timetable', source + 'terms')
    const b = credit(source + ' · Timetable', source + 'licence')
    expect(getCredits([a, b, a]).slice(0, -1).map(c => c.url)).toEqual([a.licence.url, b.licence.url])
    expect(directSources([a, b, credit('javascript:alert(1)', ''), credit('https://user@example.com', '')])).toEqual([source])
  })

  it('links only to web pages', () => {
    const odd = { ...feeds[0], feed_id: 'atv-verona', licence: { ...feeds[0].licence, attribution: 'ATV Verona (CC BY 4.0)', url: 'javascript:alert(1)' } }
    expect(getCredits([odd])[0]).toEqual({ text: 'ATV Verona (CC BY 4.0)', url: null })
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
