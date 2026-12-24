import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { Itinerary, Leg, OwnVehicle, PlanRequest } from '../api/contract.ts'
import { buildMockPlan } from '../api/mock/mock-core.ts'
import { canGuide } from '../lib/guided-journey.ts'
import { toItineraryFeatures } from '../lib/map-features.ts'
import { getLiveStatus } from '../lib/realtime.ts'
import { ItineraryDetail } from './itinerary-detail.tsx'

const centro = { lat: 45.49065, lon: 12.24245 }
const stazione = { lat: 45.48245, lon: 12.23175 }
const padova = { lat: 45.4177, lon: 11.8806 }
const NOW = Date.parse('2026-11-30T07:02:00Z')

function plan(request: Partial<PlanRequest>) {
  return buildMockPlan({ request: { from: centro, to: padova, max_itineraries: 5, ...request }, nowMs: NOW }).itineraries
}

/** The text of the detail, tags left out. */
function renderText(itinerary: Itinerary) {
  const html = renderToStaticMarkup(
    <ItineraryDetail itinerary={itinerary} origin={null} destination={null} referenceDate={null} onBack={() => {}} onStart={() => {}} onGoBack={() => {}} />,
  )
  return { html, text: html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ') }
}

describe('ItineraryDetail, real time', () => {
  const at = (clock: string) => `2026-11-30T${clock}+01:00`
  /** A plan of now with one ride, whose real-time data is replaced. */
  function renderRide(changes: Partial<Leg>) {
    const itinerary = plan({ from: stazione }).find(({ legs }) => legs.filter((leg) => leg.route !== null).length === 1)!
    const legs = itinerary.legs.map((leg) => (leg.route === null ? leg : { ...leg, departure: at('08:16:10'), arrival: at('08:31:00'), alerts: [], ...changes }))
    return renderText({ ...itinerary, legs }).text
  }

  it('shows predicted times with the delay in words, next to the timetable', () => {
    const late = renderRide({ realtime_state: 'updated', scheduled_departure: at('08:12:00'), scheduled_arrival: at('08:25:00') })
    expect(late).toContain('Orario previsto 08:12 08:16')
    expect(late).toContain('In tempo reale: +4 min')
    expect(late).toMatch(/Scendi a \S+ .*In tempo reale: \+6 min/)
    const early = renderRide({ realtime_state: 'updated', scheduled_departure: at('08:18:00'), scheduled_arrival: at('08:33:00') })
    expect(early).toContain('In tempo reale: 2 min in anticipo')
    const onTime = renderRide({ realtime_state: 'updated', scheduled_departure: at('08:16:00'), scheduled_arrival: at('08:31:00') })
    expect(onTime).toContain('In tempo reale: in orario')
    expect(onTime).not.toContain('Orario previsto')
  })

  it('names canceled and added trips, and says nothing without real-time data', () => {
    expect(renderRide({ realtime_state: 'canceled' })).toContain('In tempo reale: soppressa')
    expect(renderRide({ realtime_state: 'added', scheduled_departure: null, scheduled_arrival: null })).toContain('In tempo reale: corsa aggiunta')
    const timetable = renderRide({ realtime_state: null, scheduled_departure: null, scheduled_arrival: null })
    expect(timetable).not.toContain('tempo reale')
    expect(timetable).not.toContain('Orario previsto')
  })

  it('names the stops that the vehicle skips', () => {
    const stop = { stop_id: '1', name: 'San Marco Musatti', lat: 45.48, lon: 12.25, arrival: at('08:20:00'), departure: at('08:20:00') }
    const text = renderRide({ intermediate_stops: [{ ...stop, is_skipped: true }, { ...stop, stop_id: '2', name: 'San Marco Sansovino', is_skipped: false }] })
    expect(text).toContain('San Marco Musatti ✕ In tempo reale: non ferma qui')
    expect(text).toContain('08:20 San Marco Sansovino')
  })

  it('counts the delay on the minutes it shows', () => {
    // 08:12:50 and 08:13:10 read 08:12 and 08:13.
    expect(getLiveStatus({ state: 'updated', scheduled: at('08:12:50'), time: at('08:13:10') })?.text).toBe('+1 min')
    expect(getLiveStatus({ state: 'updated', scheduled: null, time: at('08:13:10') })?.text).toBe('in tempo reale')
  })

  it('lists the alerts of a leg, without unsafe links', () => {
    const alert = { feed_id: 'actv-aut', alert_id: '1', header: 'Linea 2 deviata', description: 'Per lavori <b>', url: 'javascript:alert(1)', effect: 'detour' as const }
    const text = renderRide({ alerts: [{ ...alert, starts_at: at('06:00:00'), ends_at: at('20:00:00') }] })
    expect(text).toContain('Linea 2 deviata')
    expect(text).toContain('Deviazione · dal lun 30 nov 06:00 al lun 30 nov 20:00')
    expect(text).toContain('Per lavori &lt;b&gt;')
    expect(text).not.toContain('Maggiori informazioni')
    expect(renderRide({ alerts: [{ ...alert, header: '', starts_at: null, ends_at: null }] })).toContain('⚠ Deviazione')
  })
})

describe('ItineraryDetail, other departures', () => {
  const [itinerary] = plan({ departure: '2026-12-01T23:20:00+01:00', leg_alternatives: true }).filter(({ transfers }) => transfers === 1)
  const [first, second] = itinerary.legs.filter((leg) => leg.route !== null)
  const render = (changes: Partial<Leg>) =>
    renderText({ ...itinerary, legs: itinerary.legs.map((leg) => (leg === second ? { ...leg, ...changes } : leg)) }).text
  const other = (departure: string, arrival: string) => ({ ...second.alternatives[0], departure: `${departure}:00+01:00`, arrival: `${arrival}:00+01:00` })
  const ride = { departure: '2026-12-01T23:40:00+01:00', arrival: '2026-12-01T23:55:00+01:00' }
  const alternatives = [
    { ...other('2026-12-01T23:36', '2026-12-01T23:58'), route: { ...second.route!, short_name: 'R 9' }, headsign: null, from: { ...second.from, stop_id: '4', name: 'Binario 4' } },
    { ...other('2026-12-02T00:20', '2026-12-02T01:10'), from: { ...second.from, stop_id: '5' }, keeps_connections: false },
    { ...other('2026-12-02T00:30', '2026-12-02T00:50'), realtime_state: 'updated' as const, scheduled_departure: '2026-12-02T00:26:00+01:00' },
  ]

  it('lists them with their line, and says which one misses the connection', () => {
    const text = render({ ...ride, alternatives })
    expect(text).toContain('Altre partenze: 23:36, 00:20 (+1), 00:30 (+1)')
    expect(text).toContain('23:36 → 23:58 R 9 da Binario 4 00:20 (+1)')
    expect(text.match(/In tempo reale: \+4 min/g)).toHaveLength(1)
    expect(text.match(/non arriva in tempo per il resto del viaggio/g)).toHaveLength(1 + first.alternatives.filter((ride) => !ride.keeps_connections).length)
    expect(text).not.toContain('Cambio stretto')
    expect(render({ alternatives: [] }).match(/Altre partenze/g)).toHaveLength(1)
  })

  it('says where the bus of another stop leaves from, not the train of another platform', () => {
    const [, next] = alternatives
    expect(render({ ...ride, alternatives: [next], tight_change: true })).not.toContain('altra fermata')
    const text = render({ ...ride, mode: 'bus', alternatives: [{ ...next, mode: 'bus' }], tight_change: true })
    expect(text).toContain('la prossima corsa utile parte alle 00:20 (+1) da un&#x27;altra fermata.')
    expect(text.match(/da un&#x27;altra fermata/g)).toHaveLength(2)
  })

  it('warns of a tight change with the ride that arrives first after it', () => {
    expect(render({ ...ride, alternatives, tight_change: true })).toContain('Cambio stretto: se lo perdi, la prossima corsa utile parte alle 00:30 (+1).')
    expect(render({ ...ride, alternatives: [alternatives[0]], tight_change: true })).toContain('Cambio stretto: se lo perdi, non risultano altre corse tra queste fermate.')
  })
})

it('shows no walk where the journey starts and ends at a stop, unless there is nothing else', () => {
  const mestre = { feed_id: 'trenitalia-veneto', stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002589' }
  const places = { from: stazione, from_place: mestre, to_place: { ...mestre, stop_id: 'IT::ScheduledStopPoint:otherTRENITALIA:830002581' } }
  const train = plan(places).find(({ transfers }) => transfers === 0)!
  expect(train.legs.map((leg) => leg.mode)).toEqual(['walk', 'rail', 'walk'])
  expect(renderText(train).text).not.toContain('A piedi')
  const [nowhere] = plan({ ...places, to: stazione })
  expect(renderText(nowhere).text).toContain('A piedi 0 m')
})

describe('ItineraryDetail, shared vehicles', () => {
  it('shows a ride between two stations, then the train', () => {
    const itinerary = plan({ sharing_modes: ['bicycle'] }).find(({ legs }) => legs.some((leg) => leg.mode === 'bicycle'))!
    expect(itinerary.legs.map((leg) => leg.mode)).toEqual(['walk', 'bicycle', 'walk', 'rail', 'walk'])
    const { html, text } = renderText(itinerary)
    expect(text).toContain('Bici in Comune')
    expect(text).toContain('Ritira alla stazione Piazza Ferretto')
    expect(text).toContain('Riconsegna alla stazione Stazione FS Mestre')
    expect(text).toMatch(/diretto · [\d,]+ (k?m) in bici · \d+ m a piedi/)
    expect(text).toContain('30 min gratis, poi 0,80 € ogni 30 min')
    expect(html).toContain('href="https://example.org/bici-in-comune"')
    // The change from the bicycle to the train is not a change of network.
    expect(text).not.toContain('Cambio rete')

    const { legs, stops, rentals } = toItineraryFeatures(itinerary)
    expect(legs.features.filter(({ properties }) => properties.isShared).map(({ properties }) => properties.mode)).toEqual(['bicycle'])
    expect(rentals.map(({ label }) => label)).toEqual(['Bici · Bici in Comune · Piazza Ferretto'])
    expect(stops.features.map(({ properties }) => properties.name)).toEqual(['Stazione FS Mestre', 'VENEZIA MESTRE', 'PADOVA'])
  })

  it('shows a vehicle taken in the street and left at the destination', () => {
    const [itinerary] = plan({ to: { lat: 45.4727, lon: 12.2735 }, sharing_modes: ['scooter'] }).filter(({ legs }) => legs[1]?.mode === 'scooter')
    const { text } = renderText(itinerary)
    expect(text).toContain('Partenza → Monopattino')
    expect(text).toContain('Prendi il mezzo in strada')
    expect(text).toMatch(/autonomia [\d,]+ km · 1 € \+ 0,25 €\/min/)
    expect(text).toContain("Lascia il mezzo dove l&#x27;operatore lo consente")
  })

  it('offers no shared vehicle unless asked', () => {
    expect(plan({}).flatMap(({ legs }) => legs).every((leg) => leg.rental === null)).toBe(true)
  })
})

describe('ItineraryDetail, own vehicle', () => {
  const treviso = { lat: 45.666, lon: 12.2452 }
  const find = ({ uses, ...own }: OwnVehicle, request: Partial<PlanRequest> = {}) =>
    plan({ ...request, own_vehicle: { uses, ...own } }).find(({ vehicle_use }) => vehicle_use === uses[0])!

  it('leaves the bicycle at a place, with what is known of it, and does not take it for a shared one', () => {
    const itinerary = find({ mode: 'bicycle', uses: ['park'] })
    expect(itinerary.legs.map((leg) => leg.mode)).toEqual(['bicycle', 'walk', 'rail', 'walk'])
    const { text } = renderText(itinerary)
    expect(text).toContain('La tua bici')
    expect(text).toContain('di cui 1 min per parcheggiare')
    expect(text).toContain('Lascia la bici a Bici Park Mestre')
    // Nobody knows whether it is watched over.
    expect(text).toContain('Parcheggio bici · coperto · a pagamento · 807 posti in tutto · lun-sab 06:00-23:00')
    expect(text).toContain('Bici Park Mestre → VENEZIA MESTRE')
    expect(text).toContain('Torna a riprenderla')
    expect(text).not.toMatch(/mezzo in strada|traffico|Avvia/)
    expect(canGuide(itinerary, NOW)).toBe(false)

    const { rentals, parkings, stops } = toItineraryFeatures(itinerary)
    expect(rentals).toEqual([])
    expect(parkings).toEqual([{ point: [12.2311, 45.4822], isKnown: true, label: 'Parcheggio bici · Bici Park Mestre' }])
    expect(stops.features.map(({ properties }) => properties.name)).toEqual(['VENEZIA MESTRE', 'PADOVA'])
  })

  it('says where no place is known, and that a car has no traffic', () => {
    const back = { from: treviso, to: stazione }
    const { text } = renderText(find({ mode: 'scooter', uses: ['park'] }, back))
    expect(text).toContain('Lascia il monopattino a TREVISO CENTRALE Nessun parcheggio bici noto: cerca dove legarlo')
    const car = renderText(find({ mode: 'car', uses: ['park'] }, back)).text
    expect(car).toMatch(/m in auto · \d+ m a piedi · tempi senza traffico/)
    expect(car).toContain("Lascia l&#x27;auto nel parcheggio Parcheggio pubblico vicino alla stazione")
  })

  it('goes back to where the bicycle waits, known to the core or not', () => {
    const waiting = { mode: 'bicycle' as const, uses: ['park' as const], parked_at: { lat: 45.4822, lon: 12.2311 } }
    const back = { from: padova, to: centro }
    expect(renderText(find({ ...waiting, parking_id: 'way/88291078' }, back)).text).toContain('Riprendi la bici a Bici Park Mestre Parcheggio bici · coperto')
    const { text } = renderText(find(waiting, back))
    expect(text).toContain("Riprendi la bici dove l&#x27;hai lasciata")
    expect(text).not.toContain('Torna a riprenderla')
  })

  it('names the rule of each ride with the bicycle on board, and no unknown one as a yes', () => {
    const toPadova = find({ mode: 'bicycle', uses: ['on_board'] })
    const { html, text } = renderText(toPadova)
    expect(text).toContain('Bici ammessa. Solo sui treni con il pittogramma')
    expect(html).toContain('href="https://www.trenitalia.com/it/regionale/bici-e-mezzi-elettrici.html"')
    expect(text).toMatch(/di cui 1 min per salire · \d+ m con la bici a mano/)
    // Ridden, then pushed to the platform.
    const [ridden, pushed] = toItineraryFeatures(toPadova).legs.features
    expect([ridden, pushed].map(({ properties }) => [properties.legIndex, properties.isWalk])).toEqual([[0, false], [0, true]])
    expect(pushed.geometry.coordinates[0]).toEqual(ridden.geometry.coordinates.at(-1))

    const unsure = renderText(find({ mode: 'bicycle', uses: ['on_board'], include_unknown: true }, { to: treviso })).text
    expect(unsure).toContain('Non sappiamo se la bici è ammessa. Chiedi a Trenitalia.')
    expect(unsure).not.toContain('Bici ammessa')
  })
})
