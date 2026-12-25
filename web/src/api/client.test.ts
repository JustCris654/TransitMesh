import { Code, ConnectError, createRouterTransport, type ConnectRouter } from '@connectrpc/connect'
import { createGrpcWebTransport } from '@connectrpc/connect-web'
import { describe, expect, it } from 'vitest'
import { createApiClient, isAbortError } from './client.ts'
import { parseBooleanFlag, readApiConfig } from './config.ts'
import type { Bbox } from './contract.ts'
import { createApiError, describeError, isApiError } from './errors.ts'
import { Mode, RealtimeState } from './gen/transitmesh/v1/common_pb.ts'
import { MobilityService, type ListStopsInBboxRequest } from './gen/transitmesh/v1/mobility_pb.ts'
import {
  Change_Verdict,
  GraphTiming_Role,
  GraphTiming_Status,
  OwnVehicle_Use,
  Parking_Kind,
  PlannerService,
  PlanWarning_Code,
  RideUpdate_State,
  WalkStep_Direction,
  WalkStep_Maneuver,
  WalkStep_NameSource,
  type PlanRequest as PlanRequestMessage,
  type RefreshItineraryRequest,
} from './gen/transitmesh/v1/planner_pb.ts'
import { Alert_Effect, RealtimeService } from './gen/transitmesh/v1/realtime_pb.ts'
import { SharingService } from './gen/transitmesh/v1/sharing_pb.ts'

const config = { baseUrl: 'http://core.test', isMockEnabled: false, mockLatencyMs: 0, geocoderUrl: '' }
const request = { from: { lat: 45.4915, lon: 12.243 }, to: { lat: 45.4365, lon: 12.317 } }

/** A client of an in-memory core. */
function createTestClient(routes: (router: ConnectRouter) => void) {
  return createApiClient({ config, transport: createRouterTransport(routes) })
}

/** A client over the real gRPC-web transport, with a fake `fetch`. */
function createFetchClient(fetch: typeof globalThis.fetch) {
  return createApiClient({ config, transport: createGrpcWebTransport({ baseUrl: config.baseUrl, fetch }) })
}

describe('config', () => {
  it('talks to the real core through the dev proxy unless VITE_TM_MOCK is switched on', () => {
    expect(readApiConfig({})).toEqual({ baseUrl: '', isMockEnabled: false, mockLatencyMs: 450, geocoderUrl: '' })
    expect(readApiConfig({ VITE_TM_MOCK: 'false', VITE_TM_CORE_BASE_URL: '' }).isMockEnabled).toBe(false)
  })

  it('parses the mock flag and trims the URLs', () => {
    expect(readApiConfig({ VITE_TM_MOCK: 'TRUE', VITE_TM_CORE_BASE_URL: ' http://localhost:8080/ ', VITE_TM_GEOCODER_URL: '/geocoder/' })).toEqual({
      baseUrl: 'http://localhost:8080',
      isMockEnabled: true,
      mockLatencyMs: 450,
      geocoderUrl: '/geocoder',
    })
    expect(readApiConfig({ VITE_TM_MOCK_LATENCY_MS: '0' }).mockLatencyMs).toBe(0)
    expect(parseBooleanFlag('false')).toBe(false)
    expect(parseBooleanFlag(undefined)).toBe(false)
    expect(parseBooleanFlag('1')).toBe(true)
  })
})

describe('describeError', () => {
  const describeCode = (code: Parameters<typeof createApiError>[0]['code'], message: string) =>
    describeError({ error: createApiError({ code, message }) })

  it('says which end is outside the coverage, from the core message', () => {
    expect(describeCode('outside_coverage', 'origin is more than 500 m from the street network').title).toBe(
      "La partenza è fuori dall'area coperta.",
    )
    expect(describeCode('outside_coverage', 'destination is more than 500 m from the street network').title).toBe(
      "L'arrivo è fuori dall'area coperta.",
    )
    const unknown = describeCode('outside_coverage', 'point is far')
    expect(unknown.title).toBe("Partenza o arrivo fuori dall'area coperta.")
    expect(unknown.hint).toContain('500 m')
    expect(unknown.isRetryable).toBe(false)
  })

  it('names the dates with a timetable for date_out_of_range', () => {
    const message = 'departure date 2027-03-01 is outside the timetable validity 2026-12-02..2027-01-15, 2026-11-16..2027-01-04'
    expect(describeCode('date_out_of_range', message)).toEqual({
      title: "La data scelta è fuori dal periodo di validità dell'orario.",
      hint: 'Orari disponibili dal 16 novembre 2026 al 15 gennaio 2027.',
      technical: `date_out_of_range: ${message}`,
      isRetryable: false,
    })
    expect(describeCode('date_out_of_range', 'no dates').hint).toBe('Scegli una data più vicina a oggi.')
  })

  it('offers a retry only for failures that can pass', () => {
    expect(describeCode('graph_unavailable', 'graph /v1/calendar: client error (Connect)')).toMatchObject({
      title: 'Orari del trasporto pubblico non disponibili al momento.',
      isRetryable: true,
    })
    expect(describeCode('not_ready', 'core is still loading')).toMatchObject({
      title: 'Il servizio si sta avviando.',
      hint: 'Riprova tra qualche secondo.',
      isRetryable: true,
    })
    expect(describeCode('network', 'HTTP 502').isRetryable).toBe(true)
    expect(describeCode('internal', 'boom').isRetryable).toBe(true)
    expect(describeCode('invalid_request', 'max_itineraries must be 3..=5').isRetryable).toBe(false)
  })

  it('keeps the raw message out of the Italian text and handles non-API errors', () => {
    const described = describeCode('internal', 'thread panicked')
    expect(`${described.title} ${described.hint}`).not.toContain('panicked')
    expect(described.technical).toBe('internal: thread panicked')
    expect(describeError({ error: new TypeError('x is undefined') })).toEqual({
      title: 'Errore inatteso.',
      hint: 'Riprova tra poco.',
      technical: 'x is undefined',
      isRetryable: true,
    })
    expect(describeError({ error: 'nope' }).technical).toBeNull()
  })
})

describe('fetchPlan', () => {
  it('sends the search options and converts a multi-graph plan', async () => {
    const received: PlanRequestMessage[] = []
    const station = { name: 'VENEZIA MESTRE', lat: 45.482031, lon: 12.23208, stopId: '830002589', feedId: 'trenitalia-veneto' }
    const padova = { name: 'PADOVA', lat: 45.417791, lon: 11.880803, stopId: '830002581', feedId: 'trenitalia-veneto' }
    const times = { departure: '2026-12-01T08:23:00+01:00', arrival: '2026-12-01T08:38:00+01:00', durationS: 900 }
    const client = createTestClient(({ service }) => {
      service(PlannerService, {
        plan: (message) => {
          received.push(message)
          return {
            itineraries: [
              {
                ...times,
                transfers: 0,
                walkDistanceM: 81,
                legs: [
                  {
                    ...times,
                    mode: Mode.WALK,
                    from: { name: 'Origin', lat: 45.48, lon: 12.23 },
                    to: station,
                    distanceM: 81,
                    geometry: { points: '' },
                    steps: [
                      { maneuver: WalkStep_Maneuver.CROSS, direction: WalkStep_Direction.SLIGHT_LEFT, startIndex: 3, distanceM: 40, name: 'Via Piave', nameSource: WalkStep_NameSource.STREET_ALONGSIDE, crossedStreet: 'Via Trento', trafficLights: true },
                      // A value of a newer core.
                      { maneuver: 99 as WalkStep_Maneuver, startIndex: 5, distanceM: 41 },
                    ],
                  },
                  {
                    ...times,
                    mode: Mode.RAIL,
                    feedId: 'trenitalia-veneto',
                    from: station,
                    to: padova,
                    distanceM: 28428,
                    route: { routeId: 'r', agencyName: 'TRENITALIA', shortName: '0083_RV', color: '#112233' },
                    tripId: 't',
                    serviceDate: '2026-12-01',
                    tripShortName: '3571',
                    fromIndex: 0,
                    toIndex: 4,
                    realtimeState: RealtimeState.UPDATED,
                    scheduledDeparture: '2026-12-01T08:19:00+01:00',
                    scheduledArrival: '2026-12-01T08:34:00+01:00',
                    alerts: [
                      { feedId: 'trenitalia-veneto', alertId: 'a1', header: 'Lavori', effect: Alert_Effect.DETOUR, endsAt: '2026-12-02T00:00:00+01:00' },
                    ],
                    intermediateStops: [{ ...times, stopId: '830002583', name: 'DOLO', lat: 45.45, lon: 12.08, realtimeState: RealtimeState.CANCELED }],
                    // The example of the format's own documentation.
                    geometry: { points: '_p~iF~ps|U_ulLnnqC_mqNvxq`@' },
                    alternatives: [
                      {
                        from: station,
                        to: padova,
                        departure: '2026-12-01T08:41:00+01:00',
                        arrival: '2026-12-01T09:05:00+01:00',
                        route: { routeId: 'r2', feedId: 'trenitalia-veneto', mode: Mode.RAIL, shortName: 'R' },
                        tripId: 't2',
                        headsign: 'PADOVA',
                        realtimeState: RealtimeState.UPDATED,
                        scheduledDeparture: '2026-12-01T08:39:00+01:00',
                      },
                    ],
                    tightChange: true,
                  },
                  {
                    ...times,
                    mode: Mode.BICYCLE,
                    from: { name: 'Stazione', lat: 45.417, lon: 11.88, stationId: '21' },
                    to: { name: 'Destination', lat: 45.41, lon: 11.87 },
                    distanceM: 1200,
                    geometry: { points: '' },
                    rental: { systemId: 'bici', systemName: 'Bici in Comune', mode: Mode.BICYCLE, webUrl: 'https://example.org/bici' },
                  },
                ],
              },
            ],
            timing: {
              totalMs: 42,
              graphMs: 14,
              graphWallMs: 11,
              graphCalls: 14,
              rounds: 4,
              graphs: [{ feedId: 'trenitalia-veneto', role: GraphTiming_Role.ENDPOINT, status: GraphTiming_Status.USED, calls: 5, ms: 3 }],
            },
            warnings: [{ code: PlanWarning_Code.GRAPH_OUT_OF_RANGE, feedId: 'mom-treviso', message: 'out' }],
          }
        },
      })
    })

    const plan = await client.fetchPlan({
      request: {
        ...request,
        from_place: { feed_id: 'actv-aut', stop_id: '6027' },
        to_place: { feed_id: 'trenitalia', stop_id: '830002593' },
        departure: '2026-12-01T08:00:00',
        arrive_by: true,
        max_itineraries: 5,
        search_window_s: 21600,
        max_access_m: 500,
        sharing_modes: ['bicycle', 'moped'],
        max_transfers: 0,
        avoid_modes: ['tram', 'ferry'],
        walk_speed_mps: 0.9,
        leg_alternatives: true,
        walk_steps: true,
        on_board: { feed_id: 'actv-aut', trip_id: 't', service_date: '2026-12-01', next_index: 3 },
      },
    })
    expect(received[0]).toMatchObject({
      ...request,
      fromPlace: { feedId: 'actv-aut', stopId: '6027' },
      toPlace: { feedId: 'trenitalia', stopId: '830002593' },
      departure: '2026-12-01T08:00:00',
      arriveBy: true,
      maxItineraries: 5,
      searchWindowS: 21600,
      maxAccessM: 500,
      sharingModes: [Mode.BICYCLE, Mode.MOPED],
      maxTransfers: 0,
      avoidModes: [Mode.TRAM, Mode.FERRY],
      walkSpeedMps: 0.9,
      legAlternatives: true,
      walkSteps: true,
      onBoard: { feedId: 'actv-aut', tripId: 't', serviceDate: '2026-12-01', nextIndex: 3 },
    })

    const legTimes = { departure: times.departure, arrival: times.arrival, duration_s: 900 }
    const from = { name: 'VENEZIA MESTRE', lat: 45.482031, lon: 12.23208, stop_id: '830002589', feed_id: 'trenitalia-veneto', station_id: null, parking: null }
    const to = { name: 'PADOVA', lat: 45.417791, lon: 11.880803, stop_id: '830002581', feed_id: 'trenitalia-veneto', station_id: null, parking: null }
    expect(plan).toEqual({
      itineraries: [
        {
          ...legTimes,
          transfers: 0,
          walk_distance_m: 81,
          vehicle_use: null,
          legs: [
            {
              ...legTimes,
              mode: 'walk',
              feed_id: null,
              from: { name: 'Origin', lat: 45.48, lon: 12.23, stop_id: null, feed_id: null, station_id: null, parking: null },
              to: from,
              distance_m: 81,
              route: null,
              trip_id: null,
              service_date: null,
              trip_short_name: null,
              from_index: null,
              to_index: null,
              headsign: null,
              intermediate_stops: [],
              geometry: { type: 'LineString', coordinates: [] },
              realtime_state: null,
              scheduled_departure: null,
              scheduled_arrival: null,
              alerts: [],
              rental: null,
              own_vehicle: null,
              bicycles: false,
              alternatives: [],
              tight_change: false,
              steps: [
                { maneuver: 'cross', direction: 'slight_left', start_index: 3, distance_m: 40, name: 'Via Piave', is_alongside: true, crossed_street: 'Via Trento', has_traffic_lights: true },
                { maneuver: null, direction: null, start_index: 5, distance_m: 41, name: null, is_alongside: false, crossed_street: null, has_traffic_lights: false },
              ],
            },
            {
              ...legTimes,
              mode: 'rail',
              feed_id: 'trenitalia-veneto',
              from,
              to,
              distance_m: 28428,
              route: { route_id: 'r', agency_name: 'TRENITALIA', short_name: '0083_RV', long_name: null, color: '#112233', text_color: null },
              trip_id: 't',
              service_date: '2026-12-01',
              trip_short_name: '3571',
              from_index: 0,
              to_index: 4,
              headsign: null,
              intermediate_stops: [{ stop_id: '830002583', name: 'DOLO', lat: 45.45, lon: 12.08, departure: times.departure, arrival: times.arrival, is_skipped: true }],
              geometry: { type: 'LineString', coordinates: [[-120.2, 38.5], [-120.95, 40.7], [-126.453, 43.252]] },
              realtime_state: 'updated',
              scheduled_departure: '2026-12-01T08:19:00+01:00',
              scheduled_arrival: '2026-12-01T08:34:00+01:00',
              alerts: [
                {
                  feed_id: 'trenitalia-veneto',
                  alert_id: 'a1',
                  header: 'Lavori',
                  description: '',
                  url: null,
                  effect: 'detour',
                  starts_at: null,
                  ends_at: '2026-12-02T00:00:00+01:00',
                },
              ],
              rental: null,
              own_vehicle: null,
              bicycles: false,
              alternatives: [
                {
                  mode: 'rail',
                  feed_id: 'trenitalia-veneto',
                  from,
                  to,
                  departure: '2026-12-01T08:41:00+01:00',
                  arrival: '2026-12-01T09:05:00+01:00',
                  route: { route_id: 'r2', agency_name: null, short_name: 'R', long_name: null, color: null, text_color: null },
                  trip_id: 't2',
                  service_date: null,
                  trip_short_name: null,
                  from_index: null,
                  to_index: null,
                  headsign: 'PADOVA',
                  realtime_state: 'updated',
                  scheduled_departure: '2026-12-01T08:39:00+01:00',
                  scheduled_arrival: null,
                  keeps_connections: false,
                },
              ],
              tight_change: true,
              steps: [],
            },
            {
              ...legTimes,
              mode: 'bicycle',
              feed_id: null,
              from: { name: 'Stazione', lat: 45.417, lon: 11.88, stop_id: null, feed_id: null, station_id: '21', parking: null },
              to: { name: 'Destination', lat: 45.41, lon: 11.87, stop_id: null, feed_id: null, station_id: null, parking: null },
              distance_m: 1200,
              route: null,
              trip_id: null,
              service_date: null,
              trip_short_name: null,
              from_index: null,
              to_index: null,
              headsign: null,
              intermediate_stops: [],
              geometry: { type: 'LineString', coordinates: [] },
              realtime_state: null,
              scheduled_departure: null,
              scheduled_arrival: null,
              alerts: [],
              rental: {
                system_id: 'bici',
                system_name: 'Bici in Comune',
                mode: 'bicycle',
                vehicle_id: null,
                type_name: null,
                motorized: false,
                range_m: null,
                android_url: null,
                ios_url: null,
                web_url: 'https://example.org/bici',
                price: null,
              },
              own_vehicle: null,
              bicycles: false,
              alternatives: [],
              tight_change: false,
              steps: [],
            },
          ],
        },
      ],
      timing: {
        total_ms: 42,
        graph_ms: 14,
        graph_wall_ms: 11,
        graph_calls: 14,
        rounds: 4,
        graphs: [{ graph_id: 'trenitalia-veneto', role: 'endpoint', status: 'used', calls: 5, ms: 3 }],
      },
      warnings: [{ code: 'graph_out_of_range', graph_id: 'mom-treviso', message: 'out' }],
    })

    // Options left out stay unset: the core applies its defaults.
    await client.fetchPlan({ request })
    expect(received[1]).toMatchObject({ departure: '', arriveBy: false, sharingModes: [], avoidModes: [], legAlternatives: false })
    expect(received[1].maxItineraries).toBeUndefined()
    expect(received[1].maxTransfers).toBeUndefined()
    expect(received[1].walkSpeedMps).toBeUndefined()
  })

  it('asks for the own vehicle, and keeps what is not known apart from a no', async () => {
    const received: PlanRequestMessage[] = []
    const place = { name: 'x', lat: 45, lon: 12 }
    const parked = { ...place, name: '', parking: { parkingId: 'way/1', kind: Parking_Kind.PARK_AND_RIDE, covered: false, capacity: 80 } }
    const client = createTestClient(({ service }) => {
      service(PlannerService, {
        plan: (message) => {
          received.push(message)
          return {
            itineraries: [
              {
                vehicleUse: OwnVehicle_Use.PARK,
                legs: [
                  { mode: Mode.BUS, from: place, to: place, geometry: {}, bicycles: true },
                  { mode: Mode.TRAM, from: place, to: place, geometry: {} },
                  { mode: Mode.CAR, from: parked, to: place, geometry: {}, ownVehicle: { takeS: 120, leaveS: 0, pushed: [{ startIndex: 2, endIndex: 4 }] } },
                ],
              },
            ],
            timing: {},
          }
        },
      })
    })
    const own_vehicle = { mode: 'car' as const, uses: ['park' as const], parked_at: { lat: 45, lon: 12 }, parking_id: 'way/1', max_ride_s: 600 }
    const [itinerary] = (await client.fetchPlan({ request: { ...request, own_vehicle } })).itineraries
    expect(received[0].ownVehicle).toMatchObject({ mode: Mode.CAR, uses: [OwnVehicle_Use.PARK], parkedAt: { lat: 45, lon: 12 }, parkingId: 'way/1', maxRideS: 600 })
    expect(itinerary.vehicle_use).toBe('park')
    const [bus, tram, car] = itinerary.legs
    expect([bus, tram].map(({ bicycles }) => bicycles)).toEqual([true, false])
    expect(car).toMatchObject({ mode: 'car', rental: null, own_vehicle: { take_s: 120, leave_s: 0, pushed: [[2, 4]] } })
    expect(car.from.parking).toEqual({ parking_id: 'way/1', kind: 'park_and_ride', covered: false, supervised: null, fee: null, capacity: 80, opening_hours: null })
  })

  it('converts every enum value and optional text', async () => {
    const place = { name: 'x', lat: 45, lon: 12 }
    const texts = { shortName: 'T1', longName: 'Favaro - Venezia', textColor: '#FFFFFF' }
    const client = createTestClient(({ service }) => {
      service(PlannerService, {
        plan: () => ({
          itineraries: [
            {
              legs: [Mode.WALK, Mode.BUS, Mode.TRAM, Mode.RAIL, Mode.FERRY].map((mode) => ({
                mode,
                from: place,
                to: place,
                headsign: 'Venezia',
                route: { routeId: 'r', ...texts },
                geometry: {},
              })),
            },
          ],
          timing: {
            graphs: [
              { role: GraphTiming_Role.ENDPOINT, status: GraphTiming_Status.USED },
              { role: GraphTiming_Role.BRIDGE, status: GraphTiming_Status.NO_SERVICE },
              { role: GraphTiming_Role.BRIDGE, status: GraphTiming_Status.OUT_OF_RANGE },
              { role: GraphTiming_Role.BRIDGE, status: GraphTiming_Status.FAILED },
            ],
          },
          warnings: [{ code: PlanWarning_Code.GRAPH_UNAVAILABLE }, { code: PlanWarning_Code.GRAPH_OUT_OF_RANGE }],
        }),
      })
    })
    const { itineraries, timing, warnings } = await client.fetchPlan({ request })
    const [{ legs }] = itineraries
    expect(legs.map((leg) => leg.mode)).toEqual(['walk', 'bus', 'tram', 'rail', 'ferry'])
    expect(legs[1]).toMatchObject({ headsign: 'Venezia', route: { short_name: 'T1', long_name: 'Favaro - Venezia', text_color: '#FFFFFF' } })
    expect(timing.graphs.map((graph) => [graph.role, graph.status])).toEqual([
      ['endpoint', 'used'],
      ['bridge', 'no_service'],
      ['bridge', 'out_of_range'],
      ['bridge', 'failed'],
    ])
    expect(warnings.map((warning) => warning.code)).toEqual(['graph_unavailable', 'graph_out_of_range'])
  })
})

describe('refreshItinerary', () => {
  const ride = { feed_id: 'actv-aut', trip_id: 't1', service_date: '2026-12-01', from_index: 1, to_index: 8, from_stop_id: 'a', to_stop_id: 'b', walk_after_s: 300 }
  const to_place = { feed_id: 'actv-aut', stop_id: 'c' }
  const request = { rides: [ride, { ...ride, trip_id: 't2' }], to: { lat: 45.5, lon: 12.3 }, to_place, ready_at: '2026-12-01T08:00:00+01:00', alternatives: true, avoid_modes: ['ferry' as const], walk_speed_mps: 0.9 }

  it('sends the rides and converts how they stand', async () => {
    const received: RefreshItineraryRequest[] = []
    const client = createTestClient(({ service }) => {
      service(PlannerService, {
        refreshItinerary: (message) => {
          received.push(message)
          return {
            rides: [
              {
                state: RideUpdate_State.LIVE,
                scheduledDeparture: '2026-12-01T08:10:00+01:00',
                stops: [{ stopId: 'a', arrival: '2026-12-01T08:12:00+01:00', realtimeState: RealtimeState.UPDATED }, { stopId: 'b', arrival: '2026-12-01T08:30:00+01:00', realtimeState: RealtimeState.CANCELED }],
                vehicle: { feedId: 'actv-aut', vehicleId: '7', lat: 45, lon: 12, tripId: 't1', measuredAt: '2026-12-01T08:01:00+01:00' },
                change: { spareS: 720, verdict: Change_Verdict.SAFE },
              },
              { state: RideUpdate_State.UNAVAILABLE },
            ],
          }
        },
      })
    })
    const updates = await client.refreshItinerary({ request })
    expect(received[0]).toMatchObject({
      rides: [{ feedId: 'actv-aut', tripId: 't1', serviceDate: '2026-12-01', fromIndex: 1, toIndex: 8, walkAfterS: 300, fromStopId: 'a', toStopId: 'b' }, { tripId: 't2' }],
      to: { lat: 45.5, lon: 12.3 },
      toPlace: { feedId: 'actv-aut', stopId: 'c' },
      readyAt: '2026-12-01T08:00:00+01:00',
      alternatives: true,
      avoidModes: [Mode.FERRY],
      walkSpeedMps: 0.9,
    })
    expect(updates).toMatchObject([
      {
        trip_id: 't1',
        state: 'live',
        scheduled_departure: '2026-12-01T08:10:00+01:00',
        stops: [{ stop_id: 'a', arrival: '2026-12-01T08:12:00+01:00', departure: '2026-12-01T08:12:00+01:00', is_skipped: false, realtime_state: 'updated' }, { stop_id: 'b', is_skipped: true }],
        vehicle: { vehicle_id: '7', trip_id: 't1' },
        change: { spare_s: 720, verdict: 'safe' },
      },
      { trip_id: 't2', state: 'unavailable', stops: [], vehicle: null, change: null },
    ])
  })

  it('answers not_found on a core without the call', async () => {
    const client = createTestClient(({ service }) => service(PlannerService, {}))
    await expect(client.refreshItinerary({ request })).rejects.toMatchObject({ code: 'not_found' })
  })
})

describe('fetchInfo', () => {
  it('converts the coverage of every feed, also of one without stops', async () => {
    const licence = { name: 'CC BY 4.0', url: 'https://creativecommons.org/licenses/by/4.0/', attribution: 'MOM' }
    const feed = { feedId: 'mom-treviso', name: 'MOM', validFrom: '2026-11-29', validTo: '2027-03-31', licence }
    const client = createTestClient(({ service }) => {
      service(PlannerService, {
        getInfo: () => ({
          bbox: { minLon: 11.49, minLat: 44.98, maxLon: 12.9, maxLat: 46.22 },
          timezone: 'Europe/Rome',
          feeds: [
            {
              ...feed,
              bbox: { minLon: 11.53, minLat: 45.4, maxLon: 12.84, maxLat: 46.18 },
              stopCount: 4358,
              modes: [Mode.BUS, Mode.FERRY],
              connectedFeeds: ['actv-aut'],
              bicycles: true,
            },
            { ...feed, feedId: 'far-away' },
          ],
          attributions: ['x'],
          unavailableFeeds: ['tper-bo'],
          // A use of a newer core.
          ownVehicles: [{ mode: Mode.BICYCLE, uses: [OwnVehicle_Use.WHOLE_WAY, OwnVehicle_Use.PARK, 9 as OwnVehicle_Use] }],
        }),
      })
    })
    const summary = { name: 'MOM', valid_from: '2026-11-29', valid_to: '2027-03-31', licence }
    expect(await client.fetchInfo()).toEqual({
      bbox: [11.49, 44.98, 12.9, 46.22],
      timezone: 'Europe/Rome',
      feeds: [
        { ...summary, feed_id: 'mom-treviso', bbox: [11.53, 45.4, 12.84, 46.18], stop_count: 4358, modes: ['bus', 'ferry'], connected_feeds: ['actv-aut'], bicycles: true },
        { ...summary, feed_id: 'far-away', bbox: null, stop_count: 0, modes: [], connected_feeds: [], bicycles: false },
      ],
      attributions: ['x'],
      unavailable_graphs: ['tper-bo'],
      own_vehicles: [{ mode: 'bicycle', uses: ['whole_way', 'park'] }],
    })
  })
})

describe('fetchStops', () => {
  const bbox: Bbox = [12.24, 45.49, 12.25, 45.5]
  const toStop = (stopId: string) => ({ stopId, name: `Stop ${stopId}`, lat: 45.49, lon: 12.24, feedId: 'actv-aut' })

  it('follows the pages and joins their stops', async () => {
    const received: ListStopsInBboxRequest[] = []
    const client = createTestClient(({ service }) => {
      service(MobilityService, {
        listStopsInBbox: (message) => {
          received.push(message)
          return message.pageToken === '' ? { stops: [toStop('1'), toStop('2')], nextPageToken: 'more' } : { stops: [toStop('3')] }
        },
      })
    })
    const { stops } = await client.fetchStops({ bbox })
    expect(stops.map((stop) => stop.stop_id)).toEqual(['1', '2', '3'])
    expect(stops[0]).toEqual({ stop_id: '1', name: 'Stop 1', lat: 45.49, lon: 12.24, feed_id: 'actv-aut' })
    expect(received.map((message) => [message.pageSize, message.pageToken])).toEqual([[5000, ''], [5000, 'more']])
    for (const message of received) expect(message.bbox).toMatchObject({ minLon: 12.24, minLat: 45.49, maxLon: 12.25, maxLat: 45.5 })
  })

  it('stops at an abort between two pages', async () => {
    const controller = new AbortController()
    let calls = 0
    const client = createTestClient(({ service }) => {
      service(MobilityService, {
        listStopsInBbox: () => {
          calls += 1
          if (calls === 2) controller.abort()
          return { stops: [toStop(String(calls))], nextPageToken: 'more' }
        },
      })
    })
    const error = await client.fetchStops({ bbox, signal: controller.signal }).catch((reason: unknown) => reason)
    expect(isAbortError(error)).toBe(true)
    expect(calls).toBe(2)
  })
})

describe('fetchSharingSystems', () => {
  it('converts what every system rents', async () => {
    const client = createTestClient(({ service }) => {
      service(SharingService, {
        listSharingSystems: () => ({ systems: [{ systemId: 'saetta', name: 'Saetta', modes: [Mode.SCOOTER, Mode.MOPED] }] }),
      })
    })
    expect(await client.fetchSharingSystems()).toEqual([
      { system_id: 'saetta', name: 'Saetta', modes: ['scooter', 'moped'], licence: null, updated_at: null },
    ])
  })

  it('answers not_found on a core without the service', async () => {
    await expect(createTestClient(() => {}).fetchSharingSystems()).rejects.toMatchObject({ code: 'not_found' })
  })
})

describe('searchStops', () => {
  it('sends the text and the point, and converts the places', async () => {
    const stop = { stopId: '830002589', name: 'VENEZIA MESTRE', lat: 45.482, lon: 12.232, feedId: 'trenitalia-veneto' }
    const client = createTestClient(({ service }) => {
      service(MobilityService, {
        searchStops: ({ query, near, limit }) => ({
          places: [{ name: `${query} ${near?.lat} ${limit}`, position: { lat: stop.lat, lon: stop.lon }, locality: 'Venezia', modes: [Mode.RAIL, Mode.BUS], stops: [stop] }],
        }),
      })
    })
    expect(await client.searchStops({ query: 'mestre', near: { lat: 45.5, lon: 12.2 }, limit: 8 })).toEqual([
      {
        name: 'mestre 45.5 8', locality: 'Venezia', lat: 45.482, lon: 12.232, modes: ['rail', 'bus'],
        stops: [{ stop_id: '830002589', name: 'VENEZIA MESTRE', lat: 45.482, lon: 12.232, feed_id: 'trenitalia-veneto' }],
      },
    ])
    await expect(createTestClient(() => {}).searchStops({ query: 'mestre', near: null, limit: 8 })).rejects.toMatchObject({ code: 'not_found' })
  })
})

it('orders departures across a place and looks up each route in its own feed', async () => {
  const client = createTestClient(({ service }) => {
    service(MobilityService, {
      listDepartures: ({ stops }) => ({
        stops: stops.map((stop, index) => ({
          stop,
          departures: [{ tripId: 'train', routeId: 'R', departure: `2026-12-09T08:0${4 - index}:00+01:00` }],
        })),
        routes: stops.map(({ feedId }) => ({ feedId, routeId: 'R', shortName: feedId, mode: Mode.RAIL })),
      }),
    })
  })
  const stops = ['one', 'two', 'three'].map((feed_id) => ({ feed_id, stop_id: 'station' }))
  const { departures } = await client.fetchPlaceTimetable({ stops, count: 2 })
  expect(departures.map((ride) => [ride.feed_id, ride.route?.short_name])).toEqual([['three', 'three'], ['two', 'two']])
  await expect(createTestClient(() => {}).fetchPlaceTimetable({ stops, count: 2 })).rejects.toMatchObject({ code: 'not_found' })
})

describe('fetchStopTimetable', () => {
  it('joins each departure with its route', async () => {
    const client = createTestClient(({ service }) => {
      service(MobilityService, {
        getStop: ({ feedId, date }) => ({
          routes: [{ feedId, routeId: 'T1', shortName: 'T1', mode: Mode.TRAM }],
          departures: [
            { tripId: 'a', routeId: 'T1', headsign: 'Venezia', departure: `${date}T08:04:00+01:00`, scheduledDeparture: `${date}T08:00:00+01:00`, realtimeState: RealtimeState.UPDATED },
            { tripId: 'b', routeId: 'T1', departure: `${date}T08:10:00+01:00`, scheduledDeparture: `${date}T08:10:00+01:00` },
          ],
          alerts: [{ feedId, alertId: '1', header: 'Fermata spostata', effect: Alert_Effect.STOP_MOVED }],
        }),
      })
    })
    const { departures, alerts } = await client.fetchStopTimetable({ feedId: 'actv-aut', stopId: '6061', date: '2026-12-09' })
    expect(departures).toMatchObject([
      { trip_id: 'a', feed_id: 'actv-aut', route: { short_name: 'T1', mode: 'tram' }, departure: '2026-12-09T08:04:00+01:00', realtime_state: 'updated' },
      { trip_id: 'b', headsign: null, realtime_state: null },
    ])
    expect(alerts).toMatchObject([{ alert_id: '1', effect: 'stop_moved' }])
  })
})

describe('fetchTrip', () => {
  it('gives every stop with its best known times and its state', async () => {
    const at = (time: string) => `2026-12-09T${time}:00+01:00`
    const stop = (stopId: string) => ({ stopId, name: stopId, lat: 45.4, lon: 12.2 })
    const client = createTestClient(({ service }) => {
      service(MobilityService, {
        getTrip: ({ tripId }) => ({
          trip: { tripId, headsign: 'VENEZIA', shortName: '3632' },
          realtimeState: RealtimeState.UPDATED,
          geometry: { points: '_p~iF~ps|U_ulLnnqC' },
          stopTimes: [
            { stop: stop('a'), arrival: at('08:00'), departure: at('08:01') },
            { stop: stop('b'), arrival: at('08:07'), departure: at('08:07'), realtimeState: RealtimeState.UPDATED },
            { stop: stop('c'), arrival: at('08:09'), departure: at('08:09'), realtimeState: RealtimeState.CANCELED },
          ],
        }),
      })
    })
    expect(await client.fetchTrip({ feedId: 'f', tripId: 't', date: '2026-12-09' })).toEqual({
      feed_id: 'f',
      trip_id: 't',
      service_date: '2026-12-09',
      headsign: 'VENEZIA',
      short_name: '3632',
      realtime_state: 'updated',
      geometry: { type: 'LineString', coordinates: [[-120.2, 38.5], [-120.95, 40.7]] },
      stops: [
        { stop_id: 'a', name: 'a', lat: 45.4, lon: 12.2, arrival: at('08:00'), departure: at('08:01'), is_skipped: false, realtime_state: null },
        { stop_id: 'b', name: 'b', lat: 45.4, lon: 12.2, arrival: at('08:07'), departure: at('08:07'), is_skipped: false, realtime_state: 'updated' },
        { stop_id: 'c', name: 'c', lat: 45.4, lon: 12.2, arrival: at('08:09'), departure: at('08:09'), is_skipped: true, realtime_state: 'canceled' },
      ],
    })
  })
})

describe('live layers of the map', () => {
  const bbox: Bbox = [12.2, 45.4, 12.3, 45.5]

  it('converts the shared vehicles and the stations of a box', async () => {
    const client = createTestClient(({ service }) => {
      service(SharingService, {
        listSharingVehicles: ({ pageToken }) =>
          pageToken === ''
            ? { vehicles: [{ lat: 45.49, lon: 12.24, rental: { systemId: 'saetta', systemName: 'Saetta', mode: Mode.SCOOTER, vehicleId: 'a', motorized: true, rangeM: 9000 } }], nextPageToken: 'more' }
            : { vehicles: [{ lat: 45.48, lon: 12.23, rental: { systemId: 'saetta', systemName: 'Saetta', mode: Mode.BICYCLE, vehicleId: 'b' } }] },
        listSharingStations: () => ({
          stations: [{ systemId: 'bici', stationId: '1', name: 'Piazza Ferretto', lat: 45.491, lon: 12.242, vehicles: [{ mode: Mode.BICYCLE, count: 3 }], isRenting: true, isReturning: false }],
        }),
      })
    })
    const { vehicles, stations } = await client.fetchSharingArea({ bbox })
    expect(vehicles.map(({ rental }) => [rental.vehicle_id, rental.mode, rental.range_m])).toEqual([['a', 'scooter', 9000], ['b', 'bicycle', null]])
    expect(stations).toEqual([
      {
        system_id: 'bici', station_id: '1', name: 'Piazza Ferretto', lat: 45.491, lon: 12.242,
        vehicles: [{ mode: 'bicycle', count: 3 }], free_docks: null, is_renting: true, is_returning: false,
      },
    ])
  })

  it('converts the live positions and the routes they name', async () => {
    const vehicle = { feedId: 'actv-aut', vehicleId: '7', lat: 45.4, lon: 12.2, bearing: 0, routeId: '2', measuredAt: '2026-12-09T08:00:00+01:00' }
    const client = createTestClient(({ service }) => {
      service(RealtimeService, {
        // Only an area or only a route.
        listVehiclePositions: ({ bbox: box, routeId }) => ({ vehicles: box ? [vehicle] : [{ ...vehicle, vehicleId: '8', routeId, tripId: 't', serviceDate: '2026-12-09' }] }),
      })
      service(MobilityService, {
        listRoutes: ({ feedId }) => ({ routes: [{ feedId, routeId: '2', shortName: '2', mode: Mode.BUS, agencyName: 'ACTV' }] }),
      })
    })
    expect(await client.fetchVehiclePositions({ bbox })).toEqual([
      { feed_id: 'actv-aut', vehicle_id: '7', label: null, lat: 45.4, lon: 12.2, bearing: 0, route_id: '2', trip_id: null, service_date: null, measured_at: '2026-12-09T08:00:00+01:00' },
    ])
    expect(await client.fetchVehiclePositions({ feedId: 'actv-aut', routeId: '4L' })).toMatchObject([
      { vehicle_id: '8', route_id: '4L', trip_id: 't', service_date: '2026-12-09' },
    ])
    expect(await client.fetchRoutes({ feedId: 'actv-aut' })).toMatchObject([{ feed_id: 'actv-aut', route_id: '2', short_name: '2', mode: 'bus' }])
  })

  it('answers not_found on a core without the services, so the layers stop asking', async () => {
    const client = createTestClient(() => {})
    await expect(client.fetchSharingArea({ bbox })).rejects.toMatchObject({ code: 'not_found' })
    await expect(client.fetchVehiclePositions({ bbox })).rejects.toMatchObject({ code: 'not_found' })
  })
})

describe('failed calls', () => {
  it('keeps the contract error code and message of the core', async () => {
    const message = 'origin is more than 500 m from the street network'
    const client = createTestClient(({ service }) => {
      service(PlannerService, {
        plan: () => {
          throw new ConnectError(message, Code.FailedPrecondition, { 'tm-error-code': 'outside_coverage' })
        },
        // The same gRPC status as an unreachable core, but the core did answer.
        getInfo: () => {
          throw new ConnectError('core is still loading', Code.Unavailable, { 'tm-error-code': 'not_ready' })
        },
      })
    })
    const error = await client.fetchPlan({ request }).catch((reason: unknown) => reason)
    expect(isApiError(error)).toBe(true)
    expect(describeError({ error })).toMatchObject({
      title: "La partenza è fuori dall'area coperta.",
      technical: `outside_coverage: ${message}`,
      isRetryable: false,
    })
    await expect(client.fetchInfo()).rejects.toMatchObject({ code: 'not_ready', message: 'core is still loading' })
  })

  it('maps the failures that do not come from the core', async () => {
    const offline = createFetchClient(async () => {
      throw new TypeError('Failed to fetch')
    })
    await expect(offline.fetchInfo()).rejects.toMatchObject({ code: 'network', message: 'Failed to fetch' })
    const answer = (status: number, body = '', contentType = 'text/plain') =>
      createFetchClient(async () => new Response(body, { status, headers: { 'Content-Type': contentType } })).fetchPlan({ request })
    await expect(answer(502)).rejects.toMatchObject({ code: 'network', message: 'HTTP 502' })
    await expect(answer(429)).rejects.toMatchObject({ code: 'network' })
    await expect(answer(500)).rejects.toMatchObject({ code: 'internal', message: 'HTTP 500' })
    await expect(answer(501)).rejects.toMatchObject({ code: 'internal' })
    // A tunnel whose agent is away, not a core without the service: that one answers with a gRPC status.
    await expect(answer(404)).rejects.toMatchObject({ code: 'network', message: 'HTTP 404' })
    await expect(answer(200, '<!doctype html><title>app</title>', 'text/html')).rejects.toMatchObject({ code: 'bad_response' })
  })

  it('refuses a plan without its required parts', async () => {
    const client = createTestClient(({ service }) => {
      service(PlannerService, { plan: () => ({}) })
    })
    await expect(client.fetchPlan({ request })).rejects.toMatchObject({ code: 'bad_response', message: 'missing timing' })
  })

  it('reports an abort as an AbortError, not as a failure', async () => {
    const controller = new AbortController()
    const client = createFetchClient(
      (_url, init) =>
        new Promise((_resolve, reject) => {
          init?.signal?.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError')))
          controller.abort()
        }),
    )
    const error = await client.fetchPlan({ request, signal: controller.signal }).catch((reason: unknown) => reason)
    expect(isAbortError(error)).toBe(true)
  })
})

describe('mock client', () => {
  const client = createApiClient({
    config: { baseUrl: '', isMockEnabled: true, mockLatencyMs: 0, geocoderUrl: '' },
    transport: createRouterTransport(() => {}),
  })

  it('answers from the mock patterns: inclusive bbox, one entry per (feed_id, stop_id), sorted', async () => {
    // Around Mestre station: ACTV stops and the Trenitalia station shared by both rail patterns.
    const { stops: station } = await client.fetchStops({ bbox: [12.231, 45.4815, 12.2335, 45.4835] })
    expect(station.map((stop) => `${stop.feed_id}/${stop.name}`)).toEqual([
      'actv-aut/Stazione MESTRE FS C1',
      'actv-aut/Stazione MESTRE FS D1',
      'trenitalia-veneto/VENEZIA MESTRE',
    ])
    const keys = station.map((stop) => `${stop.feed_id}/${stop.stop_id}`)
    expect(new Set(keys).size).toBe(keys.length)
    expect([...keys].sort()).toEqual(keys)

    // The bounds are inclusive: a bbox collapsed onto one stop still returns it.
    const { stops: exact } = await client.fetchStops({ bbox: [12.23215, 45.4829, 12.23215, 45.4829] })
    expect(exact).toEqual([{ stop_id: '5001', name: 'Stazione MESTRE FS C1', lat: 45.4829, lon: 12.23215, feed_id: 'actv-aut' }])
    expect((await client.fetchStops({ bbox: [10, 40, 10.1, 40.1] })).stops).toEqual([])
  })
})
