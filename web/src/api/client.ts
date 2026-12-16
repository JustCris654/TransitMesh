import { buildUrl, readApiConfig, type ApiConfig } from './config.ts'
import type { Bbox, FeedSummary, InfoResponse, Itinerary, Leg, MapStop, Place, PlanRequest, PlanResponse, StopsResponse } from './contract.ts'
import { createApiError, isErrorBody } from './errors.ts'
import { toStopsQuery } from '../lib/network-stops.ts'

export interface ApiClient {
  config: ApiConfig
  fetchInfo: (options?: { signal?: AbortSignal }) => Promise<InfoResponse>
  fetchPlan: (options: { request: PlanRequest; signal?: AbortSignal }) => Promise<PlanResponse>
  /** The stops of the loaded graphs inside `bbox` (`GET /stops`), of one graph with `graphId`. */
  fetchStops: (options: { bbox: Bbox; graphId?: string; signal?: AbortSignal }) => Promise<StopsResponse>
}

type FetchLike = (input: string, init?: RequestInit) => Promise<Response>

const GATEWAY_STATUSES = [502, 503, 504]

/**
 * Core API client. With `config.isMockEnabled` the calls are answered by the
 * fixture in `./mock/` (loaded lazily, so it stays out of the real bundle path).
 */
export function createApiClient({ config, fetchImpl = fetch }: { config: ApiConfig; fetchImpl?: FetchLike }): ApiClient {
  async function fetchInfo({ signal }: { signal?: AbortSignal } = {}) {
    if (config.isMockEnabled) {
      const mock = await import('./mock/mock-core.ts')
      await wait({ ms: Math.min(config.mockLatencyMs, 150), signal })
      return mock.buildMockInfo()
    }
    const body = await requestJson({ fetchImpl, url: buildUrl({ baseUrl: config.baseUrl, path: '/info' }), signal })
    if (!isInfoResponse(body)) throw createApiError({ code: 'bad_response', message: 'unexpected /info body', status: 200 })
    return normalizeInfoResponse(body)
  }

  async function fetchPlan({ request, signal }: { request: PlanRequest; signal?: AbortSignal }) {
    if (config.isMockEnabled) {
      const mock = await import('./mock/mock-core.ts')
      await wait({ ms: config.mockLatencyMs, signal })
      return mock.buildMockPlan({ request, nowMs: Date.now(), latencyMs: config.mockLatencyMs })
    }
    const body = await requestJson({
      fetchImpl,
      url: buildUrl({ baseUrl: config.baseUrl, path: '/plan' }),
      init: { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(request) },
      signal,
    })
    if (!isPlanResponse(body)) throw createApiError({ code: 'bad_response', message: 'unexpected /plan body', status: 200 })
    return normalizePlanResponse(body)
  }

  async function fetchStops({ bbox, graphId, signal }: { bbox: Bbox; graphId?: string; signal?: AbortSignal }) {
    if (config.isMockEnabled) {
      const mock = await import('./mock/mock-core.ts')
      await wait({ ms: Math.min(config.mockLatencyMs, 150), signal })
      return mock.buildMockStops({ bbox, graphId })
    }
    const body = await requestJson({
      fetchImpl,
      url: buildUrl({ baseUrl: config.baseUrl, path: `/stops?${toStopsQuery({ bbox, graphId })}` }),
      signal,
    })
    if (!isStopsResponse(body)) throw createApiError({ code: 'bad_response', message: 'unexpected /stops body', status: 200 })
    return body
  }

  return { config, fetchInfo, fetchPlan, fetchStops }
}

export const apiClient = createApiClient({ config: readApiConfig(import.meta.env) })

/** Minimal structural check of a `/plan` body; the contract guarantees the rest. */
export function isPlanResponse(value: unknown): value is PlanResponse {
  if (typeof value !== 'object' || value === null) return false
  const { itineraries, timing } = value as Partial<PlanResponse>
  return (
    Array.isArray(itineraries) &&
    typeof timing === 'object' &&
    timing !== null &&
    typeof timing.total_ms === 'number' &&
    typeof timing.graph_ms === 'number' &&
    typeof timing.graph_calls === 'number' &&
    itineraries.every((itinerary) => Array.isArray(itinerary?.legs))
  )
}

export function isInfoResponse(value: unknown): value is InfoResponse {
  if (typeof value !== 'object' || value === null) return false
  const { bbox, timezone, attributions } = value as Partial<InfoResponse>
  return Array.isArray(bbox) && bbox.length === 4 && typeof timezone === 'string' && Array.isArray(attributions)
}

/** Full check of a `/stops` body: every stop ends up on the map and in a popup. */
export function isStopsResponse(value: unknown): value is StopsResponse {
  if (typeof value !== 'object' || value === null) return false
  const { stops } = value as Partial<StopsResponse>
  return Array.isArray(stops) && stops.every(isMapStop)
}

function isMapStop(value: unknown): value is MapStop {
  if (typeof value !== 'object' || value === null) return false
  const { stop_id, name, lat, lon, feed_id } = value as Partial<MapStop>
  return (
    typeof stop_id === 'string' &&
    typeof name === 'string' &&
    typeof feed_id === 'string' &&
    typeof lat === 'number' &&
    Number.isFinite(lat) &&
    typeof lon === 'number' &&
    Number.isFinite(lon)
  )
}

/**
 * Fills the additive M4a fields a core older than multi-graph plans omits
 * (`warnings`, per-graph `timing`, `feed_id`, `agency_name`), so the rest of
 * the app can rely on the contract types.
 */
export function normalizePlanResponse(body: PlanResponse): PlanResponse {
  const timing = body.timing
  return {
    ...body,
    itineraries: body.itineraries.map(
      (itinerary): Itinerary => ({ ...itinerary, legs: itinerary.legs.map(normalizeLeg) }),
    ),
    timing: {
      ...timing,
      graph_wall_ms: typeof timing.graph_wall_ms === 'number' ? timing.graph_wall_ms : timing.graph_ms,
      rounds: typeof timing.rounds === 'number' ? timing.rounds : 0,
      graphs: Array.isArray(timing.graphs) ? timing.graphs : [],
    },
    warnings: Array.isArray(body.warnings) ? body.warnings : [],
  }
}

/** As `normalizePlanResponse`, for `/info`: per-graph coverage and `unavailable_graphs`. */
export function normalizeInfoResponse(body: InfoResponse): InfoResponse {
  return {
    ...body,
    feeds: (Array.isArray(body.feeds) ? body.feeds : []).map(
      (feed): FeedSummary => ({
        ...feed,
        bbox: Array.isArray(feed.bbox) && feed.bbox.length === 4 ? feed.bbox : null,
        stop_count: typeof feed.stop_count === 'number' ? feed.stop_count : 0,
        modes: Array.isArray(feed.modes) ? feed.modes : [],
        connected_feeds: Array.isArray(feed.connected_feeds) ? feed.connected_feeds : [],
      }),
    ),
    unavailable_graphs: Array.isArray(body.unavailable_graphs) ? body.unavailable_graphs : [],
  }
}

function normalizeLeg(leg: Leg): Leg {
  return {
    ...leg,
    feed_id: leg.feed_id ?? null,
    from: normalizePlace(leg.from),
    to: normalizePlace(leg.to),
    route: leg.route ? { ...leg.route, agency_name: leg.route.agency_name ?? null } : null,
  }
}

function normalizePlace(place: Place): Place {
  return { ...place, feed_id: place.feed_id ?? null }
}

async function requestJson({
  fetchImpl,
  url,
  init,
  signal,
}: {
  fetchImpl: FetchLike
  url: string
  init?: RequestInit
  signal?: AbortSignal
}): Promise<unknown> {
  let response: Response
  try {
    response = await fetchImpl(url, { ...init, signal, headers: { Accept: 'application/json', ...init?.headers } })
  } catch (error) {
    if (isAbortError(error)) throw error
    throw createApiError({ code: 'network', message: error instanceof Error ? error.message : String(error), status: null })
  }

  const body: unknown = await response.json().catch(() => null)
  if (response.ok) {
    if (body === null) throw createApiError({ code: 'bad_response', message: 'response is not JSON', status: response.status })
    return body
  }
  if (isErrorBody(body))
    throw createApiError({ code: body.error.code, message: body.error.message, status: response.status })
  // A gateway error without a contract body comes from a proxy in front of an unreachable core.
  if (GATEWAY_STATUSES.includes(response.status))
    throw createApiError({ code: 'network', message: `HTTP ${response.status}`, status: response.status })
  throw createApiError({
    code: response.status >= 500 ? 'internal' : 'bad_response',
    message: `HTTP ${response.status}`,
    status: response.status,
  })
}

export function isAbortError(error: unknown) {
  return error instanceof DOMException && error.name === 'AbortError'
}

function wait({ ms, signal }: { ms: number; signal?: AbortSignal }) {
  return new Promise<void>((resolve, reject) => {
    if (signal?.aborted) return reject(new DOMException('Aborted', 'AbortError'))
    const timer = setTimeout(resolve, ms)
    signal?.addEventListener('abort', () => {
      clearTimeout(timer)
      reject(new DOMException('Aborted', 'AbortError'))
    })
  })
}
