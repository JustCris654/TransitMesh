import type { Direction, WalkStep } from '../api/contract.ts'
import { formatDistance } from '../lib/format.ts'
import * as set from './settings.ts'
import { getRideIndex, type GuidanceState } from './state.ts'

/** What to do at the corners of a walk: the core gives the steps, the words are here. */

export interface Turn {
  /** In the steps of the walk. */
  index: number
  alongM: number
  step: WalkStep
}

/** The steps of a walk with where they start on its path. A recording of an older version has none. */
function listSteps(s: GuidanceState, legIndex = s.legIndex): Turn[] {
  const { alongM } = s.tracks[legIndex].path
  return (s.itinerary.legs[legIndex].steps ?? []).map((step, index) => ({ index, step, alongM: alongM[Math.min(step.start_index, alongM.length - 1)] }))
}

/** `continue` asks for nothing, and what this app does not know yet only shows its name. */
function isToDo({ step: { maneuver } }: Turn) {
  return maneuver !== null && maneuver !== 'depart' && maneuver !== 'continue'
}

/**
 * The next thing to do, with those that follow it at once: they are told
 * together. A corner is over some metres after it, because positions run ahead,
 * but before the next one, and then stays over, because they go back and forth.
 */
export function getNextTurns(s: GuidanceState): Turn[] {
  const turns = listSteps(s).filter(isToDo)
  const coming = turns.filter(({ alongM }, index) => alongM + Math.min(set.TURN_PASSED_M, ((turns[index + 1]?.alongM ?? Infinity) - alongM) / 2) >= s.furthestM)
  const gapAt = coming.findIndex((turn, index) => index > 0 && (turn.alongM - coming[index - 1].alongM > set.TURN_JOIN_M || turn.step.maneuver === 'arrive'))
  return coming.slice(0, Math.min(gapAt < 0 ? coming.length : gapAt, set.MAX_JOINED_TURNS))
}

/** The street, bridge or square that the traveller is on. */
export function getWayName(s: GuidanceState) {
  const current = listSteps(s).findLast((step) => step.alongM <= s.furthestM)
  if (!current?.step.name) return null
  return current.step.is_alongside ? `Lungo ${current.step.name}` : current.step.name
}

/** `Tra 60 m gira a sinistra in Via Dante`. */
export function describeTurn(s: GuidanceState, { step, alongM }: Turn, fromM = s.alongM ?? 0) {
  const leftM = alongM - fromM
  const text = describeStep(step)
  if (leftM < set.TURN_NOW_M) return text.charAt(0).toUpperCase() + text.slice(1)
  return `Tra ${formatDistance(Math.round(leftM / 10) * 10)} ${text}`
}

/** `poi subito a destra`, for what follows a corner at once; empty when nothing does. */
export function describeJoined([, ...others]: Turn[]) {
  return others.map(({ step }, index) => `poi ${index === 0 ? 'subito ' : ''}${describeStep(step, true)}`).join(', ')
}

/** The first corners of the walk after a ride, for who gets off: they are over before that is sure. `null` when there are none, or no walk. */
export function describeFirstTurns(s: GuidanceState) {
  if (!s.itinerary.legs[s.legIndex + 1]) return null
  const turns = listSteps(s, s.legIndex + 1).filter((turn) => isToDo(turn) && turn.step.maneuver !== 'arrive' && turn.alongM <= set.FIRST_TURNS_M)
  if (turns.length === 0) return null
  const [{ alongM }] = turns
  const text = turns.slice(0, set.MAX_JOINED_TURNS).map(({ step }, index) => describeStep(step, index > 0)).join(', poi ')
  return alongM < set.TURN_NOW_M ? text : `dopo ${formatDistance(Math.round(alongM / 10) * 10)} ${text}`
}

const TURNS: Record<Direction, string> = {
  straight: 'dritto',
  slight_left: 'leggermente a sinistra',
  left: 'a sinistra',
  sharp_left: 'tutto a sinistra',
  slight_right: 'leggermente a destra',
  right: 'a destra',
  sharp_right: 'tutto a destra',
}

/** Without names when it is `isShort`. */
function describeStep({ maneuver, direction, name, is_alongside: isAlongside, crossed_street: street, has_traffic_lights: hasLights }: WalkStep, isShort = false) {
  const turn = TURNS[direction ?? 'straight']
  const verb = turn === 'dritto' ? 'vai' : 'gira'
  // A slight turn on the way into a crossing or a staircase is no turn.
  const side = /^(sharp_)?(left|right)$/.test(direction ?? '') ? ` ${turn}` : ''
  const into = name === null || isShort ? '' : ` ${isAlongside ? 'lungo' : name.startsWith('Ponte ') ? 'sul' : 'in'} ${name}`
  switch (maneuver) {
    case 'cross':
      return `${side && `gira${side} e `}attraversa ${(!isShort && street) || 'la strada'}${hasLights ? ' al semaforo' : ''}`
    case 'roundabout':
      return `alla rotonda ${verb} ${turn}${into}`
    case 'stairs':
      return `prendi le scale${side}`
    case 'elevator':
      return `prendi l'ascensore${side}`
    case 'bridge':
      return `${side && `gira${side} e `}attraversa il ${name?.startsWith('Ponte') && !isShort ? name : 'ponte'}`
    case 'underpass':
      return `prendi il sottopasso${side}`
    default:
      return isShort ? turn : `${verb} ${turn}${into}`
  }
}

/** On which side the stop or the destination is, when the core knows it. */
export function describeArrival(s: GuidanceState, { direction }: WalkStep): string[] {
  const ride = s.itinerary.legs[getRideIndex(s)]
  const place = !ride ? 'destinazione' : ride.mode === 'rail' ? 'stazione' : 'fermata'
  const side = direction?.endsWith('left') ? 'a sinistra' : direction?.endsWith('right') ? 'a destra' : null
  return side ? [`La ${place} è ${side}`] : []
}
