// Generate one reference page per client task from the comments in the proto files.
// Methods for a task may come from several services.
import { readFileSync, readdirSync } from 'node:fs'
import { dirname, join, posix } from 'node:path'
import { fileURLToPath } from 'node:url'
import { checkExample, readProto } from './proto.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const protoDir = join(here, '../../proto/transitmesh/v1')

const GROUPS = [
  { id: 'plan', name: 'Plan a journey', methods: ['Plan', 'PlanRoundTrip'] },
  { id: 'journey', name: 'Refresh an itinerary', methods: ['RefreshItinerary'] },
  { id: 'places', name: 'Stops and places', methods: ['SearchStops', 'ListPlacesInBbox', 'GetPlaces', 'GetStop', 'ListStopsInBbox', 'ListStops'] },
  { id: 'departures', name: 'Departures and trips', methods: ['ListDepartures', 'GetTrip', 'ListRoutes', 'ListRouteTrips', 'ListTrips'] },
  { id: 'realtime', name: 'Alerts and vehicle positions', methods: ['ListVehiclePositions', 'ListAlerts'], files: ['realtime.proto'] },
  { id: 'sharing', name: 'Shared vehicles', methods: ['ListSharingSystems', 'ListSharingVehicles', 'ListSharingStations'], files: ['sharing.proto'] },
  { id: 'server', name: 'Server coverage and feeds', methods: ['GetInfo'] },
  { id: 'types', name: 'Common types', methods: [], files: ['common.proto'] },
]

export function apiPages(escape) {
  const files = Object.fromEntries(readdirSync(protoDir).sort().map((f) => [f, readFileSync(join(protoDir, f), 'utf8')]))
  const { types, services } = readProto(files)
  const methods = new Map(services.flatMap((s) => s.methods).map((m) => [m.name, m]))
  for (const name of methods.keys()) {
    if (!GROUPS.some((g) => g.methods.includes(name))) throw new Error(`${name} is in no group of site/api/pages.mjs`)
  }

  // Document each message in its file's group or the first group that uses it.
  const home = new Map()
  const place = (name, group) => {
    const type = types.get(name)
    if (home.has(name)) return
    home.set(name, GROUPS.find((g) => g.files?.includes(type.file)) ?? group)
    for (const inner of type.inside) place(inner.name, group)
    for (const field of type.fields) if (field.ref) place(field.ref, group)
  }
  for (const group of GROUPS) for (const name of group.methods) for (const t of ['request', 'response']) place(methods.get(name)[t], group)

  const href = (group, id, name) => `${group === from ? '' : `${group.id}.html`}#${id}${name ? `.${name}` : ''}`
  let from = null

  /** Resolve a code reference or uppercase enum value to a link, or return null. */
  const target = (word, type) => {
    const [first, second] = [word.split('.')[0], word.split('.').slice(1).join('.')]
    if (methods.has(first)) return href(GROUPS.find((g) => g.methods.includes(first)), first)
    if (services.some((s) => s.name === first)) return second ? target(second, type) : null
    if (types.has(word)) return href(home.get(word), word)
    if (types.has(first) && types.get(first).fields.some((f) => f.name === second)) return href(home.get(first), first, second)
    if (type?.fields.some((f) => f.name === word)) return href(home.get(type.name), type.name, word)
    for (const t of types.values()) if (t.kind === 'enum' && t.fields.some((f) => f.name === word)) return href(home.get(t.name), t.name, word)
    return null
  }

  const prose = (note, type) =>
    note
      .split(/\n\s*\n/)
      .filter(Boolean)
      .map((part) => {
        const html = escape(part.replace(/\n/g, ' ')).replace(/`([^`]+)`|\b([A-Z]{2,}(?:_[A-Z]+)+)\b/g, (_, quoted, bare) => {
          const word = quoted ?? bare
          const to = target(word, type)
          return to && to !== `#${type?.name}` ? `<a href="${to}"><code>${word}</code></a>` : `<code>${word}</code>`
        })
        return `<p>${html}</p>`
      })
      .join('')

  const kind = (f) => {
    const name = f.ref ? `<a href="${href(home.get(f.ref), f.ref)}">${f.ref}</a>` : f.type
    return { repeated: `list of ${name}`, optional: `${name}, optional`, '': name }[f.label]
  }

  const fields = (type) => {
    if (!type.fields.length) return '<p>No fields.</p>'
    const rows = type.fields.map((f) => {
      const id = `${type.name}.${f.name}`
      const what = f.type ? `<span class="type">${kind(f)}</span>` : ''
      return `<li id="${id}"><a class="field" href="#${id}">${f.name}</a>${what}${prose(f.note, type)}</li>`
    })
    return `<ul class="fields">${rows.join('')}</ul>`
  }

  const message = (name) => {
    const type = types.get(name)
    return `<section class="message"><h3 id="${name}"><code>${name}</code> <a class="anchor" href="#${name}" aria-label="Link to ${name}">#</a></h3>${prose(type.note, type)}${fields(type)}</section>`
  }

  const example = (method) => {
    let raw
    try {
      raw = readFileSync(join(here, 'examples', `${method.name}.json`), 'utf8')
    } catch {
      return ''
    }
    const { request, response } = JSON.parse(raw)
    checkExample(types, method.request, request, `${method.name}.json`)
    checkExample(types, method.response, response, `${method.name}.json`)
    const box = (title, value) => `<div><h4>${title}</h4><div class="code" data-lang="json"><pre tabindex="0"><code>${escape(JSON.stringify(value, null, 2))}</code></pre></div></div>`
    return `<h3>Example</h3><p>This example uses a response from a core running with the data in <a href="../index.html">the guide</a>. The example shows only the first entries of long lists and the start of encoded polylines.</p><div class="pair">${box('Request', request)}${box('Response', response)}</div>`
  }

  const section = (name) => {
    const m = methods.get(name)
    const part = (title, t) => {
      const type = types.get(t)
      return `<h3 id="${t}">${title} <span class="type"><code>${t}</code></span> <a class="anchor" href="#${t}" aria-label="Link to ${t}">#</a></h3>${prose(type.note, type)}${fields(type)}`
    }
    return `<section class="method"><h2 id="${name}">${name} <a class="anchor" href="#${name}" aria-label="Link to ${name}">#</a></h2>
<p class="path"><code>transitmesh.v1.${m.service}/${name}</code></p>${prose(m.note)}${example(m)}${part('Request', m.request)}${part('Response', m.response)}</section>`
  }

  const own = (group) => {
    const shown = new Set(group.methods.flatMap((n) => [methods.get(n).request, methods.get(n).response]))
    return [...home].filter(([name, g]) => g === group && !shown.has(name)).map(([name]) => name)
  }

  const pages = GROUPS.map((group) => {
    from = group
    const note = services.filter((s) => s.methods.some((m) => group.methods.includes(m.name)) && s.methods.every((m) => group.methods.includes(m.name)))
    const rest = own(group)
    const html = `<h1 id="${group.id}">${group.name}</h1>
${note.map((s) => prose(s.note)).join('')}${group.methods.map(section).join('\n')}
${rest.length && group.methods.length ? '<h2 id="messages">Related messages and enums</h2>' : ''}${rest.map(message).join('\n')}`
    return { out: `api/${group.id}.html`, label: group.name, html, headings: [{ depth: 1, id: group.id, html: group.name }] }
  })

  /** Build the index for the page at `out`. Include field names in `data-names` for filtering. */
  const index = (out) =>
    GROUPS.map((group) => {
      const page = `api/${group.id}.html`
      const at = page === out ? '' : posix.relative(posix.dirname(out), page)
      const names = (name) => {
        const m = methods.get(name)
        const list = m ? [m.request, m.response] : [name]
        return list.flatMap((t) => [t, ...types.get(t).fields.map((f) => `${t}.${f.name}`)]).join(' ')
      }
      const item = (name) => `<li data-names="${names(name)}"><a href="${at}#${name}">${name}</a></li>`
      const rest = own(group)
      return {
        head: `<a href="${at}#${group.id}">${group.name}</a>`,
        items: group.methods.map(item),
        more: group.methods.length ? rest.map((n) => item(n).replace('<li ', '<li class="type" hidden ')) : rest.map(item),
      }
    })

  /** Return the reference page for a recognised method name. */
  const methodPage = (name) => methods.has(name) && `api/${GROUPS.find((g) => g.methods.includes(name)).id}.html`

  return { pages, index, methodPage }
}
