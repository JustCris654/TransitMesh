// Makes the documentation site from the Markdown in ../docs. Every link is
// relative, so the result works below any path. `node build.mjs` writes dist/.
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, posix } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Marked } from 'marked'
import { apiPages } from './api/pages.mjs'
import { slugger } from './slug.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repo = join(here, '..')
const dist = join(here, 'dist')
const GITHUB = 'https://github.com/JustCris654/TransitMesh'
const SITE = 'https://justcris654.github.io/TransitMesh/'

/**
 * The parts of the site, in reading order. The label is what the menu says. A
 * document can become several pages, `parts`: each takes the chapters whose
 * numbers it names, and the first one also what stands before them.
 */
const SECTIONS = [
  {
    id: 'guide',
    name: 'Guide',
    pages: [
      ['docs/index.md', 'Getting started'],
      ['docs/examples.md', 'Journey planning examples'],
      ['docs/more-data.md', 'Real-time data and vehicles'],
      ['docs/deploy.md', 'Deployment'],
      ['docs/configuration.md', 'Configuration'],
      ['docs/data-licences.md', 'Data licences'],
    ],
  },
  {
    id: 'api',
    name: 'API',
    pages: [
      ['docs/api.md', 'Overview'],
      ['docs/api-json.md', 'JSON API'],
    ],
  },
  {
    id: 'internals',
    name: 'Internals',
    pages: [
      ['docs/internals/index.md', 'Architecture'],
      ['docs/internals/plan-in-motion.md', 'Journey search in motion'],
      ['docs/internals/search.md', 'Search algorithm'],
      ['docs/internals/graphs.md', 'Timetables and real-time updates'],
      ['docs/internals/streets.md', 'Streets and vehicles'],
      ['docs/internals/hot-reload.md', 'Graph registration and hot reload'],
      ['docs/internals/performance.md', 'Performance and memory'],
      ['docs/internals/siri.md', 'SIRI support'],
      ['docs/contracts.md', 'Contract', [
        ['contracts.html', 'Conventions', [1]],
        ['contracts/graph.html', 'Graph API', [2]],
        ['contracts/core.html', 'Core API', [3]],
        ['contracts/use.html', 'Graph queries, defaults and scope', [4, 5, 6]],
      ]],
    ],
  },
]

/** Addresses of pages that are no more, and where their readers go now. */
const MOVED = {
  'feeds.html': 'deploy.html#italian-example-deployments',
  'internals/decisions.html': 'internals/index.html',
}

const pages = SECTIONS.flatMap((section) =>
  section.pages.flatMap(([source, label, parts]) => {
    const out = source.replace(/^docs\//, '').replace(/\.md$/, '.html')
    if (!parts) return [{ source, label, section, out }]
    const all = parts.map(([out, name, chapters]) => ({ source, label: `${label}: ${name.toLowerCase().replace('api', 'API')}`, section, out, chapters }))
    for (const page of all) page.parts = all
    return all
  }),
)
const bySource = new Map(pages.toReversed().map((p) => [p.source, p]))

const listed = new Set(bySource.keys())
for (const file of markdownIn('docs')) if (!listed.has(file)) throw new Error(`${file} is in no section of build.mjs`)

const escape = (text) => text.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c])

const api = apiPages(escape)
const apiSection = SECTIONS.find((s) => s.id === 'api')
for (const page of api.pages) pages.splice(pages.findIndex((p) => p.source === 'docs/api-json.md'), 0, { ...page, section: apiSection, source: 'proto/transitmesh/v1' })

/** From the page at `out` to another file of the site. */
const relative = (out, target) => posix.relative(posix.dirname(out), target) || posix.basename(target)

function markdownIn(dir) {
  return readdirSync(join(repo, dir), { recursive: true })
    .filter((f) => f.endsWith('.md'))
    .map((f) => posix.join(dir, f.split('\\').join('/')))
}

/** Where a link of a document leads on the site: a page, a picture, or the file on GitHub. */
function resolveLink(page, href) {
  // A document names a generated page by its address, so that the link works on GitHub too.
  if (href.startsWith(SITE)) {
    const [out, hash] = href.slice(SITE.length).split('#')
    if (pages.some((p) => p.out === out)) return (out === page.out ? '' : relative(page.out, out)) + (hash ? `#${hash}` : '')
  }
  if (/^[a-z]+:/i.test(href)) return href
  if (href.startsWith('#')) return page.parts ? resolveLink(page, posix.basename(page.source) + href) : href
  const [path, hash = ''] = href.split('#')
  const target = posix.normalize(posix.join(posix.dirname(page.source), path)).replace(/\/$/, '')
  const anchor = hash && `#${hash}`
  if (bySource.has(target)) {
    const { out, parts } = bySource.get(target)
    const part = parts && hash ? parts.find((p) => partHeadings(p).some((h) => h.id === hash)) : null
    return relative(page.out, part?.out ?? out) + anchor
  }
  if (target.startsWith('docs/images/')) return relative(page.out, target.slice('docs/'.length))
  if (!existsSync(join(repo, target))) throw new Error(`${page.source}: ${href} leads nowhere`)
  const kind = statSync(join(repo, target)).isDirectory() ? 'tree' : 'blob'
  return `${GITHUB}/${kind}/main/${target}${anchor}`
}

/** The size of a PNG or JPEG, so that the page does not move when the picture arrives. */
function pictureSize(file) {
  const data = readFileSync(file)
  if (file.endsWith('.png')) return [data.readUInt32BE(16), data.readUInt32BE(20)]
  for (let at = 2; at < data.length; at += 2 + data.readUInt16BE(at + 2)) {
    if (data[at + 1] >= 0xc0 && data[at + 1] <= 0xc3) return [data.readUInt16BE(at + 7), data.readUInt16BE(at + 5)]
  }
  throw new Error(`no size in ${file}`)
}

function render(page, markdown) {
  const slug = slugger()
  const headings = []
  const marked = new Marked({ gfm: true })
  marked.use({
    renderer: {
      heading({ tokens, depth, text }) {
        const html = this.parser.parseInline(tokens)
        const plain = this.parser.parseInline(tokens, this.parser.textRenderer)
        const id = slug(plain)
        headings.push({ depth, id, html: html.replace(/<\/?a[^>]*>/g, '') })
        if (depth === 1) return `<h1 id="${id}">${html}</h1>\n`
        return `<h${depth} id="${id}">${html} <a class="anchor" href="#${id}" aria-label="Link to ${escape(text.replace(/`/g, ''))}">#</a></h${depth}>\n`
      },
      link({ href, tokens }) {
        return `<a href="${escape(resolveLink(page, href))}">${this.parser.parseInline(tokens)}</a>`
      },
      image({ href, text }) {
        const file = join(repo, posix.dirname(page.source), href)
        if (href.endsWith('.svg')) return drawing(file, text)
        const [width, height] = pictureSize(file)
        return `<img src="${resolveLink(page, href)}" alt="${escape(text)}" width="${width}" height="${height}">`
      },
      codespan({ text }) {
        const code = `<code>${escape(text)}</code>`
        const to = page.section === apiSection && api.methodPage(text)
        return to ? `<a href="${relative(page.out, to)}#${text}">${code}</a>` : code
      },
      code({ text, lang }) {
        const code = `<pre tabindex="0"><code>${highlight(text, lang)}</code></pre>`
        return `<div class="code" data-lang="${escape(lang ?? '')}">${code}</div>\n`
      },
      table(token) {
        const inline = (c) => this.parser.parseInline(c.tokens)
        if (hasText(token)) return entries(token, inline)
        const cell = (c, tag) => `<${tag}${c.align ? ` class="${c.align}"` : ''}>${inline(c)}</${tag}>`
        const row = (cells, tag) => `<tr>${cells.map((c) => cell(c, tag)).join('')}</tr>`
        const head = token.header.some((c) => c.text) ? `<thead>${row(token.header, 'th')}</thead>` : ''
        // On a phone the last of three columns goes below the others, unless they are numbers.
        const stack = token.header.length > 2 && !token.align.includes('right')
        return `<div class="table${stack ? ' stack' : ''}" tabindex="0"><table>${head}<tbody>${token.rows.map((r) => row(r, 'td')).join('')}</tbody></table></div>\n`
      },
    },
  })
  const html = marked
    .parse(markdown)
    // A drawing is a figure of its own, not a line of text.
    .replace(/<p>(<figure[\s\S]*?<\/figure>)<\/p>/g, '$1')
    .replace(/<!-- interactive: ([\w-]+) -->[\s\S]*?<!-- \/interactive -->/g, (_, name) => interactive(page, name))
  return { html, headings }
}

/** The part of a document that a page shows. */
function textOf(page) {
  const text = readFileSync(join(repo, page.source), 'utf8')
  if (!page.chapters) return text
  const [before, ...chapters] = text.split(/^(?=## )/m)
  const own = chapters.filter((c) => page.chapters.includes(parseInt(c.slice(3), 10)))
  if (own.length !== page.chapters.length) throw new Error(`${page.source} has not the chapters ${page.chapters}`)
  return (page === page.parts[0] ? before : `# ${page.label}\n\n`) + own.join('')
}

/** The headings of a page of a divided document. */
function partHeadings(page) {
  if (!page.headings) {
    page.headings = [] // Its own links ask for the headings too.
    page.headings = render(page, textOf(page)).headings
  }
  return page.headings
}

/** Three columns or more, the last one with sentences: as a table it would be a column of single words. */
function hasText({ header, rows }) {
  if (header.length < 3) return false
  return rows.reduce((sum, r) => sum + r.at(-1).text.length, 0) / rows.length > (header.length > 3 ? 35 : 70)
}

function entries({ header, rows }, inline) {
  const items = rows.map(([name, ...rest]) => {
    const text = rest.pop()
    const also = rest
      .map((c, i) => c.text && `<span>${inline(header[i + 1])}: ${inline(c)}</span>`)
      .filter(Boolean)
      .join(', ')
    const first = name.text ? inline(name) : ''
    return `<dt>${first}${also ? `${first && ' '}<span class="also">${also}</span>` : ''}</dt><dd>${inline(text)}</dd>`
  })
  return `<dl class="entries">${items.join('')}</dl>\n`
}

/** A drawing goes into the page, where it takes the type and the colours of the site. */
function drawing(file, text) {
  const svg = readFileSync(file, 'utf8').replace(/<style>[\s\S]*?<\/style>/, '').replace('<svg ', `<svg role="img" aria-label="${escape(text)}" `)
  return `<figure class="drawing" tabindex="0">${svg}</figure>`
}

/** Dims the comments of shell examples. More colour would say nothing more. */
function highlight(text, lang) {
  const code = escape(text)
  // Answers are lines of text: a long one goes on below, indented.
  if (lang === 'text') return code.split('\n').map((line) => `<span class="line">${line}</span>`).join('\n')
  if (lang !== 'bash') return code
  return code.replace(/(^|\s)(#.*)$/gm, '$1<span class="comment">$2</span>')
}

/** On GitHub a picture stands in its place, between the two comments. */
function interactive(page, name) {
  if (name !== 'plan-in-motion') throw new Error(`no interactive part ${name}`)
  return readFileSync(join(here, 'motion/motion.html'), 'utf8').replaceAll('{{base}}', relative(page.out, 'motion/'))
}

function menu(page, section) {
  const items = section.pages.map(([source, label]) => {
    const target = bySource.get(source)
    const current = source === page.source ? ` aria-current="${target === page ? 'page' : 'true'}"` : ''
    return `<li><a href="${relative(page.out, target.out)}"${current}>${label}</a></li>`
  })
  return `<ol>${items.join('')}</ol>`
}

const link = (href, html) => `<li><a href="${href}">${html}</a></li>`

/** What is at the right: the headings of the page, or of all pages of a divided document. */
function index(page, headings) {
  if (page.section === apiSection) return bigIndex(apiIndex(page), 'Filter methods and fields')
  if (page.parts) {
    const groups = page.parts.flatMap((part) => {
      const at = part === page ? '' : relative(page.out, part.out)
      const groups = []
      for (const h of partHeadings(part)) {
        if (h.depth === 2) groups.push({ head: `<a href="${at}#${h.id}">${h.html}</a>`, items: [] })
        if (h.depth === 3) groups.at(-1).items.push(link(`${at}#${h.id}`, h.html))
      }
      return groups
    })
    return bigIndex(groups)
  }
  const parts = headings.filter((h) => h.depth === 2)
  if (parts.length < 3) return ''
  return `<nav class="index" aria-label="On this page"><h2>On this page</h2><ul>${parts.map((h) => link(`#${h.id}`, h.html)).join('')}</ul></nav>`
}

/** The methods by what they are for, between the overview and the JSON API. */
function apiIndex(page) {
  const document = (source, label) => {
    const target = bySource.get(source)
    const at = target === page ? '' : relative(page.out, target.out)
    target.headings ??= render(target, textOf(target)).headings
    const items = target.headings.filter((h) => h.depth === 2).map((h) => link(`${at}#${h.id}`, h.html))
    return { head: `<a href="${at || '#' + target.headings[0].id}">${label}</a>`, items }
  }
  return [document('docs/api.md', 'Overview'), ...api.index(page.out), document('docs/api-json.md', 'JSON API')]
}

/** An index with groups and a field that filters them: see site.js. */
function bigIndex(groups, hint = 'Filter') {
  const list = groups.map(({ head, items, more = [] }) => `<div class="group">${head}<ul>${[...items, ...more].join('')}</ul></div>`).join('')
  return `<button class="index-button" type="button" aria-haspopup="dialog">Index</button>
<nav class="index big" aria-label="Index"><input type="search" placeholder="${hint}" aria-label="${hint}" autocomplete="off" spellcheck="false">${list}<p class="empty" hidden>No matching entries.</p></nav>`
}

function layout(page, { html, headings }) {
  const to = (file) => relative(page.out, file)
  const title = headings[0].html.replace(/<[^>]*>/g, '')
  const isHome = page.out === 'index.html'
  const tabs = SECTIONS.map((s) => {
    const current = s === page.section ? ' aria-current="true"' : ''
    return `<a href="${to(bySource.get(s.pages[0][0]).out)}"${current}>${s.name}</a>`
  }).join('')
  const reference = page.parts || page.section === apiSection
  const kind = reference ? 'reference' : html.includes('id="motion"') ? 'wide' : ''
  const siblings = pages.filter((p) => p.section === page.section)
  const at = siblings.indexOf(page)
  const step = (p, rel, word) => (p ? `<a rel="${rel}" href="${to(p.out)}"><span>${word}</span> ${p.label}</a>` : '')
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${isHome ? 'Plan public transport journeys across networks | TransitMesh' : `${title} | TransitMesh`}</title>
<meta name="description" content="Run TransitMesh with OpenStreetMap and your own GTFS or NeTEx feeds to plan public transport journeys across networks.">
<meta name="color-scheme" content="light dark">
<link rel="icon" href="${to('assets/icon.svg')}" type="image/svg+xml">
<link rel="preload" href="${to('assets/next-latin.woff2')}" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${to('assets/site.css')}">
<script type="module" src="${to('assets/site.js')}"></script>
</head>
<body${kind && ` class="${kind}"`}>
<a class="skip" href="#content">Skip to main content</a>
<header>
<div class="bar">
<a class="name" href="${to('index.html')}"><img src="${to('assets/icon.svg')}" alt="" width="24" height="24">TransitMesh</a>
<nav class="tabs" aria-label="Sections">${tabs}</nav>
<a class="source" href="${GITHUB}">GitHub</a>
</div>
</header>
<div class="page">
${reference ? '' : `<nav class="menu" aria-label="${page.section.name}"><details open><summary>${page.section.name}: ${page.label}</summary>${menu(page, page.section)}</details></nav>`}
<main id="content">
<article>
${html}
</article>
<nav class="steps" aria-label="Page navigation">${step(siblings[at - 1], 'prev', 'Previous')}${step(siblings[at + 1], 'next', 'Next')}</nav>
<footer><a href="${GITHUB}/${page.html ? 'tree' : 'blob'}/main/${page.source}">${page.html ? 'Protocol buffer definitions' : 'This page'} on GitHub</a><span>TransitMesh is free software under the GPL-3.0.</span></footer>
</main>
${index(page, headings)}
</div>
</body>
</html>
`
}

rmSync(dist, { recursive: true, force: true })
for (const page of pages) {
  const file = join(dist, page.out)
  mkdirSync(dirname(file), { recursive: true })
  writeFileSync(file, layout(page, page.html ? page : render(page, textOf(page))))
}
for (const [out, target] of Object.entries(MOVED)) {
  const to = relative(out, target)
  writeFileSync(join(dist, out), `<!doctype html><html lang="en"><meta charset="utf-8"><title>Page moved | TransitMesh</title><meta http-equiv="refresh" content="0; url=${to}"><p><a href="${to}">Go to the new location</a>.</p></html>\n`)
}
cpSync(join(repo, 'docs/images'), join(dist, 'images'), { recursive: true })
cpSync(join(here, 'assets'), join(dist, 'assets'), { recursive: true })
cpSync(join(here, 'motion'), join(dist, 'motion'), { recursive: true, filter: (f) => basename(f) !== 'motion.html' })
for (const [name, short, sets] of [['next', 'atkinson-hyperlegible-next', ['latin', 'latin-ext']], ['mono', 'atkinson-hyperlegible-mono', ['latin']]]) {
  const font = join(here, 'node_modules/@fontsource-variable', short)
  for (const set of sets) cpSync(join(font, `files/${short}-${set}-wght-normal.woff2`), join(dist, `assets/${name}-${set}.woff2`))
  cpSync(join(font, 'LICENSE'), join(dist, `assets/${name}-licence.txt`))
}
console.log(`${pages.length} pages in ${dist}`)
