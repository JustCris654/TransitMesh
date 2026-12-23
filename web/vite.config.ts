import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const coreUrl = process.env.TM_CORE_URL ?? 'http://127.0.0.1:8080'

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  server: {
    proxy: {
      // Every gRPC-web service of the core.
      '/transitmesh.v1.': coreUrl,
    },
  },
  build: {
    // maplibre-gl alone is ~1 MB minified.
    chunkSizeWarningLimit: 1700,
  },
})
