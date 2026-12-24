/**
 * The types the app works with. `./client.ts` builds them from the messages of
 * the public gRPC API (`proto/transitmesh/v1/`). A graph id is the `feed_id`
 * of its GTFS feed.
 */

/** ISO 8601 / RFC 3339 instant with offset, e.g. `2026-11-30T08:17:00+01:00`. */
export type DateTimeString = string

/** `YYYY-MM-DD` */
export type DateString = string

/** `[min_lon, min_lat, max_lon, max_lat]` */
export type Bbox = [number, number, number, number]

/** `scooter` is a kick scooter (monopattino), `moped` a sit-on one. */
export type SharingMode = 'bicycle' | 'scooter' | 'moped' | 'car'

export type TransitMode = 'bus' | 'tram' | 'rail' | 'ferry'

export type Mode = 'walk' | TransitMode | SharingMode

/** A vehicle of the traveller's own. */
export type OwnVehicleMode = Exclude<SharingMode, 'moped'>

/** `whole_way`: from door to door. `park`: left near a stop, and on by public transport. `on_board`: taken along. */
export type VehicleUse = 'whole_way' | 'park' | 'on_board'

export interface LatLon {
  lat: number
  lon: number
}

/** GeoJSON LineString; coordinates are `[lon, lat]`. */
export interface LineString {
  type: 'LineString'
  coordinates: [number, number][]
}

/** Any stop of a station, or of the stops that a traveller sees as one, names that place. */
export interface StopRef {
  feed_id: string
  stop_id: string
}

export interface PlanRequest {
  from: LatLon
  to: LatLon
  /** `from` is this place: the journey starts at any of its stops, without a walk. Of no effect with `on_board`. */
  from_place?: StopRef
  /** The same for `to`. */
  to_place?: StopRef
  /** RFC 3339, or local Europe/Rome time without offset. Omit for now. */
  departure?: string
  /** `departure` is the latest arrival instead; the search window goes back from it. */
  arrive_by?: boolean
  /** 3 to 5, default 3. */
  max_itineraries?: number
  /** Seconds after `departure` (before it with `arrive_by`) to search for trips: 1800 to 43200, default 10800 (3 h). */
  search_window_s?: number
  /** Longest street walk to the first stop and from the last stop (each): 100 to 5000 m, default 1000. */
  max_access_m?: number
  /** Shared vehicles the journey may use. Omit or leave empty for none. */
  sharing_modes?: SharingMode[]
  /** The most changes between rides, 0 for direct rides only. Omit for the core's own limit. */
  max_transfers?: number
  /** Transit modes the journey must not use. */
  avoid_modes?: TransitMode[]
  /** 0.5 to 2 m/s, default 1.3. */
  walk_speed_mps?: number
  /** Fill `alternatives` of every transit leg. */
  leg_alternatives?: boolean
  /** Fill `steps` of every walk leg. */
  walk_steps?: boolean
  /** Start on this vehicle, where it is at `departure`, and not at `from`. Not with `own_vehicle`. */
  on_board?: VehicleUnderWay
  /** Adds itineraries that use it; the others stay as they are. */
  own_vehicle?: OwnVehicle
}

export interface OwnVehicle {
  mode: OwnVehicleMode
  /** At least one of those in `InfoResponse.own_vehicles`. */
  uses: VehicleUse[]
  /** Where it stands, for the way back; not with `on_board`. Omit when the traveller has it at `from`. */
  parked_at?: LatLon
  /** The `Parking.parking_id` of that place, so that the answer describes it. */
  parking_id?: string
  /** 300 to 3600. Longest way on it to a stop, from one or between two. */
  max_ride_s?: number
  /** `on_board`: also take rides of which nobody knows whether they take a bicycle. */
  include_unknown?: boolean
}

export interface VehicleUnderWay {
  feed_id: string
  trip_id: string
  service_date: DateString
  /** Position in the stops of the trip of the next one, from 0. */
  next_index: number
}

export interface PlanResponse {
  itineraries: Itinerary[]
  timing: Timing
  /** Non-fatal problems, e.g. a graph left out of this plan; `[]` normally. */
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
  /** Of the walk legs only. */
  walk_distance_m: number
  /** How it uses the `own_vehicle` of the request; `null`: it does not. */
  vehicle_use: VehicleUse | null
  legs: Leg[]
}

export interface Leg {
  mode: Mode
  /** Graph (= GTFS feed) of a transit leg; `null` for walks, shared and own vehicles. */
  feed_id: string | null
  from: Place
  to: Place
  departure: DateTimeString
  arrival: DateTimeString
  duration_s: number
  distance_m: number
  /** `null` for walks, shared and own vehicles. */
  route: LegRoute | null
  trip_id: string | null
  /** `YYYY-MM-DD` of the trip, for `fetchTrip`; `null` for walks, shared and own vehicles. */
  service_date: DateString | null
  /** Number of a train; `null` for everything else. */
  trip_short_name: string | null
  /** Positions of `from` and `to` in the stops of the trip, from 0; `null` for walks, shared and own vehicles, and when the core does not say. */
  from_index: number | null
  to_index: number | null
  headsign: string | null
  intermediate_stops: StopCall[]
  geometry: LineString
  /** `null` without real-time data: `departure` and `arrival` are then the timetable's. */
  realtime_state: RealtimeState | null
  /** Times of the timetable, with real-time data only. */
  scheduled_departure: DateTimeString | null
  scheduled_arrival: DateTimeString | null
  /** In force for the trip, its route or the two stops. */
  alerts: Alert[]
  /** Set for the ride on a shared vehicle. */
  rental: RentalVehicle | null
  /** Set for a way on the own vehicle: this, not `mode`, tells it from a shared one. */
  own_vehicle: OwnRide | null
  /** Transit legs, when `on_board` was asked for: also in itineraries without the bicycle. */
  bicycles: BicycleRule | null
  /** Other departures between the same two stops, or others of the same places, by departure; `[]` unless asked for. */
  alternatives: LegAlternative[]
  /** The change before this ride leaves little time, and the next departure is far. */
  tight_change: boolean
  /** What to do along a walk or on an own bicycle, from `depart` to `arrive`; `[]` unless asked for. */
  steps: WalkStep[]
}

export type Maneuver = 'depart' | 'turn' | 'continue' | 'cross' | 'roundabout' | 'stairs' | 'elevator' | 'bridge' | 'underpass' | 'arrive'

export type Direction = 'straight' | 'slight_left' | 'left' | 'sharp_left' | 'slight_right' | 'right' | 'sharp_right'

/** One instruction of a walk, from where it starts to where the next one does. */
export interface WalkStep {
  /** `null`: one that this app does not know yet. */
  maneuver: Maneuver | null
  /** The turn where the step starts; for `arrive` the side of the place, for `depart` `null`. */
  direction: Direction | null
  /** The point of the leg's `geometry` where the step starts. */
  start_index: number
  distance_m: number
  /** The way that the step takes, `null` when it has no name. */
  name: string | null
  /** The way has no name of its own: `name` is that of the street next to it. */
  is_alongside: boolean
  /** For `cross`: the street, `null` when its name is not known. */
  crossed_street: string | null
  has_traffic_lights: boolean
}

export interface LegAlternative {
  mode: TransitMode
  feed_id: string
  from: Place
  to: Place
  departure: DateTimeString
  arrival: DateTimeString
  route: LegRoute
  trip_id: string
  /** `YYYY-MM-DD` of the trip, for `fetchTrip`. */
  service_date: DateString | null
  trip_short_name: string | null
  from_index: number | null
  to_index: number | null
  headsign: string | null
  /** As in the leg. */
  realtime_state: RealtimeState | null
  scheduled_departure: DateTimeString | null
  scheduled_arrival: DateTimeString | null
  /** `false`: it arrives too late for the rest of the itinerary, and says what missing the ride costs. */
  keeps_connections: boolean
  /** As in the leg. */
  bicycles: BicycleRule | null
}

/** A way on the own vehicle. Its times are without traffic. */
export interface OwnRide {
  /** Seconds of the leg before the vehicle moves, and after it has stopped. */
  take_s: number
  leave_s: number
  /** Where it is pushed: first and last point of the leg's `geometry`. */
  pushed: [number, number][]
}

/** `unknown` is no yes: the traveller has to ask. */
export type BicycleState = 'allowed' | 'not_allowed' | 'unknown'

/** Whether a ride takes a bicycle that is not folded. */
export interface BicycleRule {
  state: BicycleState
  /** The rule in words, in Italian. */
  note: string | null
  /** Page of the operator. */
  source_url: string | null
}

/** `updated`: predicted or measured; `added`: a trip that is not in the timetable. */
export type RealtimeState = 'updated' | 'canceled' | 'added'

export type AlertEffect =
  | 'no_service'
  | 'reduced_service'
  | 'significant_delays'
  | 'detour'
  | 'additional_service'
  | 'modified_service'
  | 'stop_moved'
  | 'other'

/** A service alert, in the language of the feed. */
export interface Alert {
  feed_id: string
  alert_id: string
  header: string
  description: string
  url: string | null
  effect: AlertEffect
  /** `null`: no known limit. */
  starts_at: DateTimeString | null
  ends_at: DateTimeString | null
}

/** A shared vehicle, or a kind of vehicle at a station, that can be rented. */
export interface RentalVehicle {
  system_id: string
  /** Name of the operator. */
  system_name: string
  mode: SharingMode
  /** `null` for a vehicle taken at a station. */
  vehicle_id: string | null
  type_name: string | null
  /** Has a motor: electric, assisted or fuel. */
  motorized: boolean
  /** Distance it can still go. */
  range_m: number | null
  /** Links that open the rental in the operator's app or site, as the operator gives them. */
  android_url: string | null
  ios_url: string | null
  web_url: string | null
  /** As the operator describes it. */
  price: string | null
}

export interface LegRoute {
  route_id: string
  /** Operator, from the feed's `agency.txt`; `null` when unknown. */
  agency_name: string | null
  short_name: string | null
  long_name: string | null
  /** `#RRGGBB` */
  color: string | null
  text_color: string | null
}

export interface Place {
  /** Empty where a shared vehicle is taken or left in the street, and for a parking place without a name. */
  name: string
  lat: number
  lon: number
  stop_id: string | null
  /** Graph (= feed) of `stop_id` (ids are unique per feed only); `null` for request points. */
  feed_id: string | null
  /** Set when the place is a sharing station, of the `system_id` of the leg's `rental`. */
  station_id: string | null
  /** Set where the own vehicle is left, and where it is taken again when the core knows the place. */
  parking: Parking | null
}

/** `car_park`: a public one beside a station, not meant for passengers. `none_known`: no place for bicycles is known at this stop. */
export type ParkingKind = 'bicycle_parking' | 'park_and_ride' | 'car_park' | 'none_known'

/** A place to leave the own vehicle. `null` is not known, which is not a no. */
export interface Parking {
  /** For `OwnVehicle.parking_id`. */
  parking_id: string | null
  /** `null`: one that this app does not know yet. */
  kind: ParkingKind | null
  covered: boolean | null
  supervised: boolean | null
  /** It has to be paid. */
  fee: boolean | null
  /** All places, not the free ones. */
  capacity: number | null
  /** In the syntax of OpenStreetMap: `Mo-Sa 06:00-23:00`. */
  opening_hours: string | null
}

export interface StopCall {
  stop_id: string
  name: string
  lat: number
  lon: number
  arrival: DateTimeString
  departure: DateTimeString
  /** The vehicle does not stop here on this trip. */
  is_skipped: boolean
}

export interface Timing {
  total_ms: number
  graph_ms: number
  graph_calls: number
  /** Wall time waiting on graphs; below `graph_ms` when calls overlapped. */
  graph_wall_ms: number
  /** RAPTOR rounds scanned (0 when no transit search ran). */
  rounds: number
  /** The graphs selected for this plan; graphs not listed were not called. */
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

/** One stop of the network, for the map markers. Distinct from the itinerary `StopCall`. */
export interface MapStop {
  stop_id: string
  name: string
  lat: number
  lon: number
  /** Graph id, as in `FeedSummary.feed_id`. */
  feed_id: string
}

/** What `GetStop` says about one service day of a stop. */
export interface StopTimetable {
  /** In time order; canceled ones included, with their timetable times. */
  departures: StopDeparture[]
  /** In force for the stop. */
  alerts: Alert[]
}

export interface StopDeparture {
  trip_id: string
  feed_id: string
  route: TransitRoute | null
  headsign: string | null
  /** Best known time: predicted with real-time data, else the timetable's. */
  departure: DateTimeString
  /** Time of the timetable; `null` for an added trip. */
  scheduled_departure: DateTimeString | null
  realtime_state: RealtimeState | null
}

/** A station, or a group of stops that a traveller sees as one. */
export interface StopPlace extends LatLon {
  name: string
  /** The municipality; `null` abroad, and when the core does not know it. */
  locality: string | null
  modes: Mode[]
  /** At least one; the main one first. */
  stops: MapStop[]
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
  /** Optional graphs that did not answer at startup; unused until the core restarts. */
  unavailable_graphs: string[]
  /** What `PlanRequest.own_vehicle` can ask for on this core. */
  own_vehicles: OwnVehicleUses[]
}

export interface OwnVehicleUses {
  mode: OwnVehicleMode
  uses: VehicleUse[]
}

export interface FeedSummary {
  feed_id: string
  name: string
  valid_from: DateString
  valid_to: DateString
  licence: Licence
  /** Coverage: bbox of the graph's stops linked to the street network, `null` if none. */
  bbox: Bbox | null
  /** Stops of the graph linked to the street network. */
  stop_count: number
  /** Modes of the graph's routes, sorted. */
  modes: Mode[]
  /** Graphs reachable from this one by an interchange walk. */
  connected_feeds: string[]
  /** `allowed` when at least one trip takes a bicycle on board. */
  bicycles: BicycleState
}

export interface Licence {
  name: string
  url: string
  attribution: string
}

/** A route as `MobilityService` gives it, outside an itinerary. */
export interface TransitRoute extends LegRoute {
  feed_id: string
  mode: Mode
}

/** One run of a trip, from its first to its last stop. */
export interface TripDetail {
  feed_id: string
  trip_id: string
  service_date: DateString
  headsign: string | null
  /** Number of a train; `null` for any other vehicle. */
  short_name: string | null
  realtime_state: RealtimeState | null
  stops: TripStop[]
  /** Straight lines between the stops when the feed has no shape. */
  geometry: LineString
}

export interface TripStop extends StopCall {
  /** `null`: the times are the timetable's, also for a stop the vehicle has left. */
  realtime_state: RealtimeState | null
}

/** A ride of a chosen journey, to ask how it stands now. */
export interface ItineraryRide {
  feed_id: string
  trip_id: string
  service_date: DateString
  from_index: number
  to_index: number
  from_stop_id: string | null
  to_stop_id: string | null
  /** Seconds on foot to the stop of the next ride, or to the destination. */
  walk_after_s: number
}

export interface RefreshRequest {
  /** Those that are left, the one under way first. */
  rides: ItineraryRide[]
  /** Where the journey ends, as in the plan. */
  to: LatLon
  to_place?: StopRef
  /** When the traveller can be, or was, at the first stop; `null` on board of the first ride. */
  ready_at: DateTimeString | null
  /** Also list the other departures of the rides that have not begun. */
  alternatives: boolean
  avoid_modes?: TransitMode[]
  walk_speed_mps?: number
}

/**
 * How a ride stands now. `unknown`: the feed does not have it any more;
 * `unavailable`: the feed did not answer. Both have only the id.
 */
export interface RideUpdate {
  feed_id: string
  trip_id: string
  service_date: DateString
  state: 'scheduled' | 'live' | 'canceled' | 'unknown' | 'unavailable'
  /** Times of the timetable, with `live` only. */
  scheduled_departure: DateTimeString | null
  scheduled_arrival: DateTimeString | null
  /** From the first to the last stop of the ride. */
  stops: StopUpdate[]
  vehicle: VehiclePosition | null
  /** Whether the change before the ride works; `null` when the core cannot say. */
  change: { spare_s: number; verdict: 'safe' | 'tight' | 'lost' } | null
  /** `[]`: nothing else leaves. `null`: not asked for. */
  alternatives: LegAlternative[] | null
}

export interface StopUpdate {
  stop_id: string
  arrival: DateTimeString
  departure: DateTimeString
  is_skipped: boolean
  /** `null`: the times are the timetable's, also for a stop the vehicle has left. */
  realtime_state: RealtimeState | null
}

/** Last known position of a bus, tram, train or boat. */
export interface VehiclePosition {
  feed_id: string
  vehicle_id: string
  /** Name for passengers, such as the fleet number. */
  label: string | null
  lat: number
  lon: number
  /** Degrees clockwise from north. */
  bearing: number | null
  route_id: string | null
  trip_id: string | null
  /** Service date of `trip_id`. */
  service_date: DateString | null
  measured_at: DateTimeString
}

/** A vehicle outside stations that can be rented now. */
export interface SharedVehicle extends LatLon {
  rental: RentalVehicle
}

export interface SharingStation extends LatLon {
  system_id: string
  station_id: string
  name: string
  /** What can be rented here now; a mode with none may be missing. */
  vehicles: { mode: SharingMode; count: number }[]
  /** Free places to return a vehicle; `null` when the operator does not say. */
  free_docks: number | null
  is_renting: boolean
  is_returning: boolean
}

/** The shared vehicles and stations of an area. */
export interface SharingArea {
  vehicles: SharedVehicle[]
  stations: SharingStation[]
}

/** An operator of shared vehicles the core reads. */
export interface SharingSystem {
  system_id: string
  name: string
  /** What it rents. */
  modes: SharingMode[]
  licence: Licence | null
  /** When the core last read its data; `null`: not yet. */
  updated_at: DateTimeString | null
}

/** Error codes of the core, sent in the `tm-error-code` trailer. */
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
