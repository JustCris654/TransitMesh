import type { Mode } from '../api/contract.ts'
import { MODE_PATHS } from '../lib/mode-paths.ts'

/** 24×24 glyph per mode, coloured by `currentColor`. */
export function ModeIcon({ mode, size = 16 }: { mode: Mode; size?: number }) {
  return (
    <svg className="mode-icon" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path fill="currentColor" d={MODE_PATHS[mode]} />
    </svg>
  )
}
