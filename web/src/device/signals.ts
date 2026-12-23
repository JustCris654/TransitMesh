import type { Signal } from '../guidance/messages.ts'

/** Tones in hertz, one after the other. */
const URGENT_TONES = [880, 1175]
const SOFT_TONES = [880]
const LONG_TONES = [880, 1175, 880, 1175, 880, 1175]
const TONE_S = 0.16
const VOLUME = 0.6
const VIBRATIONS = { none: [], short: [200], long: [400, 150, 400, 150, 400] }

let audio: AudioContext | null = null
let quietTimer: ReturnType<typeof setTimeout> | undefined

/** Browsers play a sound only after a tap: call it in the handler of one. */
export function unlockSound() {
  if (typeof AudioContext === 'undefined') return
  audio ??= new AudioContext()
  if (audio.state !== 'running') void audio.resume().catch(() => {})
}

/** No sound can be heard before the next tap, as after the page was loaded again. */
export function isSoundLocked() {
  return typeof AudioContext !== 'undefined' && audio?.state !== 'running'
}

/** Where the phone cannot vibrate, as with every browser on iOS, an urgent message is heard. */
export function giveSignal({ isSound, vibration, isUrgent, isFrequent }: Signal) {
  const canVibrate = 'vibrate' in navigator
  if (canVibrate && vibration !== 'none') navigator.vibrate(VIBRATIONS[vibration])
  if (!isSound && (canVibrate || !isUrgent)) return
  if (isFrequent) playTones(SOFT_TONES, 'ambient')
  else playTones(vibration === 'long' ? LONG_TONES : URGENT_TONES, 'playback')
}

/**
 * On an iPhone the silent switch mutes the sounds of a page, but for those of
 * the type `playback`, which stops the music of the traveller: only for the tones.
 */
function setSession(type: 'playback' | 'ambient') {
  const { audioSession } = navigator as Navigator & { audioSession?: { type: string } }
  if (audioSession) audioSession.type = type
}

function playTones(tones: number[], session: 'playback' | 'ambient') {
  if (audio?.state !== 'running') return
  setSession(session)
  clearTimeout(quietTimer)
  quietTimer = setTimeout(() => setSession('ambient'), tones.length * TONE_S * 1000 + 500)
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
