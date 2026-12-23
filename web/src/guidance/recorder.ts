import { readStored, writeStored } from '../lib/storage.ts'
import { DEFAULT_TIME_ZONE, toDateTimeInputValue } from '../lib/time.ts'
import type { Recording } from './replay.ts'
import type { GuidanceEvent } from './state.ts'

/**
 * Tracks for the tests of the guidance: the events of the engine, with the
 * positions, the answers of the core and the taps. Only on request, and only on
 * this phone: the traveller exports or deletes them, nothing is sent.
 */

const DATABASE = 'tm-guidance'
const STORE = 'events'
const WISH_KEY = 'tm-guidance-record'

/** Whether the traveller wants to record; the browser remembers it. */
export function isRecordingWanted() {
  return readStored(WISH_KEY) === 'true'
}

export function setRecordingWanted(isWanted: boolean) {
  writeStored(WISH_KEY, String(isWanted))
}

export async function saveEvent(event: GuidanceEvent) {
  await run('readwrite', (store) => store.add(event))
}

export async function countEvents() {
  return run('readonly', (store) => store.count())
}

export async function deleteRecording() {
  await run('readwrite', (store) => store.clear())
}

/** Hands the recording to the traveller as a file. */
export async function exportRecording() {
  const events = await run('readonly', (store) => store.getAll() as IDBRequest<GuidanceEvent[]>)
  const recording: Recording = { version: 1, events }
  const url = URL.createObjectURL(new Blob([JSON.stringify(recording)], { type: 'application/json' }))
  const link = document.createElement('a')
  link.href = url
  link.download = `transitmesh-traccia-${toDateTimeInputValue({ epochMs: Date.now(), timeZone: DEFAULT_TIME_ZONE }).replace(':', '')}.json`
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}

let database: Promise<IDBDatabase> | null = null

function openDatabase() {
  database ??= new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1)
    request.onupgradeneeded = () => request.result.createObjectStore(STORE, { autoIncrement: true })
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
  return database
}

async function run<T>(mode: IDBTransactionMode, ask: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const store = (await openDatabase()).transaction(STORE, mode).objectStore(STORE)
  return new Promise((resolve, reject) => {
    const request = ask(store)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}
