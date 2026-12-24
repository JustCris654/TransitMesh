/** Keeps the screen on until the returned function is called, and says whether it can. The browser drops the lock with every hidden page. */
export function keepScreenOn(onChange: (isKept: boolean) => void) {
  let lock: WakeLockSentinel | null = null
  let isOver = false

  async function ask() {
    if (document.hidden || isOver) return
    try {
      lock = await navigator.wakeLock.request('screen')
      if (isOver) return void lock.release()
      // The phone can take it back, to save the battery.
      lock.addEventListener('release', () => !isOver && !document.hidden && onChange(false))
      onChange(true)
    } catch {
      // Not supported, or refused: the traveller keeps the screen on.
      if (!isOver) onChange(false)
    }
  }

  document.addEventListener('visibilitychange', ask)
  void ask()
  return () => {
    isOver = true
    document.removeEventListener('visibilitychange', ask)
    void lock?.release()
    lock = null
  }
}
