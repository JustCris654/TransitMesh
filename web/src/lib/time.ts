/**
 * Time-zone helpers built on `Intl` only. The core speaks RFC 3339 with the
 * offset at the stop, which the UI shows as written; what the user types is in
 * the time zone of `GetInfo`.
 */

export const DEFAULT_TIME_ZONE = 'Europe/Rome'

export interface WallTime {
  year: number
  month: number
  day: number
  hour: number
  minute: number
  second: number
}

const LOCAL_DATE_TIME = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2}))?$/
const HAS_OFFSET = /(Z|[+-]\d{2}:\d{2})$/i

const formatters = new Map<string, Intl.DateTimeFormat>()

/** Wall-clock parts of `epochMs` in `timeZone`. */
export function getWallTime({ epochMs, timeZone }: { epochMs: number; timeZone: string }): WallTime {
  const parts = getFormatter(timeZone).formatToParts(new Date(epochMs))
  const valueOf = (type: Intl.DateTimeFormatPartTypes) =>
    Number(parts.find((part) => part.type === type)?.value ?? 0)
  return {
    year: valueOf('year'),
    month: valueOf('month'),
    day: valueOf('day'),
    hour: valueOf('hour'),
    minute: valueOf('minute'),
    second: valueOf('second'),
  }
}

/** UTC offset of `timeZone` at `epochMs`, in minutes (60 for CET). */
export function getZoneOffsetMinutes({ epochMs, timeZone }: { epochMs: number; timeZone: string }) {
  const wall = getWallTime({ epochMs, timeZone })
  const wallAsUtc = Date.UTC(wall.year, wall.month - 1, wall.day, wall.hour, wall.minute, wall.second)
  return Math.round((wallAsUtc - Math.floor(epochMs / 1000) * 1000) / 60_000)
}

/** Epoch ms of a wall-clock time in `timeZone`. */
export function wallTimeToEpoch({ wall, timeZone }: { wall: WallTime; timeZone: string }) {
  const wallAsUtc = Date.UTC(wall.year, wall.month - 1, wall.day, wall.hour, wall.minute, wall.second)
  const firstGuess = wallAsUtc - getZoneOffsetMinutes({ epochMs: wallAsUtc, timeZone }) * 60_000
  const offset = getZoneOffsetMinutes({ epochMs: firstGuess, timeZone })
  return wallAsUtc - offset * 60_000
}

/** `2026-11-30T06:15` or `2026-11-30T06:15:30` (no offset) to wall-clock parts, else `null`. */
export function parseLocalDateTime(value: string): WallTime | null {
  const match = LOCAL_DATE_TIME.exec(value.trim())
  if (!match) return null
  const [year, month, day, hour, minute, second = 0] = match.slice(1).map((part) => Number(part ?? 0))
  if (month < 1 || month > 12 || day < 1 || day > 31 || hour > 23 || minute > 59 || second > 59) return null
  return { year, month, day, hour, minute, second }
}

/**
 * Parses a `Plan` departure: RFC 3339 with offset, or a wall-clock time
 * without offset in `timeZone`. Returns epoch ms or `null`.
 */
export function parseDeparture({ value, timeZone }: { value: string; timeZone: string }) {
  if (HAS_OFFSET.test(value.trim())) {
    const epochMs = Date.parse(value)
    return Number.isNaN(epochMs) ? null : epochMs
  }
  const wall = parseLocalDateTime(value)
  if (!wall) return null
  return wallTimeToEpoch({ wall, timeZone })
}

/** RFC 3339 with the zone offset, e.g. `2026-11-30T06:19:10+01:00`. */
export function formatRfc3339({ epochMs, timeZone }: { epochMs: number; timeZone: string }) {
  const wall = getWallTime({ epochMs, timeZone })
  const offset = getZoneOffsetMinutes({ epochMs, timeZone })
  const sign = offset < 0 ? '-' : '+'
  const absOffset = Math.abs(offset)
  return `${formatWallDate(wall)}T${pad(wall.hour)}:${pad(wall.minute)}:${pad(wall.second)}${sign}${pad(Math.floor(absOffset / 60))}:${pad(absOffset % 60)}`
}

/** RFC 3339 of a moment with the offset of `stopTime`, a time of the core: the clock at that stop. */
export function formatAtStop({ epochMs, stopTime }: { epochMs: number; stopTime: string }) {
  const offset = HAS_OFFSET.exec(stopTime)?.[0] ?? 'Z'
  const offsetMs = -Date.parse(`1970-01-01T00:00:00${offset}`)
  return `${new Date(epochMs + offsetMs).toISOString().slice(0, 19)}${offset}`
}

/** Value for `<input type="datetime-local">`: `YYYY-MM-DDTHH:MM` in `timeZone`. */
export function toDateTimeInputValue({ epochMs, timeZone }: { epochMs: number; timeZone: string }) {
  const wall = getWallTime({ epochMs, timeZone })
  return `${formatWallDate(wall)}T${pad(wall.hour)}:${pad(wall.minute)}`
}

/**
 * Turns a `datetime-local` value into the contract's offset-less local
 * departure (`2026-11-30T06:15:00`), or `null` when invalid.
 */
export function toDepartureParam(inputValue: string) {
  const wall = parseLocalDateTime(inputValue)
  if (!wall) return null
  return `${formatWallDate(wall)}T${pad(wall.hour)}:${pad(wall.minute)}:${pad(wall.second)}`
}

/** Date part (`YYYY-MM-DD`) of a `datetime-local` value or RFC 3339 time, else `null`. */
export function toDatePart(value: string) {
  return /^\d{4}-\d{2}-\d{2}(?=T|$)/.exec(value.trim())?.[0] ?? null
}

/** `YYYY-MM-DD` of `epochMs` in `timeZone`. */
export function toServiceDate({ epochMs, timeZone }: { epochMs: number; timeZone: string }) {
  return formatWallDate(getWallTime({ epochMs, timeZone }))
}

function getFormatter(timeZone: string) {
  const cached = formatters.get(timeZone)
  if (cached) return cached
  const formatter = new Intl.DateTimeFormat('en-US', {
    timeZone,
    hourCycle: 'h23',
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  })
  formatters.set(timeZone, formatter)
  return formatter
}

function formatWallDate(wall: WallTime) {
  return `${String(wall.year).padStart(4, '0')}-${pad(wall.month)}-${pad(wall.day)}`
}

function pad(value: number) {
  return String(value).padStart(2, '0')
}
