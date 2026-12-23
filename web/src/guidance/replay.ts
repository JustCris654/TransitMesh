import { step } from './engine.ts'
import type { MessageId } from './messages.ts'
import type { GuidanceEvent, GuidanceState } from './state.ts'

/** What a tester can export: every event that reached the engine, but the ticks of the clock. */
export interface Recording {
  version: 1
  events: GuidanceEvent[]
}

export interface ReplayStep {
  atMs: number
  state: GuidanceState
  messages: { id: MessageId; text: string }[]
}

/** Longer without any event, the page was not running: a phone that sleeps, a page that was closed. */
const MAX_TICKS_S = 120

/** Plays a recording again, with a tick every second while the page was visible. Keeps the steps where something was said or the phase changed. */
export function replay({ events }: Recording): ReplayStep[] {
  const steps: ReplayStep[] = []
  let state: GuidanceState | null = null
  const run = (event: GuidanceEvent) => {
    const phase = event.type === 'start' ? null : state?.phase
    const next = step(state, event)
    if (next.messages.length > 0 || next.state.phase !== phase) steps.push({ atMs: event.atMs, ...next })
    state = next.state
  }
  for (const [index, event] of events.entries()) {
    const before = events[index - 1]
    if (before && before.type !== 'hidden' && event.type !== 'start') {
      const untilMs = Math.min(event.atMs, before.atMs + MAX_TICKS_S * 1000)
      for (let atMs = before.atMs + 1000; atMs < untilMs; atMs += 1000) run({ type: 'tick', atMs })
    }
    run(event)
  }
  return steps
}
