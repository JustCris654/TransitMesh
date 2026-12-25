// Refresh the example responses with grpcurl against the core from docs/index.md.
// Run `node api/record.mjs 127.0.0.1:8080`.
import { execFileSync } from 'node:child_process'
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { readProto } from './proto.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const protoDir = join(here, '../../proto/transitmesh/v1')
const { services } = readProto(Object.fromEntries(readdirSync(protoDir).map((f) => [f, readFileSync(join(protoDir, f), 'utf8')])))
const LONGEST_LIST = 2

/** Shorten lists and encoded polylines for display in the API reference. */
function shorten(value, key) {
  if (key === 'points') return value.length > 24 ? `${value.slice(0, 24)}...` : value
  if (Array.isArray(value)) return value.slice(0, key === 'legs' || key === 'steps' ? 4 : LONGEST_LIST).map((v) => shorten(v))
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, shorten(v, k)]))
  return value
}

const dir = join(here, 'examples')
for (const file of readdirSync(dir)) {
  const { request } = JSON.parse(readFileSync(join(dir, file), 'utf8'))
  const name = file.replace('.json', '')
  const service = services.find((s) => s.methods.some((m) => m.name === name)).name
  const answer = execFileSync('grpcurl', ['-plaintext', '-d', JSON.stringify(request), process.argv[2], `transitmesh.v1.${service}/${name}`], { encoding: 'utf8', maxBuffer: 1e8 })
  writeFileSync(join(dir, file), JSON.stringify({ request, response: shorten(JSON.parse(answer)) }, null, 2) + '\n')
  console.log(name)
}
