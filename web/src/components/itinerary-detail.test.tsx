import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { Itinerary, PlanRequest } from '../api/contract.ts'
import { buildMockPlan } from '../api/mock/mock-core.ts'
import { toItineraryFeatures } from '../lib/map-features.ts'
import { ItineraryDetail } from './itinerary-detail.tsx'

const centro = { lat: 45.49065, lon: 12.24245 }
const padova = { lat: 45.4177, lon: 11.8806 }
const NOW = Date.parse('2026-11-30T07:02:00Z')

function plan(request: Partial<PlanRequest>) {
  return buildMockPlan({ request: { from: centro, to: padova, max_itineraries: 5, ...request }, nowMs: NOW }).itineraries
}

/** The text of the detail, tags left out. */
function renderText(itinerary: Itinerary) {
  const html = renderToStaticMarkup(
    <ItineraryDetail itinerary={itinerary} origin={null} destination={null} referenceDate={null} onBack={() => {}} />,
  )
  return { html, text: html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ') }
}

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
    expect(text).toContain('Partenza → Mezzo condiviso')
    expect(text).toContain('Prendi il mezzo in strada')
    expect(text).toMatch(/autonomia [\d,]+ km · 1 € \+ 0,25 €\/min/)
    expect(text).toContain("Lascia il mezzo dove l&#x27;operatore lo consente")
  })

  it('offers no shared vehicle unless asked', () => {
    expect(plan({}).flatMap(({ legs }) => legs).every((leg) => leg.rental === null)).toBe(true)
  })
})
