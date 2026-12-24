import { afterEach, expect, it, vi } from 'vitest'
import { SIGNALS } from '../guidance/messages.ts'
import { giveSignal, unlockSound } from './signals.ts'

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

it('stops the music on an iPhone only for the tones of an alert', () => {
  vi.useFakeTimers()
  const node = { connect: () => node, start: () => {}, stop: () => {}, frequency: {}, gain: { setValueAtTime: () => {}, linearRampToValueAtTime: () => {} } }
  vi.stubGlobal('AudioContext', class {
    state = 'running'
    currentTime = 0
    createOscillator = () => node
    createGain = () => node
  })
  const audioSession = { type: 'auto' }
  vi.stubGlobal('navigator', { audioSession })
  unlockSound()
  expect(audioSession.type).toBe('auto')
  giveSignal(SIGNALS.next_off)
  expect(audioSession.type).toBe('playback')
  vi.advanceTimersByTime(2000)
  expect(audioSession.type).toBe('ambient')
  // A turn is told every minute.
  giveSignal(SIGNALS.turn)
  expect(audioSession.type).toBe('ambient')
})
