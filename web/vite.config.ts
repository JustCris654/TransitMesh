import react from '@vitejs/plugin-react'
import { defineConfig, type ProxyOptions } from 'vite'

const coreUrl = process.env.TM_CORE_URL ?? 'http://127.0.0.1:8080'
const geocoderUrl = process.env.TM_GEOCODER_URL

// The geocoder needs no other setting: the app calls it through the proxy below.
if (geocoderUrl) process.env.VITE_TM_GEOCODER_URL ??= '/geocoder'

const geocoderProxy: ProxyOptions = {
  target: geocoderUrl,
  changeOrigin: true,
  rewrite: (path) => path.slice('/geocoder'.length),
  // Vite logs the address of a call that fails: this one holds what was typed, and where.
  configure: (proxy) => proxy.on('error', (_error, request) => (request.url = '/geocoder')),
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],
  server: {
    proxy: {
      // Every gRPC-web service of the core.
      '/transitmesh.v1.': coreUrl,
      ...(geocoderUrl && { '/geocoder/': geocoderProxy }),
    },
  },
  build: {
    // maplibre-gl alone is ~1 MB minified.
    chunkSizeWarningLimit: 1700,
  },
})
