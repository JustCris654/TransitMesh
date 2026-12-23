export interface ApiConfig {
  /** Core base URL without trailing slash; `''` means same origin (Vite dev proxy). */
  baseUrl: string
  /** Answer every call from the built-in fixture instead of the core. */
  isMockEnabled: boolean
  /** Simulated latency of mocked calls, ms. */
  mockLatencyMs: number
  /** Pelias geocoder, without trailing slash; `''` means that there is none. */
  geocoderUrl: string
}

export interface ApiEnv {
  VITE_TM_MOCK?: string
  VITE_TM_CORE_BASE_URL?: string
  VITE_TM_MOCK_LATENCY_MS?: string
  VITE_TM_GEOCODER_URL?: string
}

const DEFAULT_MOCK_LATENCY_MS = 450

/** Reads the API settings from Vite env vars (see `web/.env`). */
export function readApiConfig(env: ApiEnv): ApiConfig {
  const latency = Number(env.VITE_TM_MOCK_LATENCY_MS)
  return {
    baseUrl: trimUrl(env.VITE_TM_CORE_BASE_URL),
    isMockEnabled: parseBooleanFlag(env.VITE_TM_MOCK),
    mockLatencyMs: Number.isFinite(latency) && latency >= 0 && env.VITE_TM_MOCK_LATENCY_MS?.trim() ? latency : DEFAULT_MOCK_LATENCY_MS,
    geocoderUrl: trimUrl(env.VITE_TM_GEOCODER_URL),
  }
}

function trimUrl(url = '') {
  return url.trim().replace(/\/+$/, '')
}

/** `1`, `true`, `yes`, `on` (any case) are true; everything else is false. */
export function parseBooleanFlag(value: string | undefined) {
  return ['1', 'true', 'yes', 'on'].includes((value ?? '').trim().toLowerCase())
}
