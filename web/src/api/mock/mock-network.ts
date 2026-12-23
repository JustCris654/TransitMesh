import type { InfoResponse, LegRoute, Mode } from '../contract.ts'

/**
 * A small hand-drawn slice of three regional networks (one graph each):
 * ACTV around Venezia Mestre station and Piazza Ferretto, two Trenitalia
 * regional lines (Venezia - Padova, Mestre - Treviso) and MOM line 1 in
 * Treviso. T1 stops and running times are the ones in the
 * `docs/contracts.md` examples, the rail and MOM stops (ids, names,
 * coordinates) are the real feeds'; the other ACTV stop ids are made up.
 */

export interface MockStop {
  stop_id: string
  name: string
  lat: number
  lon: number
}

export interface MockPattern {
  /** The graph (= feed) this line belongs to. */
  feed_id: string
  mode: Mode
  route: LegRoute
  /** Headsign when riding in stop order / in reverse order. */
  headsigns: [string, string]
  stops: MockStop[]
  /** Seconds between consecutive stops (`stops.length - 1` entries). */
  hops_s: number[]
  headway_s: number
  /** First-stop departures are at `phase_s` modulo `headway_s` (local clock). */
  phase_s: number
}

export interface MockTemplate {
  patterns: string[]
  /** Walk transfer between pattern `i` and `i + 1`: alight at `from`, board at `to`. */
  transfers: { from: string; to: string }[]
}

export const MOCK_TIME_ZONE = 'Europe/Rome'

const ACTV = 'actv-aut'
const MOM = 'mom-treviso'
const TRENITALIA = 'trenitalia-veneto'

const BUS_2: MockPattern = {
  feed_id: ACTV,
  mode: 'bus',
  route: {
    route_id: '2_UM',
    agency_name: 'ACTVs.p.a',
    short_name: '2',
    long_name: 'Mestre FS - Mestre Centro - Carpenedo',
    color: '#0072BC',
    text_color: '#FFFFFF',
  },
  headsigns: ['CARPENEDO', 'MESTRE FS'],
  stops: [
    { stop_id: '5001', name: 'Stazione MESTRE FS C1', lat: 45.4829, lon: 12.23215 },
    { stop_id: '5003', name: 'Piave Mestrina', lat: 45.4852, lon: 12.2344 },
    { stop_id: '5005', name: 'Piave Monte San Michele', lat: 45.48745, lon: 12.2366 },
    { stop_id: '5007', name: 'Piave Cialdini', lat: 45.4893, lon: 12.23855 },
    { stop_id: '5009', name: 'Carducci', lat: 45.49085, lon: 12.2406 },
    { stop_id: '5011', name: 'MESTRE CENTRO B2', lat: 45.49205, lon: 12.24355 },
    { stop_id: '5013', name: 'Circonvallazione Garibaldi', lat: 45.4942, lon: 12.2462 },
  ],
  hops_s: [60, 60, 120, 60, 60, 120],
  headway_s: 600,
  phase_s: 180,
}

const TRAM_T2: MockPattern = {
  feed_id: ACTV,
  mode: 'tram',
  route: {
    route_id: 'T2_UM',
    agency_name: 'ACTVs.p.a',
    short_name: 'T2',
    long_name: 'Mestre Centro - Marghera Panorama',
    color: '#009640',
    text_color: '#FFFFFF',
  },
  headsigns: ['MESTRE CENTRO', 'MARGHERA PANORAMA'],
  stops: [
    { stop_id: '6197', name: 'Marghera Panorama', lat: 45.4752, lon: 12.2251 },
    { stop_id: '6199', name: 'Marghera Rizzardi', lat: 45.4791, lon: 12.2292 },
    { stop_id: '6201', name: 'Stazione FS T2', lat: 45.48365, lon: 12.2348 },
    { stop_id: '6203', name: 'Cappuccina Rizzardi', lat: 45.4856, lon: 12.238 },
    { stop_id: '6205', name: 'Cappuccina Bembo', lat: 45.4876, lon: 12.2408 },
    { stop_id: '6207', name: 'Cappuccina Querini', lat: 45.4895, lon: 12.243 },
    { stop_id: '6209', name: 'MESTRE CENTRO B1', lat: 45.4924, lon: 12.2448 },
  ],
  hops_s: [120, 120, 60, 60, 60, 120],
  headway_s: 480,
  phase_s: 120,
}

const BUS_7: MockPattern = {
  feed_id: ACTV,
  mode: 'bus',
  route: {
    route_id: '7_UM',
    agency_name: 'ACTVs.p.a',
    short_name: '7',
    long_name: 'Mestre FS - Via Pio X - San Giuliano',
    color: null,
    text_color: null,
  },
  headsigns: ['SAN GIULIANO', 'MESTRE FS'],
  stops: [
    { stop_id: '5101', name: 'Stazione MESTRE FS D1', lat: 45.48265, lon: 12.2326 },
    { stop_id: '5103', name: 'Trento Cappuccina', lat: 45.4842, lon: 12.2402 },
    { stop_id: '5105', name: 'Pio X', lat: 45.4848, lon: 12.248 },
    { stop_id: '5107', name: 'Sansovino', lat: 45.4847, lon: 12.2564 },
  ],
  hops_s: [120, 120, 120],
  headway_s: 900,
  phase_s: 300,
}

const TRAM_T1: MockPattern = {
  feed_id: ACTV,
  mode: 'tram',
  route: {
    route_id: 'T1_UM',
    agency_name: 'ACTVs.p.a',
    short_name: 'T1',
    long_name: 'Monte Celo Favaro - VENEZIA CORSIA C',
    color: '#E31E24',
    text_color: '#FFFFFF',
  },
  headsigns: ['VENEZIA CORSIA C', 'MONTE CELO FAVARO'],
  stops: [
    { stop_id: '6027', name: 'MESTRE CENTRO A1', lat: 45.49316, lon: 12.245396 },
    { stop_id: '6055', name: 'San Marco Manuzio', lat: 45.492332, lon: 12.24823 },
    { stop_id: '6057', name: 'San Marco Cattaneo', lat: 45.490131, lon: 12.251319 },
    { stop_id: '6059', name: 'San Marco Musatti', lat: 45.487682, lon: 12.254318 },
    { stop_id: '6061', name: 'San Marco Sansovino', lat: 45.485058, lon: 12.257099 },
    { stop_id: '6063', name: 'San Marco Molmenti', lat: 45.482845, lon: 12.259573 },
    { stop_id: '6065', name: 'San Marco Boerio', lat: 45.48098, lon: 12.261805 },
    { stop_id: '6067', name: 'San Marco Forte Marghera', lat: 45.478283, lon: 12.265535 },
    { stop_id: '6071', name: 'Orlanda San Giuliano', lat: 45.473347, lon: 12.268441 },
    { stop_id: '6084', name: 'VENEZIA CORSIA C', lat: 45.437992, lon: 12.31911 },
  ],
  hops_s: [120, 60, 60, 120, 60, 60, 60, 120, 540],
  headway_s: 600,
  phase_s: 180,
}

const RAIL_MESTRE: MockStop = { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002589', name: 'VENEZIA MESTRE', lat: 45.482031, lon: 12.23208 }

/** Regionale Veloce Venezia S. Lucia - Padova (no route colour in the feed). */
const RAIL_PADOVA: MockPattern = {
  feed_id: TRENITALIA,
  mode: 'rail',
  route: {
    route_id: 'IT::Line:railTRENITALIA:0083_620083',
    agency_name: 'TRENITALIA',
    short_name: '0083_RV',
    long_name: 'Regionale Veloce',
    color: null,
    text_color: null,
  },
  headsigns: ['PADOVA', 'VENEZIA S.LUCIA'],
  stops: [
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002593', name: 'VENEZIA S.LUCIA', lat: 45.441466, lon: 12.320887 },
    RAIL_MESTRE,
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002581', name: 'PADOVA', lat: 45.417791, lon: 11.880803 },
  ],
  hops_s: [720, 900],
  headway_s: 1800,
  phase_s: 660,
}

/** Regionale Venezia Mestre - Treviso Centrale. */
const RAIL_TREVISO: MockPattern = {
  feed_id: TRENITALIA,
  mode: 'rail',
  route: {
    route_id: 'IT::Line:railTRENITALIA:0083_10083',
    agency_name: 'TRENITALIA',
    short_name: '0083_REG',
    long_name: 'Regionale',
    color: null,
    text_color: null,
  },
  headsigns: ['TREVISO CENTRALE', 'VENEZIA MESTRE'],
  stops: [
    RAIL_MESTRE,
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002517', name: 'Mestre Ospedale', lat: 45.512921, lon: 12.225657 },
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002717', name: 'MOGLIANO VENETO', lat: 45.561873, lon: 12.232752 },
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002715', name: 'PREGANZIOL', lat: 45.603581, lon: 12.23138 },
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002713', name: 'S.Trovaso', lat: 45.624813, lon: 12.231731 },
    { stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002712', name: 'TREVISO CENTRALE', lat: 45.659515, lon: 12.246144 },
  ],
  hops_s: [420, 300, 300, 240, 180],
  headway_s: 1800,
  phase_s: 1500,
}

/** MOM urban line 1 in Treviso, station to Piazza dei Signori. */
const MOM_1: MockPattern = {
  feed_id: MOM,
  mode: 'bus',
  route: {
    route_id: '1',
    agency_name: 'Mobilità di Marca',
    short_name: '1',
    long_name: 'Carità-Ospedale',
    color: '#009640',
    text_color: '#FFFFFF',
  },
  headsigns: ['OSPEDALE', 'CARITÀ'],
  stops: [
    { stop_id: '000046', name: 'FS VIA ROMA', lat: 45.66100034, lon: 12.24568319 },
    { stop_id: '000010', name: 'CORSO DEL POPOLO - TEATRO', lat: 45.66326482, lon: 12.24498671 },
    { stop_id: '000049', name: 'PIAZZA DEI SIGNORI', lat: 45.6655755, lon: 12.24597859 },
  ],
  hops_s: [120, 60],
  headway_s: 600,
  phase_s: 240,
}

export const MOCK_PATTERNS: Record<string, MockPattern> = {
  bus2: BUS_2,
  t2: TRAM_T2,
  bus7: BUS_7,
  t1: TRAM_T1,
  railPadova: RAIL_PADOVA,
  railTreviso: RAIL_TREVISO,
  mom1: MOM_1,
}

const TREVISO_CENTRALE = 'IT::ScheduledStopPoint:otherTRENITALIA:830002712'

/** Candidate trip chains, tried for every request. */
export const MOCK_TEMPLATES: MockTemplate[] = [
  { patterns: ['bus2'], transfers: [] },
  { patterns: ['t2'], transfers: [] },
  { patterns: ['t1'], transfers: [] },
  { patterns: ['bus7', 't1'], transfers: [{ from: '5107', to: '6061' }] },
  { patterns: ['bus2', 't1'], transfers: [{ from: '5011', to: '6027' }] },
  // Interregional: rail alone, and rail with a bus of another network at either end.
  { patterns: ['railPadova'], transfers: [] },
  { patterns: ['railTreviso'], transfers: [] },
  { patterns: ['bus2', 'railPadova'], transfers: [{ from: '5001', to: RAIL_MESTRE.stop_id }] },
  { patterns: ['t2', 'railPadova'], transfers: [{ from: '6201', to: RAIL_MESTRE.stop_id }] },
  { patterns: ['railTreviso', 'mom1'], transfers: [{ from: TREVISO_CENTRALE, to: '000046' }] },
  {
    patterns: ['bus2', 'railTreviso', 'mom1'],
    transfers: [
      { from: '5001', to: RAIL_MESTRE.stop_id },
      { from: TREVISO_CENTRALE, to: '000046' },
    ],
  },
  {
    patterns: ['t2', 'railTreviso', 'mom1'],
    transfers: [
      { from: '6201', to: RAIL_MESTRE.stop_id },
      { from: TREVISO_CENTRALE, to: '000046' },
    ],
  },
]

/** `GetInfo` of the real three-graph stack (`scripts/dev.sh`), 2026-11-28. */
export const MOCK_INFO: InfoResponse = {
  bbox: [11.494333, 44.986422, 12.897796, 46.220498],
  timezone: MOCK_TIME_ZONE,
  feeds: [
    {
      feed_id: ACTV,
      name: 'ACTV automobilistico (bus + tram)',
      valid_from: '2026-11-16',
      valid_to: '2027-01-15',
      licence: {
        name: 'IODL 2.0 / CC BY (Comune di Venezia open data regulation, art. 6)',
        url: 'https://actv.avmspa.it/sites/default/files/Regolamento%20COdiVE_open_data.pdf',
        attribution: 'Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia',
      },
      bbox: [11.882432, 45.044678, 12.384969, 45.661823],
      stop_count: 2230,
      modes: ['bus', 'tram'],
      connected_feeds: [MOM, TRENITALIA],
    },
    {
      feed_id: MOM,
      name: 'MOM Mobilità di Marca (Treviso buses)',
      valid_from: '2026-11-29',
      valid_to: '2027-03-31',
      licence: {
        name: 'CC BY 4.0',
        url: 'https://creativecommons.org/licenses/by/4.0/',
        attribution: 'Dati trasporto pubblico: MOM Mobilità di Marca S.p.A. (CC BY 4.0)',
      },
      bbox: [11.53894635, 45.40904448, 12.84067048, 46.1804985],
      stop_count: 4358,
      modes: ['bus'],
      connected_feeds: [ACTV, TRENITALIA],
    },
    {
      feed_id: TRENITALIA,
      name: 'Trenitalia (rail, clipped to the nord-est extract)',
      valid_from: '2026-11-21',
      valid_to: '2027-12-11',
      licence: {
        name: 'CC BY 4.0',
        url: 'https://creativecommons.org/licenses/by/4.0/',
        attribution: 'Dati ferroviari: Trenitalia S.p.A. / CCISS MMTIS, GTFS by deryclem/trenitalia-gtfs (CC BY 4.0)',
      },
      bbox: [11.514333, 45.006422, 12.877796, 46.200498],
      stop_count: 150,
      modes: ['bus', 'rail'],
      connected_feeds: [ACTV, MOM],
    },
  ],
  attributions: [
    '© OpenStreetMap contributors (ODbL)',
    'Dati trasporto pubblico: ACTV S.p.A. / Comune di Venezia',
    'Dati trasporto pubblico: MOM Mobilità di Marca S.p.A. (CC BY 4.0)',
    'Dati ferroviari: Trenitalia S.p.A. / CCISS MMTIS, GTFS by deryclem/trenitalia-gtfs (CC BY 4.0)',
  ],
  unavailable_graphs: [],
}
