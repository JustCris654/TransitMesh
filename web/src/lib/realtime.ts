import type { Alert, AlertEffect, Leg, LegAlternative, RealtimeState } from '../api/contract.ts'
import { formatClock, formatWeekdayDate } from './format.ts'

export type LiveKind = 'late' | 'early' | 'on-time' | 'canceled' | 'added' | 'live'

/** What real-time data says about one departure or arrival. */
export interface LiveStatus {
  kind: LiveKind
  /** `+4 min`, `in orario`, `2 min in anticipo`, `soppressa`: enough without the colour. */
  text: string
}

export interface LiveTime {
  state: RealtimeState | null
  /** Best known time. */
  time: string
  /** Time of the timetable; `null` when unknown or for an added trip. */
  scheduled: string | null
}

/** `null` without real-time data: the time is the timetable's. */
export function getLiveStatus({ state, time, scheduled }: LiveTime): LiveStatus | null {
  if (state === null) return null
  if (state === 'canceled') return { kind: 'canceled', text: 'soppressa' }
  if (state === 'added') return { kind: 'added', text: 'corsa aggiunta' }
  const minutes = scheduled === null ? null : getDelayMinutes({ time, scheduled })
  if (minutes === null) return { kind: 'live', text: 'in tempo reale' }
  if (minutes > 0) return { kind: 'late', text: `+${minutes} min` }
  if (minutes < 0) return { kind: 'early', text: `${-minutes} min in anticipo` }
  return { kind: 'on-time', text: 'in orario' }
}

/** Minutes between the two times as the app shows them, so that `08:12` and `08:16` always read `+4 min`. */
function getDelayMinutes({ time, scheduled }: { time: string; scheduled: string }) {
  const minutes = Math.floor(Date.parse(time) / 60_000) - Math.floor(Date.parse(scheduled) / 60_000)
  return Number.isFinite(minutes) ? minutes : null
}

export function getDepartureTime(leg: Leg | LegAlternative): LiveTime {
  return { state: leg.realtime_state, time: leg.departure, scheduled: leg.scheduled_departure }
}

export function getArrivalTime(leg: Leg): LiveTime {
  return { state: leg.realtime_state, time: leg.arrival, scheduled: leg.scheduled_arrival }
}

/** The alerts of some legs, once each. */
export function collectAlerts(legs: Leg[]) {
  const alerts = legs.flatMap((leg) => leg.alerts)
  return [...new Map(alerts.map((alert) => [`${alert.feed_id}\u0000${alert.alert_id}`, alert])).values()]
}

const EFFECT_LABELS: Record<AlertEffect, string> = {
  no_service: 'Servizio sospeso',
  reduced_service: 'Servizio ridotto',
  significant_delays: 'Forti ritardi',
  detour: 'Deviazione',
  additional_service: 'Corse aggiuntive',
  modified_service: 'Servizio modificato',
  stop_moved: 'Fermata spostata',
  other: 'Avviso',
}

export function getAlertTitle(alert: Alert) {
  return alert.header.trim() || EFFECT_LABELS[alert.effect]
}

/** `Deviazione · dal lun 30 nov 08:00 al mar 1 dic 20:00` */
export function describeAlertScope({ effect, starts_at: startsAt, ends_at: endsAt }: Alert) {
  const moment = (dateTime: string) => `${formatWeekdayDate(dateTime)} ${formatClock(dateTime)}`
  const period = [startsAt && `dal ${moment(startsAt)}`, endsAt && `${startsAt ? 'al' : 'fino al'} ${moment(endsAt)}`]
  return [EFFECT_LABELS[effect], period.filter(Boolean).join(' ')].filter(Boolean).join(' · ')
}
