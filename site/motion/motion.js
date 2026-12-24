// Plays a recorded plan: the core in the middle, a graph for each network around
// it, and the calls between them as dots. The recordings say what happened, in
// which order; the speed is that of somebody who reads along.
import { describe, exchange, rides, sentence, size } from './describe.js'

const root = document.getElementById('motion')
const base = new URL(`${root.dataset.base}/recordings/`, location.href)
const load = (name) => fetch(new URL(`${name}.json`, base)).then((r) => r.json())
const find = (selector) => root.querySelector(selector)
const make = (tag, props = {}, ...children) => {
  const element = Object.assign(document.createElement(tag), props)
  element.append(...children)
  return element
}

const canvas = find('canvas')
const pen = canvas.getContext('2d')
const calm = matchMedia('(prefers-reduced-motion: reduce)')

const JOURNEYS = [
  ['lagoon', 'San Marco to the Lido', 'one ferry'],
  ['airport', 'Bologna airport to Treviso', 'three networks'],
  ['dolomites', 'Canazei to Chioggia', 'five networks'],
]
/** Places to find one's way on the map: name, then position in cells. */
const TOWNS = [
  ['Bolzano', 46.498, 11.355], ['Trento', 46.07, 11.121], ['Verona', 45.429, 10.982], ['Venezia', 45.437, 12.332],
  ['Treviso', 45.666, 12.245], ['Padova', 45.417, 11.88], ['Bologna', 44.494, 11.343], ['Ferrara', 44.838, 11.62],
  ['Chioggia', 45.219, 12.279], ['Merano', 46.671, 11.16],
]
const YELLOW = '#ffcc00'
/** Order around the core: down the left side, then down the right one. */
const LEFT = ['sta', 'tt-extra', 'tt-urbano', 'trenitalia', 'tper-bo']
const RIGHT = ['mom-treviso', 'actv-aut', 'actv-nav', 'tper-fe', 'tper-mx']
/** Names that fit below a small circle. */
const SHORT = {
  'actv-aut': 'ACTV buses', 'mom-treviso': 'MOM', trenitalia: 'Trenitalia', 'actv-nav': 'ACTV ferries', 'tt-urbano': 'Trento',
  'tt-extra': 'Trentino', sta: 'South Tyrol', 'tper-bo': 'Bologna', 'tper-fe': 'Ferrara', 'tper-mx': 'Marconi Exp.',
}
// Milliseconds of a step: the stops light up, the question goes out, the answer comes.
const LIGHT = 700
const OUT = 800
const REPLY = 1300

let networks, cell
let plan = null
let words = []
let at = 0
let playing = false
let since = 0 // when the step began to move
let frame = 0
let chosen = -1
let layout = null
let view = null
let still = document.createElement('canvas')

const smooth = (t) => (t <= 0 ? 0 : t >= 1 ? 1 : t * t * (3 - 2 * t))
const part = (now, from, length) => Math.min(1, Math.max(0, (now - from) / length))

// ---- data -------------------------------------------------------------------

function toCell(lat, lon) {
  // As in the recordings: cells from 10.2 E and 47.1 N.
  return [(lon - 10.2) * Math.cos((45.6 * Math.PI) / 180) * cell, (47.1 - lat) * cell]
}

async function open(id) {
  const loaded = await load(id)
  plan = loaded
  plan.askedAt = networks.map((n) => {
    const marks = plan.asked[n.id]
    return marks ? Array.from(marks, (c) => parseInt(c, 36)) : null
  })
  words = plan.steps.map((_, i) => describe(plan, i, networks))
  view = journeyView()
  buildTrack()
  chosen = -1
  showDetail()
  go(0)
}

/** Stops asked about in step `i` are marked with `i + 1`. */
const isLit = (mark, i) => mark > 0 && mark <= i + 1

// ---- layout -----------------------------------------------------------------

function measure() {
  const stage = find('.stage')
  const width = stage.clientWidth
  const isNarrow = width < 700
  // On a large screen the picture, the buttons and the words below it fit together.
  const room = Math.max(430, Math.min(660, window.innerHeight - 350))
  const height = Math.round(isNarrow ? width * 1.335 : Math.min(width * 0.66, room))
  stage.style.height = `${height}px`
  const ratio = Math.min(window.devicePixelRatio || 1, 2)
  canvas.width = width * ratio
  canvas.height = height * ratio
  layout = { width, height, ratio, isNarrow, graphs: [] }
  if (isNarrow) {
    const r = width * 0.36
    layout.core = { x: width / 2, y: r + 10, r }
    const rows = [LEFT, RIGHT]
    const top = layout.core.y + r + width * 0.115
    rows.forEach((ids, row) => ids.forEach((id, i) => {
      layout.graphs[index(id)] = { x: (width * (i + 0.5)) / 5, y: top + row * width * 0.265, r: width * 0.066 }
    }))
  } else {
    layout.core = { x: width / 2, y: height * 0.465, r: Math.min(height * 0.4, width * 0.215) }
    // Two columns on each side, so that the names have room.
    const place = (ids, side) => ids.forEach((id, i) => {
      layout.graphs[index(id)] = {
        x: width / 2 + side * width * (i % 2 ? 0.415 : 0.3),
        y: height * [0.095, 0.275, 0.455, 0.69, 0.84][i],
        r: height * 0.072,
      }
    })
    place(LEFT, -1)
    place(RIGHT, 1)
  }
  layout.graphs.forEach((g, i) => {
    const button = graphButtons[i]
    button.style.left = `${g.x}px`
    button.style.top = `${g.y - g.r}px`
    button.style.setProperty('--r', `${g.r}px`)
    g.fit = fit(networks[i].box, g.r * 0.8)
  })
  stage.classList.toggle('narrow', isNarrow)
}

const index = (id) => networks.findIndex((n) => n.id === id)

function boxOf(points) {
  const box = [Infinity, Infinity, -Infinity, -Infinity]
  for (let i = 0; i < points.length; i += 2) {
    box[0] = Math.min(box[0], points[i])
    box[1] = Math.min(box[1], points[i + 1])
    box[2] = Math.max(box[2], points[i])
    box[3] = Math.max(box[3], points[i + 1])
  }
  return box
}

/** Centre and scale that put a box into a circle of radius `r`. */
function fit([x0, y0, x1, y1], r) {
  const half = Math.hypot(x1 - x0, y1 - y0) / 2
  return { x: (x0 + x1) / 2, y: (y0 + y1) / 2, scale: r / Math.max(half, 4) }
}

function journeyView() {
  const [a, b] = [plan.origin, plan.destination]
  const line = plan.itineraries[0].legs.flatMap((l) => l.line)
  const [x0, y0, x1, y1] = boxOf([...a, ...b, ...line])
  const room = Math.max(12, Math.hypot(x1 - x0, y1 - y0) * 0.12)
  // In radii of the core, so that it holds for every size of the window.
  return fit([x0 - room, y0 - room, x1 + room, y1 + room], 1)
}

// ---- drawing ----------------------------------------------------------------

const onCore = (x, y) => {
  const { core } = layout
  const scale = view.scale * core.r
  return [core.x + (x - view.x) * scale, core.y + (y - view.y) * scale]
}

function disc(target, { x, y, r }, colour, draw) {
  target.save()
  target.beginPath()
  target.arc(x, y, r, 0, 2 * Math.PI)
  target.fillStyle = colour
  target.fill()
  target.clip()
  draw()
  target.restore()
}

/** The stops of a network inside a circle: those that were asked about are yellow. */
function drawStops(target, n, project, isDark, dot, only) {
  const points = networks[n].points
  const marks = plan.askedAt[n]
  const length = only ?? points.length / 2
  for (const wantsLit of [false, true]) {
    target.fillStyle = wantsLit ? YELLOW : '#fff'
    for (let i = 0; i < length; i++) {
      const mark = marks ? marks[i] : 0
      const isOn = isLit(mark, at)
      if (isOn !== wantsLit) continue
      const [x, y] = project(points[2 * i], points[2 * i + 1])
      const isNew = mark === at + 1
      if (isOn) target.globalAlpha = isNew ? 0 : 0.62
      else target.globalAlpha = isDark ? 0.13 : 0.24
      if (target.globalAlpha === 0) continue
      const size = isOn ? dot * 1.25 : dot
      target.fillRect(x - size / 2, y - size / 2, size, size)
    }
  }
  target.globalAlpha = 1
}

function drawNewStops(n, project, dot, alpha, only) {
  const marks = plan.askedAt[n]
  if (!marks || alpha <= 0) return
  const points = networks[n].points
  pen.fillStyle = YELLOW
  pen.globalAlpha = alpha
  for (let i = 0; i < (only ?? marks.length); i++) {
    if (marks[i] !== at + 1) continue
    const [x, y] = project(points[2 * i], points[2 * i + 1])
    pen.fillRect(x - dot, y - dot, dot * 2, dot * 2)
  }
  pen.globalAlpha = 1
}

/** Everything that does not move during a step, drawn once. */
function drawStill() {
  const { width, height, ratio, core } = layout
  still.width = width * ratio
  still.height = height * ratio
  const target = still.getContext('2d')
  target.scale(ratio, ratio)
  const roles = at >= 1 ? plan.steps[1].roles : null
  disc(target, core, '#062561', () => {
    const dot = Math.min(4, Math.max(1.3, view.scale * core.r * 0.75))
    networks.forEach((n, i) => drawStops(target, i, onCore, roles && !roles[n.id], dot, n.linked))
  })
  target.lineWidth = 2
  target.strokeStyle = '#fff'
  target.beginPath()
  target.arc(core.x, core.y, core.r, 0, 2 * Math.PI)
  target.stroke()
  networks.forEach((n, i) => {
    const g = layout.graphs[i]
    const isOut = roles && !roles[n.id]
    disc(target, g, isOut ? '#0a357f' : '#062561', () => {
      const project = (x, y) => [g.x + (x - g.fit.x) * g.fit.scale, g.y + (y - g.fit.y) * g.fit.scale]
      drawStops(target, i, project, isOut, Math.max(1.1, Math.min(4, g.fit.scale * 0.8)))
    })
    graphButtons[i].classList.toggle('out', Boolean(isOut))
  })
}

/** The names of towns, beside their place where nothing else is written. */
function drawTowns() {
  const { core } = layout
  pen.font = '500 12px Archivo, sans-serif'
  pen.textBaseline = 'middle'
  pen.lineJoin = 'round'
  const taken = [plan.origin, plan.destination].map((end) => {
    const [x, y] = onCore(...end)
    return [x - 12, y - 12, x + 12, y + 12]
  })
  for (const [name, lat, lon] of TOWNS) {
    const [x, y] = onCore(...toCell(lat, lon))
    const { width } = pen.measureText(name)
    const box = [x + 6, x + 18, x - width - 6, x - width - 18]
      .map((left) => [left, y - 8, left + width, y + 8])
      .find(([x0, y0, x1, y1]) => [x0, x1].every((edge) => Math.hypot(edge - core.x, y - core.y) < core.r - 6)
        && taken.every((t) => x1 < t[0] || x0 > t[2] || y1 < t[1] || y0 > t[3]))
    if (!box) continue
    taken.push(box)
    pen.strokeStyle = '#062561'
    pen.lineWidth = 4
    pen.strokeText(name, box[0], y)
    pen.fillStyle = '#c9d8ff'
    pen.fillText(name, box[0], y)
  }
}

/** From the rim of the core to the rim of a graph. */
function link(i) {
  const { core } = layout
  const g = layout.graphs[i]
  const [dx, dy] = [g.x - core.x, g.y - core.y]
  const distance = Math.hypot(dx, dy)
  const [ux, uy] = [dx / distance, dy / distance]
  return [core.x + ux * core.r, core.y + uy * core.r, g.x - ux * g.r, g.y - uy * g.r]
}

function draw(now) {
  const step = plan.steps[at]
  const { ratio, core, width, height } = layout
  pen.setTransform(ratio, 0, 0, ratio, 0, 0)
  pen.clearRect(0, 0, width, height)

  // Links first, so that the circles cover their ends.
  const roles = at >= 1 ? plan.steps[1].roles : null
  const calls = step.calls ?? []
  networks.forEach((n, i) => {
    const [x0, y0, x1, y1] = link(i)
    const isActive = calls.some((c) => c.g === i)
    pen.strokeStyle = '#fff'
    pen.globalAlpha = isActive ? 0.85 : roles && !roles[n.id] ? 0.12 : 0.35
    pen.lineWidth = isActive ? 2 : 1.25
    pen.beginPath()
    pen.moveTo(x0, y0)
    pen.lineTo(x1, y1)
    pen.stroke()
  })
  pen.globalAlpha = 1
  pen.setTransform(1, 0, 0, 1, 0, 0)
  pen.drawImage(still, 0, 0)
  pen.setTransform(ratio, 0, 0, ratio, 0, 0)

  pen.save()
  pen.beginPath()
  pen.arc(core.x, core.y, core.r - 1, 0, 2 * Math.PI)
  pen.clip()
  const dot = Math.min(3, Math.max(1.1, view.scale * core.r * 0.6))
  networks.forEach((n, i) => drawNewStops(i, onCore, dot, smooth(part(now, 0, LIGHT)), n.linked))
  drawCorridor(step, now)
  drawEnds(step, now)
  drawJourney(step, now)
  drawTowns()
  pen.restore()

  networks.forEach((n, i) => {
    const g = layout.graphs[i]
    const isAsked = calls.some((c) => c.g === i)
    if (isAsked && step.kind !== 'calendar' && step.kind !== 'shapes') {
      pen.save()
      pen.beginPath()
      pen.arc(g.x, g.y, g.r, 0, 2 * Math.PI)
      pen.clip()
      const project = (x, y) => [g.x + (x - g.fit.x) * g.fit.scale, g.y + (y - g.fit.y) * g.fit.scale]
      drawNewStops(i, project, Math.max(1, Math.min(2.5, g.fit.scale * 0.6)), smooth(part(now, LIGHT + OUT * 0.8, 300)))
      pen.restore()
    }
    const isOn = isAsked && now > LIGHT + OUT * 0.8
    pen.strokeStyle = isOn || chosen === i ? YELLOW : '#fff'
    pen.globalAlpha = roles && !roles[n.id] && chosen !== i ? 0.4 : 1
    pen.lineWidth = isOn || chosen === i ? 3 : 1.5
    pen.beginPath()
    pen.arc(g.x, g.y, g.r, 0, 2 * Math.PI)
    pen.stroke()
    pen.globalAlpha = 1
  })
  for (const call of calls) drawCall(step, call, now)
}

function drawCall(step, call, now) {
  const [x0, y0, x1, y1] = link(call.g)
  const along = (t) => [x0 + (x1 - x0) * t, y0 + (y1 - y0) * t]
  const asking = part(now, LIGHT, OUT)
  if (asking > 0 && asking < 1) {
    const [x, y] = along(smooth(asking))
    pen.beginPath()
    pen.arc(x, y, 5.5, 0, 2 * Math.PI)
    pen.fillStyle = '#0b3d91'
    pen.fill()
    pen.strokeStyle = '#fff'
    pen.lineWidth = 2.5
    pen.stroke()
  }
  // One dot for the answer, and one more for every fifteen lines in it.
  const dots = Math.min(34, 1 + Math.round((call.patterns ?? call.rides ?? 0) / 15))
  const reply = LIGHT + OUT + 100
  const [nx, ny] = [-(y1 - y0), x1 - x0].map((d) => d / Math.hypot(x1 - x0, y1 - y0))
  pen.fillStyle = YELLOW
  for (let i = 0; i < dots; i++) {
    const t = part(now, reply + (i / dots) * REPLY * 0.55, REPLY * 0.45)
    if (t <= 0 || t >= 1) continue
    const [x, y] = along(1 - smooth(t))
    // The dots of a large answer spread over the width of the link.
    const aside = ((i * 7) % 5) - 2
    const spread = Math.min(1, dots / 8) * 2.6
    pen.beginPath()
    pen.arc(x + nx * aside * spread, y + ny * aside * spread, 3, 0, 2 * Math.PI)
    pen.fill()
  }
}

function drawCorridor(step, now) {
  if (step.kind !== 'choose') return
  const [ax, ay] = onCore(...plan.origin)
  const [bx, by] = onCore(...plan.destination)
  const kilometre = (cell / 111.2) * view.scale * layout.core.r
  const between = Math.hypot(bx - ax, by - ay)
  const long = (1.5 * between + 2 * kilometre) / 2
  const short = Math.sqrt(long ** 2 - (between / 2) ** 2)
  const grown = smooth(part(now, 100, 900))
  pen.beginPath()
  pen.ellipse((ax + bx) / 2, (ay + by) / 2, long * grown, short * grown, Math.atan2(by - ay, bx - ax), 0, 2 * Math.PI)
  pen.fillStyle = 'rgb(255 204 0 / 12%)'
  pen.fill()
  pen.setLineDash([6, 5])
  pen.strokeStyle = YELLOW
  pen.lineWidth = 1.5
  pen.stroke()
  pen.setLineDash([])
}

function drawEnds(step, now) {
  if (step.kind === 'streets') {
    const grown = smooth(part(now, 200, 900))
    const reach = (cell / 111.2) * view.scale * layout.core.r // 1 km
    for (const end of [plan.origin, plan.destination]) {
      const [x, y] = onCore(...end)
      pen.beginPath()
      pen.arc(x, y, Math.max(reach, 16) * grown, 0, 2 * Math.PI)
      pen.strokeStyle = YELLOW
      pen.lineWidth = 2
      pen.stroke()
    }
  }
  pen.font = '700 13px Archivo, sans-serif'
  pen.textBaseline = 'middle'
  for (const [end, name] of [[plan.origin, 'A'], [plan.destination, 'B']]) {
    const [x, y] = onCore(...end)
    pen.beginPath()
    pen.arc(x, y, 9, 0, 2 * Math.PI)
    pen.fillStyle = '#fff'
    pen.fill()
    pen.strokeStyle = '#062561'
    pen.lineWidth = 2
    pen.stroke()
    pen.fillStyle = '#062561'
    pen.textAlign = 'center'
    pen.fillText(name, x, y + 0.5)
    pen.textAlign = 'left'
  }
}

/** Follows the journey: back from the destination, then along the way. */
function drawJourney(step, now) {
  if (!['back', 'shapes', 'answer'].includes(step.kind)) return
  const legs = plan.itineraries[0].legs
  const points = legs.flatMap((leg) => {
    const own = []
    for (let i = 0; i < leg.line.length; i += 2) own.push([...onCore(leg.line[i], leg.line[i + 1]), leg.mode === 'walk'])
    return own
  })
  const isBack = step.kind === 'back'
  if (isBack) points.reverse()
  const lengths = points.map((p, i) => (i ? Math.hypot(p[0] - points[i - 1][0], p[1] - points[i - 1][1]) : 0))
  const total = lengths.reduce((a, b) => a + b, 0)
  let left = total * (step.kind === 'answer' ? 1 : smooth(part(now, isBack ? 200 : LIGHT + OUT + REPLY * 0.6, 1700)))
  if (left <= 0) return
  const path = new Path2D()
  path.moveTo(points[0][0], points[0][1])
  let tip = points[0]
  for (let i = 1; i < points.length && left > 0; i++) {
    const share = lengths[i] ? Math.min(1, left / lengths[i]) : 1
    tip = [0, 1].map((k) => points[i - 1][k] + (points[i][k] - points[i - 1][k]) * share)
    path.lineTo(tip[0], tip[1])
    left -= lengths[i]
  }
  pen.lineJoin = 'round'
  pen.lineCap = 'round'
  if (isBack) {
    pen.setLineDash([3, 8])
    pen.strokeStyle = '#fff'
    pen.lineWidth = 3
    pen.stroke(path)
    pen.setLineDash([])
  } else {
    pen.strokeStyle = '#062561'
    pen.lineWidth = 9
    pen.stroke(path)
    pen.strokeStyle = '#fff'
    pen.lineWidth = 5
    pen.stroke(path)
  }
  if (step.kind !== 'answer') return
  for (const leg of legs.filter((l) => l.mode !== 'walk')) {
    for (const [x, y] of [onCore(leg.line[0], leg.line[1]), onCore(leg.line.at(-2), leg.line.at(-1))]) {
      pen.beginPath()
      pen.arc(x, y, 5, 0, 2 * Math.PI)
      pen.fillStyle = YELLOW
      pen.fill()
      pen.strokeStyle = '#062561'
      pen.lineWidth = 2
      pen.stroke()
    }
  }
}

// ---- time -------------------------------------------------------------------

/** How long the picture of the present step moves. */
function moving() {
  const { kind, calls = [] } = plan.steps[at]
  if (kind === 'shapes') return LIGHT + OUT + REPLY + 1800
  if (calls.length) return LIGHT + OUT + REPLY + 200
  return kind === 'back' ? 2000 : 1100
}

/** And how long the step stays: long enough to read its text. */
const staying = () => Math.max(moving() + 700, 1500 + words[at].text.split(' ').length * 205)

function tick() {
  const now = performance.now() - since
  draw(calm.matches ? 1e9 : now)
  frame = 0
  if (playing && now > staying()) {
    if (at + 1 < plan.steps.length) return go(at + 1)
    setPlaying(false)
  }
  if (playing || (!calm.matches && now < moving())) frame = requestAnimationFrame(tick)
}

function go(to) {
  at = Math.max(0, Math.min(plan.steps.length - 1, to))
  since = performance.now()
  drawStill()
  tell()
  if (!frame) frame = requestAnimationFrame(tick)
}

function setPlaying(on) {
  playing = on
  find('.play').textContent = on ? 'Pause' : at + 1 === plan.steps.length ? 'Play again' : 'Play'
  if (on && !frame) frame = requestAnimationFrame(tick)
}

function redraw() {
  if (!plan) return
  measure()
  drawStill()
  if (!frame) frame = requestAnimationFrame(tick)
}

// ---- words and controls -----------------------------------------------------

function tell() {
  find('.step-title').textContent = words[at].title
  find('.step-text').textContent = words[at].text
  const done = plan.steps.slice(0, at + 1).flatMap((s) => s.calls ?? [])
  const add = (key) => done.reduce((total, c) => total + (c[key] ?? 0), 0)
  const shown = [
    ['Calls', add('calls')],
    ['Stops asked about', add('stops')],
    ['Lines received', add('patterns')],
    ['Data', size(add('bytes'))],
  ]
  find('.counters').replaceChildren(...shown.map(([name, value]) => make('div', {},
    make('dt', { textContent: name }), make('dd', { textContent: value.toLocaleString('en-GB') }))))
  for (const button of root.querySelectorAll('.track button')) {
    const step = Number(button.dataset.step)
    button.classList.toggle('past', step < at)
    if (step !== at) button.removeAttribute('aria-current')
    else {
      button.setAttribute('aria-current', 'step')
      // The track is wider than a phone. Only the track moves, not the page.
      const track = find('.track')
      track.scrollLeft = button.parentElement.offsetLeft - track.offsetLeft - track.clientWidth / 2
    }
  }
  find('.back').disabled = at === 0
  find('.forward').disabled = at + 1 === plan.steps.length
  setPlaying(playing)
  const calls = plan.steps[at].calls ?? []
  const roles = plan.steps[1].roles
  networks.forEach((n, i) => {
    const call = calls.find((c) => c.g === i)
    const unit = (value, name) => make('span', { textContent: `${value.toLocaleString('en-GB')} ${name}${value === 1 ? '' : 's'}` })
    const note = !call ? [at >= 1 && !roles[n.id] ? 'not asked' : '']
      : call.stops ? [unit(call.stops, 'stop'), ' ', unit(call.patterns ?? 0, 'line')]
        : call.rides ? [unit(call.rides, 'ride')] : ['runs today']
    graphButtons[i].querySelector('.note').replaceChildren(...note)
  })
  showDetail()
}

function showDetail() {
  const box = find('.detail')
  graphButtons.forEach((b, i) => b.setAttribute('aria-pressed', String(i === chosen)))
  if (chosen >= 0) {
    const n = networks[chosen]
    const role = plan.steps[1].roles[n.id]
    const said = plan.steps.flatMap((s, i) => (s.calls ?? []).filter((c) => c.g === chosen).map((c) => [i, s, c]))
    const does = role === 'endpoint' ? 'It has stops near the origin or the destination.'
      : role ? 'It lies between the two ends and could carry part of the way.' : 'It has nothing to do with this journey, so nobody asks it anything.'
    box.replaceChildren(
      make('h2', { textContent: n.name }),
      make('p', { textContent: `${n.where}. One process with one timetable: ${n.stops.toLocaleString('en-GB')} stops and ${n.trips.toLocaleString('en-GB')} trips. ${does}` }),
      make('ol', {}, ...said.map(([i, s, c]) => {
        const item = make('li', {}, make('strong', { textContent: `${sentence(words[i].title)} ` }), exchange(s.kind, c))
        item.classList.toggle('now', i === at)
        return item
      })),
    )
    box.hidden = false
  } else if (at + 1 === plan.steps.length) {
    const rows = rides(plan.itineraries[0], networks).map((r) => make('tr', {},
      ...[r.dep, r.frm, r.line, r.to, r.arr, r.network].map((textContent) => make('td', { textContent }))))
    const head = make('tr', {}, ...['Leaves', 'From', 'Line', 'To', 'Arrives', 'Network'].map((textContent) => make('th', { textContent })))
    const table = make('table', {}, make('thead', {}, head), make('tbody', {}, ...rows))
    box.replaceChildren(make('figure', { className: 'board' }, make('div', { className: 'table', tabIndex: 0 }, table)))
    box.hidden = false
  } else {
    box.hidden = true
  }
}

function buildTrack() {
  find('.track').replaceChildren(...words.map(({ label, title }, i) => {
    const button = make('button', { type: 'button', textContent: label, title })
    button.setAttribute('aria-label', `Step ${i + 1}: ${title}`)
    button.dataset.step = i
    button.onclick = () => {
      setPlaying(false)
      go(i)
    }
    return make('li', {}, button)
  }))
}

function zoom(factor) {
  if (!factor) view = journeyView()
  else view = { ...view, scale: Math.min(0.4, Math.max(0.002, view.scale * factor)) }
  redraw()
}

/** The map in the core can be moved with the mouse. A finger scrolls the page. */
function letDrag() {
  let from = null
  const isInside = (e) => {
    const box = canvas.getBoundingClientRect()
    return Math.hypot(e.clientX - box.left - layout.core.x, e.clientY - box.top - layout.core.y) < layout.core.r
  }
  canvas.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'touch' || !isInside(e)) return
    from = [e.clientX, e.clientY]
    canvas.setPointerCapture(e.pointerId)
  })
  canvas.addEventListener('pointermove', (e) => {
    canvas.style.cursor = from ? 'grabbing' : isInside(e) ? 'grab' : ''
    if (!from) return
    const scale = view.scale * layout.core.r
    view = { ...view, x: view.x - (e.clientX - from[0]) / scale, y: view.y - (e.clientY - from[1]) / scale }
    from = [e.clientX, e.clientY]
    redraw()
  })
  for (const end of ['pointerup', 'pointercancel']) canvas.addEventListener(end, () => (from = null))
}

// ---- start ------------------------------------------------------------------

let graphButtons = []

async function start() {
  ;({ networks, cell } = await load('networks'))
  for (const n of networks) n.box = boxOf(n.points)
  graphButtons = networks.map((n, i) => {
    const name = make('span', { className: 'graph-name', textContent: n.name })
    name.dataset.short = SHORT[n.id]
    const button = make('button', { type: 'button', className: 'graph' }, name, make('span', { className: 'note' }))
    button.onclick = () => {
      chosen = chosen === i ? -1 : i
      showDetail()
      if (!frame) frame = requestAnimationFrame(tick)
    }
    return button
  })
  // In the order in which they stand, for who goes through them with the keyboard.
  find('.graphs').append(...[...LEFT, ...RIGHT].map((id) => graphButtons[index(id)]))
  find('.journeys').append(...JOURNEYS.map(([id, title, note], i) => {
    const input = make('input', { type: 'radio', name: 'journey', value: id, checked: i === 1 })
    input.onchange = async () => {
      setPlaying(false)
      await open(id)
    }
    return make('label', {}, input, make('span', {}, title, make('small', { textContent: note })))
  }))
  find('.play').onclick = () => {
    if (!playing && at + 1 === plan.steps.length) {
      setPlaying(true)
      go(0)
    } else {
      // Go on with the text that is there instead of waiting for it again.
      if (!playing) since = Math.min(since, performance.now() - moving())
      setPlaying(!playing)
    }
  }
  find('.back').onclick = () => (setPlaying(false), go(at - 1))
  find('.forward').onclick = () => (setPlaying(false), go(at + 1))
  for (const button of root.querySelectorAll('.zoom button')) button.onclick = () => zoom(Number(button.dataset.zoom))
  root.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || chosen < 0) return
    chosen = -1
    showDetail()
    redraw()
  })
  letDrag()
  root.classList.add('ready')
  await document.fonts.ready
  // The layout needs a plan for the marks of the stops.
  plan = await load('airport')
  plan.askedAt = networks.map(() => null)
  measure()
  await open('airport')
  new ResizeObserver(() => {
    if (find('.stage').clientWidth !== layout.width) redraw()
  }).observe(find('.stage'))
  calm.addEventListener('change', redraw)
}

start()
