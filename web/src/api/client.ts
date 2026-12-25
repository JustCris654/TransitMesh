import { Code, ConnectError, createClient, type Transport } from '@connectrpc/connect'
import { createGrpcWebTransport } from '@connectrpc/connect-web'
import { readApiConfig, type ApiConfig } from './config.ts'
import type {
  Alert,
  AlertEffect,
  Bbox,
  Direction,
  FeedSummary,
  GraphPlanStatus,
  GraphRole,
  GraphTiming,
  InfoResponse,
  Itinerary,
  LatLon,
  Leg,
  LegAlternative,
  LegRoute,
  Maneuver,
  MapStop,
  Mode,
  OwnVehicle,
  OwnVehicleMode,
  Parking,
  ParkingKind,
  Place,
  PlanRequest,
  PlanResponse,
  PlanWarning,
  RealtimeState,
  RefreshRequest,
  RentalVehicle,
  RideUpdate,
  SharingArea,
  SharingMode,
  SharingSystem,
  StopDeparture,
  StopPlace,
  StopRef,
  StopTimetable,
  StopsResponse,
  TransitMode,
  TransitRoute,
  TripDetail,
  VehiclePosition,
  VehicleUse,
  WalkStep,
  WarningCode,
} from './contract.ts'
import { createApiError, isErrorCode, type ClientErrorCode } from './errors.ts'
import * as common from './gen/transitmesh/v1/common_pb.ts'
import { MobilityService, type StopDeparture as WireDeparture } from './gen/transitmesh/v1/mobility_pb.ts'
import * as planner from './gen/transitmesh/v1/planner_pb.ts'
import * as realtime from './gen/transitmesh/v1/realtime_pb.ts'
import * as sharing from './gen/transitmesh/v1/sharing_pb.ts'
import { decodePolyline } from '../lib/geo.ts'

export interface ApiClient {
  config: ApiConfig
  /** `PlannerService.GetInfo` */
  fetchInfo: (options?: { signal?: AbortSignal }) => Promise<InfoResponse>
  /** `PlannerService.Plan` */
  fetchPlan: (options: { request: PlanRequest; signal?: AbortSignal }) => Promise<PlanResponse>
  /** `PlannerService.RefreshItinerary`: the rides in the order of the request; `not_found` when the core has no such call. */
  refreshItinerary: (options: { request: RefreshRequest; signal?: AbortSignal }) => Promise<RideUpdate[]>
  /** Every stop of the loaded graphs inside `bbox`: all pages of `MobilityService.ListStopsInBbox`. */
  fetchStops: (options: { bbox: Bbox; signal?: AbortSignal }) => Promise<StopsResponse>
  /** `MobilityService.SearchStops`: the best places first; `not_found` when the core has no such call. */
  searchStops: (options: { query: string; near: LatLon | null; limit: number; signal?: AbortSignal }) => Promise<StopPlace[]>
  /** `MobilityService.GetStop`: the departures of one service day (`YYYY-MM-DD`). */
  fetchStopTimetable: (options: { feedId: string; stopId: string; date: string; signal?: AbortSignal }) => Promise<StopTimetable>
  /** `MobilityService.ListDepartures`: upcoming departures of all the stops of a place. */
  fetchPlaceTimetable: (options: { stops: StopRef[]; count: number; signal?: AbortSignal }) => Promise<StopTimetable>
  /** `MobilityService.GetTrip` on one service day; `not_found` when the trip does not run on it. */
  fetchTrip: (options: { feedId: string; tripId: string; date: string; signal?: AbortSignal }) => Promise<TripDetail>
  /** `SharingService.ListSharingSystems`; `not_found` when the core has no such service. */
  fetchSharingSystems: (options?: { signal?: AbortSignal }) => Promise<SharingSystem[]>
  /** All pages of `SharingService.ListSharingVehicles` and `ListSharingStations`. */
  fetchSharingArea: (options: { bbox: Bbox; signal?: AbortSignal }) => Promise<SharingArea>
  /** `RealtimeService.ListVehiclePositions` of an area or of a route; `not_found` when the core has no such service. */
  fetchVehiclePositions: (options: VehicleFilter & { signal?: AbortSignal }) => Promise<VehiclePosition[]>
  /** Every route of a feed: all pages of `MobilityService.ListRoutes`. */
  fetchRoutes: (options: { feedId: string; signal?: AbortSignal }) => Promise<TransitRoute[]>
}

export type VehicleFilter = { bbox: Bbox } | { feedId: string; routeId: string }

/** The largest pages the contract allows. */
const PLACES_PAGE_SIZE = 5000
const ROUTES_PAGE_SIZE = 1000

/**
 * Core API client (gRPC-web), the only module that knows the wire format: the
 * rest of the app uses the types in `./contract.ts`. With
 * `config.isMockEnabled` the calls are answered by the fixture in `./mock/`
 * (loaded lazily, so it stays out of the real bundle path).
 */
export function createApiClient({
  config,
  transport = createGrpcWebTransport({ baseUrl: config.baseUrl }),
}: {
  config: ApiConfig
  transport?: Transport
}): ApiClient {
  const plannerClient = createClient(planner.PlannerService, transport)
  const mobilityClient = createClient(MobilityService, transport)
  const realtimeClient = createClient(realtime.RealtimeService, transport)
  const sharingClient = createClient(sharing.SharingService, transport)

  /** The mock, after the time that an answer takes. */
  async function loadMock(signal: AbortSignal | undefined, ms = Math.min(config.mockLatencyMs, 150)) {
    const mock = await import('./mock/mock-core.ts')
    await wait({ ms, signal })
    return mock
  }

  async function fetchInfo({ signal }: { signal?: AbortSignal } = {}) {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockInfo()
    return toInfoResponse(await call({ request: plannerClient.getInfo({}, { signal }), signal }))
  }

  async function fetchPlan({ request, signal }: { request: PlanRequest; signal?: AbortSignal }) {
    if (config.isMockEnabled) {
      const mock = await loadMock(signal, config.mockLatencyMs)
      return mock.buildMockPlan({ request, nowMs: Date.now(), latencyMs: config.mockLatencyMs })
    }
    const message = {
      from: request.from,
      to: request.to,
      fromPlace: request.from_place && toStopRef(request.from_place),
      toPlace: request.to_place && toStopRef(request.to_place),
      departure: request.departure,
      arriveBy: request.arrive_by,
      maxItineraries: request.max_itineraries,
      searchWindowS: request.search_window_s,
      maxAccessM: request.max_access_m,
      sharingModes: request.sharing_modes?.map((mode) => MODES_ON_WIRE[mode]),
      maxTransfers: request.max_transfers,
      avoidModes: request.avoid_modes?.map((mode) => MODES_ON_WIRE[mode]),
      walkSpeedMps: request.walk_speed_mps,
      legAlternatives: request.leg_alternatives,
      walkSteps: request.walk_steps,
      onBoard: request.on_board && {
        feedId: request.on_board.feed_id,
        tripId: request.on_board.trip_id,
        serviceDate: request.on_board.service_date,
        nextIndex: request.on_board.next_index,
      },
      ownVehicle: request.own_vehicle && toOwnVehicle(request.own_vehicle),
    }
    return toPlanResponse(await call({ request: plannerClient.plan(message, { signal }), signal }))
  }

  async function refreshItinerary({ request, signal }: { request: RefreshRequest; signal?: AbortSignal }) {
    // The fixture answers like a core without this call.
    if (config.isMockEnabled) throw createApiError({ code: 'not_found', message: 'the mock has no RefreshItinerary' })
    const message = {
      rides: request.rides.map((ride) => ({
        feedId: ride.feed_id,
        tripId: ride.trip_id,
        serviceDate: ride.service_date,
        fromIndex: ride.from_index,
        toIndex: ride.to_index,
        walkAfterS: ride.walk_after_s,
        fromStopId: ride.from_stop_id ?? undefined,
        toStopId: ride.to_stop_id ?? undefined,
      })),
      to: request.to,
      toPlace: request.to_place && toStopRef(request.to_place),
      readyAt: request.ready_at ?? undefined,
      alternatives: request.alternatives,
      avoidModes: request.avoid_modes?.map((mode) => MODES_ON_WIRE[mode]),
      walkSpeedMps: request.walk_speed_mps,
    }
    const { rides } = await call({ request: plannerClient.refreshItinerary(message, { signal }), signal })
    return request.rides.map(({ feed_id, trip_id, service_date }, index) => {
      const update = toRideUpdate(required(rides[index], 'ride'))
      return { feed_id, trip_id, service_date, ...update, alternatives: request.alternatives ? update.alternatives : null }
    })
  }

  async function fetchStops({ bbox, signal }: { bbox: Bbox; signal?: AbortSignal }) {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockStops({ bbox })
    const stops = await fetchPages(signal, async (pageToken) => {
      const message = { bbox: toBoundingBox(bbox), pageSize: PLACES_PAGE_SIZE, pageToken }
      const page = await mobilityClient.listStopsInBbox(message, { signal })
      return { items: page.stops, nextPageToken: page.nextPageToken }
    })
    return { stops: stops.map(toMapStop) }
  }

  async function searchStops({ query, near, limit, signal }: { query: string; near: LatLon | null; limit: number; signal?: AbortSignal }) {
    if (config.isMockEnabled) return (await loadMock(signal)).searchMockStops({ query, near, limit })
    const { places } = await call({ request: mobilityClient.searchStops({ query, near: near ?? undefined, limit }, { signal }), signal })
    return places.map(({ name, position, locality, modes, stops }): StopPlace => {
      const { lat, lon } = required(position, 'position')
      return { name, locality: locality ?? null, lat, lon, modes: modes.map((mode) => MODES[mode]), stops: stops.map(toMapStop) }
    })
  }

  async function fetchStopTimetable({ feedId, stopId, date, signal }: { feedId: string; stopId: string; date: string; signal?: AbortSignal }) {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockStopTimetable({ feedId, stopId, date, nowMs: Date.now() })
    const answer = await call({ request: mobilityClient.getStop({ feedId, stopId, date }, { signal }), signal })
    const routes = new Map(answer.routes.map((route) => [route.routeId, toTransitRoute(route)]))
    return {
      departures: answer.departures.map((departure) => toDeparture(departure, feedId, routes.get(departure.routeId))),
      alerts: answer.alerts.map(toAlert),
    }
  }

  async function fetchPlaceTimetable({ stops, count, signal }: { stops: StopRef[]; count: number; signal?: AbortSignal }): Promise<StopTimetable> {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockPlaceTimetable({ stops, count, nowMs: Date.now() })
    // Keep a place together for the core's train deduplication, up to the RPC limit.
    const batches = []
    for (let i = 0; i < stops.length; i += 200) {
      const request = mobilityClient.listDepartures({ stops: stops.slice(i, i + 200).map(toStopRef), windowS: 86_400, maxPerLine: count }, { signal })
      batches.push(call({ request, signal }))
    }
    const answers = await Promise.all(batches)
    const departures = answers.flatMap((answer) => {
      const routes = new Map(answer.routes.map((route) => [`${route.feedId}\0${route.routeId}`, toTransitRoute(route)]))
      return answer.stops.flatMap((group) => {
        const { feedId } = required(group.stop, 'stop')
        return group.departures.map((ride) => toDeparture(ride, feedId, routes.get(`${feedId}\0${ride.routeId}`)))
      })
    })
    return {
      departures: departures.sort((a, b) => Date.parse(a.departure) - Date.parse(b.departure)).slice(0, count),
      alerts: answers.flatMap((answer) => answer.alerts.map(toAlert)),
      incomplete: answers.some((answer) => answer.warnings.length > 0),
    }
  }

  async function fetchTrip({ feedId, tripId, date, signal }: { feedId: string; tripId: string; date: string; signal?: AbortSignal }): Promise<TripDetail> {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockTrip({ feedId, tripId, date, nowMs: Date.now() })
    const answer = await call({ request: mobilityClient.getTrip({ feedId, tripId, date }, { signal }), signal })
    const trip = required(answer.trip, 'trip')
    return {
      feed_id: feedId,
      trip_id: tripId,
      service_date: date,
      headsign: trip.headsign ?? null,
      short_name: trip.shortName ?? null,
      realtime_state: REALTIME_STATES[answer.realtimeState] ?? null,
      stops: answer.stopTimes.map(({ stop, arrival, departure, realtimeState }) => {
        const { stopId, name, lat, lon } = required(stop, 'stop')
        return {
          stop_id: stopId,
          name,
          lat,
          lon,
          arrival: required(arrival, 'arrival'),
          departure: required(departure, 'departure'),
          is_skipped: realtimeState === common.RealtimeState.CANCELED,
          realtime_state: REALTIME_STATES[realtimeState] ?? null,
        }
      }),
      geometry: { type: 'LineString', coordinates: decodePolyline(required(answer.geometry, 'geometry').points) },
    }
  }

  async function fetchSharingArea({ bbox, signal }: { bbox: Bbox; signal?: AbortSignal }) {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockSharingArea({ bbox })
    const toMessage = (pageToken: string) => ({ bbox: toBoundingBox(bbox), pageSize: PLACES_PAGE_SIZE, pageToken })
    const [vehicles, stations] = await Promise.all([
      fetchPages(signal, async (pageToken) => {
        const page = await sharingClient.listSharingVehicles(toMessage(pageToken), { signal })
        return { items: page.vehicles, nextPageToken: page.nextPageToken }
      }),
      fetchPages(signal, async (pageToken) => {
        const page = await sharingClient.listSharingStations(toMessage(pageToken), { signal })
        return { items: page.stations, nextPageToken: page.nextPageToken }
      }),
    ])
    return {
      vehicles: vehicles.map(({ lat, lon, rental }) => ({ lat, lon, rental: toRentalVehicle(required(rental, 'rental')) })),
      stations: stations.map((station) => ({
        system_id: station.systemId,
        station_id: station.stationId,
        name: station.name,
        lat: station.lat,
        lon: station.lon,
        vehicles: station.vehicles.map(({ mode, count }) => ({ mode: MODES[mode] as SharingMode, count })),
        free_docks: station.freeDocks ?? null,
        is_renting: station.isRenting,
        is_returning: station.isReturning,
      })),
    }
  }

  async function fetchVehiclePositions({ signal, ...filter }: VehicleFilter & { signal?: AbortSignal }) {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockVehiclePositions({ filter, nowMs: Date.now() })
    const wanted = 'bbox' in filter ? { bbox: toBoundingBox(filter.bbox) } : filter
    const vehicles = await fetchPages(signal, async (pageToken) => {
      const page = await realtimeClient.listVehiclePositions({ ...wanted, pageSize: PLACES_PAGE_SIZE, pageToken }, { signal })
      return { items: page.vehicles, nextPageToken: page.nextPageToken }
    })
    return vehicles.map(toVehiclePosition)
  }

  async function fetchRoutes({ feedId, signal }: { feedId: string; signal?: AbortSignal }) {
    if (config.isMockEnabled) return (await import('./mock/mock-core.ts')).buildMockRoutes({ feedId })
    const routes = await fetchPages(signal, async (pageToken) => {
      const page = await mobilityClient.listRoutes({ feedId, pageSize: ROUTES_PAGE_SIZE, pageToken }, { signal })
      return { items: page.routes, nextPageToken: page.nextPageToken }
    })
    return routes.map(toTransitRoute)
  }

  async function fetchSharingSystems({ signal }: { signal?: AbortSignal } = {}) {
    if (config.isMockEnabled) return (await loadMock(signal)).buildMockSharingSystems({ nowMs: Date.now() })
    const { systems } = await call({ request: sharingClient.listSharingSystems({}, { signal }), signal })
    return systems.map(
      ({ systemId, name, modes, licence, updatedAt }): SharingSystem => ({
        system_id: systemId,
        name,
        modes: modes.map((mode) => MODES[mode] as SharingMode),
        licence: licence ? { name: licence.name, url: licence.url, attribution: licence.attribution } : null,
        updated_at: updatedAt ?? null,
      }),
    )
  }

  return { config, fetchInfo, fetchPlan, refreshItinerary, fetchStops, searchStops, fetchStopTimetable, fetchPlaceTimetable, fetchTrip, fetchSharingSystems, fetchSharingArea, fetchVehiclePositions, fetchRoutes }
}

export const apiClient = createApiClient({ config: readApiConfig(import.meta.env) })

/** Reads a paginated list to its end. */
async function fetchPages<T>(signal: AbortSignal | undefined, fetchPage: (pageToken: string) => Promise<{ items: T[]; nextPageToken: string }>) {
  const all: T[] = []
  let pageToken = ''
  do {
    const page = await call({ request: fetchPage(pageToken), signal })
    all.push(...page.items)
    pageToken = page.nextPageToken
  } while (pageToken)
  return all
}

/** Awaits a call and turns its failure into an `ApiError`, or an `AbortError` once `signal` is aborted. */
async function call<T>({ request, signal }: { request: Promise<T>; signal?: AbortSignal }): Promise<T> {
  try {
    return await request
  } catch (error) {
    if (signal?.aborted) throw new DOMException('Aborted', 'AbortError')
    const failure = ConnectError.from(error)
    throw createApiError({ code: toErrorCode(failure), message: failure.rawMessage })
  }
}

function toErrorCode({ code, metadata, cause, rawMessage }: ConnectError): ClientErrorCode {
  const contractCode = metadata.get('tm-error-code')
  if (isErrorCode(contractCode)) return contractCode
  // `fetch` reports a network failure as a TypeError. Unavailable without a
  // contract code is an HTTP 429 or 502 to 504 of a proxy in front of the core,
  // and an HTTP 404 comes from a proxy too: a core answers with a gRPC status.
  if (cause instanceof TypeError || code === Code.Unavailable || rawMessage === 'HTTP 404') return 'network'
  if (/^HTTP 5\d\d$/.test(rawMessage)) return 'internal'
  // The core has no such service. The rest is not an answer of the core.
  return code === Code.Unimplemented ? 'not_found' : 'bad_response'
}

export function isAbortError(error: unknown) {
  return error instanceof DOMException && error.name === 'AbortError'
}

const MODES: Record<number, Mode> = {
  [common.Mode.WALK]: 'walk',
  [common.Mode.BUS]: 'bus',
  [common.Mode.TRAM]: 'tram',
  [common.Mode.RAIL]: 'rail',
  [common.Mode.FERRY]: 'ferry',
  [common.Mode.BICYCLE]: 'bicycle',
  [common.Mode.SCOOTER]: 'scooter',
  [common.Mode.MOPED]: 'moped',
  [common.Mode.CAR]: 'car',
}

const MODES_ON_WIRE: Record<TransitMode | SharingMode, common.Mode> = {
  bus: common.Mode.BUS,
  tram: common.Mode.TRAM,
  rail: common.Mode.RAIL,
  ferry: common.Mode.FERRY,
  bicycle: common.Mode.BICYCLE,
  scooter: common.Mode.SCOOTER,
  moped: common.Mode.MOPED,
  car: common.Mode.CAR,
}

const VEHICLE_USES: Record<number, VehicleUse> = {
  [planner.OwnVehicle_Use.WHOLE_WAY]: 'whole_way',
  [planner.OwnVehicle_Use.PARK]: 'park',
  [planner.OwnVehicle_Use.ON_BOARD]: 'on_board',
}

const VEHICLE_USES_ON_WIRE: Record<VehicleUse, planner.OwnVehicle_Use> = {
  whole_way: planner.OwnVehicle_Use.WHOLE_WAY,
  park: planner.OwnVehicle_Use.PARK,
  on_board: planner.OwnVehicle_Use.ON_BOARD,
}

const PARKING_KINDS: Record<number, ParkingKind> = {
  [planner.Parking_Kind.BICYCLE_PARKING]: 'bicycle_parking',
  [planner.Parking_Kind.PARK_AND_RIDE]: 'park_and_ride',
  [planner.Parking_Kind.CAR_PARK]: 'car_park',
  [planner.Parking_Kind.NONE_KNOWN]: 'none_known',
}

const REALTIME_STATES: Record<number, RealtimeState> = {
  [common.RealtimeState.UPDATED]: 'updated',
  [common.RealtimeState.CANCELED]: 'canceled',
  [common.RealtimeState.ADDED]: 'added',
}

const ALERT_EFFECTS: Record<number, AlertEffect> = {
  [realtime.Alert_Effect.NO_SERVICE]: 'no_service',
  [realtime.Alert_Effect.REDUCED_SERVICE]: 'reduced_service',
  [realtime.Alert_Effect.SIGNIFICANT_DELAYS]: 'significant_delays',
  [realtime.Alert_Effect.DETOUR]: 'detour',
  [realtime.Alert_Effect.ADDITIONAL_SERVICE]: 'additional_service',
  [realtime.Alert_Effect.MODIFIED_SERVICE]: 'modified_service',
  [realtime.Alert_Effect.STOP_MOVED]: 'stop_moved',
}

const WARNING_CODES: Record<number, WarningCode> = {
  [planner.PlanWarning_Code.GRAPH_UNAVAILABLE]: 'graph_unavailable',
  [planner.PlanWarning_Code.GRAPH_OUT_OF_RANGE]: 'graph_out_of_range',
}

const GRAPH_ROLES: Record<number, GraphRole> = {
  [planner.GraphTiming_Role.ENDPOINT]: 'endpoint',
  [planner.GraphTiming_Role.BRIDGE]: 'bridge',
}

const GRAPH_STATUSES: Record<number, GraphPlanStatus> = {
  [planner.GraphTiming_Status.USED]: 'used',
  [planner.GraphTiming_Status.NO_SERVICE]: 'no_service',
  [planner.GraphTiming_Status.OUT_OF_RANGE]: 'out_of_range',
  [planner.GraphTiming_Status.FAILED]: 'failed',
}

const MANEUVERS: Record<number, Maneuver> = {
  [planner.WalkStep_Maneuver.DEPART]: 'depart',
  [planner.WalkStep_Maneuver.TURN]: 'turn',
  [planner.WalkStep_Maneuver.CONTINUE]: 'continue',
  [planner.WalkStep_Maneuver.CROSS]: 'cross',
  [planner.WalkStep_Maneuver.ROUNDABOUT]: 'roundabout',
  [planner.WalkStep_Maneuver.STAIRS]: 'stairs',
  [planner.WalkStep_Maneuver.ELEVATOR]: 'elevator',
  [planner.WalkStep_Maneuver.BRIDGE]: 'bridge',
  [planner.WalkStep_Maneuver.UNDERPASS]: 'underpass',
  [planner.WalkStep_Maneuver.ARRIVE]: 'arrive',
}

const DIRECTIONS: Record<number, Direction> = {
  [planner.WalkStep_Direction.STRAIGHT]: 'straight',
  [planner.WalkStep_Direction.SLIGHT_LEFT]: 'slight_left',
  [planner.WalkStep_Direction.LEFT]: 'left',
  [planner.WalkStep_Direction.SHARP_LEFT]: 'sharp_left',
  [planner.WalkStep_Direction.SLIGHT_RIGHT]: 'slight_right',
  [planner.WalkStep_Direction.RIGHT]: 'right',
  [planner.WalkStep_Direction.SHARP_RIGHT]: 'sharp_right',
}

const RIDE_STATES: Record<number, RideUpdate['state']> = {
  [planner.RideUpdate_State.SCHEDULED]: 'scheduled',
  [planner.RideUpdate_State.LIVE]: 'live',
  [planner.RideUpdate_State.CANCELED]: 'canceled',
  [planner.RideUpdate_State.UNKNOWN]: 'unknown',
}

const VERDICTS: Record<number, 'safe' | 'tight' | 'lost'> = {
  [planner.Change_Verdict.SAFE]: 'safe',
  [planner.Change_Verdict.TIGHT]: 'tight',
  [planner.Change_Verdict.LOST]: 'lost',
}

/** Protobuf has no required fields: a message the contract always sets can still be missing. */
function required<T>(message: T | undefined, name: string): T {
  if (message === undefined) throw createApiError({ code: 'bad_response', message: `missing ${name}` })
  return message
}

function toInfoResponse(info: planner.GetInfoResponse): InfoResponse {
  return {
    bbox: toBbox(required(info.bbox, 'bbox')),
    timezone: info.timezone,
    feeds: info.feeds.map(toFeedSummary),
    attributions: info.attributions,
    unavailable_graphs: info.unavailableFeeds,
    own_vehicles: info.ownVehicles.map(({ mode, uses }) => ({ mode: MODES[mode] as OwnVehicleMode, uses: uses.flatMap((use) => VEHICLE_USES[use] ?? []) })),
  }
}

function toFeedSummary(feed: planner.Feed): FeedSummary {
  const { name, url, attribution } = required(feed.licence, 'licence')
  return {
    feed_id: feed.feedId,
    name: feed.name,
    valid_from: feed.validFrom,
    valid_to: feed.validTo,
    licence: { name, url, attribution },
    bbox: feed.bbox ? toBbox(feed.bbox) : null,
    stop_count: feed.stopCount,
    modes: feed.modes.map((mode) => MODES[mode]),
    connected_feeds: feed.connectedFeeds,
    bicycles: feed.bicycles,
  }
}

function toBbox({ minLon, minLat, maxLon, maxLat }: common.BoundingBox): Bbox {
  return [minLon, minLat, maxLon, maxLat]
}

function toMapStop({ stopId, name, lat, lon, feedId }: common.Stop): MapStop {
  return { stop_id: stopId, name, lat, lon, feed_id: feedId }
}

function toStopRef({ feed_id, stop_id }: StopRef) {
  return { feedId: feed_id, stopId: stop_id }
}

function toOwnVehicle({ mode, uses, parked_at, parking_id, max_ride_s }: OwnVehicle) {
  return {
    mode: MODES_ON_WIRE[mode],
    uses: uses.map((use) => VEHICLE_USES_ON_WIRE[use]),
    parkedAt: parked_at,
    parkingId: parking_id,
    maxRideS: max_ride_s,
  }
}

function toBoundingBox([minLon, minLat, maxLon, maxLat]: Bbox) {
  return { minLon, minLat, maxLon, maxLat }
}

function toPlanResponse(plan: planner.PlanResponse): PlanResponse {
  const timing = required(plan.timing, 'timing')
  return {
    itineraries: plan.itineraries.map(toItinerary),
    timing: {
      total_ms: timing.totalMs,
      graph_ms: timing.graphMs,
      graph_calls: timing.graphCalls,
      graph_wall_ms: timing.graphWallMs,
      rounds: timing.rounds,
      graphs: timing.graphs.map(toGraphTiming),
    },
    warnings: plan.warnings.map(
      ({ code, feedId, message }): PlanWarning => ({ code: WARNING_CODES[code], graph_id: feedId ?? null, message }),
    ),
  }
}

function toGraphTiming({ feedId, role, status, calls, ms }: planner.GraphTiming): GraphTiming {
  return { graph_id: feedId, role: GRAPH_ROLES[role], status: GRAPH_STATUSES[status], calls, ms }
}

function toItinerary(itinerary: planner.Itinerary): Itinerary {
  return {
    departure: itinerary.departure,
    arrival: itinerary.arrival,
    duration_s: itinerary.durationS,
    transfers: itinerary.transfers,
    walk_distance_m: itinerary.walkDistanceM,
    vehicle_use: VEHICLE_USES[itinerary.vehicleUse] ?? null,
    legs: itinerary.legs.map(toLeg),
  }
}

function toLeg(leg: planner.Leg): Leg {
  return {
    mode: MODES[leg.mode],
    feed_id: leg.feedId ?? null,
    from: toPlace(required(leg.from, 'leg from')),
    to: toPlace(required(leg.to, 'leg to')),
    departure: leg.departure,
    arrival: leg.arrival,
    duration_s: leg.durationS,
    distance_m: leg.distanceM,
    route: leg.route ? toLegRoute(leg.route) : null,
    trip_id: leg.tripId ?? null,
    service_date: leg.serviceDate ?? null,
    trip_short_name: leg.tripShortName ?? null,
    from_index: leg.fromIndex ?? null,
    to_index: leg.toIndex ?? null,
    headsign: leg.headsign ?? null,
    intermediate_stops: leg.intermediateStops.map(({ stopId, name, lat, lon, arrival, departure, realtimeState }) => ({
      stop_id: stopId,
      name,
      lat,
      lon,
      arrival,
      departure,
      is_skipped: realtimeState === common.RealtimeState.CANCELED,
    })),
    geometry: { type: 'LineString', coordinates: decodePolyline(required(leg.geometry, 'leg geometry').points) },
    realtime_state: REALTIME_STATES[leg.realtimeState] ?? null,
    scheduled_departure: leg.scheduledDeparture ?? null,
    scheduled_arrival: leg.scheduledArrival ?? null,
    alerts: leg.alerts.map(toAlert),
    rental: leg.rental ? toRentalVehicle(leg.rental) : null,
    own_vehicle: leg.ownVehicle
      ? { take_s: leg.ownVehicle.takeS, leave_s: leg.ownVehicle.leaveS, pushed: leg.ownVehicle.pushed.map(({ startIndex, endIndex }) => [startIndex, endIndex]) }
      : null,
    bicycles: leg.bicycles,
    alternatives: leg.alternatives.map(toLegAlternative),
    tight_change: leg.tightChange,
    steps: leg.steps.map(toWalkStep),
  }
}

function toWalkStep({ maneuver, direction, startIndex, distanceM, name, nameSource, crossedStreet, trafficLights }: planner.WalkStep): WalkStep {
  return {
    maneuver: MANEUVERS[maneuver] ?? null,
    direction: DIRECTIONS[direction] ?? null,
    start_index: startIndex,
    distance_m: distanceM,
    name: name ?? null,
    is_alongside: nameSource === planner.WalkStep_NameSource.STREET_ALONGSIDE,
    crossed_street: crossedStreet ?? null,
    has_traffic_lights: trafficLights,
  }
}

function toRideUpdate({ state, scheduledDeparture, scheduledArrival, stops, vehicle, change, alternatives }: planner.RideUpdate) {
  const verdict = change && VERDICTS[change.verdict]
  return {
    state: RIDE_STATES[state] ?? 'unavailable',
    scheduled_departure: scheduledDeparture ?? null,
    scheduled_arrival: scheduledArrival ?? null,
    stops: stops.map(({ stopId, arrival, departure, realtimeState }) => ({
      stop_id: stopId,
      arrival,
      departure: departure ?? arrival,
      is_skipped: realtimeState === common.RealtimeState.CANCELED,
      realtime_state: REALTIME_STATES[realtimeState] ?? null,
    })),
    vehicle: vehicle ? toVehiclePosition(vehicle) : null,
    change: verdict ? { spare_s: change.spareS, verdict } : null,
    alternatives: alternatives.map(toLegAlternative),
  }
}

function toVehiclePosition({ feedId, vehicleId, label, lat, lon, bearing, routeId, tripId, serviceDate, measuredAt }: realtime.VehiclePosition): VehiclePosition {
  return {
    feed_id: feedId,
    vehicle_id: vehicleId,
    label: label ?? null,
    lat,
    lon,
    bearing: bearing ?? null,
    route_id: routeId ?? null,
    trip_id: tripId ?? null,
    service_date: serviceDate ?? null,
    measured_at: measuredAt,
  }
}

function toLegAlternative(alternative: planner.LegAlternative): LegAlternative {
  const route = required(alternative.route, 'alternative route')
  // An older core leaves both at 0.
  const hasIndexes = alternative.toIndex > alternative.fromIndex
  return {
    mode: MODES[route.mode] as TransitMode,
    feed_id: route.feedId,
    from: toPlace(required(alternative.from, 'alternative from')),
    to: toPlace(required(alternative.to, 'alternative to')),
    departure: alternative.departure,
    arrival: alternative.arrival,
    route: toLegRoute(route),
    trip_id: alternative.tripId,
    service_date: alternative.serviceDate ?? null,
    trip_short_name: alternative.tripShortName ?? null,
    from_index: hasIndexes ? alternative.fromIndex : null,
    to_index: hasIndexes ? alternative.toIndex : null,
    headsign: alternative.headsign ?? null,
    realtime_state: REALTIME_STATES[alternative.realtimeState] ?? null,
    scheduled_departure: alternative.scheduledDeparture ?? null,
    scheduled_arrival: alternative.scheduledArrival ?? null,
    keeps_connections: alternative.keepsConnections,
  }
}

function toAlert(alert: realtime.Alert): Alert {
  return {
    feed_id: alert.feedId,
    alert_id: alert.alertId,
    header: alert.header,
    description: alert.description,
    url: alert.url ?? null,
    effect: ALERT_EFFECTS[alert.effect] ?? 'other',
    starts_at: alert.startsAt ?? null,
    ends_at: alert.endsAt ?? null,
  }
}

function toRentalVehicle(rental: sharing.RentalVehicle): RentalVehicle {
  return {
    system_id: rental.systemId,
    system_name: rental.systemName,
    mode: MODES[rental.mode] as SharingMode,
    vehicle_id: rental.vehicleId ?? null,
    type_name: rental.typeName ?? null,
    motorized: rental.motorized,
    range_m: rental.rangeM ?? null,
    android_url: rental.androidUrl ?? null,
    ios_url: rental.iosUrl ?? null,
    web_url: rental.webUrl ?? null,
    price: rental.price ?? null,
  }
}

function toLegRoute(route: common.Route): LegRoute {
  return {
    route_id: route.routeId,
    agency_name: route.agencyName ?? null,
    short_name: route.shortName ?? null,
    long_name: route.longName ?? null,
    color: route.color ?? null,
    text_color: route.textColor ?? null,
  }
}

function toDeparture(ride: WireDeparture, feedId: string, route?: TransitRoute): StopDeparture {
  return {
    trip_id: ride.tripId,
    feed_id: feedId,
    route: route ?? null,
    headsign: ride.headsign ?? null,
    departure: ride.departure,
    scheduled_departure: ride.scheduledDeparture ?? null,
    realtime_state: REALTIME_STATES[ride.realtimeState] ?? null,
  }
}

function toTransitRoute(route: common.Route): TransitRoute {
  return { ...toLegRoute(route), feed_id: route.feedId, mode: MODES[route.mode] }
}

function toPlace({ name, lat, lon, stopId, feedId, stationId, parking }: planner.Place): Place {
  return { name, lat, lon, stop_id: stopId ?? null, feed_id: feedId ?? null, station_id: stationId ?? null, parking: parking ? toParking(parking) : null }
}

/** What is not set stays `null`: `false` is a no. */
function toParking({ parkingId, kind, covered, supervised, fee, capacity, openingHours }: planner.Parking): Parking {
  return {
    parking_id: parkingId ?? null,
    kind: PARKING_KINDS[kind] ?? null,
    covered: covered ?? null,
    supervised: supervised ?? null,
    fee: fee ?? null,
    capacity: capacity ?? null,
    opening_hours: openingHours ?? null,
  }
}

/** The latency of a mocked call. */
export function wait({ ms, signal }: { ms: number; signal?: AbortSignal }) {
  return new Promise<void>((resolve, reject) => {
    if (signal?.aborted) return reject(new DOMException('Aborted', 'AbortError'))
    const timer = setTimeout(resolve, ms)
    signal?.addEventListener('abort', () => {
      clearTimeout(timer)
      reject(new DOMException('Aborted', 'AbortError'))
    })
  })
}
