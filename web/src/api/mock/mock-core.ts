import type { Alert, Bbox, BicycleRule, FeedSummary, GraphTiming, InfoResponse, Itinerary, LatLon, Leg, LegAlternative, MapStop, OwnVehicle, Place, PlanRequest, PlanResponse, PlanWarning, SharingArea, SharingMode, SharingSystem, StopDeparture, StopPlace, StopRef, StopsResponse, StopTimetable, TransitRoute, TripDetail, VehiclePosition, VehicleUse, WalkStep } from '../contract.ts'
import type { VehicleFilter } from '../client.ts'
import { createApiError } from '../errors.ts'
import { haversineMetres, isInsideBbox, lineLengthMetres, toLonLat } from '../../lib/geo.ts'
import { DEFAULT_MAX_RIDE_S, MAX_RIDE_MAX_S, MAX_RIDE_MIN_S } from '../../lib/own-vehicle-choice.ts'
import {
  DEFAULT_MAX_ACCESS_M,
  DEFAULT_SEARCH_WINDOW_S,
  DEFAULT_WALK_SPEED_MPS,
  MAX_ACCESS_MAX_M,
  MAX_ACCESS_MIN_M,
  SEARCH_WINDOW_MAX_S,
  SEARCH_WINDOW_MIN_S,
  WALK_SPEED_MAX_MPS,
  WALK_SPEED_MIN_MPS,
} from '../../lib/search-options.ts'
import { formatRfc3339, getZoneOffsetMinutes, parseDeparture, toServiceDate } from '../../lib/time.ts'
import { MOCK_ALERTS, MOCK_CLOSED_STOP_ID, MOCK_INFO, MOCK_PATTERNS, MOCK_TEMPLATES, MOCK_TIME_ZONE, type MockPattern, type MockStop, type MockTemplate } from './mock-network.ts'
import { findParkingPlace, toParkedPlace } from './mock-parking.ts'
import { findMockRental, MOCK_STATIONS, MOCK_SYSTEMS, MOCK_VEHICLES } from './mock-sharing.ts'

/**
 * Fake core: answers `Plan` from the three-graph network in
 * `mock-network.ts`, honouring the contract's rules (contiguous legs, delayed
 * first walk, `transfers`, walk-only option, error codes, and the
 * multi-graph fields: `feed_id`, `agency_name`, per-graph `timing`, a
 * `graph_out_of_range` warning) for any origin/destination. Mestre centro to
 * Treviso centro gives the interregional fixture: bus ACTV, train, bus MOM.
 * Trips near `nowMs` have the real-time data of their line. With `sharing_modes` it adds rides on the vehicles of `mock-sharing.ts`: for
 * the whole way, and from Mestre to the station and on by train. With `own_vehicle` it
 * adds one itinerary for each use where a line of trains does the rest; its places to park
 * are in `mock-parking.ts`, and one of the two lines is `unknown` to take bicycles. With
 * `leg_alternatives` each ride lists the other trips between its two stops, with
 * `walk_steps` each walk its two corners. It has no `RefreshItinerary`.
 */

const MAX_DIRECT_WALK_M = 2000
const MIN_TRANSIT_DIRECT_M = 500

/** Riding speed, and the longest ride (in a straight line) the mock offers. */
const RIDES: Record<SharingMode, { speedMps: number; maxM: number }> = {
  bicycle: { speedMps: 4.2, maxM: 8000 },
  scooter: { speedMps: 4.4, maxM: 5000 },
  moped: { speedMps: 6.5, maxM: 15000 },
  car: { speedMps: 7, maxM: 40000 },
}

/** As the core. */
const MAX_WHOLE_WAY_S = { bicycle: 5400, scooter: 2700, car: 0 }
const UNKNOWN_RULE: BicycleRule = { state: 'unknown', note: null, source_url: null }

interface Ride {
  pattern: MockPattern
  boardIndex: number
  alightIndex: number
}

export function buildMockInfo(): InfoResponse {
  return structuredClone(MOCK_INFO)
}

export function buildMockSharingSystems({ nowMs }: { nowMs: number }): SharingSystem[] {
  return MOCK_SYSTEMS.map(({ system_id, name, kinds }) => ({
    system_id,
    name,
    modes: Object.keys(kinds) as SharingMode[],
    licence: { name: 'CC0 1.0', url: 'https://creativecommons.org/publicdomain/zero/1.0/', attribution: `${name} (dati inventati)` },
    updated_at: formatTime(Math.floor(nowMs / 1000) - 25),
  }))
}

export function buildMockSharingArea({ bbox }: { bbox: Bbox }): SharingArea {
  return {
    vehicles: MOCK_VEHICLES.filter((point) => isInsideBbox({ point, bbox })),
    stations: MOCK_STATIONS.filter((point) => isInsideBbox({ point, bbox })).map(({ counts, ...station }) => ({
      ...station,
      vehicles: Object.entries(counts).map(([mode, count]) => ({ mode: mode as SharingMode, count })),
    })),
  }
}

export function buildMockRoutes({ feedId }: { feedId: string }): TransitRoute[] {
  return Object.values(MOCK_PATTERNS)
    .filter((pattern) => pattern.feed_id === feedId)
    .map(({ route, mode }) => ({ ...route, mode, feed_id: feedId }))
}

/** Where the trips under way are now: they run in both directions, straight from stop to stop, with the delay of their line. */
export function buildMockVehiclePositions({ filter, nowMs }: { filter: VehicleFilter; nowMs: number }): VehiclePosition[] {
  const nowS = nowMs / 1000
  return Object.values(MOCK_PATTERNS)
    .filter((pattern) => pattern.realtime)
    .flatMap((pattern) => [0, 1].flatMap((direction) => findTripsUnderWay({ pattern, direction, nowS })))
    .filter((vehicle) => ('bbox' in filter ? isInsideBbox({ point: vehicle, bbox: filter.bbox }) : vehicle.feed_id === filter.feedId && vehicle.route_id === filter.routeId))
}

/** `GetTrip`: a run by the id that a plan or a stop gives it. */
export function buildMockTrip({ feedId, tripId, date, nowMs }: { feedId: string; tripId: string; date: string; nowMs: number }): TripDetail {
  const [, routeId, directionText, startText] = /^MOCK_(.+)_([01])_(\d+)$/.exec(tripId) ?? []
  const pattern = Object.values(MOCK_PATTERNS).find((candidate) => candidate.feed_id === feedId && candidate.route.route_id === routeId)
  const startS = Number(startText)
  if (!pattern || getServiceDate(startS) !== date) throw createApiError({ code: 'not_found', message: `no trip ${tripId} on ${date}` })
  const { stops, offsets } = getDirection({ pattern, direction: Number(directionText) })
  const live = getMockRealtime({ pattern, tripStartS: startS, nowS: Math.floor(nowMs / 1000) })
  return {
    feed_id: feedId,
    trip_id: tripId,
    service_date: date,
    headsign: pattern.headsigns[Number(directionText)],
    short_name: null,
    realtime_state: live?.state ?? null,
    stops: stops.map((stop, index) => {
      const time = formatTime(startS + offsets[index] + (live?.delayS ?? 0))
      const isSkipped = live !== null && stop.stop_id === MOCK_CLOSED_STOP_ID
      return { ...stop, arrival: time, departure: time, is_skipped: isSkipped, realtime_state: isSkipped ? 'canceled' : (live?.state ?? null) }
    }),
    geometry: { type: 'LineString', coordinates: stops.map(toLonLat) },
  }
}

/** The stops of a pattern in riding order, with the seconds from the first one. */
function getDirection({ pattern, direction }: { pattern: MockPattern; direction: number }) {
  const hops = direction === 0 ? pattern.hops_s : [...pattern.hops_s].reverse()
  return {
    stops: direction === 0 ? pattern.stops : [...pattern.stops].reverse(),
    hops,
    offsets: hops.reduce<number[]>((acc, hop) => [...acc, acc[acc.length - 1] + hop], [0]),
  }
}

function getServiceDate(tripStartS: number) {
  return toServiceDate({ epochMs: tripStartS * 1000, timeZone: MOCK_TIME_ZONE })
}

function getTripId({ pattern, direction, startS }: { pattern: MockPattern; direction: number; startS: number }) {
  return `MOCK_${pattern.route.route_id}_${direction}_${startS}`
}

function findTripsUnderWay({ pattern, direction, nowS }: { pattern: MockPattern; direction: number; nowS: number }): VehiclePosition[] {
  const { stops, hops } = getDirection({ pattern, direction })
  const tripS = hops.reduce((sum, hop) => sum + hop, 0)
  const vehicles: VehiclePosition[] = []
  const firstS = nextAlignedTime({ pattern, notBeforeS: nowS - tripS - REALTIME_MAX_DELAY_S })
  for (let startS = firstS; startS <= nowS + REALTIME_MAX_DELAY_S; startS += pattern.headway_s) {
    const live = getMockRealtime({ pattern, tripStartS: startS, nowS })
    if (!live || live.state === 'canceled') continue
    let sinceStopS = nowS - startS - live.delayS
    if (sinceStopS < 0 || sinceStopS >= tripS) continue
    let index = 0
    while (sinceStopS >= hops[index]) sinceStopS -= hops[index++]
    const [from, to] = [stops[index], stops[index + 1]]
    const share = sinceStopS / hops[index]
    const eastM = (to.lon - from.lon) * Math.cos((from.lat * Math.PI) / 180)
    const number = 1000 + ((Math.floor(startS / pattern.headway_s) * 7 + direction * 31) % 400)
    vehicles.push({
      feed_id: pattern.feed_id,
      vehicle_id: `${pattern.route.route_id}-${number}`,
      label: String(number),
      lat: from.lat + (to.lat - from.lat) * share,
      lon: from.lon + (to.lon - from.lon) * share,
      // Trains here send no heading, as many feeds.
      bearing: pattern.mode === 'rail' ? null : ((Math.atan2(eastM, to.lat - from.lat) * 180) / Math.PI + 360) % 360,
      route_id: pattern.route.route_id,
      trip_id: getTripId({ pattern, direction, startS }),
      service_date: getServiceDate(startS),
      measured_at: formatTime(Math.floor(nowS) - (number % 20)),
    })
  }
  return vehicles
}

/**
 * `ListStopsInBbox` over the mock network: the stops of every pattern, once per
 * `(feed_id, stop_id)`, inside the inclusive bbox; sorted as the core does.
 */
export function buildMockStops({ bbox }: { bbox: Bbox }): StopsResponse {
  if (!isValidBbox(bbox)) throw invalidRequest('bbox bounds are not in order')
  const byKey = new Map<string, MapStop>()
  for (const pattern of Object.values(MOCK_PATTERNS)) {
    for (const stop of pattern.stops) {
      const key = `${pattern.feed_id}\u0000${stop.stop_id}`
      if (byKey.has(key) || !isInsideBbox({ point: stop, bbox })) continue
      byKey.set(key, { stop_id: stop.stop_id, name: stop.name, lat: stop.lat, lon: stop.lon, feed_id: pattern.feed_id })
    }
  }
  const stops = [...byKey.values()].sort((a, b) => compareText(a.feed_id, b.feed_id) || compareText(a.stop_id, b.stop_id))
  return { stops }
}

/** `SearchStops`: every word starts a word of the name; rail first, then more lines, then the nearest. */
export function searchMockStops({ query, near, limit }: { query: string; near: LatLon | null; limit: number }): StopPlace[] {
  const words = toWords(query)
  if (words.length === 0) return []
  const places = new Map<string, StopPlace>()
  const lines = new Map<string, number>()
  for (const pattern of Object.values(MOCK_PATTERNS)) {
    for (const stop of pattern.stops) {
      const nameWords = toWords(stop.name)
      if (!words.every((word) => nameWords.some((nameWord) => nameWord.startsWith(word)))) continue
      const name = getPlaceName(stop)
      const place = places.get(name) ?? { name, locality: 'Venezia', lat: stop.lat, lon: stop.lon, modes: [], stops: [] }
      if (!place.modes.includes(pattern.mode)) place.modes.push(pattern.mode)
      if (!place.stops.some(({ stop_id }) => stop_id === stop.stop_id)) place.stops.push({ ...stop, feed_id: pattern.feed_id })
      places.set(name, place)
      lines.set(name, (lines.get(name) ?? 0) + 1)
    }
  }
  const rank = (place: StopPlace) => (place.modes.includes('rail') ? 0 : 1)
  const distance = (place: StopPlace) => (near ? haversineMetres(near, place) : 0)
  return [...places.values()].sort((a, b) => rank(a) - rank(b) || (lines.get(b.name) ?? 0) - (lines.get(a.name) ?? 0) || distance(a) - distance(b) || compareText(a.name, b.name)).slice(0, limit)
}

/** A platform code at the end does not make another place: `MESTRE CENTRO A1`. */
function getPlaceName({ name }: { name: string }) {
  return name.replace(/ [A-Z]\d$/, '')
}

/** The places that a request names as its ends. */
interface NamedPlaces {
  from: StopRef | undefined
  to: StopRef | undefined
}

function isOfPlace({ stop, place }: { stop: { name: string }; place: StopRef | undefined }) {
  const patterns = Object.values(MOCK_PATTERNS).filter((pattern) => pattern.feed_id === place?.feed_id)
  const named = patterns.flatMap((pattern) => pattern.stops).find(({ stop_id }) => stop_id === place?.stop_id)
  return named !== undefined && getPlaceName(named) === getPlaceName(stop)
}

/** As the core: an end is where the `stop` of the ride there is, when that is a stop of the `place`. */
function toEndAt({ end, place, stop }: { end: Place; place: StopRef | undefined; stop: Place }): Place {
  return isOfPlace({ stop, place }) ? { ...end, lat: stop.lat, lon: stop.lon } : end
}

/** Words without case and accents; `S.LUCIA` is `santa lucia`. */
export function toWords(text: string) {
  const words = text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().match(/[\p{L}\d]+/gu) ?? []
  return words.map((word) => (word === 's' ? 'santa' : word))
}

/** `GetStop`: every trip of the day through the stop, both ways, but for those that end there. */
export function buildMockStopTimetable({ feedId, stopId, date, nowMs }: { feedId: string; stopId: string; date: string; nowMs: number }): StopTimetable {
  const nowS = Math.floor(nowMs / 1000)
  const dayStartS = (parseDeparture({ value: `${date}T00:00`, timeZone: MOCK_TIME_ZONE }) ?? nowMs) / 1000
  const patterns = Object.values(MOCK_PATTERNS).filter((pattern) => pattern.feed_id === feedId)
  const departures = patterns
    .flatMap((pattern) => [0, 1].flatMap((direction) => listDepartures({ pattern, direction, stopId, fromS: dayStartS, untilS: dayStartS + 86_400, nowS })))
    .sort((a, b) => Date.parse(a.departure) - Date.parse(b.departure))
  return { departures, alerts: findMockAlerts({ feedId, routeId: null, stopIds: [stopId], nowS }) }
}

function listDepartures({ pattern, direction, stopId, fromS, untilS, nowS }: { pattern: MockPattern; direction: number; stopId: string; fromS: number; untilS: number; nowS: number }): StopDeparture[] {
  const { stops, offsets } = getDirection({ pattern, direction })
  const index = stops.findIndex((stop) => stop.stop_id === stopId)
  if (index < 0 || index === stops.length - 1) return []
  const offsetS = offsets[index]
  const departures: StopDeparture[] = []
  for (let startS = nextAlignedTime({ pattern, notBeforeS: fromS }); startS < untilS; startS += pattern.headway_s) {
    const trip = getMockRealtime({ pattern, tripStartS: startS, nowS })
    const live = trip && stopId === MOCK_CLOSED_STOP_ID ? { state: 'canceled' as const, delayS: 0 } : trip
    departures.push({
      trip_id: getTripId({ pattern, direction, startS }),
      feed_id: pattern.feed_id,
      route: { ...pattern.route, mode: pattern.mode, feed_id: pattern.feed_id },
      headsign: pattern.headsigns[direction],
      departure: formatTime(startS + offsetS + (live?.delayS ?? 0)),
      scheduled_departure: live?.state === 'added' ? null : formatTime(startS + offsetS),
      realtime_state: live?.state ?? null,
    })
  }
  return departures
}

function compareText(a: string, b: string) {
  return a < b ? -1 : a > b ? 1 : 0
}

function isValidBbox(bbox: unknown): bbox is Bbox {
  if (!Array.isArray(bbox) || bbox.length !== 4 || !bbox.every((value) => typeof value === 'number' && Number.isFinite(value))) return false
  const [minLon, minLat, maxLon, maxLat] = bbox as Bbox
  return minLon <= maxLon && minLat <= maxLat
}

/** Mocked `Plan`. Throws an `ApiError` where the core would answer with an error. */
export function buildMockPlan({
  request,
  nowMs,
  latencyMs = 0,
}: {
  request: PlanRequest
  nowMs: number
  latencyMs?: number
}): PlanResponse {
  if (!isLatLon(request.from) || !isLatLon(request.to))
    throw invalidRequest('from and to must be {lat, lon} objects')
  const maxItineraries = request.max_itineraries ?? 3
  if (!Number.isInteger(maxItineraries) || maxItineraries < 3 || maxItineraries > 5)
    throw invalidRequest('max_itineraries must be between 3 and 5')
  const searchWindowS = request.search_window_s ?? DEFAULT_SEARCH_WINDOW_S
  if (!Number.isInteger(searchWindowS) || searchWindowS < SEARCH_WINDOW_MIN_S || searchWindowS > SEARCH_WINDOW_MAX_S)
    throw invalidRequest(`search_window_s must be between ${SEARCH_WINDOW_MIN_S} and ${SEARCH_WINDOW_MAX_S}`)
  const maxAccessM = request.max_access_m ?? DEFAULT_MAX_ACCESS_M
  if (!Number.isInteger(maxAccessM) || maxAccessM < MAX_ACCESS_MIN_M || maxAccessM > MAX_ACCESS_MAX_M)
    throw invalidRequest(`max_access_m must be between ${MAX_ACCESS_MIN_M} and ${MAX_ACCESS_MAX_M}`)
  const walkMps = request.walk_speed_mps ?? DEFAULT_WALK_SPEED_MPS
  if (!(walkMps >= WALK_SPEED_MIN_MPS && walkMps <= WALK_SPEED_MAX_MPS))
    throw invalidRequest(`walk_speed_mps must be between ${WALK_SPEED_MIN_MPS} and ${WALK_SPEED_MAX_MPS}`)
  if (request.own_vehicle) checkOwnVehicle(request.own_vehicle)
  if (!isInsideBbox({ point: request.from, bbox: MOCK_INFO.bbox }))
    throw outsideCoverage('origin is more than 500 m from the street network')
  if (!isInsideBbox({ point: request.to, bbox: MOCK_INFO.bbox }))
    throw outsideCoverage('destination is more than 500 m from the street network')

  const departureMs = request.departure === undefined ? nowMs : parseDeparture({ value: request.departure, timeZone: MOCK_TIME_ZONE })
  if (departureMs === null) throw invalidRequest(`unparseable departure: ${request.departure}`)
  const serviceDate = toServiceDate({ epochMs: departureMs, timeZone: MOCK_TIME_ZONE })
  const expiredFeedIds = new Set(MOCK_INFO.feeds.filter((feed) => serviceDate < feed.valid_from || serviceDate > feed.valid_to).map((feed) => feed.feed_id))
  /** As the core: a date outside all of `feeds` is an error, a feed out of its validity is only left out. */
  const checkDate = (feeds: FeedSummary[]) => {
    if (feeds.length === 0 || feeds.some((feed) => !expiredFeedIds.has(feed.feed_id))) return
    const ranges = feeds.map((feed) => `${feed.valid_from}..${feed.valid_to}`).join(', ')
    throw createApiError({ code: 'date_out_of_range', message: `departure date ${serviceDate} is outside the timetable validity ${ranges}` })
  }
  checkDate(MOCK_INFO.feeds)
  const avoidModes = request.avoid_modes ?? []
  const templates = MOCK_TEMPLATES.filter(({ patterns, transfers }) => {
    if (transfers.length > (request.max_transfers ?? Infinity)) return false
    return patterns.every((id) => !expiredFeedIds.has(MOCK_PATTERNS[id].feed_id) && !avoidModes.includes(MOCK_PATTERNS[id].mode))
  })

  const startS = Math.ceil(departureMs / 1000)
  const origin: Place = { name: 'Origin', lat: request.from.lat, lon: request.from.lon, stop_id: null, feed_id: null, station_id: null, parking: null }
  const destination: Place = { name: 'Destination', lat: request.to.lat, lon: request.to.lon, stop_id: null, feed_id: null, station_id: null, parking: null }
  const directM = haversineMetres(origin, destination)

  /** The answer to a departure at `fromS`: the first choices, and the runs after them. */
  const planFrom = (fromS: number) => {
    const common = { nowS: Math.floor(nowMs / 1000), templates, origin, destination, named: { from: request.from_place, to: request.to_place }, startS: fromS, searchWindowS, maxAccessM }
    const walkOnly = buildWalkLeg({ from: origin, to: destination, departureS: fromS, walkMps })
    return {
      firstChoices: directM < MIN_TRANSIT_DIRECT_M ? [] : planTemplates({ ...common, walkMps, skippedTrips: 0 }),
      laterChoices: directM < MIN_TRANSIT_DIRECT_M ? [] : planTemplates({ ...common, walkMps, skippedTrips: 1 }),
      walkChoices: walkOnly.distance_m <= MAX_DIRECT_WALK_M ? [toItinerary([walkOnly])] : [],
      sharedChoices: (request.sharing_modes ?? []).flatMap((mode) => planShared({ mode, ...common })),
      ownChoices: request.own_vehicle ? planOwn({ own: request.own_vehicle, ...common }) : [],
    }
  }
  if (request.arrive_by) {
    const itineraries = planBackwards({ planFrom, deadlineS: startS, searchWindowS })
    // Each use of the own vehicle comes on top of the others, the whole way once.
    const pick = (use: VehicleUse | null, count = maxItineraries) => itineraries.filter(({ vehicle_use }) => vehicle_use === use).slice(0, count)
    return toPlanResponse(sortItineraries([...pick(null), ...pick('whole_way', 1), ...pick('park'), ...pick('on_board')]))
  }
  const { firstChoices, laterChoices, walkChoices, sharedChoices, ownChoices } = planFrom(startS)
  const picked = sortItineraries([...firstChoices, ...walkChoices, ...sharedChoices]).slice(0, maxItineraries)
  const fill = sortItineraries(laterChoices).slice(0, maxItineraries - picked.length)
  return toPlanResponse(sortItineraries([...picked, ...fill, ...ownChoices]))

  function toPlanResponse(found: Itinerary[]): PlanResponse {
    // Without a timetable at one end nothing can be found.
    if (found.length === 0) for (const point of [origin, destination]) checkDate(MOCK_INFO.feeds.filter((feed) => isFeedNear(feed.feed_id, point, maxAccessM)))
    const bounds = request.arrive_by ? { fromS: startS - searchWindowS, untilS: startS } : { fromS: startS, untilS: Infinity }
    const itineraries = found
      .map((itinerary) => addOtherDepartures({ itinerary, bounds, isListed: request.leg_alternatives ?? false, nowS: Math.floor(nowMs / 1000) }))
      .map((itinerary) => (request.own_vehicle?.uses.includes('on_board') ? { ...itinerary, legs: itinerary.legs.map(addBicycleRules) } : itinerary))
      .map((itinerary) => (request.walk_steps ? { ...itinerary, legs: itinerary.legs.map(addSteps) } : itinerary))
    const rounds = Math.max(1, ...itineraries.map((itinerary) => itinerary.transfers + 2))
    const graphs = buildGraphTimings({ origin, destination, itineraries, expiredFeedIds, maxAccessM, graphMs: Math.round(latencyMs * 0.4), rounds })
    const warnings: PlanWarning[] = graphs
      .filter((graph) => graph.status === 'out_of_range')
      .map((graph) => ({
        code: 'graph_out_of_range',
        graph_id: graph.graph_id,
        message: `graph ${graph.graph_id}: ${serviceDate} is outside the feed validity`,
      }))
    const graphMs = graphs.reduce((sum, graph) => sum + graph.ms, 0)
    return {
      itineraries,
      timing: {
        total_ms: Math.round(latencyMs) + 7,
        graph_ms: graphMs,
        graph_calls: graphs.reduce((sum, graph) => sum + graph.calls, 0),
        // The graphs are called in parallel: the wait is the slowest one's.
        graph_wall_ms: Math.max(0, ...graphs.map((graph) => graph.ms)),
        rounds: itineraries.some((itinerary) => itinerary.legs.some((leg) => leg.route !== null)) ? rounds : 0,
        graphs,
      },
      warnings,
    }
  }
}

const BACKWARDS_STEP_S = 300

/**
 * What arrives by `deadlineS`, latest departure first. The mock searches forward
 * from earlier and earlier starts; of the same rides the last start is kept.
 */
function planBackwards({
  planFrom,
  deadlineS,
  searchWindowS,
}: {
  planFrom: (fromS: number) => Record<string, Itinerary[]>
  deadlineS: number
  searchWindowS: number
}) {
  const byRides = new Map<string, Itinerary>()
  for (let fromS = deadlineS - BACKWARDS_STEP_S; fromS >= deadlineS - searchWindowS; fromS -= BACKWARDS_STEP_S) {
    for (const itinerary of Object.values(planFrom(fromS)).flat()) {
      const rides = [itinerary.vehicle_use, ...itinerary.legs.map((leg) => leg.trip_id ?? leg.mode)].join('|')
      if (toEpochS(itinerary.arrival) <= deadlineS && !byRides.has(rides)) byRides.set(rides, itinerary)
    }
  }
  return [...byRides.values()].sort((a, b) => Date.parse(b.departure) - Date.parse(a.departure))
}

/**
 * The graphs "selected" for a plan, as the core reports them: the ones with a
 * stop near an endpoint (`endpoint`) and the others ridden in between (`bridge`).
 */
function buildGraphTimings({
  origin,
  destination,
  itineraries,
  expiredFeedIds,
  maxAccessM,
  graphMs,
  rounds,
}: {
  origin: LatLon
  destination: LatLon
  itineraries: Itinerary[]
  expiredFeedIds: Set<string>
  maxAccessM: number
  graphMs: number
  rounds: number
}): GraphTiming[] {
  const riddenFeedIds = new Set(itineraries.flatMap((itinerary) => itinerary.legs.flatMap((leg) => leg.feed_id ?? [])))
  const selected = MOCK_INFO.feeds.flatMap((feed) => {
    const isEndpoint = [origin, destination].some((point) => isFeedNear(feed.feed_id, point, maxAccessM))
    if (!isEndpoint && !riddenFeedIds.has(feed.feed_id)) return []
    return [{ feedId: feed.feed_id, role: isEndpoint ? ('endpoint' as const) : ('bridge' as const) }]
  })
  // With one graph selected its `ms` is exactly `graphMs`, as before the mock had several.
  const share = selected.length > 0 ? Math.round(graphMs / selected.length) : 0
  return selected.map(({ feedId, role }, index): GraphTiming => {
    if (expiredFeedIds.has(feedId)) return { graph_id: feedId, role, status: 'out_of_range', calls: 0, ms: 0 }
    const isLast = index === selected.length - 1
    return {
      graph_id: feedId,
      role,
      status: riddenFeedIds.has(feedId) ? 'used' : 'no_service',
      calls: riddenFeedIds.has(feedId) ? rounds + 1 : 2,
      ms: isLast ? Math.max(0, graphMs - share * (selected.length - 1)) : share,
    }
  })
}

function isFeedNear(feedId: string, point: LatLon, maxAccessM: number) {
  const patterns = Object.values(MOCK_PATTERNS).filter((pattern) => pattern.feed_id === feedId)
  return patterns.some((pattern) => pattern.stops.some((stop) => haversineMetres(stop, point) <= maxAccessM))
}

function planTemplates({
  templates,
  origin,
  destination,
  named,
  startS,
  searchWindowS,
  maxAccessM,
  skippedTrips,
  walkMps,
  nowS,
}: {
  templates: MockTemplate[]
  origin: Place
  destination: Place
  named: NamedPlaces
  startS: number
  searchWindowS: number
  maxAccessM: number
  skippedTrips: number
  walkMps: number
  nowS: number
}) {
  return templates.flatMap((template) => {
    const itinerary = planTemplate({ template, origin, destination, named, startS, searchWindowS, maxAccessM, skippedTrips, walkMps, nowS })
    return itinerary ? [itinerary] : []
  })
}

function planTemplate({
  template,
  origin,
  destination,
  named,
  startS,
  searchWindowS,
  maxAccessM,
  skippedTrips,
  walkMps,
  nowS,
}: {
  template: MockTemplate
  origin: Place
  destination: Place
  named: NamedPlaces
  startS: number
  searchWindowS: number
  maxAccessM: number
  skippedTrips: number
  walkMps: number
  nowS: number
}): Itinerary | null {
  const rides = resolveRides({ template, origin, destination, named })
  if (!rides) return null

  const firstStop = toPlace(rides[0].pattern.stops[rides[0].boardIndex], rides[0].pattern.feed_id)
  const lastRide = rides[rides.length - 1]
  const lastStop = toPlace(lastRide.pattern.stops[lastRide.alightIndex], lastRide.pattern.feed_id)
  const start = toEndAt({ end: origin, place: named.from, stop: firstStop })
  const end = toEndAt({ end: destination, place: named.to, stop: lastStop })
  const accessProbe = buildWalkLeg({ from: start, to: firstStop, departureS: startS, walkMps })
  const egressProbe = buildWalkLeg({ from: lastStop, to: end, departureS: startS, walkMps })
  if (accessProbe.distance_m > maxAccessM || egressProbe.distance_m > maxAccessM) return null

  const transitAndTransfers: Leg[] = []
  let earliestS = startS + accessProbe.duration_s
  let firstBoardS = 0
  for (const [index, ride] of rides.entries()) {
    const leg = buildRideLeg({ ride, earliestS, skippedTrips: index === 0 ? skippedTrips : 0, nowS })
    const boardS = toEpochS(leg.departure)
    // Every ride is boarded inside the window; it may arrive after it.
    if (boardS - startS > searchWindowS) return null
    if (index === 0) firstBoardS = boardS
    transitAndTransfers.push(leg)
    earliestS = toEpochS(leg.arrival)
    const transfer = template.transfers[index]
    if (!transfer) continue
    const next = rides[index + 1]
    const transferWalk = buildWalkLeg({ from: leg.to, to: toPlace(next.pattern.stops[next.boardIndex], next.pattern.feed_id), departureS: earliestS, walkMps })
    transitAndTransfers.push(transferWalk)
    earliestS = toEpochS(transferWalk.arrival)
  }
  const access = buildWalkLeg({ from: start, to: firstStop, departureS: firstBoardS - accessProbe.duration_s, walkMps })
  const egress = buildWalkLeg({ from: lastStop, to: end, departureS: earliestS, walkMps })
  return toItinerary([access, ...transitAndTransfers, egress])
}

/** The whole way on a shared vehicle and, where a line alone does the rest, the vehicle to its first stop. */
function planShared({
  mode,
  templates,
  origin,
  destination,
  named,
  startS,
  searchWindowS,
  maxAccessM,
  nowS,
}: {
  mode: SharingMode
  templates: MockTemplate[]
  origin: Place
  destination: Place
  named: NamedPlaces
  startS: number
  searchWindowS: number
  maxAccessM: number
  nowS: number
}): Itinerary[] {
  const direct = buildSharedLegs({ mode, from: origin, to: destination, departureS: startS, maxAccessM })
  const withTrain = planTrains({
    templates,
    origin,
    destination,
    named,
    startS,
    searchWindowS,
    nowS,
    toStation: (station, departureS) => buildSharedLegs({ mode, from: origin, to: station, departureS, maxAccessM }),
    fromStation: (station, departureS) => {
      const walk = buildWalkLeg({ from: station, to: toEndAt({ end: destination, place: named.to, stop: station }), departureS })
      return walk.distance_m > maxAccessM ? null : [walk]
    },
  })
  return [...(direct ? [direct] : []), ...withTrain].map((legs) => toItinerary(legs))
}

/** The ways to a station, or from it, that leaves at `departureS`; `null` when they are too long. */
type BuildWays = (station: Place, departureS: number) => Leg[] | null

/** Where a line of trains alone does the rest: the next one, with the given ways to it and from it. */
function planTrains({
  templates,
  origin,
  destination,
  named,
  startS,
  searchWindowS,
  nowS,
  toStation,
  fromStation,
}: {
  templates: MockTemplate[]
  origin: Place
  destination: Place
  named: NamedPlaces
  startS: number
  searchWindowS: number
  nowS: number
  toStation: BuildWays
  fromStation: BuildWays
}): Leg[][] {
  return templates.flatMap((template): Leg[][] => {
    const rides = resolveRides({ template, origin, destination, named })
    if (template.patterns.length > 1 || !rides || rides[0].pattern.mode !== 'rail') return []
    const { pattern, boardIndex } = rides[0]
    const station = toPlace(pattern.stops[boardIndex], pattern.feed_id)
    const probe = toStation(station, startS)
    if (!probe) return []
    const readyS = toEpochS(probe[probe.length - 1].arrival)
    const train = buildRideLeg({ ride: rides[0], earliestS: readyS, skippedTrips: 0, nowS })
    const access = toStation(station, startS + toEpochS(train.departure) - readyS)
    const egress = fromStation(train.to, toEpochS(train.arrival))
    if (!access || !egress || toEpochS(train.departure) - startS > searchWindowS) return []
    return [[...access, train, ...egress]]
  })
}

/** The combinations that the core refuses. */
function checkOwnVehicle({ mode, uses, parked_at, parking_id, max_ride_s = DEFAULT_MAX_RIDE_S[mode] }: OwnVehicle) {
  const known = MOCK_INFO.own_vehicles.find((vehicle) => vehicle.mode === mode)?.uses ?? []
  if (uses.length === 0 || !uses.every((use) => known.includes(use))) throw invalidRequest(`own_vehicle.uses has nothing, or what a ${mode} cannot do`)
  if (parked_at && uses.includes('on_board')) throw invalidRequest('own_vehicle.parked_at does not go with on_board')
  if (parking_id !== undefined && !parked_at) throw invalidRequest('own_vehicle.parking_id needs parked_at')
  if (max_ride_s < MAX_RIDE_MIN_S || max_ride_s > MAX_RIDE_MAX_S) throw invalidRequest(`own_vehicle.max_ride_s must be between ${MAX_RIDE_MIN_S} and ${MAX_RIDE_MAX_S}`)
}

/** One itinerary for each use of the own vehicle, or none. */
function planOwn({
  own: { mode, uses, parked_at, parking_id, max_ride_s = DEFAULT_MAX_RIDE_S[mode], include_unknown = false },
  origin,
  destination,
  named,
  startS,
  maxAccessM,
  ...common
}: {
  own: OwnVehicle
  templates: MockTemplate[]
  origin: Place
  destination: Place
  named: NamedPlaces
  startS: number
  searchWindowS: number
  maxAccessM: number
  nowS: number
}): Itinerary[] {
  if (haversineMetres(origin, destination) < MIN_TRANSIT_DIRECT_M) return []
  const parked = parked_at ? toParkedPlace({ at: parked_at, parkingId: parking_id }) : null
  const setOffS = (parked ? 60 : 0) + (mode === 'car' ? 60 : 0)
  const ride = (from: Place, to: Place, departureS: number, standS: [number, number], maxS = max_ride_s): [Leg] | null => {
    const leg = buildOwnLeg({ mode, from, to, departureS, standS })
    return leg.duration_s - standS[0] - standS[1] > maxS ? null : [leg]
  }
  const walk = (from: Place, to: Place, departureS: number): [Leg] | null => {
    const leg = buildWalkLeg({ from, to, departureS })
    return leg.distance_m > maxAccessM ? null : [leg]
  }
  /** On foot to the vehicle that waits, and on it to the destination. */
  const fromParked = (from: Place, departureS: number, maxS?: number) => {
    const toIt = parked && walk(from, parked, departureS)
    const onIt = toIt && ride(toIt[0].to, destination, toEpochS(toIt[0].arrival), [setOffS, 0], maxS)
    return onIt && [...toIt, ...onIt]
  }

  const found: Itinerary[] = []
  if (uses.includes('whole_way')) {
    const maxS = MAX_WHOLE_WAY_S[mode]
    const legs = parked ? fromParked(origin, startS, maxS) : ride(origin, destination, startS, [setOffS, 0], maxS)
    if (legs) found.push(toItinerary(legs, 'whole_way'))
  }
  const trains = { origin, destination, named, startS, ...common }
  if (uses.includes('park')) {
    const leaveIt: BuildWays = (station, departureS) => {
      const place = findParkingPlace({ mode, station })
      const way = place && ride(origin, place, departureS, [setOffS, mode === 'car' ? 180 : place.parking?.kind === 'none_known' ? 120 : 60])
      return way && [...way, buildWalkLeg({ from: way[0].to, to: station, departureS: toEpochS(way[0].arrival) })]
    }
    const ways = parked
      ? // The train is the one to the station of the vehicle.
        planTrains({
          ...trains,
          destination: parked,
          named: { ...named, to: undefined },
          toStation: (station, departureS) => walk(toEndAt({ end: origin, place: named.from, stop: station }), station, departureS),
          fromStation: (station, departureS) => fromParked(station, departureS),
        })
      : planTrains({ ...trains, toStation: leaveIt, fromStation: (station, departureS) => walk(station, toEndAt({ end: destination, place: named.to, stop: station }), departureS) })
    found.push(...ways.map((legs) => toItinerary(legs, 'park')))
  }
  if (uses.includes('on_board')) {
    const ways = planTrains({
      ...trains,
      templates: common.templates.filter(({ patterns }) => {
        const state = MOCK_PATTERNS[patterns[0]].bicycles?.state
        return state === 'allowed' || (state === undefined && include_unknown)
      }),
      toStation: (station, departureS) => ride(origin, station, departureS, [0, 60]),
      fromStation: (station, departureS) => ride(station, destination, departureS, [60, 0]),
    })
    found.push(...ways.map((legs) => toItinerary(legs, 'on_board')))
  }
  return found
}

/** Nobody rides the last stretch to a station. */
function buildOwnLeg({ mode, from, to, departureS, standS: [take_s, leave_s] }: { mode: OwnVehicle['mode']; from: Place; to: Place; departureS: number; standS: [number, number] }): Leg {
  const path = buildWalkLeg({ from, to, departureS })
  const duration = Math.round(path.distance_m / RIDES[mode].speedMps) + take_s + leave_s
  const isPushed = mode !== 'car' && to.stop_id !== null && path.geometry.coordinates.length === 4
  return { ...path, mode, arrival: formatTime(departureS + duration), duration_s: duration, own_vehicle: { take_s, leave_s, pushed: isPushed ? [[2, 3]] : [] } }
}

/** Of the ride, and of the other departures. */
function addBicycleRules(leg: Leg): Leg {
  const find = ({ feed_id, route }: Pick<Leg, 'feed_id' | 'route'>) =>
    Object.values(MOCK_PATTERNS).find((pattern) => pattern.feed_id === feed_id && pattern.route.route_id === route?.route_id)?.bicycles ?? UNKNOWN_RULE
  if (leg.route === null) return leg
  return { ...leg, bicycles: find(leg), alternatives: leg.alternatives.map((other) => ({ ...other, bicycles: find(other) })) }
}

/** Walk to the vehicle, ride and, from the station where it is returned, walk on. */
function buildSharedLegs({
  mode,
  from,
  to,
  departureS,
  maxAccessM,
}: {
  mode: SharingMode
  from: Place
  to: Place
  departureS: number
  maxAccessM: number
}): Leg[] | null {
  const { speedMps, maxM } = RIDES[mode]
  const found = findMockRental({ mode, from, to })
  const directM = haversineMetres(from, to)
  if (!found || directM < MIN_TRANSIT_DIRECT_M || directM > maxM) return null
  const { rental, pickUp, dropOff } = found
  const start: Place = { name: pickUp.station?.name ?? '', lat: pickUp.lat, lon: pickUp.lon, stop_id: null, feed_id: null, station_id: pickUp.station?.station_id ?? null, parking: null }
  const end: Place = dropOff
    ? { name: dropOff.name, lat: dropOff.lat, lon: dropOff.lon, stop_id: null, feed_id: null, station_id: dropOff.station_id, parking: null }
    : to
  const access = buildWalkLeg({ from, to: start, departureS })
  if (access.distance_m > maxAccessM) return null
  const path = buildWalkLeg({ from: start, to: end, departureS: toEpochS(access.arrival) })
  const rideS = Math.round(path.distance_m / speedMps)
  const ride: Leg = { ...path, mode, arrival: formatTime(toEpochS(path.departure) + rideS), duration_s: rideS, rental }
  if (!dropOff) return [access, ride]
  const egress = buildWalkLeg({ from: end, to, departureS: toEpochS(ride.arrival) })
  return egress.distance_m > maxAccessM ? null : [access, ride, egress]
}

/** Boarding/alighting stop per pattern: of the places at the ends or nearest to them, transfers as configured. */
function resolveRides({
  template,
  origin,
  destination,
  named,
}: {
  template: MockTemplate
  origin: LatLon
  destination: LatLon
  named: NamedPlaces
}): Ride[] | null {
  const rides = template.patterns.map((patternId, index): Ride => {
    const pattern = MOCK_PATTERNS[patternId]
    const isFirst = index === 0
    const isLast = index === template.patterns.length - 1
    const boardIndex = isFirst ? endStopIndex({ pattern, point: origin, place: named.from }) : stopIndex({ pattern, stopId: template.transfers[index - 1].to })
    const alightIndex = isLast ? endStopIndex({ pattern, point: destination, place: named.to }) : stopIndex({ pattern, stopId: template.transfers[index].from })
    return { pattern, boardIndex, alightIndex }
  })
  const isValid = rides.every((ride) => ride.boardIndex >= 0 && ride.alightIndex >= 0 && ride.boardIndex !== ride.alightIndex)
  return isValid ? rides : null
}

function buildRideLeg({ ride, earliestS, skippedTrips, nowS }: { ride: Ride; earliestS: number; skippedTrips: number; nowS: number }): Leg {
  const { pattern } = ride
  const isForward = ride.boardIndex < ride.alightIndex
  const direction = isForward ? 0 : 1
  const { stops, offsets } = getDirection({ pattern, direction })
  const board = isForward ? ride.boardIndex : pattern.stops.length - 1 - ride.boardIndex
  const alight = isForward ? ride.alightIndex : pattern.stops.length - 1 - ride.alightIndex

  let tripStartS = nextAlignedTime({ pattern, notBeforeS: earliestS - offsets[board] })
  let live = getMockRealtime({ pattern, tripStartS, nowS })
  // The trip before may be late enough to catch, and an early one may have gone.
  const previous = getMockRealtime({ pattern, tripStartS: tripStartS - pattern.headway_s, nowS })
  if (tripStartS - pattern.headway_s + offsets[board] + (previous?.delayS ?? 0) >= earliestS) tripStartS -= pattern.headway_s
  else if (tripStartS + offsets[board] + (live?.delayS ?? 0) < earliestS) tripStartS += pattern.headway_s
  // Canceled trips are not in a plan.
  const isCanceled = () => getMockRealtime({ pattern, tripStartS, nowS })?.state === 'canceled'
  for (let toSkip = skippedTrips; toSkip > 0 || isCanceled(); tripStartS += pattern.headway_s) if (!isCanceled()) toSkip -= 1
  live = getMockRealtime({ pattern, tripStartS, nowS })
  const timeAt = (index: number) => formatTime(tripStartS + offsets[index] + (live?.delayS ?? 0))
  const hasSchedule = live !== null && live.state !== 'added'
  const ridden = stops.slice(board, alight + 1)
  const coordinates = ridden.map(toLonLat)

  return {
    mode: pattern.mode,
    feed_id: pattern.feed_id,
    from: toPlace(stops[board], pattern.feed_id),
    to: toPlace(stops[alight], pattern.feed_id),
    departure: timeAt(board),
    arrival: timeAt(alight),
    duration_s: offsets[alight] - offsets[board],
    distance_m: Math.round(lineLengthMetres(coordinates)),
    route: { ...pattern.route },
    trip_id: getTripId({ pattern, direction, startS: tripStartS }),
    service_date: getServiceDate(tripStartS),
    trip_short_name: null,
    from_index: board,
    to_index: alight,
    headsign: pattern.headsigns[direction],
    intermediate_stops: stops.slice(board + 1, alight).map((stop, i) => ({
      ...stop,
      arrival: timeAt(board + 1 + i),
      departure: timeAt(board + 1 + i),
      // As the alert of the line says.
      is_skipped: live !== null && stop.stop_id === MOCK_CLOSED_STOP_ID,
    })),
    geometry: { type: 'LineString', coordinates },
    realtime_state: live?.state ?? null,
    scheduled_departure: hasSchedule ? formatTime(tripStartS + offsets[board]) : null,
    scheduled_arrival: hasSchedule ? formatTime(tripStartS + offsets[alight]) : null,
    alerts: findMockAlerts({ feedId: pattern.feed_id, routeId: pattern.route.route_id, stopIds: [stops[board].stop_id, stops[alight].stop_id], nowS }),
    rental: null,
    own_vehicle: null,
    bicycles: null,
    alternatives: [],
    tight_change: false,
    steps: [],
  }
}

/** As the core: a change is tight below a part of the time on board, within limits, when the next arrival is much later. */
const TIGHT_CHANGE = { partOfRides: 15, minS: 120, maxS: 300, minLossS: 1800 }
const MAX_ALTERNATIVES = 3
/** How far from the shown departure other ones are looked for. */
const ALTERNATIVES_SPAN_S = 7200

/** Marks the tight changes and, with `isListed`, adds the other departures of each ride. */
function addOtherDepartures({
  itinerary,
  bounds,
  isListed,
  nowS,
}: {
  itinerary: Itinerary
  bounds: { fromS: number; untilS: number }
  isListed: boolean
  nowS: number
}): Itinerary {
  const rides = itinerary.legs.filter((leg) => leg.route !== null)
  const onBoardS = rides.reduce((sum, ride) => sum + ride.duration_s, 0)
  const tightS = Math.min(Math.max(onBoardS / TIGHT_CHANGE.partOfRides, TIGHT_CHANGE.minS), TIGHT_CHANGE.maxS)
  const sumDurations = (legs: Leg[]) => legs.reduce((sum, leg) => sum + leg.duration_s, 0)
  const legs = itinerary.legs.map((leg, index) => {
    if (leg.route === null) return leg
    const rideIndex = rides.indexOf(leg)
    const [previous, next] = [rides[rideIndex - 1], rides[rideIndex + 1]]
    const before = itinerary.legs.slice(previous ? itinerary.legs.indexOf(previous) + 1 : 0, index)
    const after = itinerary.legs.slice(index + 1, next ? itinerary.legs.indexOf(next) : undefined)
    const readyS = (previous ? toEpochS(previous.arrival) : bounds.fromS) + sumDurations(before)
    const limitS = (next ? toEpochS(next.departure) : bounds.untilS) - sumDurations(after)

    const departureS = toEpochS(leg.departure)
    const others = listOtherTrips({ leg, nowS }).filter((other) => toEpochS(other.departure) >= readyS)
    const [following] = others.filter((other) => toEpochS(other.departure) > departureS).sort((a, b) => Date.parse(a.arrival) - Date.parse(b.arrival))
    const isLossLarge = !following || toEpochS(following.arrival) - toEpochS(leg.arrival) > TIGHT_CHANGE.minLossS
    const tight_change = previous !== undefined && departureS - readyS < tightS && isLossLarge
    if (!isListed) return { ...leg, tight_change }

    const distance = (other: LegAlternative) => Math.abs(toEpochS(other.departure) - departureS)
    const listed = others
      .filter((other) => toEpochS(other.arrival) <= limitS)
      .sort((a, b) => distance(a) - distance(b))
      .slice(0, MAX_ALTERNATIVES)
    if (following && !listed.includes(following)) listed.push({ ...following, keeps_connections: toEpochS(following.arrival) <= limitS })
    return { ...leg, tight_change, alternatives: listed.sort((a, b) => Date.parse(a.departure) - Date.parse(b.departure)) }
  })
  return { ...itinerary, legs }
}

/** The trips of any line of the feed from the first to the last stop of `leg`, but for its own. */
function listOtherTrips({ leg, nowS }: { leg: Leg; nowS: number }): LegAlternative[] {
  const departureS = toEpochS(leg.departure)
  const patterns = Object.values(MOCK_PATTERNS).filter((pattern) => pattern.feed_id === leg.feed_id)
  return patterns.flatMap((pattern) => {
    const board = stopIndex({ pattern, stopId: leg.from.stop_id ?? '' })
    const alight = stopIndex({ pattern, stopId: leg.to.stop_id ?? '' })
    if (board < 0 || alight < 0) return []
    const direction = board < alight ? 0 : 1
    const toTripIndex = (index: number) => (direction === 0 ? index : pattern.stops.length - 1 - index)
    const rideS = pattern.hops_s.slice(Math.min(board, alight), Math.max(board, alight)).reduce((sum, hop) => sum + hop, 0)
    return listDepartures({ pattern, direction, stopId: pattern.stops[board].stop_id, fromS: departureS - ALTERNATIVES_SPAN_S, untilS: departureS + ALTERNATIVES_SPAN_S, nowS })
      .filter((trip) => trip.trip_id !== leg.trip_id && trip.realtime_state !== 'canceled')
      .map(
        ({ trip_id, headsign, departure, scheduled_departure, realtime_state }): LegAlternative => ({
          mode: pattern.mode,
          feed_id: pattern.feed_id,
          from: leg.from,
          to: leg.to,
          departure,
          arrival: formatTime(toEpochS(departure) + rideS),
          route: { ...pattern.route },
          trip_id,
          service_date: getServiceDate(Number(trip_id.split('_').at(-1))),
          trip_short_name: null,
          from_index: toTripIndex(board),
          to_index: toTripIndex(alight),
          headsign,
          realtime_state,
          scheduled_departure: realtime_state && scheduled_departure,
          scheduled_arrival: realtime_state && scheduled_departure && formatTime(toEpochS(scheduled_departure) + rideS),
          keeps_connections: true,
          bicycles: null,
        }),
      )
  })
}

/** Predictions cover the trips under way and those of the next hour and a half. */
const REALTIME_PAST_S = 7200
const REALTIME_AHEAD_S = 5400
/** The largest delay of `mock-network.ts`, rounded up. */
const REALTIME_MAX_DELAY_S = 900

/** Real-time data of one trip. */
function getMockRealtime({ pattern, tripStartS, nowS }: { pattern: MockPattern; tripStartS: number; nowS: number }) {
  if (!pattern.realtime || tripStartS < nowS - REALTIME_PAST_S || tripStartS > nowS + REALTIME_AHEAD_S) return null
  const value = pattern.realtime[Math.floor(tripStartS / pattern.headway_s) % pattern.realtime.length]
  if (typeof value !== 'number') return { state: value, delayS: 0 }
  return { state: 'updated' as const, delayS: value }
}

function findMockAlerts({ feedId, routeId, stopIds, nowS }: { feedId: string; routeId: string | null; stopIds: string[]; nowS: number }): Alert[] {
  return MOCK_ALERTS.filter(
    (alert) => alert.feed_id === feedId && ((routeId !== null && alert.route_ids.includes(routeId)) || alert.stop_ids.some((id) => stopIds.includes(id))),
  ).map(({ route_ids: _routes, stop_ids: _stops, since_s, until_s, ...alert }) => ({
    ...alert,
    starts_at: since_s === null ? null : formatTime(nowS - since_s),
    ends_at: until_s === null ? null : formatTime(nowS + until_s),
  }))
}

/** First trip start `>= notBeforeS` on the pattern's local-clock grid. */
function nextAlignedTime({ pattern, notBeforeS }: { pattern: MockPattern; notBeforeS: number }) {
  const offsetS = getZoneOffsetMinutes({ epochMs: notBeforeS * 1000, timeZone: MOCK_TIME_ZONE }) * 60
  const localS = notBeforeS + offsetS
  const k = Math.ceil((localS - pattern.phase_s) / pattern.headway_s)
  return k * pattern.headway_s + pattern.phase_s - offsetS
}

function buildWalkLeg({ from, to, departureS, walkMps = DEFAULT_WALK_SPEED_MPS }: { from: Place; to: Place; departureS: number; walkMps?: number }): Leg {
  const coordinates = walkPath({ from, to })
  const distance = Math.round(lineLengthMetres(coordinates))
  const duration = Math.round(distance / walkMps)
  return {
    mode: 'walk',
    feed_id: null,
    from,
    to,
    departure: formatTime(departureS),
    arrival: formatTime(departureS + duration),
    duration_s: duration,
    distance_m: distance,
    route: null,
    trip_id: null,
    service_date: null,
    trip_short_name: null,
    from_index: null,
    to_index: null,
    headsign: null,
    intermediate_stops: [],
    geometry: { type: 'LineString', coordinates },
    realtime_state: null,
    scheduled_departure: null,
    scheduled_arrival: null,
    alerts: [],
    rental: null,
    own_vehicle: null,
    bicycles: null,
    alternatives: [],
    tight_change: false,
    steps: [],
  }
}

/** The two corners of `walkPath`, in streets with names of fantasy. */
function addSteps(leg: Leg): Leg {
  if (leg.mode !== 'walk' && (!leg.own_vehicle || leg.mode === 'car')) return leg
  const { coordinates } = leg.geometry
  const isNorth = leg.to.lat > leg.from.lat
  const isEast = leg.to.lon > leg.from.lon
  const isFirstRight = isNorth === isEast
  const starts: Pick<WalkStep, 'maneuver' | 'direction' | 'name' | 'start_index'>[] = [
    { maneuver: 'depart', direction: null, name: 'Via Prima', start_index: 0 },
    ...(coordinates.length < 4
      ? []
      : [
          { maneuver: 'turn' as const, direction: isFirstRight ? ('right' as const) : ('left' as const), name: 'Via Seconda', start_index: 1 },
          { maneuver: 'turn' as const, direction: isFirstRight ? ('left' as const) : ('right' as const), name: 'Via Terza', start_index: 2 },
        ]),
    { maneuver: 'arrive', direction: 'straight', name: null, start_index: coordinates.length - 1 },
  ]
  const steps = starts.map((start, index): WalkStep => {
    const end = starts[index + 1]?.start_index ?? start.start_index
    return { ...start, distance_m: Math.round(lineLengthMetres(coordinates.slice(start.start_index, end + 1))), is_alongside: false, crossed_street: null, has_traffic_lights: false }
  })
  return { ...leg, steps }
}

/** Street-like staircase between two points (the mock has no street graph). */
function walkPath({ from, to }: { from: LatLon; to: LatLon }): [number, number][] {
  if (haversineMetres(from, to) < 30) return [toLonLat(from), toLonLat(to)]
  const midLat = (from.lat + to.lat) / 2
  return [toLonLat(from), [from.lon, midLat], [to.lon, midLat], toLonLat(to)]
}

function toItinerary(legs: Leg[], vehicle_use: VehicleUse | null = null): Itinerary {
  const departure = legs[0].departure
  const arrival = legs[legs.length - 1].arrival
  const transitLegs = legs.filter((leg) => leg.route !== null).length
  return {
    departure,
    arrival,
    duration_s: (Date.parse(arrival) - Date.parse(departure)) / 1000,
    transfers: Math.max(0, transitLegs - 1),
    walk_distance_m: legs.filter((leg) => leg.mode === 'walk').reduce((sum, leg) => sum + leg.distance_m, 0),
    vehicle_use,
    legs,
  }
}

function sortItineraries(itineraries: Itinerary[]) {
  return [...itineraries].sort(
    (a, b) => Date.parse(a.arrival) - Date.parse(b.arrival) || a.transfers - b.transfers || Date.parse(a.departure) - Date.parse(b.departure),
  )
}

function endStopIndex({ pattern, point, place }: { pattern: MockPattern; point: LatLon; place: StopRef | undefined }) {
  const ofPlace = pattern.stops.findIndex((stop) => isOfPlace({ stop, place }))
  if (ofPlace >= 0) return ofPlace
  let best = -1
  let bestDistance = Infinity
  for (const [index, stop] of pattern.stops.entries()) {
    const distance = haversineMetres(stop, point)
    if (distance >= bestDistance) continue
    best = index
    bestDistance = distance
  }
  return best
}

function stopIndex({ pattern, stopId }: { pattern: MockPattern; stopId: string }) {
  return pattern.stops.findIndex((stop) => stop.stop_id === stopId)
}

function toPlace(stop: MockStop, feedId: string): Place {
  return { name: stop.name, lat: stop.lat, lon: stop.lon, stop_id: stop.stop_id, feed_id: feedId, station_id: null, parking: null }
}

function toEpochS(dateTime: string) {
  return Date.parse(dateTime) / 1000
}

function formatTime(epochS: number) {
  return formatRfc3339({ epochMs: epochS * 1000, timeZone: MOCK_TIME_ZONE })
}

function isLatLon(value: unknown): value is LatLon {
  if (typeof value !== 'object' || value === null) return false
  const { lat, lon } = value as Partial<LatLon>
  return typeof lat === 'number' && typeof lon === 'number' && Math.abs(lat) <= 90 && Math.abs(lon) <= 180
}

function invalidRequest(message: string) {
  return createApiError({ code: 'invalid_request', message })
}

function outsideCoverage(message: string) {
  return createApiError({ code: 'outside_coverage', message })
}
