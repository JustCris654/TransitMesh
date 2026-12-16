import type { Mode } from '../api/contract.ts'

const PATHS: Record<Mode, string> = {
  walk: 'M13 4a2 2 0 1 1-4 0 2 2 0 0 1 4 0ZM10 7.5l-3 1.6V13h2v-2.7l1.2-.6-1 5.3L6.6 19l1.6 1.2 2.7-3.6.4-1.9 2 2V21h2v-4.9l-2.2-2.2.6-3 .9 1.3L17 13.6l.9-1.8-2.6-1.3-1.6-2.4A2 2 0 0 0 12 7Z',
  bus: 'M6 3h12a2 2 0 0 1 2 2v11a2 2 0 0 1-1 1.7V20h-2.5v-2h-9v2H5v-2.3A2 2 0 0 1 4 16V5a2 2 0 0 1 2-2Zm0 3v5h12V6H6Zm1.5 7.5a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4Zm9 0a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4Z',
  tram: 'M9 2h6v1.5h-2v1.5h3a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2l1.5 3h-2l-1.5-3h-4L8.5 21h-2L8 18a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h3V3.5H9V2Zm-1 5v5h8V7H8Zm1.5 7a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4Zm5 0a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4Z',
  rail: 'M8 2h8a3 3 0 0 1 3 3v10a3 3 0 0 1-2.4 2.9L18 21h-2l-1.3-3H9.3L8 21H6l1.4-3.1A3 3 0 0 1 5 15V5a3 3 0 0 1 3-3Zm-1 4v4h10V6H7Zm2 6.5a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4Zm6 0a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4Z',
  ferry: 'M11 2h2v2h3l1 4 3 1-2.5 7.5c-1.4 0-2.6-.6-3.5-1.4-.9.8-2.1 1.4-3.5 1.4s-2.6-.6-3.5-1.4c-.9.8-2.1 1.4-3.5 1.4L1 9l3-1 1-4h6V2Zm-4 4-.5 2L12 6.5 17.5 8 17 6H7ZM2 19c1.4 0 2.6-.6 3.5-1.4.9.8 2.1 1.4 3.5 1.4s2.6-.6 3.5-1.4c.9.8 2.1 1.4 3.5 1.4s2.6-.6 3.5-1.4V20c-1 .7-2.2 1-3.5 1s-2.5-.4-3.5-1c-1 .6-2.2 1-3.5 1s-2.5-.4-3.5-1c-1 .6-2.2 1-3.5 1Z',
}

/** 24×24 glyph per mode, coloured by `currentColor`. */
export function ModeIcon({ mode, size = 16 }: { mode: Mode; size?: number }) {
  return (
    <svg className="mode-icon" width={size} height={size} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path fill="currentColor" d={PATHS[mode]} />
    </svg>
  )
}
