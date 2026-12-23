import { formatClock } from '../lib/format.ts'
import type { LiveTime } from '../lib/realtime.ts'

/** The best known time, under the timetable's when they differ; struck through when the trip does not run. */
export function LiveClock({ time: { state, time, scheduled } }: { time: LiveTime }) {
  const clock = formatClock(time)
  if (state === 'canceled') return <s>{clock}</s>
  const isMoved = scheduled !== null && formatClock(scheduled) !== clock
  return (
    <span>
      {isMoved && (
        <s className="live-clock__scheduled" title="Orario previsto">
          <span className="visually-hidden">Orario previsto </span>
          {formatClock(scheduled)}
        </s>
      )}
      {clock}
    </span>
  )
}
