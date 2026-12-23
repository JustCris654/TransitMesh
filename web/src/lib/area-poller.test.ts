import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Bbox } from '../api/contract.ts'
import { createApiError } from '../api/errors.ts'
import { createAreaPoller } from './area-poller.ts'

const HOME: Bbox = [12, 45, 12.1, 45.1]
const AWAY: Bbox = [13, 45, 13.1, 45.1]
const INTERVAL_MS = 15_000

describe('createAreaPoller', () => {
  let page: EventTarget & { hidden: boolean }
  let view: Bbox | null
  let fetchArea: ReturnType<typeof vi.fn<(options: { bbox: Bbox; signal: AbortSignal }) => Promise<string>>>
  let onData: ReturnType<typeof vi.fn<(data: string | null) => void>>

  beforeEach(() => {
    vi.useFakeTimers()
    page = Object.assign(new EventTarget(), { hidden: false })
    vi.stubGlobal('document', page)
    view = HOME
    fetchArea = vi.fn(async () => 'data')
    onData = vi.fn()
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  const start = () => createAreaPoller({ intervalMs: INTERVAL_MS, getView: () => view, fetchArea, onData })
  const setHidden = (hidden: boolean) => {
    page.hidden = hidden
    page.dispatchEvent(new Event('visibilitychange'))
  }

  it('asks for the area around the view, then again after every answer', async () => {
    const poller = start()
    await vi.advanceTimersByTimeAsync(300)
    expect(fetchArea).toHaveBeenCalledTimes(1)
    expect(fetchArea.mock.calls[0][0].bbox[0]).toBeLessThan(HOME[0])
    expect(onData).toHaveBeenLastCalledWith('data')
    await vi.advanceTimersByTimeAsync(3 * INTERVAL_MS)
    expect(fetchArea).toHaveBeenCalledTimes(4)
    poller.stop()
    await vi.advanceTimersByTimeAsync(3 * INTERVAL_MS)
    expect(fetchArea).toHaveBeenCalledTimes(4)
  })

  it('never has two requests in flight, however slow the core is', async () => {
    fetchArea.mockImplementation(() => new Promise((resolve) => setTimeout(() => resolve('slow'), 10 * INTERVAL_MS)))
    const poller = start()
    await vi.advanceTimersByTimeAsync(300)
    for (let i = 0; i < 20; i++) {
      poller.refresh()
      await vi.advanceTimersByTimeAsync(INTERVAL_MS / 4)
    }
    expect(fetchArea).toHaveBeenCalledTimes(1)
    // Another area is worth a new request, and the old one is dropped.
    view = AWAY
    poller.refresh()
    await vi.advanceTimersByTimeAsync(300)
    expect(fetchArea).toHaveBeenCalledTimes(2)
    expect(fetchArea.mock.calls[0][0].signal.aborted).toBe(true)
  })

  it('does not ask again for a small move, nor at every step of a long one', async () => {
    const poller = start()
    await vi.advanceTimersByTimeAsync(300)
    view = [12.01, 45.01, 12.11, 45.11]
    poller.refresh()
    await vi.advanceTimersByTimeAsync(5000)
    expect(fetchArea).toHaveBeenCalledTimes(1)
    for (let i = 0; i < 10; i++) {
      view = [13 + i, 45, 13.1 + i, 45.1]
      poller.refresh()
      await vi.advanceTimersByTimeAsync(100)
    }
    await vi.advanceTimersByTimeAsync(300)
    expect(fetchArea).toHaveBeenCalledTimes(2)
  })

  it('rests while the tab is hidden or the map is far out', async () => {
    const poller = start()
    await vi.advanceTimersByTimeAsync(300)
    setHidden(true)
    await vi.advanceTimersByTimeAsync(10 * INTERVAL_MS)
    expect(fetchArea).toHaveBeenCalledTimes(1)
    setHidden(false)
    await vi.advanceTimersByTimeAsync(300)
    expect(fetchArea).toHaveBeenCalledTimes(2)
    view = null
    poller.refresh()
    await vi.advanceTimersByTimeAsync(10 * INTERVAL_MS)
    expect(fetchArea).toHaveBeenCalledTimes(2)
  })

  it('gives up for good on a core without the service', async () => {
    fetchArea.mockRejectedValue(createApiError({ code: 'not_found', message: 'unimplemented' }))
    const poller = start()
    await vi.advanceTimersByTimeAsync(300)
    view = AWAY
    poller.refresh()
    setHidden(true)
    setHidden(false)
    await vi.advanceTimersByTimeAsync(10 * INTERVAL_MS)
    expect(fetchArea).toHaveBeenCalledTimes(1)
    expect(onData).not.toHaveBeenCalled()
  })

  it('keeps the last data over a short failure and drops it after a long one', async () => {
    start()
    await vi.advanceTimersByTimeAsync(300)
    fetchArea.mockRejectedValue(createApiError({ code: 'network', message: 'down' }))
    await vi.advanceTimersByTimeAsync(2 * INTERVAL_MS + 100)
    expect(onData.mock.calls).toEqual([['data']])
    await vi.advanceTimersByTimeAsync(3 * INTERVAL_MS)
    expect(onData.mock.calls).toEqual([['data'], [null]])
    fetchArea.mockResolvedValue('back')
    await vi.advanceTimersByTimeAsync(INTERVAL_MS)
    expect(onData).toHaveBeenLastCalledWith('back')
  })
})
