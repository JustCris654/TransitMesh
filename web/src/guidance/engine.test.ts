import { beforeEach, describe, expect, it } from 'vitest'
import type { Direction, Itinerary, LatLon, Leg, PlanRequest, TripDetail, VehiclePosition } from '../api/contract.ts'
import { haversineMetres, toLatLon, toLonLat } from '../lib/geo.ts'
import { getDepartureTime, getLiveStatus } from '../lib/realtime.ts'
import { formatAtStop, formatRfc3339 } from '../lib/time.ts'
import { step } from './engine.ts'
import changeFixture from './fixtures/mestre-rialto-4l-boat.json'
import busFixture from './fixtures/mestre-venezia-4l.json'
import timetableFixture from './fixtures/rovereto-marco-1.json'
import walkFixture from './fixtures/rovereto-rosmini-walk.json'
import trainFixture from './fixtures/trento-rovereto-train.json'
import { getPointAt, slicePath, toPath } from './path.ts'
import { replay } from './replay.ts'
import { play, predict, toWalk, Traveller, type Journey, type Played, type PlayOptions } from './simulation.ts'
import { getAlightMs, getNeeds, hasSignal, type GuidanceEvent, type GuidanceState } from './state.ts'
import { applyTrip, getLag, toTrack } from './track.ts'
import { getNextTurns } from './turns.ts'
import { describe as describeScreen, getTurnPoint, listNotes, listRideStops } from './view.ts'

// Real answers of the core for 23 December 2026.
/** Mestre centre to Piazzale Roma: 447 m on foot, 4L at 16:58, 7 stops, arrival at 17:11, 106 m on foot. */
const bus = busFixture as unknown as Journey
/** The same bus, then 414 m on foot and the boat 2 at 17:22 to Rialto. */
const change = changeFixture as unknown as Journey
/** Rovereto, line 1 at 16:35, 17 stops, arrival at 16:55. No real-time data. */
const timetable = timetableFixture as unknown as Journey
/** From the station of Rovereto, with underpasses and stairs, to Piazza Rosmini. */
const walk = walkFixture as unknown as Journey

/** Trento to Rovereto, REG 16667 at 09:37 of 24 December, one stop on the way, arrival at 09:52. The line is that of the railway. */
const train = trainFixture as unknown as Journey

const at = (time: string) => Date.parse(`2026-12-23T${time}+01:00`)
/** Without the turns of the walks, that have their own tests. */
const ids = ({ messages }: Pick<Played, 'messages'>) => messages.map(({ id }) => id as string).filter((id) => id !== 'turn')
const phases = (played: Played) => played.phases.map(({ phase }) => phase)
const find = ({ messages }: Played, id: string) => {
  const found = messages.find((message) => message.id === id)
  if (!found) throw new Error(`no message ${id}`)
  return found
}
const withLeg = (journey: Journey, index: number, change: Partial<Itinerary['legs'][number]>): Journey => ({
  ...journey,
  itinerary: { ...journey.itinerary, legs: journey.itinerary.legs.with(index, { ...journey.itinerary.legs[index], ...change }) },
})

/** As the core finds it then: its first vehicle has not left. */
const leavingAt = (time: string, { itinerary }: Journey): Itinerary => ({ ...itinerary, legs: itinerary.legs.with(1, { ...itinerary.legs[1], departure: new Date(at(time)).toISOString() }) })

/** The same bus between two places: the walks are of 0 m, at its stops. */
const betweenPlaces: Journey = (() => {
  const [first, ride, last] = bus.itinerary.legs
  const steps = (['depart', 'arrive'] as const).map((maneuver, index) => ({ ...first.steps[0], maneuver, start_index: index, distance_m: 0 }))
  const stay = (leg: Leg, stop: Leg['from'], time: string): Leg => {
    const { lat, lon } = stop
    const end = (place: Leg['from']) => (place.stop_id === null ? { ...place, lat, lon } : place)
    return { ...leg, from: end(leg.from), to: end(leg.to), departure: time, arrival: time, duration_s: 0, distance_m: 0, geometry: { type: 'LineString', coordinates: [toLonLat(stop), toLonLat(stop)] }, steps }
  }
  return { ...bus, itinerary: { ...bus.itinerary, legs: [stay(first, ride.from, ride.departure), ride, stay(last, ride.to, ride.arrival)] } }
})()

/** What a journey says. The last hop of the 4L is short: its alert comes a stop earlier, and again at the last one. */
const LONG_HOP = ['leave_now', 'at_stop', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived']
const WHOLE = ['leave_now', 'at_stop', 'arriving', 'boarded', 'next_off', 'last_stop', 'off_here', 'arrived']

function playBus({ journey = bus, start = '16:49:00', lead = (traveller: Traveller) => traveller.stay(80).walk(0).ride(1).walk(2).stay(60), ...options }: Partial<PlayOptions> & { start?: string; lead?: (traveller: Traveller) => Traveller } = {}) {
  const startMs = at(start)
  const traveller = lead(new Traveller({ journey, startMs }))
  return play({ journey, traveller, startMs, untilMs: traveller.atMs, ...options })
}

const playTimetable = (options: Parameters<typeof playBus>[0] & { lateS?: number } = {}) =>
  playBus({ journey: timetable, start: '16:28:00', lead: (traveller) => traveller.stay(150).walk(0).ride(1, { lateS: options.lateS }).walk(2).stay(60), ...options })

const on24 = (time: string) => Date.parse(`2026-12-24T${time}+01:00`)
const playTrain = ({ lead, ...options }: Partial<PlayOptions> & { lead: (traveller: Traveller) => Traveller }) => {
  const startMs = on24('09:20:00')
  const traveller = lead(new Traveller({ journey: train, startMs }))
  return play({ journey: train, traveller, startMs, untilMs: traveller.atMs, ...options })
}

describe('a whole journey', () => {
  it('goes by bus from the door to the door', () => {
    const played = playBus()
    expect(ids(played)).toEqual(WHOLE)
    expect(played.messages.map(({ text }) => text)).toEqual([
      'Parti ora per il bus 4L delle 16:58',
      'Gira a destra, poi subito leggermente a sinistra, poi leggermente a destra',
      'Tra 30 m gira a sinistra e attraversa Via Antonio Olivi',
      'Tra 30 m gira a destra in Corso del Popolo',
      'Sei alla fermata Corso del Popolo Mestrina. Aspetta il bus 4L per VENEZIA',
      'Il bus 4L sta arrivando',
      'Sei a bordo del bus 4L. Scendi a VENEZIA, tra 7 fermate',
      'Scendi tra 2 fermate: VENEZIA',
      'Scendi alla prossima: VENEZIA',
      'Scendi qui: VENEZIA. Poi dopo 40 m gira a sinistra e attraversa la strada al semaforo',
      'Attraversa la strada al semaforo, poi subito a sinistra',
      'Sei arrivato',
    ])
    expect(phases(played).filter((phase) => phase !== 'board')).toEqual(['ready', 'walk', 'wait', 'ride', 'off', 'walk', 'done'])
    // Two minutes to spare at the stop.
    expect(find(played, 'leave_now').atMs).toBe(at('16:50:15'))
    expect(find(played, 'boarded').atMs).toBeGreaterThan(at('16:58:00'))
    expect(find(played, 'boarded').atMs).toBeLessThanOrEqual(at('16:59:00'))
    // Not at Righi, before the six minutes of the bridge, but before the short hop to the last stop.
    expect(find(played, 'next_off').atMs).toBeGreaterThan(at('17:08:30'))
    expect(find(played, 'off_here').atMs - find(played, 'next_off').atMs).toBeGreaterThanOrEqual(30_000)
  })

  it('goes from stop to stop when both ends are places', () => {
    const lead = (traveller: Traveller) => traveller.stay(240).ride(1).stay(60)
    const played = playBus({ journey: betweenPlaces, start: '16:54:00', lead })
    expect(ids(played)).toEqual(['at_stop', 'arriving', 'boarded', 'next_off', 'last_stop', 'off_here', 'arrived'])
    expect(find(played, 'off_here').text).toBe('Scendi qui: VENEZIA')
    // Nobody stays at the stop, and the phone can come out of the pocket when they are away from it.
    const walkOn = (traveller: Traveller) => traveller.stay(240).ride(1).walkTo({ lat: 45.44, lon: 12.319 }).stay(240)
    const plan = (request: PlanRequest) => [toWalk(request, bus.itinerary)]
    expect(ids(playBus({ journey: betweenPlaces, start: '16:54:00', lead: walkOn, plan }))).toEqual(ids(played))
    const events: GuidanceEvent[] = [{ type: 'hidden', atMs: at('17:10:00') }, { type: 'visible', atMs: at('17:16:00') }]
    expect(ids(playBus({ journey: betweenPlaces, start: '16:54:00', lead: walkOn, plan, events })).slice(-2)).toEqual(['next_off', 'arrived'])
  })

  it('says when to leave for the stop where the plan starts, from where the traveller is', () => {
    const startMs = at('16:49:00')
    const traveller = new Traveller({ journey: bus, startMs }).stay(100).walk(0).ride(1).stay(60)
    const options = { journey: betweenPlaces, traveller, startMs, untilMs: traveller.atMs, plan: () => [bus.itinerary] }
    const played = play(options)
    expect(ids(played)).toEqual(['leave_now', 'rerouted', ...WHOLE.slice(1)])
    expect(describeScreen(play({ ...options, untilMs: at('16:49:30') }).state).details).toEqual(['Il bus 4L passa alle 16:58, la fermata è a 6 min a piedi.'])
    // From another town nobody comes on foot.
    const distort = () => ({ lat: 45.41, lon: 11.88, accuracyM: 5 })
    expect(ids(play({ ...options, distort, untilMs: at('16:55:50') }))).toEqual([])
  })

  it('has one instruction on the screen at each moment', () => {
    const show = (time: string) => {
      const { context, title, figure, details } = describeScreen(playBus({ untilMs: at(time) }).state)
      return [context, title, figure, ...details].filter(Boolean).join(' | ')
    }
    expect(show('16:49:05')).toBe('Arrivo alle 17:12 | Parti tra | 1 min | Il bus 4L passa alle 16:58, la fermata è a 6 min a piedi.')
    expect(show('16:53:00')).toBe('Via Mestrina | Gira a destra in Corso del Popolo | tra 170 m | Fermata Corso del Popolo Mestrina a 240 m | Bus 4L tra 5 min, arrivi con 2 min di anticipo')
    expect(show('16:56:00')).toBe('Fermata Corso del Popolo Mestrina | Aspetta | tra 2 min | Passa alle 16:58 | Dopo: 17:08, 17:18, 17:28')
    expect(show('17:02:00')).toBe('A bordo del bus 4L | Scendi a VENEZIA | tra 5 fermate | Arrivo alla fermata alle 17:11')
    expect(show('17:12:00')).toBe('A bordo del bus 4L | Scendi alla prossima | VENEZIA | Poi cammina 106 m. | Dalla fermata dopo 40 m gira a sinistra e attraversa la strada al semaforo.')
  })

  it('shows each time on the clock of its stop', () => {
    // As if the bus ended in London.
    const there = (time: string) => formatAtStop({ epochMs: Date.parse(time), stopTime: 'Z' })
    const [first, ride, last] = bus.itinerary.legs
    const legs = [first, { ...ride, arrival: there(ride.arrival) }, { ...last, departure: there(last.departure), arrival: there(last.arrival) }]
    const itinerary = { ...bus.itinerary, arrival: there(bus.itinerary.arrival), legs }
    const ready = step(null, { type: 'start', atMs: at('16:49:00'), itinerary, request: bus.request, timeZone: 'Europe/Rome', isResumed: false }).state
    expect(describeScreen(ready)).toMatchObject({ context: 'Arrivo alle 16:12', details: [expect.stringContaining('passa alle 16:58')] })
    const aboard = step(ready, { type: 'tap', atMs: at('17:00:00'), tap: 'boarded' }).state
    expect(describeScreen(aboard).details).toEqual(['Arrivo alla fermata alle 16:11'])
    const times = listRideStops(aboard).stops.map(({ time }) => time)
    expect([times[0], times.at(-1)]).toEqual(['17:00', '16:11'])
  })

  it('changes from the bus to a boat, which is little faster than a walker', () => {
    const played = playBus({ journey: change, lead: (traveller) => traveller.stay(80).walk(0).ride(1).walk(2).ride(3).walk(4).stay(60) })
    expect(ids(played)).toEqual([...WHOLE.slice(0, -1), 'at_stop', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived'])
    expect(played.messages.filter(({ id }) => id === 'at_stop')[1].text).toBe('Sei alla fermata Ferrovia "B". Aspetta il battello 2 per Rialto "D"')
  })

  it('crosses the canal by a boat that is over before it is sure that they are on it', () => {
    const leg = change.itinerary.legs[3]
    const trip = change.trips.find(({ trip_id }) => trip_id === leg.trip_id)!
    const coordinates = slicePath({ path: toPath(leg.geometry.coordinates), fromM: 0, toM: 150 })
    const ride = { geometry: { type: 'LineString' as const, coordinates }, arrival: '2026-12-23T17:24:00+01:00' }
    const there = toLatLon(coordinates.at(-1)!)
    const stops = [trip.stops[leg.from_index!], { ...trip.stops[leg.to_index!], ...there, arrival: ride.arrival, departure: ride.arrival }]
    const journey = { ...withLeg(change, 3, { ...ride, to: { ...leg.to, ...there }, from_index: 0, to_index: 1, intermediate_stops: [], alternatives: [] }), trips: [change.trips[0], { ...trip, ...ride, stops }] }
    const played = playBus({ journey, lead: (traveller) => traveller.stay(80).walk(0).ride(1).walk(2).ride(3).stay(60) })
    expect(ids(played).slice(-4)).toEqual(['at_stop', 'arriving', 'boarded', 'off_here'])
  })

  it('is the same without real-time data', () => {
    const played = playTimetable()
    expect(ids(played)).toEqual(LONG_HOP)
    expect(find(played, 'arriving').atMs).toBe(at('16:34:00'))
    expect(find(played, 'next_off').text).toBe('Scendi alla prossima: Marco Centro')
  })

  it('is the same on a core without a refresh of the journey', () => {
    const played = playBus({ hasRefresh: false })
    expect(ids(played)).toEqual(WHOLE)
    expect(played.events.some((event) => event.type === 'refresh' && event.updates)).toBe(false)
  })

  it('is played again from its recording', () => {
    const played = playBus()
    const recording = JSON.parse(JSON.stringify({ version: 1, events: played.events }))
    expect(replay(recording).flatMap(({ messages }) => ids({ messages: messages as Played['messages'] }))).toEqual(WHOLE)
  })
})

describe('a late bus without real-time data', () => {
  it('does not matter when it is 4 minutes late', () => {
    const played = playTimetable({ lateS: 240 })
    expect(ids(played)).toEqual(LONG_HOP)
    expect(find(played, 'boarded').atMs).toBeLessThanOrEqual(at('16:40:00'))
  })

  it('is given up after 5 minutes, and is the planned one again when it comes after 7', () => {
    const played = playTimetable({ lateS: 420 })
    expect(ids(played)).toEqual(['leave_now', 'at_stop', 'arriving', 'gone', 'boarded', 'next_off', 'off_here', 'arrived'])
    expect(find(played, 'gone')).toMatchObject({ atMs: at('16:40:00'), text: 'Il bus 1 delle 16:35 risulta passato. Il prossimo passa alle 17:45' })
    expect(find(played, 'boarded').text).toBe('Sei a bordo del bus 1. Scendi a Marco Centro, tra 17 fermate')
  })

  it('is given up, and the next one is boarded instead', () => {
    // The boat comes from far away: the stop is the twelfth of its line.
    const played = playBus({ journey: change, lead: (traveller) => traveller.stay(80).walk(0).ride(1).walk(2).ride(3, { lateS: 720 }).walk(4).stay(60) })
    expect(find(played, 'gone').text).toBe('Il battello 2 delle 17:22 risulta passato. Il prossimo passa alle 17:34')
    expect(ids(played).slice(-6)).toEqual(['gone', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived'])
  })

  it('moves the arrival by what the position on the line says', () => {
    const played = playTimetable({ lateS: 420, untilMs: at('16:50:00') })
    expect(getAlightMs(played.state, 1)).toBeGreaterThan(at('17:01:00'))
    expect(getAlightMs(played.state, 1)).toBeLessThan(at('17:04:00'))
  })
})

const vehicleAt = (journey: Journey, stopIndex: number, atMs: number): VehiclePosition => {
  const leg = journey.itinerary.legs[1]
  const { lat, lon } = journey.trips[0].stops[stopIndex]
  return { feed_id: leg.feed_id!, vehicle_id: '1', label: null, lat, lon, bearing: null, route_id: leg.route!.route_id, trip_id: leg.trip_id, service_date: leg.service_date, measured_at: new Date(atMs - 25_000).toISOString() }
}

describe('real-time data', () => {
  it('tells a delay once, and that the bus arrives only when it was seen at the stop before', () => {
    const late = bus.trips.map((trip) => predict(trip, 240))
    const played = playBus({
      lead: (traveller) => traveller.stay(80).walk(0).ride(1, { lateS: 300 }).walk(2).stay(60),
      // The prediction comes when the bus gets ready, and says one minute less than what happens. The first stop is the one before.
      answer: (atMs) => (atMs < at('16:54:00') ? { trips: bus.trips } : { trips: late, vehicles: [vehicleAt(bus, 0, atMs)] }),
    })
    expect(ids(played)).toEqual(['leave_now', 'delay', 'at_stop', 'arriving', 'boarded', 'next_off', 'last_stop', 'off_here', 'arrived'])
    expect(find(played, 'delay').text).toBe('Il bus 4L ora passa alle 17:02')
    expect(find(played, 'arriving').atMs).toBe(at('17:01:00'))
    expect(getLiveStatus(getDepartureTime(played.state.itinerary.legs[1]))?.text).toBe('+4 min')
  })

  it('knows that the bus has gone while the traveller is still at the stop', () => {
    const played = playBus({
      lead: (traveller) => traveller.stay(80).walk(0).stay(900),
      untilMs: at('17:02:00'),
      answer: (atMs) => ({ trips: bus.trips, vehicles: atMs < at('16:58:30') ? [] : [vehicleAt(bus, 3, atMs)] }),
    })
    expect(find(played, 'gone').atMs).toBeLessThan(at('17:00:00'))
    expect(played.state.itinerary.legs[1].trip_id).toBe(bus.trips[1].trip_id)
  })

  it('takes the next departure when the ride is canceled', () => {
    const canceled: TripDetail = { ...bus.trips[0], realtime_state: 'canceled' }
    const played = playBus({ untilMs: at('16:56:00'), answer: () => ({ trips: [canceled, bus.trips[1]] }) })
    expect(ids(played)[0]).toBe('canceled')
    expect(find(played, 'canceled').text).toBe('Il bus 4L delle 16:58 è soppresso. Il prossimo passa alle 17:08')
    expect(find(played, 'at_stop').atMs).toBeLessThan(at('16:56:00'))
  })

  it('looks for another way at once when the whole line is suspended', () => {
    const { trip_id, alternatives } = bus.itinerary.legs[1]
    const canceled = [trip_id!, ...alternatives.map((other) => other.trip_id)].map((id): TripDetail => ({ ...bus.trips[0], trip_id: id, realtime_state: 'canceled' }))
    const played = playBus({ untilMs: at('16:57:30'), answer: (atMs) => ({ trips: atMs < at('16:56:00') ? bus.trips : canceled }) })
    expect(played.messages.filter(({ id }) => id === 'canceled').map(({ text }) => text)).toEqual(['Il bus 4L delle 16:58 è soppresso. Cerco un altro percorso'])
  })

  it('waits for a late bus also when its delay is lost around the departure, and then boards it', () => {
    // Five minutes late, so that by the timetable it is gone in the minute in which it comes.
    const isLost = (atMs: number) => atMs >= at('17:02:10') && atMs < at('17:03:50')
    const played = playBus({
      lead: (traveller) => traveller.stay(80).walk(0).ride(1, { lateS: 300 }).walk(2).stay(60),
      answer: (atMs) => ({ trips: atMs < at('16:54:00') || isLost(atMs) ? bus.trips : bus.trips.map((trip) => predict(trip, 300)) }),
    })
    expect(ids(played)).toEqual(['leave_now', 'delay', 'at_stop', 'arriving', 'boarded', 'next_off', 'last_stop', 'off_here', 'arrived'])
    expect(find(played, 'boarded').atMs).toBeLessThan(at('17:04:00'))
  })

  it('tells every change of the time, also back to one told before', () => {
    const lateS = (atMs: number) => (atMs < at('16:51:00') || atMs > at('16:53:00') ? 300 : 0)
    const played = playBus({ untilMs: at('16:55:00'), answer: (atMs) => ({ trips: bus.trips.map((trip) => predict(trip, lateS(atMs))) }) })
    expect(played.messages.filter(({ id }) => id === 'delay').map(({ text }) => text.slice(-5))).toEqual(['17:03', '16:58', '17:03'])
  })

  it('goes on with the last predictions when they end on board, without a signal', () => {
    const lost = at('17:06:00')
    const played = playBus({
      lead: (traveller) => traveller.stay(80).walk(0).ride(1, { lateS: 300 }).walk(2),
      answer: (atMs) => ({ trips: atMs < lost ? bus.trips.map((trip) => predict(trip, 300)) : bus.trips }),
      distort: (position, atMs) => (atMs < lost ? position : null),
    })
    // By the clock: 17:16 less two minutes.
    expect(find(played, 'next_off').atMs).toBeGreaterThanOrEqual(at('17:14:00'))
  })

  it('keeps the prediction of a stop that the vehicle has left', () => {
    const leg = bus.itinerary.legs[1]
    const first = applyTrip({ leg, track: toTrack(leg), trip: predict(bus.trips[0], 240), nowMs: 0 })!
    const left = predict(bus.trips[0], 240)
    left.stops = left.stops.map((stop, index) => (index > 1 ? stop : { ...bus.trips[0].stops[index], realtime_state: null }))
    expect(Date.parse(applyTrip({ ...first, trip: left, nowMs: 0 })!.leg.departure)).toBe(at('17:02:00'))
  })
})

describe('a train', () => {
  it('is followed also where its line is only a sketch, kilometres away from the railway', () => {
    // What Trenitalia publishes for its trains between the same stations.
    const sketch: [number, number][] = [[11.11895, 46.0724], [11.12532, 46.00744], [11.09508, 45.93701], [11.03353, 45.89097]]
    const { stops } = train.trips[0]
    const toLine = (coordinates: [number, number][]) => ({ type: 'LineString' as const, coordinates })
    const whole = toLine([toLonLat(stops[0]), ...sketch, toLonLat(stops[4])])
    const journey = { ...withLeg(train, 1, { geometry: toLine(sketch) }), trips: [{ ...train.trips[0], geometry: whole }] }
    const played = playTrain({ journey, lead: (traveller) => traveller.stay(150).walk(0).ride(1).walk(2).stay(60) })
    expect(ids(played)).toEqual(['leave_now', 'at_stop', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived'])
    expect(find(played, 'boarded').atMs).toBeLessThan(on24('09:38:00'))
    expect(find(played, 'next_off')).toMatchObject({ text: 'Scendi alla prossima: Rovereto' })
    expect(find(played, 'off_here').atMs - find(played, 'next_off').atMs).toBeGreaterThan(60_000)
  })
})

it('does not take the time that a train stands at a stop for a delay', () => {
  const { track } = applyTrip({ leg: train.itinerary.legs[1], track: toTrack(train.itinerary.legs[1]), trip: train.trips[0], nowMs: 0 })!
  const { alongM, arrivalMs } = track.stops[2]
  const standing = { ...track, stops: track.stops.with(2, { ...track.stops[2], departureMs: arrivalMs + 360_000 }) }
  // On one of the last coaches, 60 m before the point of the station.
  expect([30, 300, 420].map((seconds) => getLag(standing, alongM - 60, arrivalMs + seconds * 1000))).toEqual([0, 0, 60_000])
})

describe('a train that goes on as another trip', () => {
  // As two feeds have it, each with a part of its line: one to Calliano, the other from there.
  const [trip] = train.trips
  const [walkThere, ride, walkOn] = train.itinerary.legs
  const { track } = applyTrip({ leg: ride, track: toTrack(ride), trip, nowMs: 0 })!
  const { stops } = trip
  const cut = (part: { id: string; first: number; last: number; board: number; alight: number }) => {
    const { path } = track
    const { [part.board]: from, [part.alight]: to } = stops
    const coordinates = slicePath({ path, fromM: track.stops[part.first].alongM, toM: track.stops[part.last].alongM })
    const geometry = { type: 'LineString' as const, coordinates }
    const own = { trip_id: part.id, from_index: part.board - part.first, to_index: part.alight - part.first, departure: from.departure, arrival: to.arrival }
    return {
      leg: { ...ride, ...own, from: { ...ride.from, ...from }, to: { ...ride.to, ...to }, intermediate_stops: stops.slice(part.board + 1, part.alight), alternatives: [], geometry },
      trip: { ...trip, trip_id: part.id, stops: stops.slice(part.first, part.last + 1), geometry },
    }
  }
  const [first, second] = [cut({ id: 'north', first: 0, last: 2, board: 1, alight: 2 }), cut({ id: 'south', first: 2, last: 4, board: 2, alight: 3 })]
  const journey = { ...train, itinerary: { ...train.itinerary, legs: [walkThere, first.leg, second.leg, walkOn] }, trips: [first.trip, second.trip] }
  const startMs = on24('09:20:00')
  const traveller = new Traveller({ journey, startMs }).stay(150).walk(0).ride(1).ride(2).walk(3).stay(60)
  const options = { journey, traveller, startMs, untilMs: traveller.atMs }
  const TOLD = ['leave_now', 'at_stop', 'arriving', 'boarded', 'stay_on', 'next_off', 'off_here', 'arrived']

  it('is one ride to the traveller, also when the plan has two', () => {
    const played = play(options)
    expect(ids(played)).toEqual(TOLD)
    expect(find(played, 'boarded').text).toBe('Sei a bordo del treno REG 16667. Scendi a Rovereto, tra 2 fermate')
    expect(find(played, 'stay_on').text).toBe('Resta a bordo: il treno prosegue per Rovereto')
    expect(phases(played).filter((phase) => phase === 'off')).toHaveLength(1)
    const { state } = play({ ...options, untilMs: find(played, 'boarded').atMs })
    expect(describeScreen(state)).toMatchObject({ title: 'Scendi a Rovereto', figure: 'tra 2 fermate' })
    expect(listRideStops(state).stops.map(({ name }) => name)).toEqual(stops.slice(1, 4).map(({ name }) => name))
  })

  it('is so for who sits at the end of the train, without a position as it leaves', () => {
    // 90 m behind the point of the station.
    const distort = (position: LatLon & { accuracyM: number }, atMs: number) => {
      if (haversineMetres(position, stops[2]) > 100) return position
      return atMs < Date.parse(stops[2].departure) ? { ...position, lat: position.lat + 0.0008 } : null
    }
    expect(ids(play({ ...options, distort }))).toEqual(TOLD)
  })

  it('is so when a search from on board finds the other trip', () => {
    // It leaves where the vehicle is, or begins at a stop farther ahead: then the core has its departure now.
    const whole = cut({ id: 'whole', first: 0, last: 4, board: 1, alight: 3 })
    const start = { ...journey, itinerary: { ...journey.itinerary, legs: [walkThere, first.leg, walkOn] }, trips: [first.trip, second.trip, whole.trip] }
    const events: GuidanceEvent[] = [{ type: 'tap', tap: 'search', atMs: on24('09:41:00') }, { type: 'choose', index: 0, atMs: on24('09:41:05') }]
    const search = (leg: Leg) => play({ ...options, journey: start, events, plan: () => [{ ...train.itinerary, legs: [{ ...leg, departure: '2026-12-24T09:41:00+01:00' }, walkOn] }] })
    expect(ids(search(whole.leg))).toEqual(TOLD.filter((id) => id !== 'stay_on'))
    const played = search(second.leg)
    expect(ids(played)).toEqual(TOLD)
    expect(played.state.itinerary.legs.map(({ trip_id: id, to }) => [id, to.name])).toEqual([['north', stops[2].name], ['south', stops[3].name], [null, walkOn.to.name]])
  })

  it('shows each stop on its own clock, and compares moments', () => {
    // As if the other trip were in the zone of London.
    const there = <T extends { arrival: string; departure: string }>(call: T): T => ({ ...call, arrival: formatAtStop({ epochMs: Date.parse(call.arrival), stopTime: 'Z' }), departure: formatAtStop({ epochMs: Date.parse(call.departure), stopTime: 'Z' }) })
    const [leg, south] = [there(second.leg), { ...second.trip, stops: second.trip.stops.map(there) }]
    const abroad = { ...journey, itinerary: { ...journey.itinerary, legs: [walkThere, first.leg, leg, walkOn] }, trips: [first.trip, south] }
    const played = play({ ...options, journey: abroad })
    expect(ids(played)).toEqual(TOLD)
    const show = (state: GuidanceState) => [describeScreen(state).details[0], ...listRideStops(state).stops.map(({ time }) => time)]
    const planned = play({ ...options, journey: abroad, untilMs: find(played, 'boarded').atMs })
    expect(show(planned.state)).toEqual(['Arrivo alla fermata alle 08:52', '09:35', '09:46', '08:52'])
    // The same after a search that found it from on board.
    const { state } = play({
      ...options,
      journey: { ...abroad, itinerary: { ...journey.itinerary, legs: [walkThere, first.leg, walkOn] } },
      untilMs: on24('09:41:05'),
      events: [{ type: 'tap', tap: 'search', atMs: on24('09:41:00') }, { type: 'choose', index: 0, atMs: on24('09:41:05') }],
      plan: () => [{ ...train.itinerary, legs: [{ ...leg, departure: '2026-12-24T08:41:00Z' }, walkOn] }],
    })
    expect(state.itinerary.legs.slice(0, 2).map(({ departure, arrival }) => [departure.slice(11), arrival.slice(11)])).toEqual([['09:37:00+01:00', '09:46:00+01:00'], ['08:47:00Z', '08:52:00Z']])
    expect(show(state)).toEqual(['Arrivo alla fermata alle 08:52', '09:35', '09:46', '08:52'])
  })
})

describe('a long platform', () => {
  it('is all at the station, for who waits far from its point', () => {
    const played = playTrain({ lead: (traveller) => traveller.stay(150).walk(0).walkAlong(1, 150).ride(1).walk(2).stay(60) })
    expect(ids(played)).toEqual(['leave_now', 'at_stop', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived'])
  })

  it('is so also for who never comes near that point', () => {
    const played = playTrain({ lead: (traveller) => traveller.stay(150).walk(0, { untilM: 690 }).stay(420), untilMs: on24('09:38:00') })
    const { from } = train.itinerary.legs[1]
    expect(haversineMetres(played.state.trail.at(-1)!, from)).toBeGreaterThan(100)
    expect(ids(played)).not.toContain('missed')
  })

  it('is not the way of the train, with bad positions before the departure', () => {
    // The errors of the positions move by more than a walker does.
    const jitter = (position: LatLon & { accuracyM: number }, atMs: number) => ({ ...position, lat: position.lat - (Math.floor(atMs / 12_000) % 2) * 0.0005, accuracyM: 30 })
    const played = playTrain({ lead: (traveller) => traveller.stay(150).walk(0).walkAlong(1, 200).ride(1), distort: jitter, untilMs: on24('09:36:00') })
    expect(ids(played)).toEqual(['at_stop', 'arriving'])
  })

  it('does not hide that the train has gone', () => {
    const played = playTrain({ lead: (traveller) => traveller.stay(150).walk(0).walkAlong(1, 150).stay(900) })
    expect(find(played, 'gone')).toMatchObject({ atMs: on24('09:42:00') })
  })
})

describe('a ride of one short stop', () => {
  // 191 m, from Corso Rosmini to Via Savioli.
  const { stops } = timetable.trips[0]
  const [from, to] = stops.slice(11, 13)
  const { track } = applyTrip({ leg: timetable.itinerary.legs[1], track: toTrack(timetable.itinerary.legs[1]), trip: timetable.trips[0], nowMs: 0 })!
  const { path } = track
  const toWay = (coordinates: [number, number][]) => ({ type: 'LineString' as const, coordinates })
  const hop = withLeg(withLeg(timetable, 0, { geometry: toWay([[from.lon, from.lat + 0.0018], toLonLat(from)]), distance_m: 200, duration_s: 154 }), 1, {
    ...{ from: { ...timetable.itinerary.legs[1].from, ...from }, to: { ...timetable.itinerary.legs[1].to, ...to }, departure: from.departure, arrival: to.arrival },
    ...{ from_index: 11, to_index: 12, intermediate_stops: [], alternatives: [], geometry: toWay(slicePath({ path, fromM: track.stops[11].alongM, toM: track.stops[12].alongM })) },
  })
  const start = formatRfc3339({ epochMs: Date.parse(from.departure) - 330_000, timeZone: 'Europe/Rome' }).slice(11, 19)

  it('has its alert before the stop, and on the screen', () => {
    const lead = (traveller: Traveller) => traveller.stay(30).walk(0).ride(1).stay(60)
    const played = playBus({ journey: hop, start, lead })
    const { atMs, text } = find(played, 'next_off')
    expect(text).toBe(`Scendi alla prossima: ${to.name}`)
    expect(find(played, 'off_here').atMs - atMs).toBeGreaterThan(5000)
    expect(describeScreen(playBus({ journey: hop, start, lead, untilMs: atMs }).state)).toMatchObject({ title: 'Scendi alla prossima', figure: to.name, isAlert: true })
  })

  it('has none for who walks along its road', () => {
    const played = playBus({ journey: hop, start, noiseM: 12, lead: (traveller) => traveller.stay(30).walk(0).stay(150).walkAlong(1, 190).stay(60) })
    expect(ids(played)).not.toContain('next_off')
  })
})

describe('late or lost', () => {
  it('moves on to the next departure when the bus cannot be caught, and proposes only what is much earlier', () => {
    const [better, same] = [at('17:12:00'), at('17:21:00')].map((arrivalMs) => ({ ...leavingAt('17:05:00', bus), arrival: new Date(arrivalMs).toISOString() }))
    const searches: PlanRequest[] = []
    const places = { from_place: { feed_id: 'actv-aut', stop_id: '13' }, to_place: { feed_id: 'actv-aut', stop_id: '6084' } }
    const played = playBus({
      journey: { ...bus, request: { ...bus.request, ...places } },
      start: '16:54:00',
      lead: (traveller) => traveller.walk(0, { mps: 1 }).stay(60),
      plan: (request) => {
        searches.push(request)
        return [better, same]
      },
    })
    expect(ids(played)).toEqual(['leave_now', 'late_risk', 'missed', 'at_stop'])
    expect(find(played, 'missed').text).toBe('Non prendi il bus 4L delle 16:58. Il prossimo passa alle 17:08')
    expect(searches).toHaveLength(1)
    expect(searches[0]).toMatchObject({ to: bus.request.to, departure: formatRfc3339({ epochMs: find(played, 'missed').atMs, timeZone: 'Europe/Rome' }), leg_alternatives: true })
    // From where the traveller is, to any stop of the place where they go.
    expect(searches[0]).toMatchObject({ from_place: undefined, to_place: places.to_place })
    expect(played.state.proposals).toEqual([better])
  })

  it('looks for a new journey from here when nothing else leaves', () => {
    const journey = withLeg(bus, 1, { alternatives: [] })
    const found = leavingAt('17:08:00', bus)
    const played = playBus({ journey, start: '16:56:30', lead: (traveller) => traveller.walk(0).stay(30), plan: () => [found] })
    expect(find(played, 'missed').text).toBe('Non prendi il bus 4L delle 16:58. Cerco un altro percorso')
    expect(played.state).toMatchObject({ lost: { reason: 'missed' }, proposals: [found] })
    const chosen = step(played.state, { type: 'choose', index: 0, atMs: played.state.nowMs + 1000 }).state
    expect(chosen).toMatchObject({ lost: null, proposals: null, phase: 'wait' })
  })

  it('searches from here and now, also after minutes without an answer', () => {
    // The state of who misses the bus on the way, and walks on with no network.
    const journey = withLeg(bus, 1, { alternatives: [] })
    const lost = playBus({ journey, start: '16:56:30', untilMs: at('16:56:50') }).events
    let state = lost.reduce<GuidanceState | null>((s, event) => (event.type === 'plan' ? s : step(s, event).state), null)!
    const first = getNeeds(state).search!
    const [lon, lat] = bus.itinerary.legs[0].geometry.coordinates[4]
    for (let atMs = at('16:57:00'); atMs <= at('17:08:00'); atMs += 1000) {
      state = step(state, { type: 'position', atMs, measuredMs: atMs, lat, lon, accuracyM: 10 }).state
      state = step(state, { type: 'tick', atMs }).state
    }
    const last = getNeeds(state).search!
    expect(Date.parse(first.departure!)).toBeLessThan(at('16:57:00'))
    expect(Date.parse(last.departure!)).toBeGreaterThanOrEqual(at('17:07:00'))
    expect(last.from).toEqual({ lat, lon })
    // Not at every second: an answer is taken only for the last request.
    expect(getNeeds(step(state, { type: 'tick', atMs: at('17:08:01') }).state).search).toBe(last)
  })

  it('says to get off at the next stop after a missed one, and searches from there', () => {
    const searches: PlanRequest[] = []
    const found = leavingAt('17:45:00', timetable)
    const played = playTimetable({
      lead: (traveller) => traveller.stay(80).walk(0).ride(1, { stopsMore: 2 }),
      plan: (request) => {
        searches.push(request)
        return [found]
      },
    })
    const alight = timetable.trips[0].stops.findIndex(({ stop_id }) => stop_id === timetable.itinerary.legs[1].to.stop_id)
    // The next one is some metres away: too late to press the button.
    const next = timetable.trips[0].stops[alight + 2]
    expect(ids(played).slice(-2)).toEqual(['off_here', 'passed'])
    expect(find(played, 'passed').text).toBe(`Hai passato la tua fermata. Scendi a ${next.name}`)
    // The core starts from the vehicle, one that cannot from the place of its next stop.
    expect(searches.at(-1)).toMatchObject({ from: { lat: next.lat, lon: next.lon }, on_board: { trip_id: timetable.trips[0].trip_id, next_index: alight + 2 } })
    expect(played.state).toMatchObject({ lost: { reason: 'passed', nextStop: next.name }, proposals: [found] })
  })

  it('names the stop after that one once the vehicle has passed it too, and searches from there', () => {
    const { stops } = timetable.trips[0]
    const { from } = timetable.itinerary.legs[1]
    const alight = stops.findIndex(({ stop_id }) => stop_id === from.stop_id) + 5
    const journey = withLeg(timetable, 1, { to: { ...timetable.itinerary.legs[1].to, ...stops[alight] }, to_index: alight, arrival: stops[alight].arrival, intermediate_stops: stops.slice(alight - 4, alight) })
    const searches: PlanRequest[] = []
    const played = playTimetable({
      journey,
      lead: (traveller) => traveller.stay(150).walk(0).ride(1, { stopsMore: 5 }),
      plan: (request) => {
        searches.push(request)
        return [timetable.itinerary]
      },
    })
    const named = searches.map((search) => stops.findIndex(({ lat, lon }) => lat === search.from.lat && lon === search.from.lon))
    expect(named.length).toBeGreaterThan(2)
    expect(named).toEqual([...new Set(named)].toSorted((a, b) => a - b))
    expect(ids(played).filter((id) => id === 'passed')).toHaveLength(1)
    expect(played.state.lost).toMatchObject({ reason: 'passed', nextStop: stops[alight + 5].name })
  })

  it('tells the stop of every new way that is chosen on the same vehicle', () => {
    const { stops } = timetable.trips[0]
    const [walkThere, ride, walkOn] = timetable.itinerary.legs
    const rideTo = (from: number, to: number) => ({ ...ride, from_index: from, to_index: to, from: { ...ride.from, ...stops[from] }, to: { ...ride.to, ...stops[to] }, arrival: stops[to].arrival, intermediate_stops: stops.slice(from + 1, to), alternatives: [] })
    const exits = [14, 18, 22]
    const journey = { ...timetable, itinerary: { ...timetable.itinerary, legs: [walkThere, rideTo(ride.from_index!, 14), walkOn] } }
    let searches = 0
    const played = playTimetable({
      journey,
      lead: (traveller) => traveller.stay(150).walk(0).ride(1, { stopsMore: 8 }),
      plan: ({ on_board }) => [{ ...timetable.itinerary, legs: [rideTo(on_board!.next_index - 1, exits[++searches]), walkOn] }],
      events: ['16:41:00', '16:45:00'].map((time) => ({ type: 'choose', index: 0, atMs: at(time) })),
    })
    expect(played.messages.filter(({ id }) => id === 'off_here').map(({ text }) => text)).toEqual(exits.map((index) => `Scendi qui: ${stops[index].name}`))
  })

  it('says it when the vehicle takes another road, and forgets it when it comes back', () => {
    // From 17:03, two minutes on a road beside the line.
    const isAway = (atMs: number) => atMs >= at('17:03:00') && atMs < at('17:05:00')
    const played = playBus({ distort: (position, atMs) => (isAway(atMs) ? { ...position, lat: position.lat + 0.003 } : position) })
    expect(ids(played)).toEqual([...WHOLE.slice(0, 4), 'off_route', ...WHOLE.slice(4)])
    expect(find(played, 'off_route').text).toBe('Non sei più sul percorso previsto')
    expect(find(played, 'off_route').atMs).toBeLessThan(at('17:03:40'))
    expect(played.state.lost).toBeNull()
  })

  it('says it too on the same road the other way', () => {
    const back = [...bus.trips[0].stops].slice(0, 2).reverse()
    const played = playBus({ lead: (traveller) => traveller.stay(80).walk(0).stay(150).walkTo(back[1], 8).walkTo({ lat: 45.5, lon: 12.25 }, 8), plan: () => [] })
    expect(ids(played)).toContain('off_route')
    expect(ids(played)).not.toContain('boarded')
  })

  it('sees that the traveller got off too early', () => {
    const { stops } = bus.trips[0]
    const played = playBus({
      // Down from the bus at the second stop, and into a side street.
      lead: (traveller) => traveller.stay(80).walk(0).ride(1).leaveAt(at('17:00:00')).walkTo({ lat: stops[3].lat - 0.0012, lon: stops[3].lon + 0.0024 }),
    })
    expect(played.state).toMatchObject({ phase: 'ride', lost: { reason: 'early' } })
    expect(getNeeds(step(played.state, { type: 'tap', tap: 'search', atMs: played.state.nowMs }).state).search?.to).toEqual(bus.request.to)
  })
})

describe('the warning on the way to the stop', () => {
  // The bus leaves at 16:58, and the walk takes 344 s at the pace of the plan.
  const playWalk = (start: string, lead: (traveller: Traveller) => Traveller) => playBus({ start, lead, untilMs: at('16:57:00') })

  it('does not come for a walk that was planned with little to spare', () => {
    expect(ids(playWalk('16:51:40', (traveller) => traveller.walk(0).stay(60)))).not.toContain('late_risk')
  })

  it('comes when there is less time than there was', () => {
    const played = playWalk('16:51:00', (traveller) => traveller.walk(0, { untilM: 200 }).stay(60).walkTo(bus.itinerary.legs[1].from))
    expect(ids(played)).toContain('late_risk')
  })

  it('comes when the pace does not make it', () => {
    expect(ids(playWalk('16:51:50', (traveller) => traveller.walk(0, { mps: 1.15 })))).toContain('late_risk')
  })

  it('comes too for who goes another way, with a new walk every 30 seconds', () => {
    const { from } = bus.itinerary.legs[1]
    const played = playBus({ start: '16:48:00', lead: (traveller) => traveller.walk(0, { untilM: 100 }).walkTo({ lat: from.lat + 0.006, lon: from.lon }), plan: (request) => [toWalk(request, bus.itinerary)], untilMs: at('16:57:00') })
    expect(find(played, 'missed').atMs - find(played, 'late_risk').atMs).toBeGreaterThan(45_000)
  })
})

describe('on foot', () => {
  it('asks for another walk after leaving the path, not more than every 30 seconds', () => {
    const searches: PlanRequest[] = []
    const played = playBus({
      lead: (traveller) => traveller.stay(80).walk(0, { untilM: 60 }).walkTo(bus.itinerary.legs[1].from),
      plan: (request) => {
        searches.push(request)
        return [toWalk(request, bus.itinerary)]
      },
    })
    expect(ids(played)).toEqual(['leave_now', 'rerouted', 'at_stop'])
    expect(searches).toHaveLength(1)
    expect(searches[0]).toMatchObject({ to: { lat: 45.490269, lon: 12.24437 }, avoid_modes: ['bus', 'tram', 'rail', 'ferry'] })
  })

  it('is at the stop at once, for who starts there and not where the plan does', () => {
    const { from } = bus.itinerary.legs[1]
    const startMs = at('16:52:00')
    const played = play({ journey: bus, traveller: { getPosition: () => from } as unknown as Traveller, startMs, untilMs: at('16:53:00') })
    expect(find(played, 'at_stop').atMs - startMs).toBeLessThan(5000)
  })

  it('is not at a stop that is near but on the other side', () => {
    const { from } = bus.itinerary.legs[1]
    // Past the stop on the other bank, 22 m from it, and back from the bridge.
    const coordinates = [[-0.004, 0.0002], [0.0015, 0.0002], [0.0015, 0], [0, 0]].map(([lon, lat]): [number, number] => [from.lon + lon, from.lat + lat])
    const journey = withLeg(bus, 0, { steps: [], distance_m: 568, duration_s: 437, geometry: { type: 'LineString', coordinates } })
    const played = playBus({ journey, start: '16:45:00', lead: (traveller) => traveller.stay(30).walk(0).stay(60) })
    const secondsBefore = (played.events.at(-1)!.atMs - find(played, 'at_stop').atMs) / 1000 - 60
    expect(secondsBefore).toBeLessThan(90)
  })

  it('is at the stop also where the path goes on to a crossing and comes back', () => {
    const { from } = bus.itinerary.legs[1]
    const coordinates = [[-0.004, 0.0001], [0.0008, 0.0001], [0.0008, 0], [0, 0]].map(([lon, lat]): [number, number] => [from.lon + lon, from.lat + lat])
    const journey = withLeg(bus, 0, { steps: [], distance_m: 450, duration_s: 346, geometry: { type: 'LineString', coordinates } })
    const played = playBus({ journey, start: '16:50:00', noiseM: 8, lead: (traveller) => traveller.walk(0, { untilM: 312 }).walkTo(from).stay(200), untilMs: at('16:57:50') })
    expect(ids(played)).not.toContain('late_risk')
    expect(find(played, 'at_stop').atMs).toBeLessThan(at('16:54:30'))
  })

  it('lets the traveller leave the stop for a while', () => {
    const { from } = bus.itinerary.legs[1]
    const played = playBus({ start: '16:40:00', lead: (traveller) => traveller.walk(0).stay(60).walkTo({ lat: from.lat + 0.0012, lon: from.lon + 0.0012 }).stay(120).walkTo(from).ride(1).walk(2).stay(60) })
    expect(ids(played)).toEqual(WHOLE.filter((id) => id !== 'leave_now'))
    expect(phases(played).filter((phase) => phase !== 'board').slice(0, 5)).toEqual(['ready', 'walk', 'wait', 'walk', 'wait'])
  })
})

describe('the turns of a walk', () => {
  const playWalk = (options: Partial<PlayOptions> = {}, journey = walk) => {
    const startMs = Date.parse(journey.itinerary.departure)
    const traveller = new Traveller({ journey, startMs }).walk(0).stay(40)
    return play({ journey, traveller, startMs, untilMs: traveller.atMs, ...options })
  }

  it.each([1, 5])('are told once, before the corner, with those that follow at once, with a position every %i s', (everyS) => {
    const { alongM } = toPath(walk.itinerary.legs[0].geometry.coordinates)
    const played = playWalk({ everyS })
    const turns = played.messages.filter(({ id }) => id === 'turn')
    expect(turns.map(({ text }) => text.replace(/^Tra \d+ m (.)/, (_, first: string) => first.toUpperCase()))).toEqual([
      'Prendi il sottopasso',
      'Gira leggermente a destra, poi subito a sinistra',
      'Prendi il sottopasso a destra, poi subito a destra',
      'Prendi il sottopasso',
      'Gira a sinistra, poi subito a sinistra',
      'Gira tutto a destra lungo Strada Statale 12 del Brennero, poi subito tutto a destra, poi prendi le scale a sinistra',
      'Gira a destra lungo Via delle Grazie',
      'Gira leggermente a sinistra in Borgo Santa Caterina',
      'Gira a destra in Via Dante Alighieri',
    ])
    // The last one, at 1.3 m a second.
    const cornerS = alongM[walk.itinerary.legs[0].steps[15].start_index] / 1.3
    const beforeS = cornerS - (turns[8].atMs - played.events[0].atMs) / 1000
    expect(beforeS).toBeGreaterThan(15)
    expect(beforeS).toBeLessThan(35)
  })

  it('do not come back once they are over, also where the positions go back and forth', () => {
    const { events } = playWalk({ noiseM: 12 })
    let state = step(null, events[0]).state
    const shown: number[] = []
    for (const event of events.slice(1)) {
      state = step(state, event).state
      if (state.phase === 'walk') shown.push(getNextTurns(state)[0]?.index ?? Infinity)
    }
    expect(new Set(shown).size).toBeGreaterThan(8)
    expect(shown).toEqual(shown.toSorted((a, b) => a - b))
  })

  /** Points in metres to the east and north of the start, and the turn at each corner. */
  const draw = (points: [number, number][], turns: Direction[]) => {
    const leg = walk.itinerary.legs[0]
    const coordinates = points.map(([eastM, northM]): [number, number] => [leg.from.lon + eastM / 77_400, leg.from.lat + northM / 111_195])
    const steps = turns.map((direction, index) => ({ ...leg.steps[0], maneuver: 'turn' as const, direction, name: `Via ${index + 1}`, start_index: index + 1 }))
    return withLeg(walk, 0, { steps, to: { ...leg.to, ...toLatLon(coordinates.at(-1)!) }, geometry: { type: 'LineString', coordinates } })
  }

  it('are those ahead where the path comes back beside itself', () => {
    const journey = draw([[0, 0], [110, 0], [110, 10], [30, 10], [30, 200]], ['left', 'left', 'right'])
    expect(playWalk({ noiseM: 10 }, journey).messages.map(({ text }) => text)).toEqual(['Tra 30 m gira a sinistra in Via 1, poi subito a sinistra', 'Tra 30 m gira a destra in Via 3', 'Sei arrivato'])
  })

  it('are over after a hairpin, also when a position falls on the way there', () => {
    const journey = draw([[0, 0], [0, 100], [5, 100], [5, -100]], ['sharp_right', 'right'])
    const untilMs = Date.parse(journey.itinerary.legs[0].departure) + 105_000
    expect(getNextTurns(playWalk({ noiseM: 5, untilMs }, journey).state)).toEqual([])
  })

  it('come before the arrival, however near the goal is as the crow flies', () => {
    const journey = draw([[0, 0], [0, 100], [15, 100], [15, 80]], ['right', 'right'])
    const { atMs, id } = playWalk({}, journey).messages.at(-1)!
    expect(id).toBe('arrived')
    expect(atMs - Date.parse(journey.itinerary.legs[0].departure)).toBeGreaterThan((115 / 1.3) * 1000)
  })

  it('begin with the way back when a new walk is behind the traveller', () => {
    const journey = draw([[0, 0], [100, 0], [100, 200]], ['left'])
    const [, corner, end] = journey.itinerary.legs[0].geometry.coordinates.map(toLatLon)
    const startMs = Date.parse(journey.itinerary.departure)
    const traveller = new Traveller({ journey, startMs }).walk(0, { untilM: 100 }).walkTo({ ...corner, lon: corner.lon + 0.0009 }).walkTo(corner).walkTo(end).stay(30)
    const [leg] = draw([[170, 0], [100, 0], [100, 200]], ['right']).itinerary.legs
    const options = { journey, traveller, startMs, untilMs: traveller.atMs, noiseM: 3, plan: () => [{ ...journey.itinerary, legs: [leg] }] }
    const played = play(options)
    expect(played.messages.map(({ text }) => text)).toEqual(['Tra 30 m gira a sinistra in Via 1', 'Nuovo percorso: torna indietro', 'Tra 30 m gira a destra in Via 1', 'Sei arrivato'])
    expect(describeScreen(play({ ...options, untilMs: find(played, 'rerouted').atMs }).state)).toMatchObject({ title: 'Torna indietro', figure: null })
  })

  it('show only the name of the street for a step that this app does not know', () => {
    const leg = walk.itinerary.legs[0]
    const steps = leg.steps.map((step, index) => (index === 14 ? { ...step, maneuver: null } : step))
    const played = playWalk({ untilMs: Date.parse(leg.departure) + (570 / 1.3) * 1000 }, withLeg(walk, 0, { steps }))
    expect(played.messages.some(({ text }) => text.includes('Borgo'))).toBe(false)
    expect(describeScreen(played.state)).toMatchObject({ context: 'Borgo Santa Caterina', title: 'Gira a destra in Via Dante Alighieri', arrow: 'right' })
  })

  it('are on the map where the next one is, until the last stretch', () => {
    const { coordinates } = walk.itinerary.legs[0].geometry
    const show = (metres: number) => getTurnPoint(playWalk({ untilMs: Date.parse(walk.itinerary.departure) + (metres / 1.3) * 1000 }).state)
    const [lon, lat] = coordinates[walk.itinerary.legs[0].steps[15].start_index]
    expect(show(600)).toEqual({ lat, lon })
    expect(show(760)).toBeNull()
  })

  it('are only shown after three new walks in a few minutes', () => {
    // Each new walk is the planned one again, and the traveller goes beside it.
    const { from, to } = walk.itinerary.legs[0]
    const startMs = Date.parse(walk.itinerary.departure)
    const traveller = new Traveller({ journey: walk, startMs }).walkTo({ lat: from.lat - 0.004, lon: to.lon + 0.002 })
    const played = play({ journey: walk, traveller, startMs, untilMs: traveller.atMs, plan: (request) => [{ ...walk.itinerary, legs: [{ ...toWalk(request, walk.itinerary).legs[0], steps: walk.itinerary.legs[0].steps }] }] })
    expect(played.state.rerouteMs.length).toBeGreaterThan(3)
    expect(ids(played).filter((id) => id === 'rerouted')).toHaveLength(2)
    expect(played.messages.filter(({ id, atMs }) => id === 'turn' && atMs > played.state.rerouteMs[2])).toEqual([])
    expect(describeScreen(played.state).details).toContain('Ti seguo in silenzio.')
  })
})

describe('the next change', () => {
  const late = (lateS: number) => (atMs: number) => ({ trips: atMs < at('17:00:00') ? change.trips : [predict(change.trips[0], lateS), ...change.trips.slice(1)] })
  const lead = (lateS: number) => (traveller: Traveller) => traveller.stay(80).walk(0).ride(1, { lateS })
  const searches: PlanRequest[] = []
  const plan = (found: Itinerary[]) => (request: PlanRequest) => {
    searches.push(request)
    return found
  }
  beforeEach(() => void searches.splice(0))

  it('says nothing when there is time enough', () => {
    const played = playBus({ journey: change, lead: lead(180), answer: late(180) })
    expect(ids(played).filter((id) => id.startsWith('change'))).toEqual([])
    expect(searches).toEqual([])
  })

  it('that becomes tight is told once, on board', () => {
    const played = playBus({ journey: change, lead: lead(300), answer: late(300) })
    expect(ids(played).filter((id) => id.startsWith('change'))).toEqual(['change_risk'])
    expect(find(played, 'change_risk').text).toBe('Al cambio hai 6 min, 5 min di cammino: scendi pronto')
    const { state } = playBus({ journey: change, lead: lead(300), answer: late(300), untilMs: find(played, 'change_risk').atMs })
    expect(state.phase).toBe('ride')
    expect(describeScreen(state).details).toContain('Al cambio hai 6 min, 5 min di cammino.')
  })

  it('that is lost gives way to the next departure', () => {
    const played = playBus({ journey: change, lead: (traveller) => lead(420)(traveller).walk(2).ride(3, { lateS: 720 }).walk(4).stay(60), answer: late(420), plan: plan([]) })
    expect(ids(played).slice(ids(played).indexOf('boarded'))).toEqual(['boarded', 'change_lost', 'next_off', 'last_stop', 'off_here', 'at_stop', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived'])
    // At 17:32 another line leaves.
    expect(find(played, 'change_lost').text).toBe('Perdi il battello 2 delle 17:22. Il prossimo passa alle 17:34')
    expect(played.state.itinerary.legs[3].trip_id).toBe(change.itinerary.legs[3].alternatives[1].trip_id)
  })

  it('that is lost, and its vehicle comes so late that they take it, also after the phone was locked on the way', () => {
    const played = playBus({
      journey: change,
      lead: (traveller) => lead(420)(traveller).walk(2).ride(3, { lateS: 300 }).walk(4).stay(60),
      answer: late(420),
      plan: plan([]),
      events: [{ type: 'hidden', atMs: at('17:13:00') }, { type: 'visible', atMs: at('17:13:30') }],
    })
    expect(ids(played)).toContain('change_lost')
    expect(played.state.itinerary.legs[3].trip_id).toBe(change.itinerary.legs[3].trip_id)
  })

  it('that was lost, and is not after all: the ride is announced as any other', () => {
    const played = playBus({
      journey: withLeg(change, 3, { alternatives: [] }),
      lead: (traveller) => lead(300)(traveller).walk(2).ride(3, { lateS: 60 }),
      answer: (atMs) => late(atMs < at('17:10:00') ? 420 : 300)(atMs),
      plan: plan([]),
    })
    expect(ids(played).filter((id) => id.startsWith('change') || id === 'arriving')).toEqual(['arriving', 'change_risk', 'change_lost', 'arriving'])
  })

  it('with a ride that is canceled gives way to it too', () => {
    const canceled: TripDetail = { ...change.trips[2], realtime_state: 'canceled' }
    const played = playBus({ journey: change, lead: lead(0), answer: (atMs) => ({ trips: atMs < at('17:03:00') ? change.trips : [change.trips[0], canceled, change.trips[3]] }), plan: plan([]) })
    expect(ids(played).filter((id) => id === 'canceled')).toHaveLength(1)
    expect(find(played, 'canceled').text).toBe('Il battello 2 delle 17:22 è soppresso. Il prossimo passa alle 17:34')
  })

  it('is not lost for one answer that says so', () => {
    let count = 0
    const answer = (atMs: number) => (atMs >= at('17:04:00') && count++ === 0 ? late(900)(atMs) : late(0)(at('16:00:00')))
    const played = playBus({ journey: change, lead: lead(0), answer })
    expect(count).toBeGreaterThan(1)
    expect(ids(played)).not.toContain('change_lost')
  })

  it('that cannot be made any more looks for another way from the vehicle, and stays on it when chosen', () => {
    const journey = withLeg(change, 3, { alternatives: [] })
    // Off at the third stop, and on foot from there.
    const trip = change.trips[0]
    const [, ride, , , last] = change.itinerary.legs
    const stop = trip.stops[7]
    const other: Itinerary = { ...change.itinerary, legs: [{ ...ride, from_index: 4, to_index: 7, from: { ...ride.from, ...trip.stops[4] }, to: { ...ride.to, ...stop }, arrival: stop.arrival, intermediate_stops: trip.stops.slice(5, 7) }, last] }
    // To unlock the phone is what one does to read the proposals.
    const events: GuidanceEvent[] = [{ type: 'hidden', atMs: at('17:11:00') }, { type: 'visible', atMs: at('17:11:30') }]
    const played = playBus({ journey, lead: lead(420), answer: late(420), plan: plan([other]), events, untilMs: at('17:12:00') })
    expect(find(played, 'change_lost').text).toBe('Perdi il battello 2 delle 17:22. Cerco un altro percorso')
    expect(searches).toHaveLength(1)
    expect(searches[0].on_board).toMatchObject({ trip_id: trip.trip_id, service_date: ride.service_date })
    const { stops } = played.state.tracks[1]
    expect(stops[searches[0].on_board!.next_index].arrivalMs).toBeGreaterThanOrEqual(find(played, 'change_lost').atMs - 60_000)
    expect(played.state).toMatchObject({ phase: 'ride', lost: null, isWayNeeded: true, proposals: [other] })
    expect(describeScreen(played.state).details.slice(-2)).toEqual(['Perdi il battello 2 delle 17:22.', 'Scegli come proseguire:'])

    // Who does nothing until that stop needs another way again.
    const { state } = playBus({ journey, lead: lead(420), answer: late(420), plan: plan([other]), untilMs: Date.parse(stop.arrival) + 540_000 })
    expect(state.proposals).toEqual([])
    expect(searches).toHaveLength(3)

    const chosen = step(played.state, { type: 'choose', index: 0, atMs: played.state.nowMs + 1000 }).state
    // And nobody is asked where they are.
    expect(chosen).toMatchObject({ phase: 'ride', legIndex: 0, alongM: played.state.alongM, proposals: null, question: null })
    expect(chosen.tracks[0]).toMatchObject({ isWhole: true, alight: 7 })
    expect(describeScreen(chosen).title).toBe(`Scendi a ${stop.name}`)
  })

  it('that is lost before boarding: a better way is looked for again on board, and after getting off', () => {
    const better = { ...leavingAt('17:40:00', change), arrival: '2026-12-23T17:45:00+01:00' }
    // From on board it gets off at the same stop: until there it can be chosen, and after that it is looked for from the street.
    const fromBus = { ...better, legs: better.legs.slice(1) }
    const played = playBus({ journey: change, lead: (traveller) => lead(900)(traveller).walk(2, { untilM: 100 }), answer: () => ({ trips: change.trips.map((trip, index) => (index === 0 ? predict(trip, 900) : trip)) }), plan: (request) => plan([request.on_board ? fromBus : better])(request) })
    expect(played.phases.at(-1)).toMatchObject({ phase: 'walk', legIndex: 2 })
    expect(searches.map(({ on_board }) => on_board !== undefined)).toEqual([false, true, false])
    expect(played.state).toMatchObject({ isWayNeeded: false, proposals: [better] })
  })

  it('is looked for from the next stop on an older core', () => {
    const played = playBus({ journey: withLeg(change, 3, { alternatives: [] }), lead: lead(420), answer: late(420), plan: plan([]), hasRefresh: false, untilMs: at('17:12:00') })
    expect(ids(played)).toContain('change_lost')
    expect(searches[0].on_board).toBeUndefined()
    expect(change.trips[0].stops.map(({ lat }) => lat)).toContain(searches[0].from.lat)
  })
})

it('tells the core since when the traveller is at the stop, not that they are there now', () => {
  const played = playBus({ untilMs: at('16:57:50') })
  expect(played.state.phase).toBe('wait')
  expect(Date.parse(getNeeds(played.state).refresh!.ready_at!)).toBe(Math.floor(find(played, 'at_stop').atMs / 1000) * 1000)
  expect(getNeeds(playBus({ untilMs: at('17:03:00') }).state).refresh?.ready_at).toBeNull()
})

it('looks for the position once it is allowed, and asks for it before', () => {
  const { state } = playBus({ distort: () => null, untilMs: at('16:49:30') })
  expect(listNotes(state, true)).toEqual(['Cerco la tua posizione…'])
  expect(listNotes(state, false)[0]).toMatch(/^Consenti la posizione/)
})

describe('a jam', () => {
  it('at the stop does not take the bus that crawls for someone on foot', () => {
    const played = playBus({ lead: (traveller) => traveller.stay(80).walk(0).ride(1, { jam: { hop: 6, metres: 60 } }).walk(2).stay(60) })
    expect(ids(played)).toEqual(WHOLE)
    const { atMs } = played.phases.find(({ legIndex }) => legIndex === 2)!
    expect(atMs - find(played, 'off_here').atMs).toBeGreaterThan(40_000)
  })

  it('that looks like a walk beside the road does not silence the alert to get off', () => {
    // The last 150 m to the second stop, with positions 40 m beside the road.
    const isJam = (atMs: number) => atMs >= at('16:59:30') && atMs < at('17:02:30')
    const options = { noiseM: 3, lead: (traveller: Traveller) => traveller.stay(80).walk(0).ride(1, { jam: { hop: 1, metres: 150 } }).walk(2).stay(60), distort: (position: LatLon & { accuracyM: number }, atMs: number) => (isJam(atMs) ? { ...position, lon: position.lon + 0.0006 } : position) }
    expect(playBus({ ...options, untilMs: at('17:01:45') }).state.lost).toMatchObject({ reason: 'early' })
    expect(ids(playBus(options))).toEqual(WHOLE)
  })
})

describe('bad positions', () => {
  it('does not take the first ones, that wander, for the start of the walk', () => {
    const played = playBus({ start: '16:44:00', lead: (traveller) => traveller.stay(385).walk(0).ride(1).walk(2).stay(60), distort: (position, atMs) => (atMs < at('16:44:40') ? { ...position, lat: position.lat + 0.0004, accuracyM: 25 } : position) })
    expect(ids(played)).toEqual(WHOLE)
    expect(find(played, 'leave_now').atMs).toBe(at('16:50:15'))
  })

  it('stands jumps and a tunnel', () => {
    const played = playBus({
      noiseM: 8,
      distort: (position, atMs) => {
        // Two positions 400 m away every 40 s, a position of the cell network, and three minutes without any on the bridge.
        if (atMs % 40_000 < 2000) return { ...position, lat: position.lat + 0.0036 }
        if (atMs % 60_000 === 0) return { ...position, lat: position.lat - 0.02, accuracyM: 1500 }
        return atMs > at('17:05:00') && atMs < at('17:08:00') ? null : position
      },
    })
    expect(ids(played)).toEqual(WHOLE)
  })

  it('follows the times of the vehicle without a signal, and is not sure of the stop', () => {
    const played = playBus({ distort: (position, atMs) => (atMs > at('17:02:00') ? null : position), untilMs: at('17:14:00') })
    expect(ids(played)).toEqual(['leave_now', 'at_stop', 'arriving', 'boarded', 'next_off', 'last_stop'])
    expect(find(played, 'next_off').text).toBe('La tua fermata, VENEZIA, dovrebbe essere tra 2 fermate: controlla il nome')
    expect(hasSignal(played.state)).toBe(false)
  })

  it('works by taps and by the clock when the position is refused', () => {
    const tap = (time: string, name: 'at_stop' | 'boarded' | 'got_off'): GuidanceEvent => ({ type: 'tap', tap: name, atMs: at(time) })
    const played = playBus({ distort: () => null, events: [tap('16:56:00', 'at_stop'), tap('16:58:20', 'boarded'), tap('17:11:30', 'got_off')] })
    expect(ids(played)).toEqual(['leave_now', 'at_stop', 'arriving', 'boarded', 'next_off'])
    expect(played.state).toMatchObject({ phase: 'walk', legIndex: 2 })
  })
})

/** The time as far after `middleMs` as `time` is before it, and the other way round. */
const mirror = (time: string, middleMs: number) => new Date(2 * middleMs - Date.parse(time)).toISOString()

describe('a road that the line uses twice', () => {
  it('does not take the way to the stop for the way back from it', () => {
    const [trip, ...others] = bus.trips
    const { coordinates } = trip.geometry
    const endMs = Date.parse(trip.stops.at(-1)!.arrival)
    const back = trip.stops.slice(0, -1).reverse().map((stop) => ({ ...stop, stop_id: `${stop.stop_id} back`, arrival: mirror(stop.departure, endMs), departure: mirror(stop.arrival, endMs) }))
    const thereAndBack: TripDetail = { ...trip, stops: [...trip.stops, ...back], geometry: { type: 'LineString', coordinates: [...coordinates, ...coordinates.toReversed()] } }
    expect(ids(playBus({ journey: { ...bus, trips: [thereAndBack, ...others] }, everyS: 5 }))).toEqual(WHOLE)
  })

  it('does not take the bus that arrives for one that has passed', () => {
    // Before the stop, the bus comes from the third one after it, on the other side of the same road.
    const [trip, ...others] = bus.trips
    const [, board, , , third] = trip.stops
    const { path, stops } = applyTrip({ leg: bus.itinerary.legs[1], track: toTrack(bus.itinerary.legs[1]), trip, nowMs: 0 })!.track
    const otherSide = slicePath({ path, fromM: stops[1].alongM, toM: stops[4].alongM }).reverse().map(([lon, lat]): [number, number] => [lon, lat + 0.0001])
    const startMs = at('16:53:00')
    const first = { ...third, stop_id: 'first', arrival: new Date(startMs).toISOString(), departure: new Date(startMs).toISOString() }
    const around: TripDetail = { ...trip, stops: [first, board, ...trip.stops.slice(2)], geometry: { type: 'LineString', coordinates: [...otherSide, ...slicePath({ path, fromM: stops[1].alongM, toM: Infinity })] } }
    const way = toPath(otherSide)
    const played = playBus({
      journey: { ...bus, trips: [around, ...others] },
      answer: (atMs) => {
        const share = Math.min(1, Math.max(0, (atMs - startMs) / (at('16:58:00') - startMs)))
        const [lon, lat] = getPointAt({ path: way, alongM: share * way.alongM.at(-1)! })
        // Its position is a little off, towards the lane of the way back.
        return { trips: [around, ...others], vehicles: atMs > at('16:58:00') ? [] : [{ ...vehicleAt(bus, 0, atMs), lon, lat: lat - 0.00008, measured_at: new Date(atMs).toISOString() }] }
      },
    })
    expect(ids(played)).toEqual(WHOLE)
  })

  it('knows which way it was going after some seconds without the page', () => {
    // Two minutes late, to the fourth stop and back along the same road: the stop to get off at is the second one, on the way back.
    const [trip, ...others] = bus.trips
    const { path, stops: placed } = applyTrip({ leg: bus.itinerary.legs[1], track: toTrack(bus.itinerary.legs[1]), trip, nowMs: 0 })!.track
    const there = slicePath({ path, fromM: 0, toM: placed[4].alongM })
    const endMs = Date.parse(trip.stops[4].arrival)
    const back = trip.stops.slice(2, 4).reverse().map((stop) => ({ ...stop, stop_id: `${stop.stop_id} back`, arrival: mirror(stop.departure, endMs), departure: mirror(stop.arrival, endMs) }))
    const loop: TripDetail = { ...trip, stops: [...trip.stops.slice(0, 5), ...back], geometry: { type: 'LineString', coordinates: [...there, ...there.toReversed()] } }
    const to = { ...bus.itinerary.legs[1].to, ...back[1] }
    const journey = { ...withLeg(bus, 1, { to, to_index: 6, arrival: back[1].arrival, intermediate_stops: loop.stops.slice(2, 6) }), trips: [loop, ...others] }
    const ride = (events: GuidanceEvent[] = []) => playBus({ journey, lead: (traveller) => traveller.stay(80).walk(0).ride(1, { lateS: 120 }), events })
    const thereMs = find(ride(), 'off_here').atMs
    for (const time of ['17:02:30', '17:02:50', '17:03:10', '17:03:30']) {
      const played = ride([{ type: 'hidden', atMs: at(time) }, { type: 'visible', atMs: at(time) + 30_000 }])
      expect([time, ids(played).includes('off_route'), Math.abs(find(played, 'off_here').atMs - thereMs) < 20_000]).toEqual([time, false, true])
    }
  })
})

describe('a pause in the signal', () => {
  it('from the way to the stop until after the departure does not lose the ride', () => {
    const played = playBus({ everyS: 5, distort: (position, atMs) => (atMs >= at('16:53:00') && atMs < at('16:59:00') ? null : position) })
    expect(ids(played)).toEqual(['leave_now', 'boarded', 'next_off', 'last_stop', 'off_here', 'arrived'])
    expect(find(played, 'boarded').atMs).toBeLessThan(at('17:00:00'))
  })

  it('that ends after the stop does not say to get off there', () => {
    // Still on the bus, that stands at the next stop when the signal comes back.
    const { stops } = timetable.trips[0]
    const next = stops[stops.findIndex(({ stop_id }) => stop_id === timetable.itinerary.legs[1].to.stop_id) + 1]
    const played = playTimetable({
      lead: (traveller) => traveller.stay(80).walk(0).ride(1, { stopsMore: 1 }),
      distort: (position, atMs) => (atMs > at('16:54:00') && haversineMetres(position, next) > 20 ? null : position),
    })
    expect(ids(played).slice(-2)).toEqual(['boarded', 'next_off'])
    expect(describeScreen(played.state)).toMatchObject({ title: 'Hai passato la tua fermata?', figure: 'Marco Centro' })
  })
})

describe('on foot near the ride', () => {
  it('is not on the boat while walking along the canal', () => {
    const legs = change.itinerary.legs.slice(2)
    const journey = { ...change, itinerary: { ...change.itinerary, legs } }
    const played = playBus({ journey, start: '17:08:00', lead: (traveller) => traveller.walk(0).walkAlong(1, 600, 1.4), everyS: 3, noiseM: 8 })
    expect(ids(played)).not.toContain('boarded')
  })

  it('hears of the bus also when waiting some way down its road', () => {
    const played = playBus({ start: '16:45:00', lead: (traveller) => traveller.walk(0).walkAlong(1, 82).stay(1200), everyS: 4, untilMs: at('17:06:00') })
    expect(ids(played)).toEqual(['at_stop', 'late_risk', 'arriving', 'gone'])
  })
})

describe('a page that was not there', () => {
  it('finds the traveller on board after the screen was off, and still says where to get off', () => {
    const played = playBus({ events: [{ type: 'hidden', atMs: at('16:53:00') }, { type: 'visible', atMs: at('17:03:00') }] })
    expect(ids(played)).toEqual(['leave_now', 'next_off', 'last_stop', 'off_here', 'arrived'])
    expect(played.phases[2]).toMatchObject({ phase: 'ride', legIndex: 1 })
    expect(played.phases[2].atMs - at('17:03:00')).toBeLessThanOrEqual(2000)
  })

  it('waits for the late bus also when its source has just lost it', () => {
    // Seven minutes late. The last prediction seen is older than the time for which one is kept.
    const isLost = (atMs: number) => atMs >= at('17:02:30') && atMs < at('17:04:10')
    const played = playBus({
      lead: (traveller) => traveller.stay(80).walk(0).ride(1, { lateS: 420 }),
      answer: (atMs) => ({ trips: isLost(atMs) ? bus.trips : bus.trips.map((trip) => predict(trip, 420)) }),
      events: [{ type: 'hidden', atMs: at('16:59:00') }, { type: 'visible', atMs: at('17:03:20') }],
    })
    expect(ids(played)).toEqual(['delay', 'at_stop', 'arriving', 'boarded', 'next_off', 'last_stop', 'off_here'])
  })

  it('leaves the traveller on a late bus when the next ride is due by then', () => {
    // The bus is 5 minutes late. Of the next ride there is no line, as for most trains, so nobody can be beside it.
    const { from, to } = change.itinerary.legs[3]
    const journey = withLeg(change, 3, { departure: '2026-12-23T17:05:00+01:00', geometry: { type: 'LineString', coordinates: [toLonLat(from), toLonLat(to)] } })
    const played = playBus({ journey, lead: (traveller) => traveller.stay(80).walk(0).ride(1, { lateS: 300 }), answer: () => null, events: [{ type: 'hidden', atMs: at('17:04:20') }, { type: 'visible', atMs: at('17:05:00') }], untilMs: at('17:05:10') })
    expect(played.state).toMatchObject({ phase: 'ride', legIndex: 1 })
  })

  it('leads who got off with the phone locked to the next ride', () => {
    const played = playBus({ journey: change, lead: (traveller) => traveller.stay(80).walk(0).ride(1).walk(2).ride(3).walk(4).stay(60), events: [{ type: 'hidden', atMs: at('17:10:00') }, { type: 'visible', atMs: at('17:13:00') }] })
    expect(ids(played).slice(5)).toEqual(['at_stop', 'arriving', 'boarded', 'next_off', 'off_here', 'arrived'])
  })

  it('still says when to leave after the phone was locked at home', () => {
    const played = playBus({ start: '16:35:00', lead: (traveller) => traveller.stay(920).walk(0).ride(1), untilMs: at('16:52:00'), events: [{ type: 'hidden', atMs: at('16:36:00') }, { type: 'visible', atMs: at('16:46:00') }] })
    expect(ids(played)).toEqual(['leave_now'])
    expect(played.messages[0]).toEqual({ atMs: at('16:50:15'), id: 'leave_now', text: 'Parti ora per il bus 4L delle 16:58' })
    expect(phases(played)).toEqual(['ready', 'walk'])
  })

  it('goes on after the page was loaded again', () => {
    const start: GuidanceEvent = { type: 'start', atMs: at('17:03:00'), itinerary: bus.itinerary, request: bus.request, timeZone: 'Europe/Rome', isResumed: true }
    const played = playBus({ events: [start] })
    expect(ids(played).slice(-4)).toEqual(['next_off', 'last_stop', 'off_here', 'arrived'])
  })

  it('goes by the clock when there is no position', () => {
    const { state } = step(null, { type: 'start', atMs: at('17:04:00'), itinerary: bus.itinerary, request: bus.request, timeZone: 'Europe/Rome', isResumed: true })
    expect(step(state, { type: 'tick', atMs: at('17:04:05') }).state.phase).toBe('ready')
    expect(step(state, { type: 'tick', atMs: at('17:04:11') }).state).toMatchObject({ phase: 'ride', legIndex: 1, question: { isClear: true } })
  })

  // Two seconds after the first good position.
  const comeBackAt = (time: string, { hidden, lostS = 12 }: { hidden: string; lostS?: number }) => ({
    events: [{ type: 'hidden' as const, atMs: at(hidden) }, { type: 'visible' as const, atMs: at(time) }],
    // Indoors, or in a bus: the first positions are too coarse to be used.
    distort: (position: LatLon & { accuracyM: number }, atMs: number) => (atMs >= at(time) && atMs < at(time) + lostS * 1000 ? { ...position, accuracyM: 1200 } : position),
  })

  it('looks again where the traveller is once a position follows a guess by the clock', () => {
    // Four minutes late, on board, and after the time of the arrival.
    const aboard = playTimetable({ lateS: 240, ...comeBackAt('16:57:30', { hidden: '16:36:00' }) })
    expect(phases(aboard)).toContain('walk')
    expect(ids(aboard).slice(-3)).toEqual(['next_off', 'off_here', 'arrived'])
    // The same where the stop is the destination: nobody has arrived by a guess.
    const toStop = playBus({ journey: betweenPlaces, start: '16:54:00', lead: (traveller) => traveller.stay(240).ride(1, { lateS: 300 }).stay(60), ...comeBackAt('17:13:30', { hidden: '17:00:00', lostS: 45 }) })
    expect(phases(toStop)).toContain('walk')
    expect(ids(toStop)).toEqual(['at_stop', 'arriving', 'next_off', 'last_stop', 'off_here', 'arrived'])
    // At the stop, after the time of the departure, and no bus comes.
    const waiting = playTimetable({ lead: (traveller) => traveller.stay(150).walk(0).stay(900), ...comeBackAt('16:38:00', { hidden: '16:36:00' }) })
    expect(ids(waiting)).toEqual(['leave_now', 'at_stop', 'arriving', 'gone'])
  })

  it('believes the traveller more than a position', () => {
    const { events, distort } = comeBackAt('16:57:30', { hidden: '16:36:00' })
    const played = playTimetable({ lateS: 240, events: [...events, { type: 'tap', tap: 'confirm', atMs: at('16:57:41') }], distort, untilMs: at('16:58:00') })
    expect(played.state.phase).toBe('walk')
    // And they can still say that they are on the bus.
    const { taps } = describeScreen(played.state)
    expect(taps).toEqual([{ tap: 'boarded', label: 'Sono ancora a bordo' }])
    expect(step(played.state, { type: 'tap', tap: 'boarded', atMs: played.state.nowMs }).state).toMatchObject({ phase: 'ride', legIndex: 1 })
  })

  it('knows how late the vehicle was, without a position', () => {
    // On board until 16:50, and then nothing any more.
    const played = playTimetable({ lateS: 240, ...comeBackAt('16:57:30', { hidden: '16:50:00' }), untilMs: at('16:57:41') })
    expect(played.state).toMatchObject({ legIndex: 1, question: { isClear: true } })
  })

  it('asks where the traveller can as well be on foot as on board', () => {
    // The walk comes to the stop along the road that the bus takes from there.
    const road = bus.itinerary.legs[1].geometry.coordinates.slice(0, 12).reverse()
    const { itinerary, request } = withLeg(bus, 0, { geometry: { type: 'LineString', coordinates: road } })
    const [lon, lat] = road[4]
    const atMs = at('16:58:20')
    const { state } = step(step(null, { type: 'start', atMs, itinerary, request, timeZone: 'Europe/Rome', isResumed: true }).state, { type: 'position', atMs, measuredMs: atMs, lat, lon, accuracyM: 10 })
    expect(state.question).toMatchObject({ isClear: false, options: [{ phase: 'walk', legIndex: 0 }, { phase: 'ride', legIndex: 1 }] })
    expect(step(state, { type: 'place', placement: { phase: 'ride', legIndex: 1 }, atMs }).state).toMatchObject({ phase: 'ride', legIndex: 1, question: null })
  })
})

describe('corrections by the traveller', () => {
  it('does not undo «Sono alla fermata» where the position is wrong', () => {
    const played = playBus({
      start: '16:50:00',
      lead: (traveller) => traveller.walk(0, { untilM: 250 }).stay(400),
      events: [{ type: 'tap', tap: 'at_stop', atMs: at('16:54:00') }],
      untilMs: at('16:57:50'),
    })
    expect(haversineMetres(played.state.trail.at(-1)!, bus.itinerary.legs[1].from)).toBeGreaterThan(100)
    expect(played.state.phase).toBe('wait')
  })

  it('does not lose the ride after «Sono sceso» for the alert, before the stop', () => {
    const tapMs = find(playBus(), 'next_off').atMs + 4000
    const events: GuidanceEvent[] = [{ type: 'tap', tap: 'got_off', atMs: tapMs }]
    // The bus moves on, and with it the traveller: the alert stays.
    expect(describeScreen(playBus({ events, untilMs: tapMs + 2000 }).state)).toMatchObject({ title: 'Scendi tra 2 fermate', figure: 'VENEZIA' })
    expect(ids(playBus({ events }))).toEqual(WHOLE)
    const played = playBus({ journey: change, events, lead: (traveller) => traveller.stay(80).walk(0).ride(1).walk(2) })
    expect(ids(played)).not.toContain('missed')
  })

  it('starts on board', () => {
    const boardedMs = at('17:02:00')
    const traveller = new Traveller({ journey: bus, startMs: at('16:50:00') }).ride(1).walk(2).stay(60)
    const played = play({ journey: bus, traveller, startMs: boardedMs, untilMs: traveller.atMs, events: [{ type: 'tap', tap: 'boarded', atMs: boardedMs + 5000 }] })
    expect(ids(played)).toEqual(['boarded', 'next_off', 'last_stop', 'off_here', 'arrived'])
  })
})

it('finds the right call of a trip that comes to the same stop twice', () => {
  // An older core does not say which call it is.
  const leg = { ...bus.itinerary.legs[1], from_index: null, to_index: null }
  const [first, board, ...rest] = bus.trips[0].stops
  const earlier = { ...board, arrival: '2026-12-23T16:20:00+01:00', departure: '2026-12-23T16:20:00+01:00' }
  const loop: TripDetail = { ...bus.trips[0], stops: [earlier, first, board, ...rest] }
  expect(applyTrip({ leg, track: toTrack(leg), trip: loop, nowMs: 0 })?.track).toMatchObject({ board: 2, alight: loop.stops.length - 1 })
})

it('is not disturbed by an answer about a ride that is over', () => {
  const whole = playBus()
  const refresh = whole.events.findLast(({ type }) => type === 'refresh')!
  const { state } = playBus({ untilMs: find(whole, 'arrived').atMs - 5000 })
  expect(state).toMatchObject({ phase: 'walk', legIndex: 2 })
  expect(step(state, { ...refresh, atMs: state.nowMs + 500 }).state.change).toBeNull()
})

it('goes on without the core, with the last times', () => {
  const played = playBus({ answer: (atMs) => (atMs > at('16:55:00') ? null : { trips: bus.trips }) })
  expect(ids(played)).toEqual(WHOLE)
  expect(played.state.refreshedMs).toBeLessThanOrEqual(at('16:55:00'))
})
