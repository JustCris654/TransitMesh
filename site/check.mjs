// Checks every link: those between the documents of the repository, as GitHub
// shows them, the documents that comments in the code name, and those of the
// built site. `--external` also asks for every address on other hosts.
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, posix } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Marked } from 'marked'
import { slugger } from './slug.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const repo = join(here, '..')
const dist = join(here, 'dist')
const problems = []
const external = new Map()
const read = (file) => readFileSync(join(repo, file), 'utf8')

const files = execFileSync('git', ['ls-files', '--cached', '--others', '--exclude-standard'], { cwd: repo, encoding: 'utf8' })
  .split('\n')
  .filter((f) => f && existsSync(join(repo, f)))

function note(url, from) {
  if (!external.has(url)) external.set(url, from)
}

// ---- the documents -----------------------------------------------------------

/** The links and the heading ids of a document. */
function readDocument(file) {
  const slug = slugger()
  const ids = new Set()
  const links = []
  const marked = new Marked({ gfm: true })
  marked.use({
    renderer: {
      heading({ tokens }) {
        ids.add(slug(this.parser.parseInline(tokens, this.parser.textRenderer)))
        return this.parser.parseInline(tokens)
      },
      link({ href, tokens }) {
        links.push(href)
        return this.parser.parseInline(tokens)
      },
      image({ href }) {
        links.push(href)
        return ''
      },
    },
  })
  marked.parse(read(file))
  return { ids, links }
}

const documents = new Map(files.filter((f) => f.endsWith('.md')).map((f) => [f, readDocument(f)]))
for (const [file, { links }] of documents) {
  for (const href of links) {
    if (/^https?:/.test(href)) {
      note(href, file)
      continue
    }
    const [path, hash] = href.split('#')
    const target = path ? posix.normalize(posix.join(posix.dirname(file), path)).replace(/\/$/, '') : file
    if (!existsSync(join(repo, target))) problems.push(`${file}: ${href} leads nowhere`)
    else if (hash && documents.has(target) && !documents.get(target).ids.has(hash)) problems.push(`${file}: no heading for ${href}`)
  }
}

// ---- documents named in the code ---------------------------------------------

const sections = new Set([...read('docs/contracts.md').matchAll(/^#+ (\d+(?:\.\d+)?)/gm)].map((m) => m[1]))
for (const file of files.filter((f) => /\.(rs|ts|tsx|mjs|py|sh|toml|yml|proto)$/.test(f) && !f.startsWith('site/'))) {
  const text = read(file)
  for (const [name] of text.matchAll(/\bdocs\/[\w/-]+\.md/g)) if (!existsSync(join(repo, name))) problems.push(`${file}: ${name} does not exist`)
  for (const [, first] of text.matchAll(/docs\/contracts\.md`?,?(?: section| §)? (\d+(?:\.\d+)?)/g)) {
    if (!sections.has(first)) problems.push(`${file}: docs/contracts.md has no section ${first}`)
  }
}

// ---- the site ----------------------------------------------------------------

if (!existsSync(dist)) problems.push('site/dist does not exist: run `npm run build` first')
const built = existsSync(dist) ? readdirSync(dist, { recursive: true }).filter((f) => f.endsWith('.html')) : []
const idsOf = new Map(built.map((f) => [f, new Set([...readFileSync(join(dist, f), 'utf8').matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]))]))
for (const file of built) {
  const html = readFileSync(join(dist, file), 'utf8')
  for (const [, , raw] of html.matchAll(/\s(href|src|data-base)="([^"]*)"/g)) {
    const href = raw.replace(/&amp;/g, '&')
    if (/^https?:/.test(href)) {
      note(href, `site ${file}`)
      continue
    }
    if (href.startsWith('/')) problems.push(`site ${file}: ${href} is not relative`)
    const [path, hash] = href.split('#')
    const target = path ? posix.normalize(posix.join(posix.dirname(file), path)) : file
    if (!existsSync(join(dist, target))) problems.push(`site ${file}: ${href} leads nowhere`)
    else if (hash && !idsOf.get(target)?.has(hash)) problems.push(`site ${file}: no place for ${href}`)
  }
  for (const [, src] of html.matchAll(/<(?:script|link|img)[^>]*?(?:src|href)="(https?:[^"]*)"/g)) problems.push(`site ${file}: loads ${src} from another host`)
}

// ---- other hosts -------------------------------------------------------------

if (process.argv.includes('--external')) {
  const ask = async ([url, from]) => {
    // Links to this repository name main, where a new file is only after the merge.
    const own = /^https:\/\/github\.com\/JustCris654\/TransitMesh\/(?:blob|tree)\/main\/([^#]*)/.exec(url)
    if (own) return existsSync(join(repo, decodeURIComponent(own[1]))) ? null : problems.push(`${from}: ${url} is not in the repository`)
    if (/^https?:\/\/(localhost|127\.0\.0\.1)/.test(url)) return
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(20_000), headers: { 'user-agent': 'Mozilla/5.0 (link check)' } })
      await response.body?.cancel()
      if (!response.ok) console.log(`${response.status} ${url} (${from})`)
    } catch (error) {
      console.log(`${error.cause?.code ?? error.name} ${url} (${from})`)
    }
  }
  const queue = [...external]
  await Promise.all(Array.from({ length: 12 }, async () => {
    while (queue.length) await ask(queue.pop())
  }))
}

const size = built.reduce((total, f) => total + statSync(join(dist, f)).size, 0)
console.log(`${documents.size} documents, ${built.length} pages (${Math.round(size / 1024)} kB), ${external.size} addresses on other hosts`)
if (problems.length) {
  console.error(problems.join('\n'))
  process.exit(1)
}
