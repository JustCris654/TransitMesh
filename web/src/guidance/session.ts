import { apiClient } from '../api/client.ts'
import type { Itinerary, PlanRequest } from '../api/contract.ts'
import { isApiError } from '../api/errors.ts'
import { watchPosition } from '../device/position.ts'
import { giveSignal, unlockSound } from '../device/signals.ts'
import { keepScreenOn } from '../device/wake-lock.ts'
import { deleteJourney, saveJourney, type GuidedJourney } from '../lib/guided-journey.ts'
import { step } from './engine.ts'
import { SIGNALS, type Message } from './messages.ts'
import { isRecordingWanted, saveEvent } from './recorder.ts'
import * as set from './settings.ts'
import { getNeeds, isForgotten, type GuidanceEvent, type GuidanceState, type Needs } from './state.ts'

/** An event without its time: the session adds it. */
type WithoutTime<T> = T extends unknown ? Omit<T, 'atMs'> : never
export type SessionEvent = WithoutTime<GuidanceEvent>

export interface SessionView {
  state: GuidanceState
  /** The last message, and when it came. */
  message: (Message & { atMs: number }) | null
  /** `false`: the traveller or the browser refuses the position; `null` until they are asked. */
  isPositionAllowed: boolean | null
  /** The browser keeps the screen on. */
  isScreenKept: boolean
  /** The core did not answer the last search: it is sent again. */
  isSearchFailed: boolean
}

/** An answer that takes longer is asked for again. */
const REQUEST_TIMEOUT_MS = 10_000

/**
 * Runs the engine on the phone: position, clock, screen, signals and the calls
 * to the core. Everything pauses while the page is hidden.
 */
export function startSession({ journey, onChange }: { journey: GuidedJourney; onChange: (view: SessionView) => void }) {
  const controllers = new Set<AbortController>()
  let isRecording = isRecordingWanted()
  let stopPosition: (() => void) | null = null
  let letScreenOff: (() => void) | null = null
  let isRefreshing = false
  let refreshedFor = ''
  let refreshAtMs = 0
  let searching: PlanRequest | null = null
  let searchAtMs = 0
  // An older core can have none of the two.
  let hasRefresh = true
  let hasVehicles = true
  /** Trips that a new timetable does not have. */
  const unknownTrips = new Set<string | null>()

  // What cannot be started or drawn must not come back with the next visit: it is saved below, once it runs.
  deleteJourney()
  const toStart = (itinerary: Itinerary, isResumed: boolean) => ({ type: 'start' as const, atMs: Date.now(), itinerary, request: journey.request, timeZone: journey.timeZone, isResumed })
  const start = toStart(journey.itinerary, journey.isResumed)
  let view: SessionView = { state: step(null, start).state, message: null, isPositionAllowed: null, isScreenKept: true, isSearchFailed: false }
  record(start)

  function record(event: GuidanceEvent) {
    // Nothing more after the arrival. A phone without room for the track still guides.
    if (isRecording && event.type !== 'tick' && view.state.phase !== 'done') void saveEvent(event).catch(() => {})
  }

  function update(change: Partial<SessionView>) {
    view = { ...view, ...change }
    onChange(view)
  }

  function send(event: SessionEvent) {
    const timed = { ...event, atMs: Date.now() } as GuidanceEvent
    record(timed)
    const { state, messages } = step(view.state, timed)
    const hasChanged = state.itinerary !== view.state.itinerary
    const hasEnded = state.phase === 'done' && view.state.phase !== 'done'
    for (const message of messages) giveSignal(SIGNALS[message.id])
    const last = messages[messages.length - 1]
    update({ state, message: last ? { ...last, atMs: timed.atMs } : view.message })
    if (hasEnded) deleteJourney()
    else if (hasChanged && state.phase !== 'done') saveJourney({ itinerary: state.itinerary, request: state.request, timeZone: state.timeZone })
  }

  /** Every second while the page is on the screen. */
  function tick() {
    if (document.hidden) return
    send({ type: 'tick' })
    const needs = getNeeds(view.state)
    const { rides, refreshS, search } = needs
    const nowMs = Date.now()
    // Another ride is wanted at once, the same ones at their pace.
    const key = rides.map((ride) => ride.trip_id).join(' ')
    if (rides.length > 0 && !isRefreshing && (key !== refreshedFor || nowMs >= refreshAtMs)) {
      refreshedFor = key
      refreshAtMs = nowMs + refreshS * 1000
      void refresh(needs)
    }
    if (search && search !== searching && nowMs >= searchAtMs) void findJourneys(search)
    if (!isForgotten(view.state)) letScreenOff ??= keepScreenOn((isScreenKept) => update({ isScreenKept }))
    else if (letScreenOff) {
      letScreenOff()
      letScreenOff = null
    }
    // Long enough on the screen after the arrival.
    if (view.state.phase === 'done' && nowMs - view.state.phaseMs > set.CLOSE_AFTER_S * 1000) stopPosition?.()
  }

  /** One call for all rides, and once for each the whole line of its trip. A core without that call gives trips and vehicles. */
  async function refresh({ rides, vehicleOf, lines, refresh }: Needs) {
    isRefreshing = true
    const request = hasRefresh ? refresh : null
    const asked = request ? lines.filter((ride) => !unknownTrips.has(ride.trip_id)) : rides
    const [updates, trips, vehicles] = await Promise.all([
      request && ask((signal) => apiClient.refreshItinerary({ request, signal })),
      Promise.all(asked.map((ride) => ask((signal) => apiClient.fetchTrip({ feedId: ride.feed_id ?? '', tripId: ride.trip_id ?? '', date: ride.service_date ?? '', signal })))),
      !request && vehicleOf && hasVehicles ? ask((signal) => apiClient.fetchVehiclePositions({ feedId: vehicleOf.feed_id ?? '', routeId: vehicleOf.route?.route_id ?? '', signal })) : null,
    ])
    isRefreshing = false
    if (document.hidden || isOver) return
    if (vehicles?.isUnknown) hasVehicles = false
    if (updates?.isUnknown) {
      hasRefresh = false
      refreshAtMs = 0
    }
    for (const [index, ride] of asked.entries()) if (trips[index].isUnknown) unknownTrips.add(ride.trip_id)
    // A feed that is down does not fail the call: with no ride known, nothing is new.
    const isFailed = updates ? !updates.value?.some(({ state }) => state !== 'unavailable') : trips.every(({ value, isUnknown }) => value === null && !isUnknown)
    send({ type: 'refresh', trips: trips.flatMap(({ value }) => value ?? []), vehicles: vehicles?.value ?? [], updates: updates?.value ?? undefined, isFailed })
  }

  async function findJourneys(request: PlanRequest) {
    searching = request
    const fallback = view.state.search?.fallback
    let { value, isUnknown } = await ask((signal) => apiClient.fetchPlan({ request, signal }))
    if (isUnknown && fallback) ({ value, isUnknown } = await ask((signal) => apiClient.fetchPlan({ request: fallback, signal })))
    if (isOver || searching !== request) return
    searching = null
    if (value === null && !isUnknown) {
      searchAtMs = Date.now() + set.RETRY_S * 1000
      return update({ isSearchFailed: true })
    }
    update({ isSearchFailed: false })
    if (getNeeds(view.state).search === request) send({ type: 'plan', itineraries: value?.itineraries ?? [] })
  }

  /** `isUnknown`: the core answered that it has no such thing, so asking again is useless. */
  async function ask<T>(call: (signal: AbortSignal) => Promise<T>): Promise<{ value: T | null; isUnknown: boolean }> {
    const controller = new AbortController()
    controllers.add(controller)
    const timer = setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS)
    try {
      return { value: await call(controller.signal), isUnknown: false }
    } catch (error) {
      return { value: null, isUnknown: isApiError(error) && !['network', 'too_many_requests', 'not_ready', 'graph_unavailable', 'timeout', 'internal', 'bad_response'].includes(error.code) }
    } finally {
      clearTimeout(timer)
      controllers.delete(controller)
    }
  }

  function followPosition() {
    stopPosition?.()
    stopPosition = watchPosition({
      onPosition: (position) => send({ type: 'position', ...position }),
      onAccess: (isAllowed) => isAllowed !== view.isPositionAllowed && update({ isPositionAllowed: isAllowed }),
    })
  }

  function handleVisibility() {
    send({ type: document.hidden ? 'hidden' : 'visible' })
    if (document.hidden) {
      stopPosition?.()
      for (const controller of controllers) controller.abort()
      return
    }
    if (view.state.phase === 'done') return
    refreshAtMs = 0
    unlockSound()
    followPosition()
    tick()
  }

  let isOver = false
  saveJourney(journey)
  followPosition()
  document.addEventListener('visibilitychange', handleVisibility)
  const timer = setInterval(tick, 1000)
  // Not in this call: the caller has nothing to show it with yet.
  queueMicrotask(() => !isOver && tick())

  return {
    send,
    /** From now on. The recording starts with the journey as it is. */
    setRecording(isWanted: boolean) {
      isRecording = isWanted
      if (isWanted) record(toStart(view.state.itinerary, false))
    },
    stop() {
      isOver = true
      clearInterval(timer)
      document.removeEventListener('visibilitychange', handleVisibility)
      stopPosition?.()
      letScreenOff?.()
      for (const controller of controllers) controller.abort()
    },
  }
}

export type Session = ReturnType<typeof startSession>
