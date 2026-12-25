import { Fragment } from 'react'
import type { Leg, Mode } from '../api/contract.ts'
import { formatDuration, formatNetworkChange, formatNetworkChangeWalk } from '../lib/format.ts'
import { describeTransitLeg, getLegLabel, getLegOperator, getNetworkChange, isTransitLeg, listShownLegs, MODE_LABELS, resolveLegColors, type LegColors, type NetworkChange } from '../lib/legs.ts'
import { getDepartureTime, getLiveStatus } from '../lib/realtime.ts'
import { LiveBadge } from './live-badge.tsx'
import { ModeIcon } from './mode-icon.tsx'

/**
 * Compact leg summary: walk chips with minutes, transit chips in line colour
 * and shared-vehicle chips with the operator, and a "cambio rete" chip where the itinerary switches
 * regional network. A leg with real-time data carries its delay.
 */
export function LegChips({ legs: all }: { legs: Leg[] }) {
  const legs = listShownLegs(all)
  return (
    <ol className="leg-chips">
      {legs.map((leg, index) => {
        const change = getNetworkChange({ legs, index })
        return (
          <Fragment key={`${index}-${leg.mode}`}>
            {index > 0 && <Separator />}
            {/* Two networks meeting at one place: no walk leg carries the change. */}
            {change && isTransitLeg(leg) && (
              <>
                <li>
                  <NetworkChangeChip change={change} />
                </li>
                <Separator />
              </>
            )}
            <li>
              {change && leg.mode === 'walk' ? (
                <NetworkChangeChip change={change} />
              ) : (
                <span className="leg-chips__leg">
                  {(isTransitLeg(leg) || leg.mode === 'walk') && <span className="visually-hidden">{MODE_LABELS[leg.mode]} </span>}
                  <LegChip leg={leg} />
                  <LiveBadge status={getLiveStatus(getDepartureTime(leg))} />
                </span>
              )}
            </li>
          </Fragment>
        )
      })}
    </ol>
  )
}

export function LegChip({ leg }: { leg: Leg }) {
  if (leg.mode === 'walk')
    return (
      <span className="chip chip--walk" title={`${MODE_LABELS.walk}, ${formatDuration(leg.duration_s)}`}>
        <ModeIcon mode="walk" size={14} />
        {formatMinutes(leg.duration_s)}
      </span>
    )
  return <LineChip mode={leg.mode} label={getLegLabel(leg)} operator={getLegOperator(leg)} colors={resolveLegColors(leg)} title={describeTransitLeg(leg)} />
}

/** Icon, operator and name of a line or of a shared vehicle, on its colour. */
export function LineChip({
  mode,
  label,
  operator = null,
  colors: { color, textColor },
  title,
}: {
  mode: Mode
  label: string
  operator?: string | null
  colors: LegColors
  title?: string
}) {
  return (
    <span className={`chip chip--${mode}`} style={{ background: color, color: textColor }} title={title}>
      <ModeIcon mode={mode} size={14} />
      {operator && <span className="chip__operator">{operator}</span>}
      {/* A route without short name falls back to its long name: clipped by CSS. */}
      <span className="chip__label">{label}</span>
    </span>
  )
}

/** The walk (if any) between two networks: `⇄ Cambio rete 2′`. */
export function NetworkChangeChip({ change }: { change: NetworkChange }) {
  return (
    <span className="chip chip--network-change" title={`${formatNetworkChange(change)}: ${formatNetworkChangeWalk(change)}`}>
      <span className="chip__swap" aria-hidden="true">
        ⇄
      </span>
      Cambio rete
      {change.walkDurationS > 0 && <span className="chip__walk-time">{formatMinutes(change.walkDurationS)}</span>}
    </span>
  )
}

function Separator() {
  return (
    <li className="leg-chips__separator" aria-hidden="true">
      ›
    </li>
  )
}

function formatMinutes(seconds: number) {
  return formatDuration(seconds).replace(' min', '′')
}
