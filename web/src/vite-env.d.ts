/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** `true` serves `/plan` and `/info` from the built-in fixture (see `src/api/mock/`). */
  readonly VITE_TM_MOCK?: string
  /** Core base URL; empty means same origin (Vite dev proxy to `TM_CORE_URL`). */
  readonly VITE_TM_CORE_BASE_URL?: string
  /** Simulated latency of mocked calls in ms (default 450). */
  readonly VITE_TM_MOCK_LATENCY_MS?: string
  /** Raster tile URL template (default OSM standard tiles). */
  readonly VITE_TM_TILE_URL?: string
  /** Region name in the panel subtitle with more than three networks (default `Nord-est`). */
  readonly VITE_TM_REGION?: string
}

interface ImportMeta {
  readonly env: ImportMetaEnv
}
