import { describe, expect, it } from 'vitest'
import type { MapStop } from '../api/contract.ts'
import { assignNextEndpoint, getNextRole, nameEndpoint, toMapEndpoint, toStopEndpoint } from './endpoints.ts'

const stop: MapStop = { stop_id: '6027', name: 'MESTRE CENTRO A1', lat: 45.49316, lon: 12.245396, feed_id: 'actv-aut' }

describe('toStopEndpoint', () => {
  it('names the endpoint after the stop, with network and stop id as detail', () => {
    expect(toStopEndpoint(stop)).toEqual({
      point: { lat: 45.49316, lon: 12.245396 },
      label: 'MESTRE CENTRO A1',
      detail: 'ACTV · 6027',
      isNamed: true,
      place: { feed_id: 'actv-aut', stop_id: '6027' },
    })
    expect(toStopEndpoint({ ...stop, stop_id: '830002589', feed_id: 'trenitalia-veneto' }).detail).toBe('Trenitalia · 830002589')
  })

  it('copes with unknown networks and nameless stops', () => {
    expect(toStopEndpoint({ ...stop, feed_id: 'atv-verona' }).detail).toBe('atv-verona · 6027')
    expect(toStopEndpoint({ ...stop, name: '  ' })).toMatchObject({ label: 'Fermata 6027', isNamed: true })
  })
})

describe('toMapEndpoint', () => {
  it('has only the coordinates of a map click', () => {
    expect(toMapEndpoint({ lat: 45.4915, lon: 12.243 })).toEqual({
      point: { lat: 45.4915, lon: 12.243 },
      label: 'Punto scelto',
      detail: '45.49150, 12.24300',
      isNamed: false,
    })
  })
})

describe('nameEndpoint', () => {
  const point = { lat: 45.4908, lon: 12.2355 }
  const pair = { origin: toMapEndpoint(point), destination: toStopEndpoint(stop) }
  const address = { kind: 'address' as const, name: 'Via Piave 12', town: 'Mestre (VE)', lat: 45.490723, lon: 12.235401, isStreetOnly: false }

  it('names a point after the address next to it, without moving it', () => {
    const named = nameEndpoint({ pair, point, address })
    expect(named.origin).toEqual({ point, label: 'Via Piave 12', detail: 'Mestre (VE)', isNamed: true })
    // The same object: a pin under a finger is not drawn again.
    expect(named.origin?.point).toBe(point)
    expect(named.destination).toBe(pair.destination)
  })

  it('leaves the point as it is when the address is far, or the point is another one by now', () => {
    expect(nameEndpoint({ pair, point, address: { ...address, lat: 45.4914 } })).toEqual(pair)
    expect(nameEndpoint({ pair, point: { lat: 45.4907, lon: 12.2354 }, address })).toEqual(pair)
  })
})

describe('assignNextEndpoint', () => {
  it('fills origin, then destination, then starts a new pair', () => {
    const a = toStopEndpoint(stop)
    const b = toMapEndpoint({ lat: 45.44, lon: 12.32 })
    expect(getNextRole({ origin: null, destination: null })).toBe('origin')
    const first = assignNextEndpoint({ pair: { origin: null, destination: null }, endpoint: a })
    expect(first).toEqual({ origin: a, destination: null })
    expect(getNextRole(first)).toBe('destination')
    const second = assignNextEndpoint({ pair: first, endpoint: b })
    expect(second).toEqual({ origin: a, destination: b })
    expect(getNextRole(second)).toBe('origin')
    expect(assignNextEndpoint({ pair: second, endpoint: b })).toEqual({ origin: b, destination: null })
  })
})
