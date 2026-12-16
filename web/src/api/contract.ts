/**
 * Core API types (`POST /plan`, `GET /info`, errors). Hand-kept mirror of
 * `contract/src/plan.rs` and `contract/src/common.rs`; `docs/contracts.md`
 * is normative.
 *
 * The fields marked M4a came with multi-graph (interregional) plans. The core
 * always sends them; a core older than M4a omits them, so the helpers in
 * `src/lib/` read them defensively (`?? null`, `?? []`).
 */

/** ISO 8601 / RFC 3339 instant with offset, e.g. `2026-11-30T08:17:00+01:00`. */
export type DateTimeString = string

/** `YYYY-MM-DD` */
export type DateString = string

/** `[min_lon, min_lat, max_lon, max_lat]` */
export type Bbox = [number, number, number, number]

export type Mode = 'walk' | 'bus' | 'tram' | 'rail' | 'ferry'

export interface LatLon {
  lat: number
  lon: number
}

/** GeoJSON LineString; coordinates are `[lon, lat]`. */
export interface LineString {
  type: 'LineString'
  coordinates: [number, number][]
}

export interface PlanRequest {
  from: LatLon
  to: LatLon
  /** RFC 3339, or local Europe/Rome time without offset. Omit for now. */
  departure?: string
  /** 3 to 5, default 3. */
  max_itineraries?: number
  /** Seconds after `departure` to search for trips: 1800 to 43200, default 10800 (3 h). */
  search_window_s?: number
  /** Longest street walk to the first stop and from the last stop (each): 100 to 5000 m, default 1000. */
  max_access_m?: number
}

export interface PlanResponse {
  itineraries: Itinerary[]
  timing: Timing
  /** M4a. Non-fatal problems, e.g. a graph left out of this plan; `[]` normally. */
  warnings: PlanWarning[]
}

export type WarningCode = 'graph_unavailable' | 'graph_out_of_range'

export interface PlanWarning {
  code: WarningCode
  /** The graph (= `feed_id`) concerned, if any. */
  graph_id: string | null
  message: string
}

export interface Itinerary {
  departure: DateTimeString
  arrival: DateTimeString
  duration_s: number
  transfers: number
  walk_distance_m: number
  legs: Leg[]
}

export interface Leg {
  mode: Mode
  /** M4a. Graph (= GTFS feed) of a transit leg; `null` for walk legs. */
  feed_id: string | null
  from: Place
  to: Place
  departure: DateTimeString
  arrival: DateTimeString
  duration_s: number
  distance_m: number
  /** `null` for walk legs. */
  route: LegRoute | null
  trip_id: string | null
  headsign: string | null
  intermediate_stops: StopCall[]
  geometry: LineString
}

export interface LegRoute {
  route_id: string
  /** M4a. Operator, from the feed's `agency.txt`; `null` when unknown. */
  agency_name: string | null
  short_name: string | null
  long_name: string | null
  /** `#RRGGBB` */
  color: string | null
  text_color: string | null
}

export interface Place {
  name: string
  lat: number
  lon: number
  stop_id: string | null
  /** M4a. Graph (= feed) of `stop_id` (ids are unique per feed only); `null` for request points. */
  feed_id: string | null
}

export interface StopCall {
  stop_id: string
  name: string
  lat: number
  lon: number
  arrival: DateTimeString
  departure: DateTimeString
}

export interface Timing {
  total_ms: number
  graph_ms: number
  graph_calls: number
  /** M4a. Wall time waiting on graphs; below `graph_ms` when calls overlapped. */
  graph_wall_ms: number
  /** M4a. RAPTOR rounds scanned (0 when no transit search ran). */
  rounds: number
  /** M4a. The graphs selected for this plan; graphs not listed were not called. */
  graphs: GraphTiming[]
}

/** `endpoint`: has a stop near the origin or destination; `bridge`: in the corridor between endpoint graphs. */
export type GraphRole = 'endpoint' | 'bridge'

export type GraphPlanStatus = 'used' | 'no_service' | 'out_of_range' | 'failed'

/** Per-graph share of a plan. */
export interface GraphTiming {
  graph_id: string
  role: GraphRole
  status: GraphPlanStatus
  calls: number
  /** Summed wall time of this graph's calls. */
  ms: number
}

/**
 * One stop of the core `GET /stops` list (map markers). Distinct from the
 * itinerary `StopCall`.
 */
export interface MapStop {
  stop_id: string
  name: string
  lat: number
  lon: number
  /** Graph id, as in `FeedSummary.feed_id`. */
  feed_id: string
}

export interface StopsResponse {
  /** Sorted by `feed_id`, then `stop_id`. */
  stops: MapStop[]
}

export interface InfoResponse {
  bbox: Bbox
  timezone: string
  /** One per regional graph that answered at startup (graph id = `feed_id`). */
  feeds: FeedSummary[]
  attributions: string[]
  /** M4a. Optional graphs that did not answer at startup; unused until the core restarts. */
  unavailable_graphs: string[]
}

export interface FeedSummary {
  feed_id: string
  name: string
  valid_from: DateString
  valid_to: DateString
  licence: Licence
  /** M4a. Coverage: bbox of the graph's stops linked to the street network, `null` if none. */
  bbox: Bbox | null
  /** M4a. Stops of the graph linked to the street network. */
  stop_count: number
  /** M4a. Modes of the graph's routes, sorted. */
  modes: Mode[]
  /** M4a. Graphs reachable from this one by an interchange walk. */
  connected_feeds: string[]
}

export interface Licence {
  name: string
  url: string
  attribution: string
}

export type ErrorCode =
  | 'invalid_request'
  | 'unauthorized'
  | 'not_found'
  | 'conflict'
  | 'payload_too_large'
  | 'outside_coverage'
  | 'date_out_of_range'
  | 'not_ready'
  | 'graph_unavailable'
  | 'internal'

export interface ErrorBody {
  error: {
    code: ErrorCode
    message: string
  }
}
