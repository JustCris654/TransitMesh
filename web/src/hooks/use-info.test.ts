import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { InfoResponse } from '../api/contract.ts'
import { createApiError } from '../api/errors.ts'
import { MOCK_INFO } from '../api/mock/mock-network.ts'
import { createInfoLoader } from './use-info.ts'

const DOWN = createApiError({ code: 'network', message: 'down' })
const [ACTV, MOM, TRENITALIA] = MOCK_INFO.feeds
const withFeeds = (...feeds: InfoResponse['feeds']): InfoResponse => ({ ...MOCK_INFO, feeds })

describe('createInfoLoader', () => {
  const fetchInfo = vi.fn<(options?: { signal?: AbortSignal }) => Promise<InfoResponse>>()
  const onInfo = vi.fn()
  const onError = vi.fn()
  const start = () => createInfoLoader({ fetchInfo, onInfo, onError })
  /** Lets the answers in, without time for a new attempt. */
  const settle = () => vi.advanceTimersByTimeAsync(0)

  beforeEach(() => {
    vi.useFakeTimers()
    vi.spyOn(console, 'error').mockImplementation(() => {})
    vi.spyOn(console, 'warn').mockImplementation(() => {})
  })
  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
    vi.resetAllMocks()
  })

  it('asks until the core answers', async () => {
    fetchInfo.mockRejectedValueOnce(DOWN).mockRejectedValueOnce(DOWN).mockResolvedValue(MOCK_INFO)
    start()
    await settle()
    expect(onError).toHaveBeenCalledWith(DOWN)
    await vi.advanceTimersByTimeAsync(60_000)
    expect(fetchInfo).toHaveBeenCalledTimes(3)
    expect(onError).toHaveBeenCalledTimes(2)
    expect(onInfo.mock.calls).toEqual([[MOCK_INFO]])
  })

  it('asks again for a feed that it does not know, once', async () => {
    fetchInfo.mockResolvedValueOnce(withFeeds(ACTV)).mockResolvedValueOnce(withFeeds(ACTV, MOM)).mockResolvedValue(withFeeds(ACTV, MOM, TRENITALIA))
    const { refreshIfUnknown } = start()
    await settle()
    refreshIfUnknown(['actv-aut'])
    refreshIfUnknown([])
    await settle()
    expect(fetchInfo).toHaveBeenCalledTimes(1)
    refreshIfUnknown(['actv-aut', 'mom-treviso', 'atv-verona'])
    await settle()
    expect(onInfo).toHaveBeenLastCalledWith(withFeeds(ACTV, MOM))
    // One is known now, and the core has no such feed as the other.
    refreshIfUnknown(['mom-treviso', 'atv-verona'])
    await settle()
    expect(fetchInfo).toHaveBeenCalledTimes(2)
    refreshIfUnknown(['atv-verona', 'trenitalia-veneto'])
    await settle()
    expect(fetchInfo).toHaveBeenCalledTimes(3)
  })

  it('has one request in flight, also at the start', async () => {
    fetchInfo.mockImplementation(() => new Promise((resolve) => setTimeout(() => resolve(MOCK_INFO), 1000)))
    const { refreshIfUnknown } = start()
    refreshIfUnknown(['actv-aut'])
    refreshIfUnknown(['atv-verona'])
    await vi.advanceTimersByTimeAsync(60_000)
    refreshIfUnknown(['atv-verona'])
    expect(fetchInfo).toHaveBeenCalledTimes(1)
    refreshIfUnknown(['amt-genova'])
    refreshIfUnknown(['gtt-torino'])
    await vi.advanceTimersByTimeAsync(60_000)
    expect(fetchInfo).toHaveBeenCalledTimes(2)
  })

  it('keeps what it has when a later request fails, and asks at the next occasion', async () => {
    fetchInfo.mockResolvedValueOnce(withFeeds(ACTV)).mockRejectedValueOnce(DOWN).mockResolvedValue(MOCK_INFO)
    const { refreshIfUnknown } = start()
    refreshIfUnknown(['atv-verona'])
    await settle()
    refreshIfUnknown(['mom-treviso'])
    await vi.advanceTimersByTimeAsync(60_000)
    expect(fetchInfo).toHaveBeenCalledTimes(2)
    expect(onInfo).toHaveBeenCalledTimes(1)
    expect(onError).not.toHaveBeenCalled()
    expect(console.warn).toHaveBeenCalledWith('GetInfo refresh failed', DOWN)
    // The first answer did not have this one, and the failure says nothing about it.
    refreshIfUnknown(['atv-verona'])
    await settle()
    expect(fetchInfo).toHaveBeenCalledTimes(2)
    refreshIfUnknown(['mom-treviso'])
    await settle()
    expect(onInfo).toHaveBeenLastCalledWith(MOCK_INFO)
  })

  it('says and asks nothing any more once it is stopped', async () => {
    fetchInfo.mockRejectedValueOnce(DOWN).mockResolvedValue(MOCK_INFO)
    const waiting = start()
    await settle()
    waiting.stop()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(fetchInfo).toHaveBeenCalledTimes(1)
    const asking = start()
    asking.stop()
    expect(fetchInfo.mock.lastCall?.[0]?.signal?.aborted).toBe(true)
    await settle()
    expect(onInfo).not.toHaveBeenCalled()
  })
})
