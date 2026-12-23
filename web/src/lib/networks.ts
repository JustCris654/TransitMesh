import type { Feature, FeatureCollection, Polygon } from 'geojson'
import type { Bbox, FeedSummary, Mode, PlanWarning, SharingSystem } from '../api/contract.ts'
import { toWebUrl } from './links.ts'

/**
 * The regional networks (one graph = one GTFS feed each) the core plans
 * across: short operator names, map colours, coverage and data credits.
 */

interface KnownNetwork {
  /** Short operator name for chips and legends. */
  operator: string
  /** Coverage outline, and the leg colour when a route has none. */
  color: string
  /** Credit in the attribution line. */
  credit: string
}

const KNOWN_NETWORKS: Record<string, KnownNetwork> = {
  'actv-aut': { operator: 'ACTV', color: '#C62828', credit: 'ACTV S.p.A. / Comune di Venezia (CC BY)' },
  'mom-treviso': { operator: 'MOM', color: '#2E7D32', credit: 'MOM Mobilità di Marca (CC BY 4.0)' },
  'trenitalia-veneto': { operator: 'Trenitalia', color: '#8E24AA', credit: 'Trenitalia via deryclem/trenitalia-gtfs (CC BY 4.0)' },
}

/**
 * Short legend names of the other catalog feeds; a feed missing here falls
 * back to its `GetInfo` name, see {@link shortenFeedName}.
 */
const FEED_LABELS: Record<string, string> = {
  'actv-nav': 'ACTV navigazione',
  'tt-urbano': 'Trentino trasporti urbano',
  'tt-extra': 'Trentino trasporti extraurbano',
  sta: 'STA Alto Adige',
  'tper-bo': 'TPER Bologna',
  'tper-fe': 'TPER Ferrara',
  'tper-mx': 'Marconi Express',
  italo: 'Italo',
}

/** Outline colours for graphs this file does not know. */
const EXTRA_COLORS = ['#EF6C00', '#00838F', '#5D4037', '#455A64']

const OSM_CREDIT = '© OpenStreetMap contributors'
const OSM_LICENCE_URL = 'https://www.openstreetmap.org/copyright'

/** `S.p.A.` glued to or after the name (`ACTVs.p.a`, `MOM S.p.A.`, `Foo SpA`). */
const COMPANY_SUFFIX = /(\s+s\.?p\.?a\.?|s\.p\.a\.?)$/i

const MODE_NAMES: Record<Mode, string> = {
  walk: 'a piedi',
  bus: 'bus',
  tram: 'tram',
  rail: 'treno',
  ferry: 'battello',
  bicycle: 'bici',
  scooter: 'monopattino',
  moped: 'scooter',
  car: 'auto',
}

/**
 * Short operator name of a graph: `ACTV`, `MOM`, `Trenitalia` for the known
 * feeds, else the GTFS agency name without its company suffix, else the feed
 * id. `null` when neither is known (walk legs).
 */
export function getOperatorName({ feedId, agencyName = null }: { feedId: string | null | undefined; agencyName?: string | null }) {
  const known = feedId ? KNOWN_NETWORKS[feedId] : undefined
  if (known) return known.operator
  const agency = tidyAgencyName(agencyName)
  if (agency) return agency
  return (feedId && FEED_LABELS[feedId]) || feedId || null
}

/**
 * Legend name of a graph: the hand-written operator of the known feeds, the
 * catalog's short label, else the feed name without its trailing
 * `(...)` and `[...]` notes, else the feed id.
 */
export function getFeedLabel({ feed_id: feedId, name }: Pick<FeedSummary, 'feed_id' | 'name'>) {
  return KNOWN_NETWORKS[feedId]?.operator ?? FEED_LABELS[feedId] ?? (shortenFeedName(name) || feedId)
}

/** `TPER Bologna (bus)` or `Italo (high-speed rail)` to `TPER Bologna` / `Italo`. */
export function shortenFeedName(name: string | null | undefined) {
  let short = (name ?? '').trim()
  for (;;) {
    const next = short.replace(/\s*(\([^()]*\)|\[[^[\]]*\])$/, '').trim()
    if (next === short) return short
    short = next
  }
}

/** `ACTVs.p.a` to `ACTV`, `TRENITALIA` to `Trenitalia`; `null` when empty. */
export function tidyAgencyName(agencyName: string | null | undefined) {
  const name = (agencyName ?? '').trim().replace(COMPANY_SUFFIX, '').trim()
  if (!name) return null
  // One long all-caps word reads better capitalised; acronyms (ACTV, MOM) stay.
  if (/^\p{Lu}{6,}$/u.test(name)) return name[0] + name.slice(1).toLowerCase()
  return name
}

/** Colour of a known graph, `null` otherwise. */
export function getNetworkColor(feedId: string | null | undefined) {
  return (feedId && KNOWN_NETWORKS[feedId]?.color) || null
}

export interface CoverageEntry {
  feedId: string
  operator: string
  /** The feed's full name, for tooltips. */
  name: string
  color: string
  /** `bus, tram` */
  modes: string
  stopCount: number
  bbox: Bbox | null
}

/** One legend row per graph of `GetInfo`, in configuration order. */
export function getCoverageEntries(feeds: FeedSummary[] | undefined): CoverageEntry[] {
  let extra = 0
  return (feeds ?? []).map((feed) => ({
    feedId: feed.feed_id,
    operator: getFeedLabel(feed),
    name: feed.name,
    color: getNetworkColor(feed.feed_id) ?? EXTRA_COLORS[extra++ % EXTRA_COLORS.length],
    modes: feed.modes.map((mode) => MODE_NAMES[mode]).join(', '),
    stopCount: feed.stop_count,
    bbox: feed.bbox,
  }))
}

export interface CoverageFeatureProperties {
  feedId: string
  operator: string
  color: string
}

/** Coverage rectangles (the graphs' stop bboxes) as GeoJSON polygons. */
export function toCoverageFeatures(entries: CoverageEntry[]): FeatureCollection<Polygon, CoverageFeatureProperties> {
  const features = entries.flatMap((entry): Feature<Polygon, CoverageFeatureProperties>[] => {
    if (!entry.bbox) return []
    const [minLon, minLat, maxLon, maxLat] = entry.bbox
    return [
      {
        type: 'Feature',
        geometry: {
          type: 'Polygon',
          coordinates: [[[minLon, minLat], [maxLon, minLat], [maxLon, maxLat], [minLon, maxLat], [minLon, minLat]]],
        },
        properties: { feedId: entry.feedId, operator: entry.operator, color: entry.color },
      },
    ]
  })
  return { type: 'FeatureCollection', features }
}

/**
 * The area to show at startup when the core plans over several graphs: the
 * union of their coverages. `null` with one graph (or none with a coverage):
 * the caller keeps its city-sized default.
 */
export function getRegionBbox(feeds: FeedSummary[] | undefined): Bbox | null {
  const boxes = getCoverageEntries(feeds).flatMap((entry) => (entry.bbox ? [entry.bbox] : []))
  if (boxes.length < 2) return null
  return [
    Math.min(...boxes.map((bbox) => bbox[0])),
    Math.min(...boxes.map((bbox) => bbox[1])),
    Math.max(...boxes.map((bbox) => bbox[2])),
    Math.max(...boxes.map((bbox) => bbox[3])),
  ]
}

export interface Credit {
  text: string
  /** The licence, which CC BY wants next to the credit. */
  url: string | null
}

/** One credit per feed and sharing system (duplicates dropped), the licence's own attribution for unknown feeds; OpenStreetMap last. */
export function getCredits(feeds: FeedSummary[] | undefined, sharingSystems: SharingSystem[] = []): Credit[] {
  const credits = [
    ...(feeds ?? []).map(({ feed_id, name, licence }) => ({ text: KNOWN_NETWORKS[feed_id]?.credit ?? licence?.attribution ?? name, url: licence?.url })),
    ...sharingSystems.map(({ name, licence }) => ({ text: licence?.attribution || name, url: licence?.url })),
    { text: OSM_CREDIT, url: OSM_LICENCE_URL },
  ]
  const byText = new Map(credits.map(({ text, url }) => [text, { text, url: toWebUrl(url ?? null) }]))
  return [...byText.values()].filter(({ text }) => text)
}

/**
 * Panel subtitle: `Veneto: ACTV, MOM e Trenitalia` with two or three
 * networks, `Nord-est: 23 reti` with more (`region` names the area, e.g.
 * `Italia` for the whole-Italy stack), the MVP line with one.
 */
export function formatNetworksSubtitle(operators: string[], region = 'Nord-est') {
  if (operators.length > 3) return `${region}: ${operators.length} reti`
  if (operators.length > 1) return `Veneto: ${formatOperatorList(operators)}`
  return 'Venezia · Mestre: bus e tram ACTV'
}

/** `ACTV, MOM e Trenitalia` */
export function formatOperatorList(operators: string[]) {
  if (operators.length <= 1) return operators.join('')
  return `${operators.slice(0, -1).join(', ')} e ${operators[operators.length - 1]}`
}

/** Italian text for a non-fatal `Plan` warning. */
export function describeWarning(warning: PlanWarning) {
  const operator = getOperatorName({ feedId: warning.graph_id })
  if (warning.code === 'graph_out_of_range')
    return operator ? `Rete ${operator}: nessun orario per questa data, itinerari calcolati senza.` : 'Una rete non ha orari per questa data.'
  if (warning.code === 'graph_unavailable')
    return operator
      ? `Rete ${operator} non raggiungibile: gli itinerari possono essere incompleti.`
      : 'Una rete non è raggiungibile: gli itinerari possono essere incompleti.'
  return warning.message
}

