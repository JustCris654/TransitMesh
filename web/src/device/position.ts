/** Position of the phone. A browser gives it over HTTPS or on localhost, and only while the page is on the screen. */

export interface MeasuredPosition {
  lat: number
  lon: number
  accuracyM: number
  measuredMs: number
}

export interface PositionOptions {
  onPosition: (position: MeasuredPosition) => void
  /** The traveller or the browser refuses it: no more positions will come. */
  onDenied: () => void
}

/** Follows the position until the returned function is called. */
export function watchPosition({ onPosition, onDenied }: PositionOptions) {
  if (!('geolocation' in navigator)) {
    onDenied()
    return () => {}
  }
  // The time comes from the satellites, and the clock of the phone can differ: the freshest position tells by how much.
  let offsetMs = Infinity
  const id = navigator.geolocation.watchPosition(
    ({ coords, timestamp }) => {
      offsetMs = Math.min(offsetMs, Date.now() - timestamp)
      onPosition({ lat: coords.latitude, lon: coords.longitude, accuracyM: coords.accuracy, measuredMs: timestamp + offsetMs })
    },
    // The other errors pass: the next position can come at any time.
    (error) => error.code === error.PERMISSION_DENIED && onDenied(),
    { enableHighAccuracy: true, maximumAge: 1000 },
  )
  return () => navigator.geolocation.clearWatch(id)
}
