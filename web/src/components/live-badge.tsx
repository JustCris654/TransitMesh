import type { LiveKind, LiveStatus } from '../lib/realtime.ts'

const GLYPHS: Partial<Record<LiveKind, string>> = { canceled: '✕', added: '+' }

/** Marks a time that comes from real-time data: the waves of a live signal and the delay in words. */
export function LiveBadge({ status }: { status: LiveStatus | null }) {
  if (!status) return null
  const glyph = GLYPHS[status.kind]
  return (
    <span className={`live-badge live-badge--${status.kind}`} title={`Dato in tempo reale: ${status.text}`}>
      {glyph ? <span aria-hidden="true">{glyph}</span> : <LiveIcon />}
      <span className="visually-hidden">In tempo reale: </span>
      {status.text}
    </span>
  )
}

function LiveIcon() {
  return (
    <svg className="live-badge__icon" width="11" height="11" viewBox="0 0 12 12" aria-hidden="true" focusable="false">
      <circle cx="2.5" cy="9.5" r="1.7" fill="currentColor" />
      <path d="M2.5 5.2a4.3 4.3 0 0 1 4.3 4.3M2.5 1.6a7.9 7.9 0 0 1 7.9 7.9" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  )
}
