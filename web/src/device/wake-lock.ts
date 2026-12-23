/** Keeps the screen on until the returned function is called. The browser drops the lock with every hidden page. */
export function keepScreenOn() {
  let lock: WakeLockSentinel | null = null
  let isOver = false

  async function ask() {
    if (document.hidden || isOver) return
    try {
      lock = await navigator.wakeLock.request('screen')
      if (isOver) void lock.release()
    } catch {
      // Not supported, or refused to save the battery: the traveller keeps the screen on.
    }
  }

  document.addEventListener('visibilitychange', ask)
  void ask()
  return () => {
    isOver = true
    document.removeEventListener('visibilitychange', ask)
    void lock?.release()
  }
}
