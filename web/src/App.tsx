import type { MapLibreMap } from 'maplibre-gl'
import { useCallback, useMemo, useRef, useState } from 'react'
import { apiClient } from './api/client.ts'
import type { Itinerary, LatLon, OwnVehicleUses, PlanRequest, PlanResponse } from './api/contract.ts'
import { geocoder } from './api/geocoder.ts'
import { CoverageLegend } from './components/coverage-legend.tsx'
import { Credits } from './components/credits.tsx'
import { GuidanceBoundary } from './components/guidance/boundary.tsx'
import { fitItinerary } from './components/map-layout.ts'
import { MapView } from './components/map-view.tsx'
import { PlannerForm } from './components/planner-form.tsx'
import { ResultsPanel, SearchStatus } from './components/results-panel.tsx'
import { useAddressNames } from './hooks/use-address-names.ts'
import { useGuidedJourney } from './hooks/use-guided-journey.ts'
import { useInfo } from './hooks/use-info.ts'
import { usePlan } from './hooks/use-plan.ts'
import { useSharingSystems } from './hooks/use-sharing-systems.ts'
import {
  assignNextEndpoint,
  getNextRole,
  toMapEndpoint,
  toStopEndpoint,
  toStopRef,
  type Board,
  type Endpoint,
  type EndpointPair,
  type EndpointRole,
} from './lib/endpoints.ts'
import { collectPlanFeedIds } from './lib/feeds.ts'
import { getItineraryKey } from './lib/legs.ts'
import { getVisibleStopFeeds, toggleHiddenFeed } from './lib/network-stops.ts'
import {
  formatNetworksSubtitle,
  getCoverageEntries,
  directSources,
  getCredits,
  getRegionBbox,
} from './lib/networks.ts'
import { loadOwnVehicle, saveOwnVehicle, toOwnVehicle, type ParkedVehicle } from './lib/own-vehicle-choice.ts'
import { getAvailableTrips, type SampleTrip } from './lib/sample-trips.ts'
import { ANY_TRANSFERS, DEFAULT_MAX_ACCESS_M, DEFAULT_SEARCH_WINDOW_S, DEFAULT_WALK_SPEED_MPS, TRANSIT_MODES, type SearchOptions } from './lib/search-options.ts'
import { getAvailableSharingModes, loadSharingModes, saveSharingModes } from './lib/sharing.ts'
import { parseDeparture, toDatePart, toDateTimeInputValue, toDepartureParam, toServiceDate } from './lib/time.ts'

/** The contract allows 3 to 5 (`max_itineraries`, an upper bound); ask for the most. */
const MAX_ITINERARIES = 5

const NO_GRAPHS: string[] = []
const NO_POINTS: LatLon[] = []
const NO_VEHICLES: OwnVehicleUses[] = []

/** "Arriva entro" now would find only journeys of the past: suggest an hour from now. */
const ARRIVE_BY_LEAD_MS = 3_600_000

/** TransitMesh: full-screen map with the planner as a floating side panel. */
export function App() {
  const { info, feeds, timeZone, validity, error: infoError, refreshIfUnknown } = useInfo()
  /** The itinerary drawn on the map: the first one of a search, then the one the user picks. */
  const [selectedKey, setSelectedKey] = useState<string | null>(null)
  /** The panel shows the steps of the selected itinerary instead of the list. */
  const [isDetailOpen, setIsDetailOpen] = useState(false)
  const handlePlanSuccess = useCallback(
    (response: PlanResponse) => {
      const [first] = response.itineraries
      // Earlier and later itineraries leave the selection alone.
      if (first) setSelectedKey((key) => key ?? getItineraryKey(first))
      refreshIfUnknown(collectPlanFeedIds(response))
    },
    [refreshIfUnknown],
  )
  const { state: planState, search, searchMore, reset } = usePlan({ onSuccess: handlePlanSuccess })
  const [endpoints, setEndpoints] = useState<EndpointPair>({ origin: null, destination: null })
  useAddressNames(endpoints, setEndpoints)
  const departuresRef = useRef<((stop: Board) => void) | null>(null)
  const resultsRef = useRef<HTMLElement>(null)
  const [isDepartureNow, setIsDepartureNow] = useState(true)
  const [departureInput, setDepartureInput] = useState(() => toDateTimeInputValue({ epochMs: Date.now(), timeZone }))
  const [isArriveBy, setIsArriveBy] = useState(false)
  /** The time in the form is the one proposed with "Arriva entro", not one the user chose. */
  const [isArrivalProposed, setIsArrivalProposed] = useState(false)
  const [options, setOptions] = useState<SearchOptions>(() => ({
    searchWindowS: DEFAULT_SEARCH_WINDOW_S,
    maxAccessM: DEFAULT_MAX_ACCESS_M,
    maxTransfers: ANY_TRANSFERS,
    walkSpeedMps: DEFAULT_WALK_SPEED_MPS,
    avoidModes: [],
    sharingModes: loadSharingModes(),
    ownVehicle: loadOwnVehicle(toServiceDate({ epochMs: Date.now(), timeZone })),
  }))
  const sharingSystems = useSharingSystems()
  // "Adesso" omits the time from the request, even when pressed again hours later.
  const [submittedTime, setSubmittedTime] = useState('')
  const searchDate = toDatePart(submittedTime)
  const [isCoverageVisible, setIsCoverageVisible] = useState(true)
  /** Stops layer: the master switch, the networks switched off on their own, and whether the zoom shows it. */
  const [isStopsVisible, setIsStopsVisible] = useState(true)
  const [hiddenStopFeeds, setHiddenStopFeeds] = useState<string[]>(NO_GRAPHS)
  const [isStopsZoom, setIsStopsZoom] = useState(false)
  const [isVehiclesVisible, setIsVehiclesVisible] = useState(true)
  /** The switch of the live positions appears with the first one: most feeds have none. */
  const [hasVehicles, setHasVehicles] = useState(false)
  const [isSharingVisible, setIsSharingVisible] = useState(true)

  const [pointsToShow, setPointsToShow] = useState<LatLon[]>(NO_POINTS)

  const [map, setMap] = useState<MapLibreMap | null>(null)
  const guidance = useGuidedJourney()
  const { guided } = guidance

  const coverage = useMemo(() => getCoverageEntries(feeds), [feeds])
  const regionBbox = useMemo(() => getRegionBbox(feeds), [feeds])
  const sourceUrls = useMemo(() => directSources(feeds), [feeds])
  const credits = useMemo(() => getCredits(feeds, sharingSystems), [feeds, sharingSystems])
  const availableTransitModes = useMemo(() => TRANSIT_MODES.filter((mode) => feeds.some((feed) => feed.modes.includes(mode))), [feeds])
  const availableSharingModes = useMemo(() => getAvailableSharingModes(sharingSystems), [sharingSystems])
  const sampleTrips = useMemo(() => getAvailableTrips(info?.bbox ?? null), [info])
  const unavailableGraphs = info?.unavailable_graphs ?? NO_GRAPHS
  const ownVehicles = info?.own_vehicles ?? NO_VEHICLES
  const visibleStopFeeds = useMemo(
    () => getVisibleStopFeeds({ feedIds: coverage.map((entry) => entry.feedId), isStopsVisible, hiddenFeedIds: hiddenStopFeeds }),
    [coverage, isStopsVisible, hiddenStopFeeds],
  )

  const selectedItinerary = useMemo(() => {
    if (planState.status !== 'success' || selectedKey === null) return null
    return planState.response.itineraries.find((itinerary) => getItineraryKey(itinerary) === selectedKey) ?? null
  }, [planState, selectedKey])

  /** Read by the search field, never drawn. */
  const mapCenterRef = useRef<LatLon | null>(null)
  const handleMapMove = useCallback((center: LatLon | null) => {
    mapCenterRef.current = center
  }, [])
  const getSearchScope = useCallback(() => ({ near: mapCenterRef.current, area: info?.bbox ?? null }), [info])

  const clearSelection = useCallback(() => {
    setSelectedKey(null)
    setIsDetailOpen(false)
  }, [])

  const updateEndpoints = useCallback(
    (update: (pair: EndpointPair) => EndpointPair) => {
      setEndpoints(update)
      clearSelection()
      reset()
    },
    [clearSelection, reset],
  )

  const handleMapClick = useCallback(
    (point: LatLon) => updateEndpoints((pair) => assignNextEndpoint({ pair, endpoint: toMapEndpoint(point) })),
    [updateEndpoints],
  )

  /** A dragged pin, or «Parti da qui» / «Arriva qui» of the right-click menu: that role exactly. */
  const handleUsePoint = useCallback(
    ({ role, point }: { role: EndpointRole; point: LatLon }) => updateEndpoints((pair) => ({ ...pair, [role]: toMapEndpoint(point) })),
    [updateEndpoints],
  )

  /** «Parti da qui» / «Arriva qui» of a stop popup: that role exactly, whatever is already set. */
  const handleUseStop = useCallback(
    ({ role, stop }: { role: EndpointRole; stop: Board }) => updateEndpoints((pair) => ({ ...pair, [role]: toStopEndpoint(stop) })),
    [updateEndpoints],
  )

  /** A place found by name can be anywhere: show it, together with the other end. */
  function handlePickPlace({ role, endpoint }: { role: EndpointRole; endpoint: Endpoint }) {
    const pair = { ...endpoints, [role]: endpoint }
    updateEndpoints(() => pair)
    setPointsToShow([pair.origin, pair.destination].flatMap((end) => end?.point ?? []))
  }

  const handleToggleStopFeed = useCallback(
    ({ feedId, isVisible }: { feedId: string; isVisible: boolean }) =>
      setHiddenStopFeeds((hiddenFeedIds) => toggleHiddenFeed({ hiddenFeedIds, feedId, isVisible })),
    [],
  )

  /** A sample trip sets the form: both endpoints, departure, search window and walk, and no limit that could hide it. */
  function handlePickTrip(trip: SampleTrip) {
    updateEndpoints(() => ({ origin: trip.origin, destination: trip.destination }))
    handleDepartureChange(trip.departure)
    setIsArriveBy(false)
    handleOptionsChange({ searchWindowS: trip.searchWindowS, maxAccessM: trip.maxAccessM, maxTransfers: ANY_TRANSFERS, avoidModes: [] })
  }

  function handleClear(role: EndpointRole | 'all') {
    updateEndpoints((pair) => (role === 'all' ? { origin: null, destination: null } : { ...pair, [role]: null }))
  }

  function handleSwap() {
    updateEndpoints(({ origin, destination }) => ({ origin: destination, destination: origin }))
  }

  function handleDepartureChange(value: string) {
    setDepartureInput(value)
    setIsDepartureNow(false)
    setIsArrivalProposed(false)
  }

  function handleDepartureNow() {
    setDepartureInput(toDateTimeInputValue({ epochMs: Date.now(), timeZone }))
    setIsDepartureNow(true)
  }

  function handleArriveByChange(value: boolean) {
    setIsArriveBy(value)
    if (value && isDepartureNow) {
      handleDepartureChange(toDateTimeInputValue({ epochMs: Date.now() + ARRIVE_BY_LEAD_MS, timeZone }))
      setIsArrivalProposed(true)
    }
    if (!value && isArrivalProposed) handleDepartureNow()
  }

  /** The browser remembers the vehicles for the next visit. */
  function handleOptionsChange(changed: Partial<SearchOptions>) {
    setOptions((known) => ({ ...known, ...changed }))
    if (changed.sharingModes) saveSharingModes(changed.sharingModes)
    if (changed.ownVehicle) saveOwnVehicle(changed.ownVehicle)
  }

  /** «Torna a riprenderla»: the form asks for the way back, and only the time is left to choose. */
  function handleGoBack(parked: ParkedVehicle) {
    handleOptionsChange({ ownVehicle: { ...options.ownVehicle, mode: parked.mode, parked, isParked: true } })
    handleSwap()
    resultsRef.current?.parentElement?.scrollTo({ top: 0 })
  }

  function handleOpenItinerary(key: string) {
    if (map && selectedItinerary && key === selectedKey) fitItinerary(map, selectedItinerary)
    setSelectedKey(key)
    setIsDetailOpen(true)
  }

  function handleBack() {
    setIsDetailOpen(false)
    requestAnimationFrame(() => resultsRef.current?.querySelector<HTMLElement>('.itinerary-card[aria-current]')?.focus())
  }

  function formRequest(): PlanRequest | null {
    const { origin, destination } = endpoints
    if (!origin || !destination || !departureInput) return null
    const { searchWindowS, maxAccessM, maxTransfers, walkSpeedMps, avoidModes, sharingModes, ownVehicle } = options
    return {
      from: origin.point,
      to: destination.point,
      from_place: toStopRef(origin.place),
      to_place: toStopRef(destination.place),
      departure: isDepartureNow ? undefined : (toDepartureParam(departureInput) ?? undefined),
      arrive_by: isArriveBy,
      max_itineraries: MAX_ITINERARIES,
      search_window_s: searchWindowS,
      max_access_m: maxAccessM,
      sharing_modes: availableSharingModes.filter((mode) => sharingModes.includes(mode)),
      own_vehicle: toOwnVehicle({ choice: ownVehicle, ownVehicles }),
      max_transfers: maxTransfers === ANY_TRANSFERS ? undefined : maxTransfers,
      avoid_modes: avoidModes,
      // The normal pace is the core's own.
      walk_speed_mps: walkSpeedMps === DEFAULT_WALK_SPEED_MPS ? undefined : walkSpeedMps,
      leg_alternatives: true,
      walk_steps: true,
    }
  }

  const request = formRequest()
  const isPrevious = planState.status === 'success' && (departureInput !== submittedTime || JSON.stringify(request) !== JSON.stringify(planState.request))

  function handleSubmit() {
    if (!request) return
    const input = isDepartureNow ? toDateTimeInputValue({ epochMs: Date.now(), timeZone }) : departureInput
    if (isDepartureNow) setDepartureInput(input)
    setSubmittedTime(input)
    clearSelection()
    void search(request)
    requestAnimationFrame(() => resultsRef.current?.scrollIntoView())
  }

  function handleStart(itinerary: Itinerary) {
    // Who is guided left without their vehicle, and new searches start from where they are.
    if (planState.status === 'success') guidance.start({ itinerary, request: { ...planState.request, own_vehicle: undefined }, timeZone, isResumed: false })
  }

  const guidanceError = guidance.hasFailed && (
    <div className="panel__warning panel__warning--action" role="alert">
      <p>La guida non si è avviata. Ricarica la pagina e riprova.</p>
      <button type="button" className="button button--chip" onClick={guidance.reload}>
        Ricarica
      </button>
    </div>
  )

  return (
    <div className="app">
      {!guided && (
        <a
          className="button button--primary skip-search"
          href="#planner"
          onClick={(event) => {
            event.preventDefault()
            document.querySelector<HTMLElement>('.endpoint__input, #planner [type="submit"]:enabled, #planner [type="datetime-local"]')?.focus()
          }}
        >
          Vai alla ricerca
        </a>
      )}
      <MapView
        origin={guided ? null : endpoints.origin}
        destination={guided ? null : endpoints.destination}
        itinerary={guided ? null : selectedItinerary}
        timeZone={timeZone}
        coverage={coverage}
        sourceUrls={sourceUrls}
        isCoverageVisible={isCoverageVisible && !guided}
        regionBbox={regionBbox}
        visibleStopFeeds={guided ? NO_GRAPHS : visibleStopFeeds}
        isVehiclesVisible={isVehiclesVisible && !guided}
        onVehiclesSeen={() => setHasVehicles(true)}
        isSharingVisible={isSharingVisible && !guided}
        sharingSystems={sharingSystems}
        onMapClick={handleMapClick}
        departuresRef={departuresRef}
        onUseStop={handleUseStop}
        onUsePoint={handleUsePoint}
        onStopsZoomChange={setIsStopsZoom}
        onStopsFeedIds={refreshIfUnknown}
        onEndpointDrag={handleUsePoint}
        onMove={handleMapMove}
        pointsToShow={pointsToShow}
        isGuiding={guided !== null}
        onReady={setMap}
      />
      {guided ? (
        <GuidanceBoundary onError={guidance.giveUp}>
          <guided.Screen journey={guided.journey} map={map} onClose={guidance.end} />
        </GuidanceBoundary>
      ) : (
        <>
          <CoverageLegend
            compact={!!(endpoints.origin || endpoints.destination)}
            coverage={coverage}
            unavailableGraphs={unavailableGraphs}
            isVisible={isCoverageVisible}
            onToggle={setIsCoverageVisible}
            isStopsVisible={isStopsVisible}
            visibleStopFeeds={visibleStopFeeds}
            isStopsZoom={isStopsZoom}
            onToggleStops={setIsStopsVisible}
            liveLayers={[
              ...(hasVehicles ? [{ label: 'Mezzi in tempo reale', isVisible: isVehiclesVisible, onToggle: setIsVehiclesVisible }] : []),
              ...(sharingSystems.length > 0 ? [{ label: 'Mezzi condivisi', closeUpName: 'i mezzi condivisi', isVisible: isSharingVisible, onToggle: setIsSharingVisible }] : []),
            ]}
            onToggleStopFeed={handleToggleStopFeed}
          />
          <aside className="panel" aria-label="Pianifica il viaggio">
            <header className="panel__header">
              <h1>TransitMesh</h1>
              <span className="panel__subtitle">
                {formatNetworksSubtitle(coverage.map((entry) => entry.operator), import.meta.env.VITE_TM_REGION || undefined)}
              </span>
              {apiClient.config.isMockEnabled && <span className="badge">mock</span>}
            </header>
            {!isDetailOpen && guidanceError}
            {infoError !== null && <p className="panel__warning">Il server non risponde ancora: riprovo ogni pochi secondi.</p>}
            <PlannerForm
              origin={endpoints.origin}
              destination={endpoints.destination}
              nextRole={getNextRole(endpoints)}
              departureInput={departureInput}
              isDepartureNow={isDepartureNow}
              isArriveBy={isArriveBy}
              options={options}
              availableTransitModes={availableTransitModes}
              availableSharingModes={availableSharingModes}
              ownVehicles={ownVehicles}
              isSearching={planState.status === 'loading'}
              sampleTrips={sampleTrips}
              feeds={feeds}
              validity={validity}
              // The warnings under the results name them too.
              showMissingNetworks={isPrevious || planState.status !== 'success'}
              getSearchScope={getSearchScope}
              onDepartures={(stop) => departuresRef.current?.(stop)}
              onPickPlace={handlePickPlace}
              onPickTrip={handlePickTrip}
              onClear={handleClear}
              onSwap={handleSwap}
              onDepartureChange={handleDepartureChange}
              onDepartureNow={handleDepartureNow}
              onArriveByChange={handleArriveByChange}
              onOptionsChange={handleOptionsChange}
              onSubmit={handleSubmit}
            />
            <section ref={resultsRef} className="results">
              <SearchStatus planState={planState} referenceDate={searchDate} />
              {isPrevious && (
                <div className="results__empty" role="status">
                  Risultati della ricerca precedente.
                  <button type="submit" form="planner" className="button button--chip">Cerca di nuovo</button>
                </div>
              )}
              <ResultsPanel
                planState={planState}
                selectedItinerary={selectedItinerary}
                isDetailOpen={isDetailOpen}
                origin={endpoints.origin}
                destination={endpoints.destination}
                referenceDate={searchDate}
                arrivalLimitMs={planState.status === 'success' && planState.request.arrive_by && planState.request.departure
                  ? parseDeparture({ value: planState.request.departure, timeZone }) : null}
                isMock={apiClient.config.isMockEnabled}
                onOpen={handleOpenItinerary}
                onBack={handleBack}
                guidanceError={guidanceError}
                onStart={handleStart}
                onGoBack={handleGoBack}
                onMore={(direction) => void searchMore({ current: planState, direction, timeZone })}
              />
            </section>
            <Credits credits={credits} hasAddresses={geocoder !== null} />
          </aside>
        </>
      )}
    </div>
  )
}
