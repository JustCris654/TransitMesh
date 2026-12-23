import type { Signal } from '../guidance/messages.ts'

/** Tones in hertz, one after the other. */
const URGENT_TONES = [880, 1175]
const LONG_TONES = [880, 1175, 880, 1175, 880, 1175]
const TONE_S = 0.16
const VOLUME = 0.6
const VIBRATIONS = { none: [], short: [200], long: [400, 150, 400, 150, 400] }

let audio: AudioContext | null = null

/** Browsers play a sound only after a tap: call it in the handler of one. */
export function unlockSound() {
  if (typeof AudioContext === 'undefined') return
  // Else the silent switch of an iPhone turns the tones off too.
  const { audioSession } = navigator as Navigator & { audioSession?: { type: string } }
  if (audioSession) audioSession.type = 'playback'
  audio ??= new AudioContext()
  if (audio.state !== 'running') void audio.resume().catch(() => {})
}

/** No sound can be heard before the next tap, as after the page was loaded again. */
export function isSoundLocked() {
  return typeof AudioContext !== 'undefined' && audio?.state !== 'running'
}

/** Where the phone cannot vibrate, as with every browser on iOS, an urgent message is heard. */
export function giveSignal({ isSound, vibration, isUrgent }: Signal) {
  const canVibrate = 'vibrate' in navigator
  if (canVibrate && vibration !== 'none') navigator.vibrate(VIBRATIONS[vibration])
  if (isSound || (isUrgent && !canVibrate)) playTones(vibration === 'long' ? LONG_TONES : URGENT_TONES)
}

function playTones(tones: number[]) {
  if (audio?.state !== 'running') return
  for (const [index, frequency] of tones.entries()) {
    const startS = audio.currentTime + index * TONE_S
    const tone = audio.createOscillator()
    const volume = audio.createGain()
    tone.frequency.value = frequency
    // Without a slope at both ends a tone clicks.
    volume.gain.setValueAtTime(0, startS)
    volume.gain.linearRampToValueAtTime(VOLUME, startS + 0.02)
    volume.gain.linearRampToValueAtTime(0, startS + TONE_S)
    tone.connect(volume).connect(audio.destination)
    tone.start(startS)
    tone.stop(startS + TONE_S)
  }
}
