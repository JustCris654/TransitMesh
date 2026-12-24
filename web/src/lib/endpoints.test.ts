import { describe, expect, it } from 'vitest'
import type { MapStop } from '../api/contract.ts'
import { assignNextEndpoint, getNextRole, nameEndpoint, setEndpoint, toMapEndpoint, toSampleEndpoint, toStopEndpoint } from './endpoints.ts'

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

  it('differs from a bare map point at the same place', () => {
    expect(toMapEndpoint({ lat: stop.lat, lon: stop.lon })).toMatchObject({ label: 'Punto scelto', isNamed: false })
  })
})

describe('toMapEndpoint and toSampleEndpoint', () => {
  it('marks sample places as named and map clicks as bare points', () => {
    expect(toSampleEndpoint({ id: 'milano-duomo', label: 'Milano', detail: 'Piazza del Duomo', point: { lat: 45.4642, lon: 9.19 } })).toEqual({
      point: { lat: 45.4642, lon: 9.19 },
      label: 'Milano',
      detail: 'Piazza del Duomo',
      isNamed: true,
    })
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

describe('setEndpoint', () => {
  const a = toStopEndpoint(stop)
  const b = toMapEndpoint({ lat: 45.44, lon: 12.32 })
  const c = toMapEndpoint({ lat: 45.41, lon: 11.88 })

  it('fills exactly the chosen role, even the destination of an empty pair', () => {
    expect(setEndpoint({ pair: { origin: null, destination: null }, role: 'destination', endpoint: b })).toEqual({
      origin: null,
      destination: b,
    })
  })

  it('replaces only that role when both are set, unlike a plain click', () => {
    const pair = { origin: a, destination: b }
    expect(setEndpoint({ pair, role: 'destination', endpoint: c })).toEqual({ origin: a, destination: c })
    expect(setEndpoint({ pair, role: 'origin', endpoint: c })).toEqual({ origin: c, destination: b })
    expect(pair).toEqual({ origin: a, destination: b })
  })
})
