export interface ApiConfig {
  /** Core base URL without trailing slash; `''` means same origin (Vite dev proxy). */
  baseUrl: string
  /** Serve `/plan` and `/info` from the built-in fixture instead of the core. */
  isMockEnabled: boolean
  /** Simulated latency of mocked calls, ms. */
  mockLatencyMs: number
}

export interface ApiEnv {
  VITE_TM_MOCK?: string
  VITE_TM_CORE_BASE_URL?: string
  VITE_TM_MOCK_LATENCY_MS?: string
}

const DEFAULT_MOCK_LATENCY_MS = 450

/** Reads the API settings from Vite env vars (see `web/.env`). */
export function readApiConfig(env: ApiEnv): ApiConfig {
  const latency = Number(env.VITE_TM_MOCK_LATENCY_MS)
  return {
    baseUrl: (env.VITE_TM_CORE_BASE_URL ?? '').trim().replace(/\/+$/, ''),
    isMockEnabled: parseBooleanFlag(env.VITE_TM_MOCK),
    mockLatencyMs: Number.isFinite(latency) && latency >= 0 && env.VITE_TM_MOCK_LATENCY_MS?.trim() ? latency : DEFAULT_MOCK_LATENCY_MS,
  }
}

/** `1`, `true`, `yes`, `on` (any case) are true; everything else is false. */
export function parseBooleanFlag(value: string | undefined) {
  return ['1', 'true', 'yes', 'on'].includes((value ?? '').trim().toLowerCase())
}

export function buildUrl({ baseUrl, path }: { baseUrl: string; path: string }) {
  return `${baseUrl}${path.startsWith('/') ? path : `/${path}`}`
}
