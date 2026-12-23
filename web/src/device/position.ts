/** Position of the phone. A browser gives it over HTTPS or on localhost, and only while the page is on the screen. */

export interface MeasuredPosition {
  lat: number
  lon: number
  accuracyM: number
  measuredMs: number
}

export interface PositionOptions {
  onPosition: (position: MeasuredPosition) => void
  /** The traveller and the browser give it, or one of them refuses it and no more positions will come. */
  onAccess: (isAllowed: boolean) => void
}

/** The clock of the phone and that of the satellites differ by less, unless one is wrong. */
const CLOCKS_AGREE_MS = 10_000

/** Follows the position until the returned function is called. */
export function watchPosition({ onPosition, onAccess }: PositionOptions) {
  if (!('geolocation' in navigator)) {
    onAccess(false)
    return () => {}
  }
  let watch = 0
  let status: PermissionStatus | null = null
  let isOver = false
  /** Of the position before: its time, and how far the clock of the phone was ahead of it. */
  let before: { timestamp: number; aheadMs: number } | null = null

  function handlePosition({ coords, timestamp }: GeolocationPosition) {
    onAccess(true)
    if (timestamp === before?.timestamp) return
    const aheadMs = Date.now() - timestamp
    // Far behind the clock, a position is old, as the first one after a pause can be, or the clocks differ. The next one tells.
    const isUnclear = before === null && aheadMs > CLOCKS_AGREE_MS
    const offsetMs = Math.min(aheadMs, before?.aheadMs ?? aheadMs)
    before = { timestamp, aheadMs }
    if (!isUnclear) onPosition({ lat: coords.latitude, lon: coords.longitude, accuracyM: coords.accuracy, measuredMs: timestamp + offsetMs })
  }

  function start() {
    navigator.geolocation.clearWatch(watch)
    watch = navigator.geolocation.watchPosition(
      handlePosition,
      // The other errors pass: the next position can come at any time.
      (error) => onAccess(error.code !== error.PERMISSION_DENIED),
      { enableHighAccuracy: true, maximumAge: 1000 },
    )
  }

  start()
  // Allowed before, the first position can still take a while. Refused, and then allowed in the bar of the browser, it has to be asked for again.
  navigator.permissions?.query({ name: 'geolocation' }).then(
    (found) => {
      if (isOver) return
      status = found
      if (found.state === 'granted') onAccess(true)
      status.onchange = () => found.state !== 'denied' && start()
    },
    () => {},
  )
  return () => {
    isOver = true
    if (status) status.onchange = null
    navigator.geolocation.clearWatch(watch)
  }
}
