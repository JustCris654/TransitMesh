/** The messages that come by themselves: their words, and what is heard and felt. */

export type MessageId =
  | 'leave_now'
  | 'late_risk'
  | 'missed'
  | 'gone'
  | 'canceled'
  | 'rerouted'
  | 'turn'
  | 'at_stop'
  | 'arriving'
  | 'delay'
  | 'boarded'
  | 'change_risk'
  | 'change_lost'
  | 'change_works'
  | 'stay_on'
  | 'next_off'
  | 'last_stop'
  | 'off_here'
  | 'passed'
  | 'off_route'
  | 'arrived'

export interface Message {
  id: MessageId
  text: string
}

export interface Signal {
  isSound: boolean
  vibration: 'none' | 'short' | 'long'
  /** The traveller has to do something now. */
  isUrgent: boolean
  /** The instruction on the screen does not say it. */
  isNews: boolean
  /** So often that where it is heard, it is one tone over the music, and not instead of it. */
  isFrequent?: boolean
}

const INFO: Signal = { isSound: false, vibration: 'short', isUrgent: false, isNews: false }
const URGENT: Signal = { isSound: true, vibration: 'short', isUrgent: true, isNews: false }

export const SIGNALS: Record<MessageId, Signal> = {
  leave_now: URGENT,
  late_risk: { ...INFO, isNews: true },
  missed: { ...INFO, isUrgent: true, isNews: true },
  gone: { ...INFO, isNews: true },
  canceled: { ...URGENT, isNews: true },
  rerouted: { ...INFO, isNews: true },
  turn: { ...INFO, isUrgent: true, isFrequent: true },
  at_stop: INFO,
  arriving: URGENT,
  delay: { ...INFO, isNews: true },
  boarded: INFO,
  change_risk: { ...INFO, isNews: true },
  change_lost: { ...URGENT, isNews: true },
  change_works: { ...INFO, isNews: true },
  stay_on: { ...INFO, isNews: true },
  next_off: { ...URGENT, vibration: 'long' },
  last_stop: URGENT,
  off_here: { ...INFO, isUrgent: true },
  passed: URGENT,
  off_route: URGENT,
  arrived: INFO,
}

/** `next`: when the same line leaves again, `null` when nothing is known. */
interface Replaced {
  vehicle: string
  time: string
  next: string | null
}

const describeNext = (next: string | null) => (next === null ? 'Cerco un altro percorso' : `Il prossimo passa alle ${next}`)

/** The names of some feeds begin with the word. */
export const nameStop = (name: string) => (/^fermata\b/i.test(name) ? name.replace(/^F/, 'f') : `fermata ${name}`)

export const TEXTS = {
  leave_now: ({ vehicle, time }: { vehicle: string; time: string }) => `Parti ora per il ${vehicle} delle ${time}`,
  late_risk: ({ vehicle, wait, distance }: { vehicle: string; wait: string; distance: string }) => `Il ${vehicle} passa tra ${wait}, ti mancano ${distance}`,
  missed: ({ vehicle, time, next }: Replaced) => `Non prendi il ${vehicle} delle ${time}. ${describeNext(next)}`,
  gone: ({ vehicle, time, next }: Replaced) => `Il ${vehicle} delle ${time} risulta passato. ${describeNext(next)}`,
  canceled: ({ vehicle, time, next }: Replaced) => `Il ${vehicle} delle ${time} è soppresso. ${describeNext(next)}`,
  rerouted: ({ isBehind }: { isBehind: boolean }) => (isBehind ? 'Nuovo percorso: torna indietro' : 'Nuovo percorso a piedi'),
  at_stop: ({ stop, vehicle, headsign }: { stop: string; vehicle: string; headsign: string | null }) =>
    `Sei alla ${nameStop(stop)}. Aspetta il ${vehicle}${headsign ? ` per ${headsign}` : ''}`,
  arriving: ({ vehicle }: { vehicle: string }) => `Il ${vehicle} sta arrivando`,
  delay: ({ vehicle, time }: { vehicle: string; time: string }) => `Il ${vehicle} ora passa alle ${time}`,
  boarded: ({ vehicle, stop, count }: { vehicle: string; stop: string; count: string }) => `Sei a bordo del ${vehicle}. Scendi a ${stop}, tra ${count}`,
  /** `time`: from the arrival to the next departure, with the walk between them. */
  change_risk: ({ time, walk }: { time: string; walk: string | null }) => `Al cambio hai ${time}${walk ? `, ${walk} di cammino` : ''}: scendi pronto`,
  change_lost: ({ vehicle, time, next }: Replaced) => `Perdi il ${vehicle} delle ${time}. ${describeNext(next)}`,
  change_works: ({ vehicle, time }: { vehicle: string; time: string }) => `Fai in tempo a prendere il ${vehicle} delle ${time}`,
  stay_on: ({ stop }: { stop: string }) => `Resta a bordo: il treno prosegue per ${stop}`,
  /** `isSure`: the position of the phone says it, not the clock. */
  next_off: ({ stop, stopsLeft, isSure }: { stop: string; stopsLeft: number; isSure: boolean }) => {
    const place = stopsLeft > 1 ? `tra ${stopsLeft} fermate` : 'alla prossima'
    if (!isSure) return `La tua fermata, ${stop}, dovrebbe essere ${stopsLeft > 1 ? place : 'la prossima'}: controlla il nome`
    return `Scendi ${place}: ${stop}`
  },
  /** `turns`: the first ones of the walk from there. */
  off_here: ({ stop, turns }: { stop: string; turns: string | null }) => `Scendi qui: ${stop}${turns ? `. Poi ${turns}` : ''}`,
  passed: ({ next }: { next: string | null }) => `Hai passato la tua fermata. Scendi ${next ? `a ${next}` : 'alla prossima'}`,
  off_route: () => 'Non sei più sul percorso previsto',
  arrived: () => 'Sei arrivato',
}
