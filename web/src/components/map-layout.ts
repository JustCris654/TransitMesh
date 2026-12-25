import type { MapLibreMap, PaddingOptions } from 'maplibre-gl'
import type { Itinerary } from '../api/contract.ts'
import { getItineraryBbox } from '../lib/map-features.ts'

export function fitItinerary(map: MapLibreMap, itinerary: Itinerary) {
  const bbox = getItineraryBbox(itinerary)
  if (bbox) map.fitBounds(bbox, { padding: getFitPadding(), maxZoom: 17, duration: 700 })
}

/** Keeps fitted content clear of the side panel (desktop) or bottom sheet (mobile). */
export function getFitPadding(): PaddingOptions {
  const panel = document.querySelector('.panel')?.getBoundingClientRect()
  const legend = document.querySelector('.legend--compact')?.getBoundingClientRect()
  const { innerWidth: width, innerHeight: height } = window
  const desktop = width >= 768
  const visible = desktop ? height : Math.max(1, Math.floor(panel?.top ?? height * 0.45))
  // On short maps put the legend beside the route. Leave most of the height for the trip.
  const above = Math.ceil(legend?.bottom ?? 16) + 48
  const top = Math.min(above, Math.floor(visible / 2), Math.max(40, Math.floor(visible / 4)))
  const below = Math.min(desktop ? 64 : 32, Math.floor(visible / 12))
  const beside = legend && top < above ? legend.right + 24 : 32
  const left = desktop ? (panel?.right ?? 400) + 48 : beside
  return {
    top,
    bottom: height - visible + below,
    left: Math.min(Math.ceil(left), Math.floor(width * 0.6)),
    right: Math.min(desktop ? 64 : 32, Math.floor(width / 5)),
  }
}

/** How to open the map's «Parti da qui» / «Arriva qui» menu: touch screens have no right click. */
export const POINT_MENU_HINT =
  typeof window !== 'undefined' && window.matchMedia?.('(pointer: coarse)').matches
    ? 'tieni premuto sulla mappa'
    : 'tasto destro sulla mappa'
