import {
  LngLatBounds,
  MapLibreMap,
  Marker,
  NavigationControl,
  Popup,
  Point,
  ScaleControl,
  setWorkerUrl,
  type GeoJSONSource,
  type MapMouseEvent,
  type MapOptions,
} from 'maplibre-gl'
import 'maplibre-gl/dist/maplibre-gl.css'
import maplibreWorkerUrl from 'maplibre-gl/dist/maplibre-gl-worker.mjs?url'
import { useEffect, useRef, useState, type RefObject } from 'react'
import type { Bbox, Itinerary, LatLon, Mode, SharingSystem } from '../api/contract.ts'
import type { Board, Endpoint, EndpointRole } from '../lib/endpoints.ts'
import { MODE_PATHS } from '../lib/mode-paths.ts'
import { toItineraryFeatures } from '../lib/map-features.ts'
import { toCoverageFeatures, type CoverageEntry } from '../lib/networks.ts'
import { addSharingLayers, addTransitVehicleLayers, useSharing, useTransitVehicles } from './live-layers.tsx'
import { fitItinerary, getFitPadding, POINT_MENU_HINT } from './map-layout.ts'
import { addMapImages } from './map-images.ts'
import { createPointMenuPopup } from './map-point-menu.tsx'
import { addNetworkStopsLayer, findNetworkStop, useNetworkStops } from './network-stops-layer.ts'
import { createStopPopup } from './stop-popup.tsx'

// MapLibre resolves its worker next to its own module, which breaks once Vite
// pre-bundles or hashes it; ship the (self-contained) worker as an asset instead.
setWorkerUrl(maplibreWorkerUrl)

/** In sight until the networks are known. */
const WORLD_BBOX: Bbox = [-170, -55, 170, 75]

export interface MapViewProps {
  origin: Endpoint | null
  destination: Endpoint | null
  itinerary: Itinerary | null
  /** Of the feeds: the departures of a stop are those of its day. */
  timeZone: string
  /** The regional graphs, drawn as light coverage outlines. */
  coverage: CoverageEntry[]
  sourceUrls: string[]
  isCoverageVisible: boolean
  /** What the map shows at startup, `null` while the networks are not known. */
  regionBbox: Bbox | null
  /** Networks whose stops are drawn (from zoom 14); `[]` hides the stops layer. */
  visibleStopFeeds: string[]
  /** Live positions of buses and trains (from zoom 11). */
  isVehiclesVisible: boolean
  /** Called when a live position is on the map: this core has some. */
  onVehiclesSeen: () => void
  /** Shared vehicles and stations (from zoom 14) of these systems. */
  isSharingVisible: boolean
  sharingSystems: SharingSystem[]
  onMapClick: (point: LatLon) => void
  /** The map supplies the function that opens a stop or station board. */
  departuresRef: RefObject<((stop: Board) => void) | null>
  /** A button of a network stop's popup: set that stop as origin or destination. */
  onUseStop: (options: { role: EndpointRole; stop: Board }) => void
  /** A button of the right-click (long-press) menu: set that point as origin or destination. */
  onUsePoint: (options: { role: EndpointRole; point: LatLon }) => void
  /** Whether the zoom is close enough for the stops layer (zoom 14+). */
  onStopsZoomChange: (isZoomedIn: boolean) => void
  /** Called with the `feed_id`s of each `ListStopsInBbox` response so `GetInfo` can refresh on a new graph. */
  onStopsFeedIds: (feedIds: string[]) => void
  onEndpointDrag: (options: { role: EndpointRole; point: LatLon }) => void
  /** Called with the centre of the map after each move. */
  /** `null` while the map shows so much that its centre says nothing of where the user looks. */
  onMove: (center: LatLon | null) => void
  /** Points to bring into view, each time a new array comes. */
  pointsToShow: LatLon[]
  /** Guidance draws on the map and moves it: clicks set nothing. */
  isGuiding: boolean
  /** The map once its style is loaded, `null` when it goes away. */
  onReady: (map: MapLibreMap | null) => void
}

/**
 * Full-screen MapLibre map on OSM raster tiles: origin/destination markers
 * (draggable), the coverage of each regional graph (light outlines), the
 * stops of every network (from zoom 14, clickable), the shared vehicles, the
 * live positions of the transit vehicles and, between these two, the selected
 * itinerary (walk dashed, transit in line or operator colour, rail
 * with sleepers, shared vehicles dotted, the own vehicle in its colour and
 * dashed where it is pushed, stop circles, a marker where the network changes,
 * where a shared vehicle is picked up and where the own one is parked).
 * A right click (a long press on touch) opens a menu to use the point as
 * origin or destination; on a network stop it opens that stop's popup.
 */
export function MapView({
  origin,
  destination,
  itinerary,
  timeZone,
  coverage,
  sourceUrls,
  isCoverageVisible,
  regionBbox,
  visibleStopFeeds,
  isVehiclesVisible,
  onVehiclesSeen,
  isSharingVisible,
  sharingSystems,
  onMapClick,
  departuresRef,
  onUseStop,
  onUsePoint,
  onStopsZoomChange,
  onStopsFeedIds,
  onEndpointDrag,
  onMove,
  pointsToShow,
  isGuiding,
  onReady,
}: MapViewProps) {
  const containerRef = useRef<HTMLDivElement>(null)
  const mapRef = useRef<MapLibreMap | null>(null)
  const [isStyleReady, setIsStyleReady] = useState(false)
  const findVehiclePopup = useTransitVehicles({ mapRef, isStyleReady, isEnabled: isVehiclesVisible, onSeen: onVehiclesSeen })
  const findSharingPopup = useSharing({ mapRef, isStyleReady, isEnabled: isSharingVisible, systems: sharingSystems })
  /** What the listeners of the map, set once, see of the last render. */
  const callbacks = { hasBothEnds: !!origin && !!destination, onMove, timeZone, onMapClick, onEndpointDrag, onUseStop, onUsePoint, findVehiclePopup, findSharingPopup, isGuiding, onReady }
  const callbacksRef = useRef(callbacks)
  /** The open popup, if any: a network stop's or the right-click menu. */
  const popupRef = useRef<Popup | null>(null)
  /** Set once the user pans or zooms, or an itinerary is framed: the startup view is then left alone. */
  const hasMovedRef = useRef(false)

  useEffect(() => {
    callbacksRef.current = callbacks
  })

  useEffect(() => {
    if (!containerRef.current) return
    const map = new MapLibreMap({
      container: containerRef.current,
      style: OSM_STYLE,
      bounds: WORLD_BBOX,
      fitBoundsOptions: { padding: getFitPadding() },
      // Always in sight, as the owner of the tiles wants. The credits of the timetables are in the panel.
      attributionControl: { compact: false },
      maxZoom: 19,
      locale: { 'Map.Title': 'Mappa', 'NavigationControl.ZoomIn': 'Avvicina', 'NavigationControl.ZoomOut': 'Allontana', 'Popup.Close': 'Chiudi' },
    })
    map.addControl(new NavigationControl({ showCompass: false }), 'top-right')
    map.addControl(new ScaleControl({ unit: 'metric' }), 'bottom-right')
    map.on('load', () => {
      addMapImages(map)
      // Bottom to top: coverage outlines, network stops, shared vehicles, selected itinerary, buses and trains.
      addCoverageLayers(map)
      addNetworkStopsLayer(map)
      addSharingLayers(map)
      addItineraryLayers(map)
      addTransitVehicleLayers(map)
      addStopPopups(map)
      setIsStyleReady(true)
      callbacksRef.current.onReady(map)
    })
    /** Shows `popup` as the one open popup of the map. */
    const showPopup = (popup: Popup) => {
      popupRef.current?.remove()
      const trigger = document.activeElement
      popupRef.current = popup.addTo(map)
      const element = popup.getElement()
      element.addEventListener('keydown', (event) => {
        if (event.key === 'Escape') popup.remove()
      })
      // Runs at once, and again when more content makes the popup grow.
      const legend = document.querySelector('.legend')
      const checkOverlap = () => {
        const bounds = legend?.getBoundingClientRect()
        if (!bounds || !element.querySelector('.departures')) return
        const rect = element.getBoundingClientRect()
        legend?.classList.toggle('is-covered', rect.left < bounds.right && rect.right > bounds.left && rect.top < bounds.bottom && rect.bottom > bounds.top)
      }
      const observer = new ResizeObserver(() => {
        placePopup({ map, popup })
        checkOverlap()
      })
      observer.observe(element)
      map.on('move', checkOverlap)
      popup.on('close', () => {
        map.off('move', checkOverlap)
        legend?.classList.remove('is-covered')
        observer.disconnect()
        if (trigger instanceof HTMLButtonElement && document.activeElement === document.body) trigger.focus({ preventScroll: true })
        if (popupRef.current === popup) popupRef.current = null
      })
    }
    const showDepartures = (stop: Board) =>
      showPopup(createStopPopup({ stop, timeZone: callbacksRef.current.timeZone, onUse: (options) => callbacksRef.current.onUseStop(options) }))
    departuresRef.current = showDepartures
    const showStopPopup = (point: Point) => {
      const stop = findNetworkStop({ map, point })
      if (!stop) return false
      showDepartures(stop)
      return true
    }
    /** A live vehicle or a sharing station under the pointer; `false` when there is none. */
    const showLivePopup = (point: Point) => {
      const popup = callbacksRef.current.findVehiclePopup(point) ?? callbacksRef.current.findSharingPopup(point)
      if (popup && popup !== 'handled') showPopup(popup)
      return popup !== null
    }
    // A long press opens the menu while the finger is still down; the browser may
    // then send a click for the lift, which must not dismiss the menu just opened.
    let isTouching = false
    let isLongPress = false
    let ignoreClicksUntil = 0
    map.on('touchstart', () => {
      isTouching = true
      isLongPress = false
    })
    map.on('touchend', () => {
      isTouching = false
      if (isLongPress) ignoreClicksUntil = performance.now() + LIFT_CLICK_MS
    })
    map.on('touchcancel', () => {
      isTouching = false
    })
    const showPointMenu = (point: LatLon) => showPopup(createPointMenuPopup({ point, onUse: (options) => callbacksRef.current.onUsePoint(options) }))
    const canvas = map.getCanvas()
    const inspect = (event: KeyboardEvent) => {
      if (event.key !== 'Enter' || callbacksRef.current.isGuiding) return
      event.preventDefault()
      const aim = document.querySelector('.map-aim')?.getBoundingClientRect()
      if (!aim?.width) return
      map.stop()
      const point = new Point(aim.x + aim.width / 2, aim.y + aim.height / 2)
      if (showLivePopup(point) || showStopPopup(point)) return
      const { lat, lng } = map.unproject(point)
      showPointMenu({ lat, lon: lng })
    }
    canvas.addEventListener('keydown', inspect)
    map.on('click', (event: MapMouseEvent) => {
      if (performance.now() < ignoreClicksUntil) {
        ignoreClicksUntil = 0
        return
      }
      if (isMarkerEvent(event) || callbacksRef.current.isGuiding) return
      const openPopup = popupRef.current
      openPopup?.remove()
      if (showLivePopup(event.point)) return
      // A network stop takes the click: its popup opens instead of a bare "Punto scelto".
      if (showStopPopup(event.point)) return
      // A click elsewhere with a popup open only dismisses it.
      if (openPopup) return
      const point = { lat: event.lngLat.lat, lon: event.lngLat.lng }
      if (callbacksRef.current.hasBothEnds) showPointMenu(point)
      else callbacksRef.current.onMapClick(point)
    })
    // Right click, or a long press on touch (MapLibre fires `contextmenu` for both
    // and, since it is listened to, keeps the browser menu closed).
    map.on('contextmenu', (event: MapMouseEvent) => {
      if (isMarkerEvent(event) || callbacksRef.current.isGuiding) return
      if (isTouching) isLongPress = true
      popupRef.current?.remove()
      if (showStopPopup(event.point)) return
      showPointMenu({ lat: event.lngLat.lat, lon: event.lngLat.lng })
    })
    map.on('movestart', (event) => {
      // Only moves made by the user carry the original DOM event.
      if (event.originalEvent) hasMovedRef.current = true
    })
    const reportCenter = () => {
      const { lat, lng } = map.getCenter()
      callbacksRef.current.onMove(map.getZoom() < CENTER_MIN_ZOOM ? null : { lat, lon: lng })
    }
    reportCenter()
    map.on('moveend', reportCenter)
    mapRef.current = map
    return () => {
      callbacksRef.current.onReady(null)
      canvas.removeEventListener('keydown', inspect)
      departuresRef.current = null
      map.remove()
      mapRef.current = null
      popupRef.current = null
      setIsStyleReady(false)
    }
  }, [departuresRef])

  // Keep direct credits visible even when guidance replaces the planning panel.
  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady || !sourceUrls.length) return
    const links = document.createElement('div')
    links.className = 'maplibregl-ctrl maplibregl-ctrl-attrib'
    for (const url of sourceUrls) {
      const link = document.createElement('a')
      link.href = url
      link.textContent = new URL(url).host
      link.target = '_blank'
      link.rel = 'noreferrer'
      if (links.childElementCount) links.append(' · ')
      links.append(link)
    }
    const control = { onAdd: () => links, onRemove: () => links.remove() }
    map.addControl(control, 'bottom-right')
    return () => { if (map.hasControl(control)) map.removeControl(control) }
  }, [sourceUrls, isStyleReady])

  // During the guidance taps on the map do nothing: a popup would stay, and go on asking for its departures.
  useEffect(() => {
    const canvas = mapRef.current?.getCanvas()
    if (isGuiding) {
      popupRef.current?.remove()
      canvas?.removeAttribute('aria-describedby')
    } else canvas?.setAttribute('aria-describedby', 'map-keys')
  }, [isGuiding])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady) return
    map.getSource<GeoJSONSource>(COVERAGE_SOURCE)?.setData(toCoverageFeatures(coverage))
  }, [coverage, isStyleReady])

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady) return
    for (const layer of COVERAGE_LAYERS) map.setLayoutProperty(layer, 'visibility', isCoverageVisible ? 'visible' : 'none')
  }, [isCoverageVisible, isStyleReady])

  // Start on the area of the networks, unless the user already moved the map.
  useEffect(() => {
    const map = mapRef.current
    if (!map || !regionBbox || hasMovedRef.current) return
    map.fitBounds(regionBbox, { padding: getFitPadding(), duration: 0 })
  }, [regionBbox])

  useEffect(() => {
    const map = mapRef.current
    if (!map || pointsToShow.length === 0) return
    hasMovedRef.current = true
    const bounds = new LngLatBounds()
    for (const { lat, lon } of pointsToShow) bounds.extend([lon, lat])
    map.fitBounds(bounds, { padding: getFitPadding(), maxZoom: 15, duration: 700 })
  }, [pointsToShow])

  useNetworkStops({
    mapRef,
    isStyleReady,
    coverage,
    visibleFeedIds: visibleStopFeeds,
    onZoomVisibilityChange: onStopsZoomChange,
    onStopsFeedIds,
  })

  useEndpointMarker({ mapRef, endpoint: origin, role: 'origin', callbacksRef })
  useEndpointMarker({ mapRef, endpoint: destination, role: 'destination', callbacksRef })

  useEffect(() => {
    const map = mapRef.current
    if (!map || !isStyleReady) return
    const features = toItineraryFeatures(itinerary)
    map.getSource<GeoJSONSource>(LEGS_SOURCE)?.setData(features.legs)
    map.getSource<GeoJSONSource>(STOPS_SOURCE)?.setData(features.stops)
    const markers = [
      ...features.interchanges.map(({ point, label }) => ({ point, element: createBadgeElement({ className: 'interchange-marker', text: '⇄', label }) })),
      ...features.parkings.map(({ point, label, isKnown }) => ({ point, element: createBadgeElement({ className: 'parking-marker', text: isKnown ? 'P' : '?', label }) })),
      ...features.rentals.map(({ point, mode, label }) => ({ point, element: createRentalElement({ mode, label }) })),
    ].map(({ point, element }) => new Marker({ element, anchor: 'center' }).setLngLat(point).addTo(map))
    if (itinerary) {
      hasMovedRef.current = true
      fitItinerary(map, itinerary)
    }
    return () => {
      for (const marker of markers) marker.remove()
    }
  }, [itinerary, isStyleReady])

  return (
    <>
      <div ref={containerRef} className="map" role="application" aria-label={`Mappa: scegli partenza e arrivo. Per scegliere quale dei due, ${POINT_MENU_HINT}.`} />
      {!isGuiding && (
        <div className="map-aim" id="map-keys"><span>Sposta la mappa con le frecce. Premi Invio per esplorare il punto.</span></div>
      )}
    </>
  )
}

function useEndpointMarker({
  mapRef,
  endpoint,
  role,
  callbacksRef,
}: {
  mapRef: RefObject<MapLibreMap | null>
  endpoint: Endpoint | null
  role: EndpointRole
  callbacksRef: RefObject<Pick<MapViewProps, 'onEndpointDrag'>>
}) {
  const point = endpoint?.point ?? null
  const name = endpoint?.isNamed ? endpoint.label : null
  const elementRef = useRef<HTMLElement | null>(null)

  useEffect(() => {
    const map = mapRef.current
    if (!map || !point) return
    const element = createPinElement(role)
    elementRef.current = element
    const marker = new Marker({ element, anchor: 'bottom', offset: PIN_TIP_OFFSET, draggable: true }).setLngLat([point.lon, point.lat]).addTo(map)
    marker.on('dragend', () => {
      const { lat, lng } = marker.getLngLat()
      callbacksRef.current.onEndpointDrag({ role, point: { lat, lon: lng } })
    })
    return () => {
      marker.remove()
    }
  }, [mapRef, point, role, callbacksRef])

  // The name can come after the point: the pin stays, also while it is dragged.
  useEffect(() => {
    if (!elementRef.current) return
    const title = role === 'origin' ? 'Partenza' : 'Arrivo'
    elementRef.current.title = `${name ? `${title}: ${name}` : title} (trascina per spostare)`
  }, [point, name, role])
}

/** Coverage of each graph: a faint fill and a dashed outline in the operator colour, under the itinerary. */
function addCoverageLayers(map: MapLibreMap) {
  map.addSource(COVERAGE_SOURCE, { type: 'geojson', data: { type: 'FeatureCollection', features: [] } })
  map.addLayer({
    id: COVERAGE_LAYERS[0],
    type: 'fill',
    source: COVERAGE_SOURCE,
    paint: { 'fill-color': ['get', 'color'], 'fill-opacity': 0.04 },
  })
  map.addLayer({
    id: COVERAGE_LAYERS[1],
    type: 'line',
    source: COVERAGE_SOURCE,
    layout: { 'line-join': 'round' },
    paint: { 'line-color': ['get', 'color'], 'line-width': 1.6, 'line-opacity': 0.75, 'line-dasharray': [4, 3] },
  })
}

function addItineraryLayers(map: MapLibreMap) {
  const empty = { type: 'FeatureCollection' as const, features: [] }
  map.addSource(LEGS_SOURCE, { type: 'geojson', data: empty })
  map.addSource(STOPS_SOURCE, { type: 'geojson', data: empty })
  map.addLayer({
    id: 'legs-walk',
    type: 'line',
    source: LEGS_SOURCE,
    filter: ['==', ['get', 'isWalk'], true],
    layout: { 'line-join': 'round' },
    paint: { 'line-color': ['get', 'color'], 'line-width': 4.5, 'line-dasharray': [1.2, 1] },
  })
  map.addLayer({
    id: 'legs-transit-casing',
    type: 'line',
    source: LEGS_SOURCE,
    filter: ['==', ['get', 'isWalk'], false],
    layout: { 'line-join': 'round', 'line-cap': 'round' },
    paint: { 'line-color': ['get', 'casing'], 'line-width': 10 },
  })
  map.addLayer({
    id: 'legs-transit',
    type: 'line',
    source: LEGS_SOURCE,
    filter: ['all', ['==', ['get', 'isWalk'], false], ['==', ['get', 'isShared'], false]],
    layout: { 'line-join': 'round', 'line-cap': 'round' },
    paint: { 'line-color': ['get', 'color'], 'line-width': 6 },
  })
  // Round dots on the white casing: neither the dashes of a walk nor the solid line of a bus.
  map.addLayer({
    id: 'legs-shared',
    type: 'line',
    source: LEGS_SOURCE,
    filter: ['==', ['get', 'isShared'], true],
    layout: { 'line-join': 'round', 'line-cap': 'round' },
    paint: { 'line-color': ['get', 'color'], 'line-width': 6, 'line-dasharray': [0, 1.5] },
  })
  // Rail legs get contrasting "sleepers" so a train reads differently from a bus at a glance.
  map.addLayer({
    id: 'legs-rail-sleepers',
    type: 'line',
    source: LEGS_SOURCE,
    filter: ['==', ['get', 'mode'], 'rail'],
    paint: { 'line-color': ['get', 'casing'], 'line-width': 2.5, 'line-dasharray': [2.4, 2.4] },
  })
  map.addLayer({
    id: STOP_LAYERS[0],
    type: 'circle',
    source: STOPS_SOURCE,
    filter: ['==', ['get', 'kind'], 'intermediate'],
    paint: { 'circle-radius': 3.5, 'circle-color': '#FFFFFF', 'circle-stroke-width': 2, 'circle-stroke-color': ['get', 'color'] },
  })
  map.addLayer({
    id: STOP_LAYERS[1],
    type: 'circle',
    source: STOPS_SOURCE,
    filter: ['!=', ['get', 'kind'], 'intermediate'],
    paint: { 'circle-radius': 6.5, 'circle-color': '#FFFFFF', 'circle-stroke-width': 3, 'circle-stroke-color': ['get', 'color'] },
  })
}

/** Stop names on hover (the raster style has no glyphs for map labels). */
function addStopPopups(map: MapLibreMap) {
  const popup = new Popup({ closeButton: false, closeOnClick: false, offset: 10, className: 'stop-popup' })
  map.on('mouseenter', STOP_LAYERS, (event) => {
    const feature = event.features?.[0]
    if (!feature || feature.geometry.type !== 'Point') return
    map.getCanvas().style.cursor = 'default'
    popup
      .setLngLat(feature.geometry.coordinates as [number, number])
      .setText(String(feature.properties?.name ?? ''))
      .addTo(map)
  })
  map.on('mouseleave', STOP_LAYERS, () => {
    map.getCanvas().style.cursor = ''
    popup.remove()
  })
}

/** MapLibre owns the marker element's `transform`, so the rotated pin is a child. */
function createPinElement(role: EndpointRole) {
  const element = document.createElement('div')
  element.className = 'pin-marker'
  const pin = document.createElement('div')
  pin.className = `pin pin--${role}`
  const label = document.createElement('span')
  label.textContent = role === 'origin' ? 'A' : 'B'
  pin.append(label)
  element.append(pin)
  return element
}

/** Badge with a sign: "⇄" where the itinerary switches network, "P" where the own vehicle is parked. `label` is its tooltip. */
function createBadgeElement({ className, text, label }: { className: string; text: string; label: string }) {
  const element = document.createElement('div')
  element.className = className
  element.title = label
  element.setAttribute('aria-label', label)
  element.textContent = text
  return element
}

/** Round badge with the glyph of the shared vehicle where it is picked up; the text is its tooltip. */
function createRentalElement({ mode, label }: { mode: Mode; label: string }) {
  const element = document.createElement('div')
  element.className = 'rental-marker'
  element.title = label
  element.setAttribute('role', 'img')
  element.setAttribute('aria-label', label)
  element.innerHTML = `<svg width="18" height="18" viewBox="0 0 24 24"><path fill="currentColor" d="${MODE_PATHS[mode]}"/></svg>`
  return element
}

function isMarkerEvent(event: MapMouseEvent) {
  const target = event.originalEvent.target
  return target instanceof Element && target.closest('.maplibregl-marker') !== null
}

/** Opens a popup on the side where it fits best, and moves the map when it still does not fit. */
function placePopup({ map, popup }: { map: MapLibreMap; popup: Popup }) {
  const free = getFreeArea()
  popup.setPadding(free)
  if (popup.options.closeOnMove) return
  const outer = map.getContainer().getBoundingClientRect()
  const inner = popup.getElement().getBoundingClientRect()
  const getShift = (before: number, after: number) => (before < 0 ? before : Math.max(0, -after))
  const shift: [number, number] = [
    getShift(inner.left - outer.left - free.left, outer.right - free.right - inner.right),
    getShift(inner.top - outer.top - free.top, outer.bottom - free.bottom - inner.bottom),
  ]
  if (shift[0] !== 0 || shift[1] !== 0) map.panBy(shift, { duration: 250 })
}

function getFreeArea() {
  const panel = document.querySelector('.panel')?.getBoundingClientRect()
  if (window.innerWidth >= 768) {
    const left = (panel?.right ?? 400) + 16
    const legend = document.querySelector('.legend')?.getBoundingClientRect()
    if (legend && legend.left - left < 340) return { top: legend.bottom + 8, right: 8, bottom: 8, left }
    return { top: 8, right: legend ? window.innerWidth - legend.left + 8 : 48, bottom: 8, left }
  }
  return { top: 8, right: 8, bottom: Math.ceil(window.innerHeight - (panel?.top ?? 0)) + 8, left: 8 }
}

const COVERAGE_SOURCE = 'coverage'
const COVERAGE_LAYERS = ['coverage-fill', 'coverage-outline']
const LEGS_SOURCE = 'itinerary-legs'
const STOPS_SOURCE = 'itinerary-stops'
const STOP_LAYERS = ['stops-intermediate', 'stops-main']
/** How long after a long press is lifted a click still counts as that lift's. */
const LIFT_CLICK_MS = 500
/** The 30 px pin rotated by 45° has its tip ~6 px below its layout box. */
const PIN_TIP_OFFSET: [number, number] = [0, -6]
/** About 100 km across a phone. */
const CENTER_MIN_ZOOM = 8

const TILE_URL = import.meta.env.VITE_TM_TILE_URL || 'https://tile.openstreetmap.org/{z}/{x}/{y}.png'

const OSM_STYLE: MapOptions['style'] = {
  version: 8,
  sources: {
    osm: {
      type: 'raster',
      tiles: [TILE_URL],
      tileSize: 256,
      maxzoom: 19,
      attribution: '© <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">OpenStreetMap</a> contributors',
    },
  },
  layers: [{ id: 'osm', type: 'raster', source: 'osm' }],
}
