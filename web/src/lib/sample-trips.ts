import type { Bbox } from '../api/contract.ts'
import type { Endpoint } from './endpoints.ts'
import { formatWeekdayDate } from './format.ts'
import { isInsideBbox } from './geo.ts'
import { MAX_ACCESS_OPTIONS, SEARCH_WINDOW_OPTIONS } from './search-options.ts'

/** A ready-made search: both endpoints, departure, search window and access walk. */
export interface SampleTrip {
  id: string
  /** Chip text, e.g. `Milano → Brindisi`. */
  label: string
  origin: Endpoint
  destination: Endpoint
  /** `datetime-local` value, wall-clock time of the feeds: `2026-12-09T07:00`. */
  departure: string
  /** One of `SEARCH_WINDOW_OPTIONS`. */
  searchWindowS: number
  /** One of `MAX_ACCESS_OPTIONS`. */
  maxAccessM: number
}

/**
 * Long trips across Italy, tried on the Italy stack on Wed 9 Dec 2026 (inside
 * the Trenord, STA and Swiss feeds, which end on 12 Dec): each finds
 * itineraries with several changes between networks. The search window must
 * cover the whole trip, so most use 12 hours (Trento → Napoli finds nothing
 * with 3 hours).
 */
export const SAMPLE_TRIPS: SampleTrip[] = [
  {
    // ATM metro, Frecciarossa, STP Brindisi bus.
    id: 'milano-brindisi',
    label: 'Milano → Brindisi',
    origin: { label: 'Milano', detail: 'Piazza del Duomo', point: { lat: 45.4642, lon: 9.19 }, isNamed: true },
    destination: { label: 'Brindisi', detail: 'Centro storico', point: { lat: 40.6383, lon: 17.942 }, isNamed: true },
    departure: '2026-12-09T07:00',
    searchWindowS: 43200,
    maxAccessM: 500,
  },
  {
    // Trentino bus, Frecciarossa or Trenitalia via Bologna, Roma metro and bus.
    id: 'trento-roma',
    label: 'Trento → Roma',
    origin: { label: 'Trento', detail: 'Piazza Duomo', point: { lat: 46.0678, lon: 11.1211 }, isNamed: true },
    destination: { label: 'Roma', detail: 'Piazza Venezia', point: { lat: 41.896, lon: 12.4823 }, isNamed: true },
    departure: '2026-12-09T07:00',
    searchWindowS: 21600,
    maxAccessM: 500,
  },
  {
    // Trento urban bus, Frecciarossa to Bologna, Italo, Trenitalia urban rail.
    // Only 07:20 with a window of 12 hours finds it.
    id: 'trento-napoli',
    label: 'Trento → Napoli',
    origin: { label: 'Trento', detail: 'Ospedale S. Camillo', point: { lat: 46.06417, lon: 11.13244 }, isNamed: true },
    destination: { label: 'Napoli', detail: 'Museo Archeologico', point: { lat: 40.8534, lon: 14.2505 }, isNamed: true },
    departure: '2026-12-09T07:20',
    searchWindowS: 43200,
    maxAccessM: 1000,
  },
  {
    // Trenord or Swiss cross-border rail from Como, Italo or Frecciarossa, Firenze tram/bus.
    id: 'como-firenze',
    label: 'Como → Firenze',
    origin: { label: 'Como', detail: 'Piazza Cavour', point: { lat: 45.8118, lon: 9.0807 }, isNamed: true },
    destination: { label: 'Firenze', detail: 'Piazza del Duomo', point: { lat: 43.7731, lon: 11.256 }, isNamed: true },
    departure: '2026-12-09T06:30',
    searchWindowS: 21600,
    maxAccessM: 1000,
  },
  {
    // Near the Swiss border: Trenord, Frecciarossa, regional train, SGM Lecce bus.
    id: 'varese-lecce',
    label: 'Varese → Lecce',
    origin: { label: 'Varese', detail: 'Centro', point: { lat: 45.8183, lon: 8.8253 }, isNamed: true },
    destination: { label: 'Lecce', detail: "Piazza Sant'Oronzo", point: { lat: 40.3527, lon: 18.172 }, isNamed: true },
    departure: '2026-12-09T06:00',
    searchWindowS: 43200,
    maxAccessM: 1000,
  },
  {
    // AMT Genova metro/bus, Trenitalia, Italo, AMTAB Bari bus.
    id: 'genova-bari',
    label: 'Genova → Bari',
    origin: { label: 'Genova', detail: 'Piazza De Ferrari', point: { lat: 44.4073, lon: 8.9339 }, isNamed: true },
    destination: { label: 'Bari', detail: 'Piazza del Ferrarese', point: { lat: 41.1257, lon: 16.8719 }, isNamed: true },
    departure: '2026-12-09T07:00',
    searchWindowS: 43200,
    maxAccessM: 500,
  },
  {
    // Roma metro/bus, Trenitalia InterCity across the Strait of Messina, AMTS Catania bus.
    id: 'roma-catania',
    label: 'Roma → Catania',
    origin: { label: 'Roma', detail: 'Piazza Venezia', point: { lat: 41.896, lon: 12.4823 }, isNamed: true },
    destination: { label: 'Catania', detail: 'Piazza Duomo', point: { lat: 37.5027, lon: 15.0873 }, isNamed: true },
    departure: '2026-12-09T06:30',
    searchWindowS: 43200,
    maxAccessM: 1000,
  },
  {
    // Frecciarossa (STA) to Roma, Italo to Napoli, Intercity, Calabrian bus.
    id: 'bolzano-reggio',
    label: 'Bolzano → Reggio Calabria',
    origin: { label: 'Bolzano', detail: 'Piazza Walther', point: { lat: 46.4983, lon: 11.3548 }, isNamed: true },
    destination: { label: 'Reggio Calabria', detail: 'Centro', point: { lat: 38.11, lon: 15.647 }, isNamed: true },
    departure: '2026-12-09T06:30',
    searchWindowS: 43200,
    maxAccessM: 3000,
  },
]

/**
 * For a smaller stack (the Veneto one, the mock) where no trip above fits:
 * ACTV bus, train, MOM bus.
 */
export const LOCAL_SAMPLE_TRIPS: SampleTrip[] = [
  {
    id: 'mestre-treviso',
    label: 'Mestre → Treviso',
    origin: { label: 'Mestre', detail: 'Piazza Ferretto', point: { lat: 45.49065, lon: 12.24245 }, isNamed: true },
    destination: { label: 'Treviso', detail: 'Piazza dei Signori', point: { lat: 45.666, lon: 12.2452 }, isNamed: true },
    departure: '2026-12-09T07:30',
    searchWindowS: 10800,
    maxAccessM: 1000,
  },
]

/**
 * The trips with both endpoints inside the plannable area (`GetInfo` bbox), else
 * the local ones that fit; all of `SAMPLE_TRIPS` while the area is unknown.
 */
export function getAvailableTrips(bbox: Bbox | null): SampleTrip[] {
  if (!bbox) return SAMPLE_TRIPS
  const fits = (trip: SampleTrip) => isInsideBbox({ point: trip.origin.point, bbox }) && isInsideBbox({ point: trip.destination.point, bbox })
  const trips = SAMPLE_TRIPS.filter(fits)
  return trips.length > 0 ? trips : LOCAL_SAMPLE_TRIPS.filter(fits)
}

/** Chip tooltip: `Piazza del Duomo, Milano → Centro storico, Brindisi · mer 9 dic, 07:00 · finestra 12 ore · a piedi 500 m`. */
export function describeSampleTrip(trip: SampleTrip) {
  const [date, time] = trip.departure.split('T')
  const window = SEARCH_WINDOW_OPTIONS.find((option) => option.value === trip.searchWindowS)?.label ?? `${trip.searchWindowS / 3600} ore`
  const walk = MAX_ACCESS_OPTIONS.find((option) => option.value === trip.maxAccessM)?.label ?? `${trip.maxAccessM} m`
  const place = ({ label, detail }: Endpoint) => `${detail}, ${label}`
  return `${place(trip.origin)} → ${place(trip.destination)} · ${formatWeekdayDate(date)}, ${time} · finestra ${window} · a piedi ${walk}`
}
