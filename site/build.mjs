// Makes the documentation site from the Markdown in ../docs. Every link is
// relative, so the result works below any path. `node build.mjs` writes dist/.
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { basename, dirname, join, posix } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Marked } from 'marked'
import { textVersion } from './motion/describe.js'
import { slugger } from './slug.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repo = join(here, '..')
const dist = join(here, 'dist')
const GITHUB = 'https://github.com/JustCris654/TransitMesh'

/** The two halves of the site, in reading order. The label is what the menu says. */
const SECTIONS = [
  {
    id: 'use',
    name: 'Use it',
    pages: [
      ['docs/index.md', 'Start here'],
      ['docs/examples.md', 'Examples'],
      ['docs/deploy.md', 'Deploy'],
      ['docs/configuration.md', 'Configuration'],
      ['docs/feeds.md', 'Feeds'],
      ['docs/data-licences.md', 'Data and licences'],
    ],
  },
  {
    id: 'built',
    name: 'How it is built',
    pages: [
      ['docs/internals/index.md', 'Overview'],
      ['docs/internals/plan-in-motion.md', 'A plan in motion'],
      ['docs/internals/search.md', 'The search'],
      ['docs/internals/graphs.md', 'The timetables'],
      ['docs/internals/streets.md', 'Streets and vehicles'],
      ['docs/internals/hot-reload.md', 'Networks at run time'],
      ['docs/internals/performance.md', 'Speed and size'],
      ['docs/internals/decisions.md', 'Design decisions'],
      ['docs/internals/siri.md', 'SIRI real time'],
      ['docs/contracts.md', 'API contract'],
    ],
  },
]

const pages = SECTIONS.flatMap((section) =>
  section.pages.map(([source, label]) => ({
    source,
    label,
    section,
    out: source.replace(/^docs\//, '').replace(/\.md$/, '.html'),
  })),
)
const bySource = new Map(pages.map((p) => [p.source, p]))

const listed = new Set(bySource.keys())
for (const file of markdownIn('docs')) if (!listed.has(file)) throw new Error(`${file} is in no section of build.mjs`)

const escape = (text) => text.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c])

/** From the page at `out` to another file of the site. */
const relative = (out, target) => posix.relative(posix.dirname(out), target) || posix.basename(target)

function markdownIn(dir) {
  return readdirSync(join(repo, dir), { recursive: true })
    .filter((f) => f.endsWith('.md'))
    .map((f) => posix.join(dir, f.split('\\').join('/')))
}

/** Where a link of a document leads on the site: a page, a picture, or the file on GitHub. */
function resolveLink(page, href) {
  if (/^[a-z]+:/i.test(href) || href.startsWith('#')) return href
  const [path, hash = ''] = href.split('#')
  const target = posix.normalize(posix.join(posix.dirname(page.source), path)).replace(/\/$/, '')
  const anchor = hash && `#${hash}`
  if (bySource.has(target)) return relative(page.out, bySource.get(target).out) + anchor
  if (target.startsWith('docs/images/')) return relative(page.out, target.slice('docs/'.length))
  if (!existsSync(join(repo, target))) throw new Error(`${page.source}: ${href} leads nowhere`)
  const kind = statSync(join(repo, target)).isDirectory() ? 'tree' : 'blob'
  return `${GITHUB}/${kind}/main/${target}${anchor}`
}

/** The size of a PNG or JPEG, so that the page does not move when the picture arrives. */
function pictureSize(file) {
  const data = readFileSync(file)
  if (file.endsWith('.png')) return [data.readUInt32BE(16), data.readUInt32BE(20)]
  if (file.endsWith('.svg')) return /viewBox="0 0 ([\d.]+) ([\d.]+)"/.exec(data.toString()).slice(1, 3)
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
        const [width, height] = pictureSize(join(repo, posix.dirname(page.source), href))
        return `<img src="${resolveLink(page, href)}" alt="${escape(text)}" width="${width}" height="${height}">`
      },
      code({ text, lang }) {
        const code = `<pre tabindex="0"><code>${highlight(text, lang)}</code></pre>`
        return `<div class="code" data-lang="${escape(lang ?? '')}">${code}</div>\n`
      },
      table(token) {
        const cell = (c, tag) =>
          `<${tag}${c.align ? ` class="${c.align}"` : ''}>${this.parser.parseInline(c.tokens)}</${tag}>`
        const row = (cells, tag) => `<tr>${cells.map((c) => cell(c, tag)).join('')}</tr>`
        const head = `<thead>${row(token.header, 'th')}</thead>`
        return `<div class="table" tabindex="0"><table>${head}<tbody>${token.rows.map((r) => row(r, 'td')).join('')}</tbody></table></div>\n`
      },
    },
  })
  const html = marked
    .parse(markdown)
    // A table after `<!-- board: TITLE -->` is shown as a station's list of departures.
    .replace(/<!-- board: (.*?) -->\s*<div class="table" tabindex="0">([\s\S]*?<\/table>)<\/div>/g, (_, title, table) => {
      return `<figure class="board"><figcaption>${title}</figcaption><div class="table" tabindex="0">${table}</div></figure>`
    })
    .replace(/<!-- interactive: ([\w-]+) -->([\s\S]*?)<!-- \/interactive -->/g, (_, name, still) => interactive(page, name, still))
  return { html, headings }
}

/** Dims the comments of shell examples. More colour would say nothing more. */
function highlight(text, lang) {
  const code = escape(text)
  if (lang !== 'bash') return code
  return code.replace(/(^|\s)(#.*)$/gm, '$1<span class="comment">$2</span>')
}

const recordings = ['lagoon', 'airport', 'dolomites'].map((id) => json(`motion/recordings/${id}.json`))
const { networks } = json('motion/recordings/networks.json')

function json(file) {
  return JSON.parse(readFileSync(join(here, file), 'utf8'))
}

function interactive(page, name, still) {
  if (name !== 'plan-in-motion') throw new Error(`no interactive part ${name}`)
  const picture = /<img[^>]*>/.exec(still)[0]
  const text = recordings.map((r) => textVersion(r, networks, escape)).join('')
  return readFileSync(join(here, 'motion/motion.html'), 'utf8')
    .replaceAll('{{base}}', relative(page.out, 'motion/'))
    .replace('{{still}}', picture)
    .replace('{{text}}', text)
}

function menu(page, section) {
  const items = section.pages.map(([source, label]) => {
    const target = bySource.get(source)
    const current = target === page ? ' aria-current="page"' : ''
    return `<li><a href="${relative(page.out, target.out)}"${current}>${label}</a></li>`
  })
  return `<ol>${items.join('')}</ol>`
}

function layout(page, { html, headings }) {
  const to = (file) => relative(page.out, file)
  const title = headings[0].html.replace(/<[^>]*>/g, '')
  const isHome = page.out === 'index.html'
  const tabs = SECTIONS.map((s) => {
    const current = s === page.section ? ' aria-current="true"' : ''
    return `<a class="tab ${s.id}" href="${to(bySource.get(s.pages[0][0]).out)}"${current}>${s.name}</a>`
  }).join('')
  const parts = headings.filter((h) => h.depth === 2)
  const contents = parts.length > 2
    ? `<nav class="contents" aria-label="On this page"><h2>On this page</h2><ul>${parts.map((h) => `<li><a href="#${h.id}">${h.html}</a></li>`).join('')}</ul></nav>`
    : ''
  const siblings = page.section.pages.map(([source]) => bySource.get(source))
  const at = siblings.indexOf(page)
  const step = (p, rel, word) => (p ? `<a rel="${rel}" href="${to(p.out)}"><span>${word}</span> ${p.label}</a>` : '')
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${isHome ? 'TransitMesh: plan journeys across networks' : `${title} | TransitMesh`}</title>
<meta name="description" content="A journey planner for public transport over any number of GTFS and NeTEx timetables">
<meta name="color-scheme" content="light dark">
<link rel="icon" href="${to('assets/icon.svg')}" type="image/svg+xml">
<link rel="preload" href="${to('assets/archivo-latin.woff2')}" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="${to('assets/site.css')}">
<script type="module" src="${to('assets/site.js')}"></script>
</head>
<body class="${page.section.id}${isHome ? ' home' : ''}${html.includes('id="motion"') ? ' wide' : ''}">
<a class="skip" href="#content">Skip to the text</a>
<header>
<div class="sign">
<a class="name" href="${to('index.html')}">TransitMesh</a>
<nav class="tabs" aria-label="Sections">${tabs}</nav>
<a class="source" href="${GITHUB}">GitHub</a>
</div>
</header>
<div class="page">
<nav class="menu" aria-label="${page.section.name}"><details open><summary>${page.section.name}: ${page.label}</summary>${menu(page, page.section)}</details></nav>
<main id="content">
<article>
${html}
</article>
<nav class="steps" aria-label="Next pages">${step(siblings[at - 1], 'prev', 'Before:')}${step(siblings[at + 1], 'next', 'Next:')}</nav>
<footer><a href="${GITHUB}/blob/main/${page.source}">This page on GitHub</a><span>Code under the GPL-3.0. Data under <a href="${to('data-licences.html')}">its own licences</a>.</span></footer>
</main>
${contents}
</div>
</body>
</html>
`
}

rmSync(dist, { recursive: true, force: true })
for (const page of pages) {
  const file = join(dist, page.out)
  mkdirSync(dirname(file), { recursive: true })
  writeFileSync(file, layout(page, render(page, readFileSync(join(repo, page.source), 'utf8'))))
}
cpSync(join(repo, 'docs/images'), join(dist, 'images'), { recursive: true })
cpSync(join(here, 'assets'), join(dist, 'assets'), { recursive: true })
cpSync(join(here, 'motion'), join(dist, 'motion'), { recursive: true, filter: (f) => basename(f) !== 'motion.html' })
const font = join(here, 'node_modules/@fontsource-variable/archivo')
cpSync(join(font, 'files/archivo-latin-wdth-normal.woff2'), join(dist, 'assets/archivo-latin.woff2'))
cpSync(join(font, 'files/archivo-latin-ext-wdth-normal.woff2'), join(dist, 'assets/archivo-latin-ext.woff2'))
cpSync(join(font, 'LICENSE'), join(dist, 'assets/archivo-licence.txt'))
console.log(`${pages.length} pages in ${dist}`)
