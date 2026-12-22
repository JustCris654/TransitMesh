import { describe, expect, it, vi } from 'vitest'
import type { InfoResponse, PlanResponse, StopsResponse } from '../api/contract.ts'
import { createApiError } from '../api/errors.ts'
import { MOCK_INFO } from '../api/mock/mock-network.ts'
import { collectPlanFeedIds, collectStopsFeedIds } from '../lib/feeds.ts'
import { formatAttribution } from '../lib/networks.ts'
import { createInfoRefresher } from './use-info.ts'

const [ACTV, MOM, TRENITALIA] = MOCK_INFO.feeds

function makeInfo(feeds: InfoResponse['feeds']): InfoResponse {
  return {
    ...MOCK_INFO,
    feeds,
    attributions: ['© OpenStreetMap contributors (ODbL)', ...feeds.map((feed) => feed.licence.attribution)],
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

describe('createInfoRefresher', () => {
  it('refetches GetInfo once when a Plan or ListStopsInBbox response brings an unknown feed_id', async () => {
    let current = makeInfo([ACTV])
    const updated = makeInfo([ACTV, MOM])
    const fetchInfo = vi.fn(async () => updated)
    const refresher = createInfoRefresher({
      fetchInfo,
      initialInfo: current,
      onInfo: (next) => {
        current = next
      },
    })

    const plan = {
      itineraries: [
        {
          legs: [
            {
              mode: 'walk',
              feed_id: null,
              from: { name: 'Origin', lat: 45.49, lon: 12.24, stop_id: null, feed_id: null },
              to: { name: 'Stop', lat: 45.49, lon: 12.24, stop_id: '1', feed_id: 'actv-aut' },
            },
            {
              mode: 'bus',
              feed_id: 'mom-treviso',
              from: { name: 'A', lat: 45.66, lon: 12.24, stop_id: '2', feed_id: 'mom-treviso' },
              to: { name: 'B', lat: 45.67, lon: 12.25, stop_id: '3', feed_id: 'mom-treviso' },
            },
          ],
        },
      ],
    } as unknown as PlanResponse

    await refresher.refreshIfUnknown(collectPlanFeedIds(plan))
    expect(fetchInfo).toHaveBeenCalledTimes(1)
    expect(current).toBe(updated)
    expect(formatAttribution(current)).toContain('MOM Mobilità di Marca')

    // A later ListStopsInBbox response with the newly learned feed triggers no refetch.
    const stops: StopsResponse = {
      stops: [
        { stop_id: '1', name: 'A', lat: 45.49, lon: 12.24, feed_id: 'actv-aut' },
        { stop_id: '2', name: 'B', lat: 45.66, lon: 12.24, feed_id: 'mom-treviso' },
      ],
    }
    await refresher.refreshIfUnknown(collectStopsFeedIds(stops))
    expect(fetchInfo).toHaveBeenCalledTimes(1)
  })

  it('triggers no refetch when every feed_id is already known or empty', async () => {
    const fetchInfo = vi.fn(async () => MOCK_INFO)
    const onInfo = vi.fn()
    const refresher = createInfoRefresher({
      fetchInfo,
      initialInfo: makeInfo([ACTV, MOM]),
      onInfo,
    })

    await refresher.refreshIfUnknown(['actv-aut', 'mom-treviso', null, undefined, ''])
    await refresher.refreshIfUnknown([])
    expect(fetchInfo).not.toHaveBeenCalled()
    expect(onInfo).not.toHaveBeenCalled()
  })

  it('does not refetch again for a feed_id still unknown after a refetch, until a different unknown id arrives', async () => {
    let current = makeInfo([ACTV])
    const withTrenitalia = makeInfo([ACTV, TRENITALIA])
    const fetchInfo = vi
      .fn<() => Promise<InfoResponse>>()
      .mockResolvedValueOnce(makeInfo([ACTV]))
      .mockResolvedValueOnce(withTrenitalia)
    const refresher = createInfoRefresher({
      fetchInfo,
      initialInfo: current,
      onInfo: (next) => {
        current = next
      },
    })

    await refresher.refreshIfUnknown(['atv-verona'])
    expect(fetchInfo).toHaveBeenCalledTimes(1)

    // Still unknown after refetch: repeated sightings of the same id do not refetch again.
    await refresher.refreshIfUnknown(['atv-verona'])
    await refresher.refreshIfUnknown(['actv-aut', 'atv-verona'])
    expect(fetchInfo).toHaveBeenCalledTimes(1)

    // A different unknown id in a later response does trigger one refetch.
    await refresher.refreshIfUnknown(['atv-verona', 'trenitalia-veneto'])
    expect(fetchInfo).toHaveBeenCalledTimes(2)
    expect(current).toBe(withTrenitalia)

    // Still-unknown atv-verona still does not loop; trenitalia-veneto is now known.
    await refresher.refreshIfUnknown(['atv-verona', 'trenitalia-veneto'])
    expect(fetchInfo).toHaveBeenCalledTimes(2)
  })

  it('shares a single in-flight request across concurrent calls', async () => {
    let current = makeInfo([ACTV])
    const updated = makeInfo([ACTV, MOM, TRENITALIA])
    const pending = deferred<InfoResponse>()
    const fetchInfo = vi.fn(() => pending.promise)
    const onInfo = vi.fn((next: InfoResponse) => {
      current = next
    })
    const refresher = createInfoRefresher({ fetchInfo, initialInfo: current, onInfo })

    const first = refresher.refreshIfUnknown(['mom-treviso'])
    const second = refresher.refreshIfUnknown(['mom-treviso'])
    const third = refresher.refreshIfUnknown(['trenitalia-veneto'])

    expect(fetchInfo).toHaveBeenCalledTimes(1)
    expect(current.feeds.map((feed) => feed.feed_id)).toEqual(['actv-aut'])

    pending.resolve(updated)
    await Promise.all([first, second, third])

    expect(fetchInfo).toHaveBeenCalledTimes(1)
    expect(onInfo).toHaveBeenCalledTimes(1)
    expect(current).toBe(updated)
  })

  it('shares an in-flight startup GetInfo fetch instead of issuing a second request', async () => {
    const startup = deferred<InfoResponse>()
    const fetchInfo = vi.fn(async () => MOCK_INFO)
    const onInfo = vi.fn()
    const refresher = createInfoRefresher({ fetchInfo, onInfo })

    refresher.trackInFlight(startup.promise)
    const waitRefresh = refresher.refreshIfUnknown(['actv-aut'])
    expect(fetchInfo).not.toHaveBeenCalled()

    startup.resolve(makeInfo([ACTV]))
    await waitRefresh
    expect(fetchInfo).not.toHaveBeenCalled()

    // Now that startup settled with ACTV only, a new feed triggers a refetch.
    await refresher.refreshIfUnknown(['mom-treviso'])
    expect(fetchInfo).toHaveBeenCalledTimes(1)
    expect(onInfo).toHaveBeenCalledWith(MOCK_INFO)
  })

  it('keeps the previous info and warns when the refetch fails', async () => {
    const initial = makeInfo([ACTV])
    let current = initial
    const failure = createApiError({ code: 'network', message: 'HTTP 502' })
    const fetchInfo = vi.fn<() => Promise<InfoResponse>>().mockRejectedValueOnce(failure)
    const onInfo = vi.fn((next: InfoResponse) => {
      current = next
    })
    const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      const refresher = createInfoRefresher({ fetchInfo, initialInfo: initial, onInfo })

      await refresher.refreshIfUnknown(['mom-treviso'])
      expect(fetchInfo).toHaveBeenCalledTimes(1)
      expect(onInfo).not.toHaveBeenCalled()
      expect(current).toBe(initial)
      expect(warnSpy).toHaveBeenCalledWith('GetInfo refresh failed', failure)

      // Once the server recovers, a later response can still pick up the new feed.
      const recovered = makeInfo([ACTV, MOM])
      fetchInfo.mockResolvedValueOnce(recovered)
      await refresher.refreshIfUnknown(['mom-treviso'])
      expect(fetchInfo).toHaveBeenCalledTimes(2)
      expect(current).toBe(recovered)
    } finally {
      warnSpy.mockRestore()
    }
  })

  it('aborts an in-flight refetch on cleanup without updating or warning', async () => {
    const initial = makeInfo([ACTV])
    const pending = deferred<InfoResponse>()
    let receivedSignal: AbortSignal | undefined
    const fetchInfo = vi.fn((options?: { signal?: AbortSignal }) => {
      receivedSignal = options?.signal
      return pending.promise
    })
    const onInfo = vi.fn()
    const onWarn = vi.fn()
    const refresher = createInfoRefresher({ fetchInfo, initialInfo: initial, onInfo, onWarn })

    const run = refresher.refreshIfUnknown(['mom-treviso'])
    expect(receivedSignal?.aborted).toBe(false)

    refresher.abort()
    expect(receivedSignal?.aborted).toBe(true)

    pending.resolve(makeInfo([ACTV, MOM]))
    await run
    expect(onInfo).not.toHaveBeenCalled()
    expect(onWarn).not.toHaveBeenCalled()
  })
})
