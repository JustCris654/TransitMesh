import { describe, expect, it } from 'vitest'
import { createApiClient, isInfoResponse, isPlanResponse, isStopsResponse, normalizeInfoResponse, normalizePlanResponse } from './client.ts'
import type { InfoResponse, PlanResponse } from './contract.ts'
import { buildUrl, parseBooleanFlag, readApiConfig } from './config.ts'
import { createApiError, describeError, isApiError, isErrorBody } from './errors.ts'

const realConfig = { baseUrl: 'http://core.test', isMockEnabled: false, mockLatencyMs: 0 }

function jsonResponse(status: number, body: unknown) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}

describe('config', () => {
  it('parses the mock flag and trims the base URL', () => {
    expect(readApiConfig({ VITE_TM_MOCK: 'TRUE', VITE_TM_CORE_BASE_URL: ' http://localhost:8080/ ' })).toEqual({
      baseUrl: 'http://localhost:8080',
      isMockEnabled: true,
      mockLatencyMs: 450,
    })
    expect(readApiConfig({ VITE_TM_MOCK_LATENCY_MS: '0' }).mockLatencyMs).toBe(0)
    expect(parseBooleanFlag('false')).toBe(false)
    expect(parseBooleanFlag(undefined)).toBe(false)
    expect(parseBooleanFlag('1')).toBe(true)
    expect(buildUrl({ baseUrl: '', path: '/plan' })).toBe('/plan')
  })
})

describe('defaults', () => {
  it('talks to the real core through the dev proxy unless VITE_TM_MOCK is switched on', () => {
    expect(readApiConfig({})).toEqual({ baseUrl: '', isMockEnabled: false, mockLatencyMs: 450 })
    expect(readApiConfig({ VITE_TM_MOCK: 'false', VITE_TM_CORE_BASE_URL: '' }).isMockEnabled).toBe(false)
  })
})

describe('describeError', () => {
  const validity = { from: '2026-11-16', to: '2027-01-15' }
  const describeCode = (code: Parameters<typeof createApiError>[0]['code'], message: string, status: number | null = 422) =>
    describeError({ error: createApiError({ code, message, status }), validity })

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
    const message = 'departure date 2027-03-01 is outside the timetable validity 2026-11-16..2027-01-15'
    expect(describeCode('date_out_of_range', message)).toEqual({
      title: "La data scelta è fuori dal periodo di validità dell'orario.",
      hint: 'Orari disponibili dal 16 novembre 2026 al 15 gennaio 2027.',
      technical: `date_out_of_range: ${message}`,
      isRetryable: false,
    })
    const withoutInfo = describeError({ error: createApiError({ code: 'date_out_of_range', message, status: 422 }) })
    expect(withoutInfo.hint).toBe('Scegli una data più vicina a oggi.')
  })

  it('offers a retry only for failures that can pass', () => {
    expect(describeCode('graph_unavailable', 'graph /v1/calendar: client error (Connect)', 502)).toMatchObject({
      title: 'Orari del trasporto pubblico non disponibili al momento.',
      isRetryable: true,
    })
    expect(describeCode('not_ready', 'core is still loading', 503)).toMatchObject({
      title: 'Il servizio si sta avviando.',
      hint: 'Riprova tra qualche secondo.',
      isRetryable: true,
    })
    expect(describeCode('network', 'HTTP 502', 502).isRetryable).toBe(true)
    expect(describeCode('internal', 'boom', 500).isRetryable).toBe(true)
    expect(describeCode('invalid_request', 'max_itineraries must be 3..=5', 400).isRetryable).toBe(false)
  })

  it('keeps the raw message out of the Italian text and handles non-API errors', () => {
    const described = describeCode('internal', 'thread panicked', 500)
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

describe('error bodies', () => {
  it('recognises the contract error shape only', () => {
    expect(isErrorBody({ error: { code: 'outside_coverage', message: 'origin is far' } })).toBe(true)
    expect(isErrorBody({ error: { code: 'unauthorized', message: 'bad token' } })).toBe(true)
    expect(isErrorBody({ error: { code: 'conflict', message: 'feed already registered' } })).toBe(true)
    expect(isErrorBody({ error: { code: 'teapot', message: 'x' } })).toBe(false)
    expect(isErrorBody({ error: 'boom' })).toBe(false)
    expect(isErrorBody(null)).toBe(false)
  })
})

describe('createApiClient', () => {
  it('POSTs the request as JSON and returns the plan', async () => {
    const calls: { url: string; init?: RequestInit }[] = []
    const client = createApiClient({
      config: realConfig,
      fetchImpl: async (url, init) => {
        calls.push({ url, init })
        return jsonResponse(200, { itineraries: [], timing: { total_ms: 3, graph_ms: 1, graph_calls: 2 } })
      },
    })
    const request = { from: { lat: 45.4915, lon: 12.243 }, to: { lat: 45.4365, lon: 12.317 } }
    const plan = await client.fetchPlan({ request })
    expect(plan.timing.graph_calls).toBe(2)
    expect(calls[0].url).toBe('http://core.test/plan')
    expect(calls[0].init?.method).toBe('POST')
    expect(JSON.parse(String(calls[0].init?.body))).toEqual(request)
  })

  it('turns contract errors into ApiErrors with code and status', async () => {
    const client = createApiClient({
      config: realConfig,
      fetchImpl: async () => jsonResponse(422, { error: { code: 'outside_coverage', message: 'origin is more than 500 m from the street network' } }),
    })
    const error = await client.fetchPlan({ request: { from: { lat: 45, lon: 13 }, to: { lat: 45, lon: 12 } } }).catch((reason: unknown) => reason)
    expect(isApiError(error)).toBe(true)
    expect(error).toMatchObject({ code: 'outside_coverage', status: 422 })
    expect(describeError({ error })).toMatchObject({
      title: "La partenza è fuori dall'area coperta.",
      technical: 'outside_coverage: origin is more than 500 m from the street network',
      isRetryable: false,
    })
  })

  it('maps non-contract failures to internal / bad_response / network', async () => {
    const request = { from: { lat: 45, lon: 12 }, to: { lat: 45, lon: 12 } }
    const crashed = createApiClient({ config: realConfig, fetchImpl: async () => new Response('<html>', { status: 500 }) })
    await expect(crashed.fetchPlan({ request })).rejects.toMatchObject({ code: 'internal', status: 500 })

    const proxy = createApiClient({ config: realConfig, fetchImpl: async () => new Response('', { status: 502 }) })
    await expect(proxy.fetchPlan({ request })).rejects.toMatchObject({ code: 'network', status: 502 })

    const graphDown = createApiClient({
      config: realConfig,
      fetchImpl: async () => jsonResponse(502, { error: { code: 'graph_unavailable', message: 'graph timed out' } }),
    })
    await expect(graphDown.fetchPlan({ request })).rejects.toMatchObject({ code: 'graph_unavailable', status: 502 })

    const garbage = createApiClient({ config: realConfig, fetchImpl: async () => jsonResponse(200, { hello: 'world' }) })
    await expect(garbage.fetchPlan({ request })).rejects.toMatchObject({ code: 'bad_response' })

    const offline = createApiClient({
      config: realConfig,
      fetchImpl: async () => {
        throw new TypeError('Failed to fetch')
      },
    })
    await expect(offline.fetchInfo()).rejects.toMatchObject({ code: 'network', status: null })
  })

  it('parses the multi-graph fields of /plan (docs/contracts.md 3.3)', async () => {
    const place = { name: 'VENEZIA MESTRE', lat: 45.482031, lon: 12.23208, stop_id: '830002589', feed_id: 'trenitalia-veneto' }
    const body = {
      itineraries: [
        {
          departure: '2026-12-01T08:23:00+01:00',
          arrival: '2026-12-01T08:38:00+01:00',
          duration_s: 900,
          transfers: 0,
          walk_distance_m: 0,
          legs: [
            {
              mode: 'rail',
              feed_id: 'trenitalia-veneto',
              from: place,
              to: { ...place, name: 'PADOVA' },
              departure: '2026-12-01T08:23:00+01:00',
              arrival: '2026-12-01T08:38:00+01:00',
              duration_s: 900,
              distance_m: 28428,
              route: { route_id: 'r', agency_name: 'TRENITALIA', short_name: '0083_RV', long_name: 'Regionale Veloce', color: null, text_color: null },
              trip_id: 't',
              headsign: null,
              intermediate_stops: [],
              geometry: { type: 'LineString', coordinates: [[12.23208, 45.482031], [11.880803, 45.417791]] },
            },
          ],
        },
      ],
      timing: {
        total_ms: 42,
        graph_ms: 14,
        graph_calls: 14,
        graph_wall_ms: 11,
        rounds: 4,
        graphs: [{ graph_id: 'trenitalia-veneto', role: 'endpoint', status: 'used', calls: 5, ms: 3 }],
      },
      warnings: [{ code: 'graph_out_of_range', graph_id: 'mom-treviso', message: 'out' }],
    }
    const client = createApiClient({ config: realConfig, fetchImpl: async () => jsonResponse(200, body) })
    const plan = await client.fetchPlan({ request: { from: { lat: 45.48, lon: 12.23 }, to: { lat: 45.41, lon: 11.88 } } })
    expect(plan).toEqual(body)
    const [leg] = plan.itineraries[0].legs
    expect([leg.mode, leg.feed_id, leg.route?.agency_name, leg.from.feed_id]).toEqual(['rail', 'trenitalia-veneto', 'TRENITALIA', 'trenitalia-veneto'])
    expect(plan.timing.graphs[0]).toEqual({ graph_id: 'trenitalia-veneto', role: 'endpoint', status: 'used', calls: 5, ms: 3 })
    expect(plan.warnings[0].code).toBe('graph_out_of_range')
  })

  it('fills the additive fields a pre-M4a core omits', () => {
    const legacyPlace = { name: 'MESTRE CENTRO A1', lat: 45.49316, lon: 12.245396, stop_id: '6027' }
    const legacy = {
      itineraries: [
        {
          legs: [
            { mode: 'tram', from: legacyPlace, to: legacyPlace, route: { route_id: 'T1_UM', short_name: 'T1' } },
            { mode: 'walk', from: legacyPlace, to: legacyPlace, route: null },
          ],
        },
      ],
      timing: { total_ms: 84, graph_ms: 31, graph_calls: 6 },
    } as unknown as PlanResponse
    const plan = normalizePlanResponse(legacy)
    expect(plan.warnings).toEqual([])
    expect(plan.timing).toEqual({ total_ms: 84, graph_ms: 31, graph_calls: 6, graph_wall_ms: 31, rounds: 0, graphs: [] })
    const [tram, walk] = plan.itineraries[0].legs
    expect([tram.feed_id, tram.from.feed_id, tram.to.feed_id, tram.route?.agency_name]).toEqual([null, null, null, null])
    expect(walk.route).toBeNull()
  })

  it('parses the per-graph coverage of /info and defaults it for an older core', async () => {
    const feed = {
      feed_id: 'mom-treviso',
      name: 'MOM Mobilità di Marca (Treviso buses)',
      valid_from: '2026-11-29',
      valid_to: '2027-03-31',
      licence: { name: 'CC BY 4.0', url: 'https://creativecommons.org/licenses/by/4.0/', attribution: 'MOM' },
    }
    const coverage = { bbox: [11.53, 45.4, 12.84, 46.18], stop_count: 4358, modes: ['bus'], connected_feeds: ['actv-aut'] }
    const body = { bbox: [11.49, 44.98, 12.9, 46.22], timezone: 'Europe/Rome', feeds: [{ ...feed, ...coverage }], attributions: ['x'], unavailable_graphs: ['tper-bo'] }
    const client = createApiClient({ config: realConfig, fetchImpl: async () => jsonResponse(200, body) })
    const info = await client.fetchInfo()
    expect(info).toEqual(body)
    expect(info.feeds[0]).toMatchObject(coverage)

    const legacy = normalizeInfoResponse({ ...body, feeds: [feed], unavailable_graphs: undefined } as unknown as InfoResponse)
    expect(legacy.feeds[0]).toMatchObject({ bbox: null, stop_count: 0, modes: [], connected_feeds: [] })
    expect(legacy.unavailable_graphs).toEqual([])
    expect(isInfoResponse({ bbox: [1, 2, 3], timezone: 'Europe/Rome', attributions: [] })).toBe(false)
  })

  it('validates plan bodies structurally', () => {
    expect(isPlanResponse({ itineraries: [{ legs: [] }], timing: { total_ms: 1, graph_ms: 1, graph_calls: 1 } })).toBe(true)
    expect(isPlanResponse({ itineraries: [], timing: null })).toBe(false)
  })
})

describe('fetchStops', () => {
  const stops = [
    { stop_id: '6027', name: 'MESTRE CENTRO A1', lat: 45.49316, lon: 12.245396, feed_id: 'actv-aut' },
    { stop_id: '6055', name: 'San Marco Manuzio', lat: 45.492332, lon: 12.24823, feed_id: 'actv-aut' },
  ]
  const mockConfig = { baseUrl: '', isMockEnabled: true, mockLatencyMs: 0 }
  const forbiddenFetch = async () => {
    throw new Error('the mock client must not call fetch')
  }

  it('GETs /stops with the bbox (and graph_id) and returns the stops (docs/contracts.md 3.4)', async () => {
    const calls: { url: string; init?: RequestInit }[] = []
    const client = createApiClient({
      config: realConfig,
      fetchImpl: async (url, init) => {
        calls.push({ url, init })
        return jsonResponse(200, { stops })
      },
    })
    const controller = new AbortController()
    expect(await client.fetchStops({ bbox: [12.24, 45.49, 12.25, 45.5], signal: controller.signal })).toEqual({ stops })
    expect(calls[0].url).toBe('http://core.test/stops?bbox=12.24,45.49,12.25,45.5')
    expect(calls[0].init?.method).toBeUndefined()
    expect(calls[0].init?.signal).toBe(controller.signal)

    await client.fetchStops({ bbox: [12.24, 45.49, 12.25, 45.5], graphId: 'actv-aut' })
    expect(calls[1].url).toBe('http://core.test/stops?bbox=12.24,45.49,12.25,45.5&graph_id=actv-aut')
  })

  it('rejects bodies that are not a stop list, and passes contract errors on', async () => {
    const bbox: [number, number, number, number] = [12.24, 45.49, 12.25, 45.5]
    const garbage = createApiClient({ config: realConfig, fetchImpl: async () => jsonResponse(200, { stops: [{ stop_id: '6027', name: 'x' }] }) })
    await expect(garbage.fetchStops({ bbox })).rejects.toMatchObject({ code: 'bad_response', status: 200 })
    const missing = createApiClient({ config: realConfig, fetchImpl: async () => jsonResponse(200, { itineraries: [] }) })
    await expect(missing.fetchStops({ bbox })).rejects.toMatchObject({ code: 'bad_response' })

    const unknownGraph = createApiClient({
      config: realConfig,
      fetchImpl: async () => jsonResponse(400, { error: { code: 'invalid_request', message: 'unknown graph_id mock-bus' } }),
    })
    await expect(unknownGraph.fetchStops({ bbox, graphId: 'mock-bus' })).rejects.toMatchObject({ code: 'invalid_request', status: 400 })
    const loading = createApiClient({
      config: realConfig,
      fetchImpl: async () => jsonResponse(503, { error: { code: 'not_ready', message: 'core is still loading' } }),
    })
    await expect(loading.fetchStops({ bbox })).rejects.toMatchObject({ code: 'not_ready', status: 503 })
  })

  it('validates stop bodies structurally', () => {
    expect(isStopsResponse({ stops })).toBe(true)
    expect(isStopsResponse({ stops: [] })).toBe(true)
    expect(isStopsResponse({ stops: [{ ...stops[0], lat: '45.49' }] })).toBe(false)
    expect(isStopsResponse({ stops: [{ ...stops[0], feed_id: null }] })).toBe(false)
    expect(isStopsResponse({ stops: null })).toBe(false)
    expect(isStopsResponse(null)).toBe(false)
  })

  it('answers from the mock patterns: inclusive bbox, one entry per (feed_id, stop_id), sorted', async () => {
    const client = createApiClient({ config: mockConfig, fetchImpl: forbiddenFetch })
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

  it('filters the mock stops by graph_id and refuses unknown graphs and bad bboxes', async () => {
    const client = createApiClient({ config: mockConfig, fetchImpl: forbiddenFetch })
    const region: [number, number, number, number] = [11.4, 44.9, 12.9, 46.3]
    const all = (await client.fetchStops({ bbox: region })).stops
    expect([...new Set(all.map((stop) => stop.feed_id))]).toEqual(['actv-aut', 'mom-treviso', 'trenitalia-veneto'])
    const rail = (await client.fetchStops({ bbox: region, graphId: 'trenitalia-veneto' })).stops
    expect(rail.length).toBeGreaterThan(0)
    expect(rail).toEqual(all.filter((stop) => stop.feed_id === 'trenitalia-veneto'))
    expect(rail.filter((stop) => stop.name === 'VENEZIA MESTRE')).toHaveLength(1)

    await expect(client.fetchStops({ bbox: region, graphId: 'atv-verona' })).rejects.toMatchObject({ code: 'invalid_request', status: 400 })
    await expect(client.fetchStops({ bbox: [12.9, 44.9, 11.4, 46.3] })).rejects.toMatchObject({ code: 'invalid_request', status: 400 })
  })
})
