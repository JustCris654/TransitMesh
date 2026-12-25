// Plays a recorded plan: the core, ten timetables around it, and the data between them.
// Everything on the stage is a function of one number, the time `now` in seconds, so
// the time line can go forward and back and always shows the same picture.

const JOURNEYS = [
  { id: 'airport', label: 'Three rides', from: 'Bologna airport', to: 'Treviso' },
  { id: 'dolomites', label: 'Seven rides', from: 'Canazei', to: 'Chioggia' },
  { id: 'lagoon', label: 'One ferry', from: 'San Marco', to: 'Lido' },
]
const SHORT = {
  'actv-aut': 'Venice buses', 'mom-treviso': 'Treviso buses', trenitalia: 'Trains', 'actv-nav': 'Venice ferries', 'tt-urbano': 'Trento town',
  'tt-extra': 'Trentino', sta: 'South Tyrol', 'tper-bo': 'Bologna buses', 'tper-fe': 'Ferrara buses', 'tper-mx': 'Airport shuttle',
}
/** Around the core: an arch on a wide page (in halves of its width and in its height),
    where the largest timetable gets a long way, and a ring on a phone. */
const ARCH = [
  ['sta', -0.98, -0.02], ['trenitalia', -0.85, 0.63], ['tt-urbano', -0.58, 0.25], ['tt-extra', -0.45, 0.86], ['tper-mx', -0.15, 1],
  ['actv-nav', 0.15, 0.9], ['tper-bo', 0.5, 0.88], ['actv-aut', 0.76, 0.56], ['mom-treviso', 0.99, 0.32], ['tper-fe', 0.84, -0.05],
]
const RING = [
  ['tt-extra', 0.13, 0.15], ['trenitalia', 0.385, 0.135], ['tper-bo', 0.64, 0.12], ['actv-aut', 0.88, 0.15],
  ['sta', 0.11, 0.4], ['mom-treviso', 0.89, 0.4], ['tt-urbano', 0.11, 0.66], ['tper-fe', 0.89, 0.66],
  ['actv-nav', 0.27, 0.9], ['tper-mx', 0.73, 0.9],
]
const BALL = 4000 // bytes of an answer that one ball stands for
const SEED = 20 // lines of a timetable that one of its dots stands for
const OUT = 0.85 // seconds that a question travels
const BACK = 1.35 // seconds that a ball of an answer travels
const REST = 7
const CORE = 10 // in the place of a network, when the core is under the pointer

const root = document.getElementById('motion')
const find = (selector) => root.querySelector(selector)
const make = (tag, props = {}, ...children) => {
  const element = Object.assign(document.createElement(tag), props)
  element.append(...children)
  return element
}
const base = new URL(`${root.dataset.base}/recordings/`, location.href)
const load = (name) => fetch(new URL(`${name}.json`, base)).then((r) => r.json())

const stage = find('.motion-stage')
const canvas = find('.motion-stage canvas')
const pen = canvas.getContext('2d')
const wave = find('.motion-wave canvas')
const range = find('input')
const playButton = find('.motion-play')
const trip = find('.motion-trip')
const calm = matchMedia('(prefers-reduced-motion: reduce)')

const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v))
const smooth = (t) => { const v = clamp(t); return v * v * (3 - 2 * v) }
const mix = (a, b, t) => a + (b - a) * t
/** Goes a little past its goal and comes back: something that clicks into place. */
const click = (t) => { const v = clamp(t) - 1; return 1 + 2.7 * v * v * v + 1.7 * v * v }
/** The same number between 0 and 1 for the same input, always. */
const chance = (n) => { const v = Math.sin(n * 127.1 + 11.7) * 43758.5453; return v - Math.floor(v) }
const number = (n) => n.toLocaleString('en-GB')
const count = (n, one) => `${number(n)} ${one}${n === 1 ? '' : 's'}`
const size = (b) => (b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB` : b >= 1000 ? `${Math.round(b / 1000)} kB` : `${b} bytes`)
const sum = (list, key) => list.reduce((total, c) => total + (c[key] ?? 0), 0)

let networks
let colour = {}
let layout
let show // the plan on the stage, see `direct`
let option = 0 // which of the journeys found is drawn
let now = 0
let playing = false
let last = 0
let frame = 0
let held = -1 // the network under the pointer or with the focus
let pinned = -1
let seen = false

// ---- the script: from a recording to moments --------------------------------

/** Turns a recording into balls, stops and words that each have their time. */
function direct(plan, journey) {
  const script = { plan, journey, asks: [], balls: [], stops: networks.map(() => []), words: [], streams: networks.map(() => []) }
  const { steps } = plan
  const marks = networks.map((n) => (plan.asked[n.id] ? Array.from(plan.asked[n.id], (c) => parseInt(c, 36)) : null))
  const start = plan.origin
  const say = (at, text, more = '') => script.words.push({ at, text, more })
  const roles = steps.find((s) => s.kind === 'choose').roles
  script.takesPart = networks.map((n) => n.id in roles)

  // The stops by the step in which they were asked about, near ones first.
  const asked = steps.map(() => networks.map(() => []))
  marks.forEach((list, g) => list?.forEach((mark, i) => {
    if (!mark) return
    const x = networks[g].points[2 * i], y = networks[g].points[2 * i + 1]
    asked[mark - 1][g].push([x, y, Math.hypot(x - start[0], y - start[1])])
  }))
  asked.forEach((step) => step.forEach((list) => list.sort((a, b) => a[2] - b[2])))

  let at = 0.5
  let before = null // the exchange before this one: its lines lead to the stops of this one
  let foundAt = 0
  const ends = [] // when the answers of a step are in
  say(0, `${journey.from} to ${journey.to}`, `Leaving after ${plan.departure.slice(11)}`)

  const exchange = (index, step, { quick = false, haste = 1 } = {}) => {
    const answers = []
    let end = at
    for (const [n, call] of step.calls.entries()) {
      const calls = call.calls ?? 1
      const leave = at + (quick ? 0 : 0.05 * n)
      for (let i = 0; i < Math.min(calls, 6); i++) {
        script.asks.push({ g: call.g, at: leave + i * 0.14, out: OUT * haste, stops: (call.stops ?? 0) / calls })
      }
      const from = leave + OUT * haste + 0.12
      const long = 0.2 + 3.1 * haste * (call.bytes / 1e6) ** 0.62
      const balls = Math.max(1, Math.round(call.bytes / BALL))
      const stream = { g: call.g, from, to: from + long, end: from + long + BACK * haste, call, step, index }
      for (let i = 0; i < balls; i++) {
        const seed = script.balls.length + 1
        script.balls.push({
          g: call.g, at: from + (long * (i + 0.7 * chance(seed))) / balls, lane: (chance(seed * 3.1) + chance(seed * 7.7) - 1),
          r: balls === 1 ? clamp(1.2 + Math.sqrt(call.bytes / BALL) * 1.6, 1.4, 2.8) : 2.6, pace: haste * (0.88 + 0.24 * chance(seed * 5.3)), seed, x: 0, y: 0, has: false,
        })
        stream.first ??= script.balls.length - 1
      }
      stream.balls = balls
      script.streams[call.g].push(stream)
      answers.push(stream)
      end = Math.max(end, stream.end)
    }
    ends[index] = end
    // The stops asked about now were reached on the lines of the exchange before.
    if (before) light(before, asked[index])
    before = { answers, end }
    return { answers, end }
  }

  /** Each ball that gets to the core lights up the stops that its lines lead to. */
  const light = ({ answers, end }, reached) => reached.forEach((list, g) => {
    const stream = answers.find((s) => s.g === g)
    list.forEach(([x, y], i) => {
      if (stream) {
        const ball = script.balls[stream.first + Math.floor((i / list.length) * stream.balls)]
        if (!ball.has) Object.assign(ball, { x, y, has: true })
        script.stops[g].push({ x, y, at: ball.at + BACK * ball.pace + 0.25 * chance(i) })
      } else {
        script.stops[g].push({ x, y, at: end - 0.5 + 0.6 * (i / list.length) })
      }
    })
  })

  const rounds = steps.filter((s) => s.kind === 'round')
  steps.forEach((step, i) => {
    const calls = step.calls ?? []
    const active = calls.filter((c) => c.patterns)
    const numbers = `${count(calls.length, 'timetable')}, ${count(sum(calls, 'stops'), 'stop')}`
    if (step.kind === 'streets') {
      asked[steps.findIndex((s) => s.kind === 'round')].forEach((list, g) => list.forEach(([x, y], n) => script.stops[g].push({ x, y, at: 0.9 + 0.5 * (n / list.length) })))
      at = 1.8
    } else if (step.kind === 'round') {
      const quick = step.k > 2 && sum(calls, 'bytes') < 1e5
      if (step.k === 1) say(at - 0.1, 'Which lines leave near the start?', numbers)
      else if (foundAt || quick) {
        if (!script.doubt) say(at, foundAt ? 'Is there anything faster?' : 'Any more lines?', numbers)
        script.doubt = true
      } else if (!quick) say(at, step.k === 2 ? 'And at the stops they reach?' : `And from ${count(sum(calls, 'stops'), 'new stop')}?`, step.k === 2 ? numbers : `${count(calls.length, 'timetable')} at the same time`)
      const { end } = exchange(i, step, { quick, haste: foundAt || step.k > 3 ? 0.75 : 1 })
      const answered = Math.min(...before.answers.map((a) => a.from))
      if (step.k > 1 && !quick && !foundAt) say(answered + 0.5, `${count(sum(active, 'patterns'), 'line')} come back`, `${size(sum(calls, 'bytes'))} of timetable`)
      at = end + (quick ? -1.1 : -0.1)
      if (step.found && !foundAt) {
        foundAt = end
        script.found = step.found
        say(end, `${journey.to} is reached, at ${step.found}`, 'The core has a journey. It goes on looking')
        at = end + 1.5
      }
      if (step === rounds.at(-1)) at = end + 0.2
    } else if (step.kind === 'more') {
      say(at, 'Not there yet. What runs later today?', `Timetables until ${step.until}`)
      at = exchange(i, step).end + 0.05
      say(before.answers[0].from + 0.6, `${count(sum(active, 'patterns'), 'line')} come back`, `${size(sum(calls, 'bytes'))} of timetable`)
    } else if (step.kind === 'again') {
      say(at, 'The same search, with more hours', numbers)
      const { end } = exchange(i, step)
      foundAt = end
      script.found = step.found
      say(end, `${journey.to} is reached, at ${step.found}`, 'The core has a journey')
      at = end + 1.6
    } else if (step.kind === 'back') {
      say(at, 'How late can one leave for that?', 'The search again, backwards, from the arrival')
      script.back = at + 0.3
      at += 2.6
    } else if (step.kind === 'later') {
      say(at, 'And who leaves later?', calls.length ? numbers : 'The core has all the lines it needs')
      const from = at
      at = calls.length ? exchange(i, step, { quick: true, haste: 0.8 }).end + 0.1 : at + 1.8
      script.later = [from + 0.6, at]
    } else if (step.kind === 'shapes') {
      say(at, 'The exact way of each ride, please', count(calls.length, 'timetable'))
      at = exchange(i, step, { quick: true, haste: 0.8 }).end
    }
  })
  script.end = at + 0.4
  say(script.end - 0.4, null, null)
  script.length = script.end + 1.2
  script.asks.sort((a, b) => a.at - b.at)
  script.balls.sort((a, b) => a.at - b.at)

  // Balls whose lines lead nowhere new go to a stop that the core knows already.
  const known = networks.map((n, g) => script.stops[g].filter((s) => s.at < script.end))
  for (const ball of script.balls) {
    if (ball.has) continue
    const stop = known[ball.g][Math.floor(chance(ball.seed * 9.1) * known[ball.g].length)]
    if (stop) Object.assign(ball, { x: stop.x, y: stop.y })
    else Object.assign(ball, { x: start[0], y: start[1] })
  }

  // A ride is known when the graph has answered about the stop where it begins.
  script.journeys = plan.itineraries.map((itinerary, n) => {
    const legs = itinerary.legs
    const rides = legs.filter((l) => l.mode !== 'walk')
    let least = 0
    rides.forEach((ride, r) => {
      ride.known = script.later[0] + ((script.later[1] - script.later[0]) * (r + 0.5)) / rides.length
      if (n) return
      const { points } = networks[ride.g]
      let best = Infinity, step = 0
      for (let i = 0; i < points.length; i += 2) {
        const far = Math.hypot(points[i] - ride.line[0], points[i + 1] - ride.line[1])
        const mark = marks[ride.g][i / 2]
        if (mark && (far < best - 0.4 || (far < 1.2 && mark - 1 < step))) { best = Math.min(best, far); step = mark - 1 }
      }
      const more = steps.findIndex((s) => s.kind === 'more')
      if (more > 0 && ride.dep > steps[more].from) step = Math.max(step, more)
      least = Math.max(least + 0.45, ends[step] ?? foundAt)
      ride.known = least
    })
    return { ...itinerary, rides }
  })
  // All rides of the first journey are there when the core says that it arrived.
  const first = script.journeys[0].rides
  first.forEach((ride, i) => { ride.known = Math.min(ride.known - 0.25, foundAt - 0.4 * (first.length - 1 - i)) })
  script.foundAt = foundAt
  return script
}

// ---- the journey as a line with stops ---------------------------------------

function tidy(name) {
  const plain = name.replace(/["“”]/g, '').replace(/\s+/g, ' ')
  return /[a-z]{2}/.test(plain) ? plain : plain.toLowerCase().replace(/(^|[\s.'-])(\p{L})/gu, (_, a, b) => a + b.toUpperCase()).replace(/C\.Le/, 'Centrale').replace(/S\.L/, 'S. L')
}
const minutes = (a, b) => (Number(b.slice(0, 2)) - Number(a.slice(0, 2))) * 60 + Number(b.slice(3)) - Number(a.slice(3))

let parts = { stops: [], ways: [] }
function buildTrip() {
  describe()
  const { journey } = show
  const { rides, legs, dep, arr } = show.journeys[option]
  const stops = [{ name: journey.from, times: [dep], kind: 'end first' }]
  const ways = [{ walk: true, weight: 1.05 }]
  rides.forEach((ride, i) => {
    stops.push({ name: tidy(ride.frm), times: i ? [rides[i - 1].arr, ride.dep] : [ride.dep], kind: i ? 'change' : '' })
    ways.push({ ride, weight: 1 + Math.sqrt(minutes(ride.dep, ride.arr)) / 14 })
  })
  stops.push({ name: tidy(rides.at(-1).to), times: [rides.at(-1).arr], kind: '' })
  ways.push({ walk: true, weight: 1.05 })
  stops.push({ name: journey.to, times: [arr], kind: 'end last' })

  const { width, narrow } = layout
  const crowded = !narrow && width / stops.length < 90
  trip.classList.toggle('crowded', crowded)
  if (crowded) ways[0].weight = ways.at(-1).weight = 1.5
  const total = sum(ways, 'weight')
  let place = 0
  parts = { stops: [], ways: [] }
  trip.replaceChildren()
  const put = (element, a, b) => {
    element.style.setProperty('--a', a / total)
    if (b !== undefined) element.style.setProperty('--b', b / total)
    trip.append(element)
  }
  const places = [0]
  for (const way of ways) {
    const line = make('i')
    const element = make('li', { className: way.walk ? 'way walk' : 'way' }, line)
    if (way.ride) {
      const badge = make('b', { textContent: way.ride.route })
      element.style.setProperty('--c', `var(--m-${networks[way.ride.g].id})`)
      element.style.setProperty('--on', `var(--m-on-${networks[way.ride.g].id}, var(--m-paper))`)
      element.append(badge)
      element.addEventListener('pointerenter', () => hold(way.ride.g))
      element.addEventListener('pointerleave', () => hold(-1))
      way.badge = badge
    } else element.setAttribute('aria-hidden', 'true')
    put(element, place, place + way.weight)
    place += way.weight
    places.push(place)
    parts.ways.push({ ...way, line, p: -1 })
  }
  stops.forEach((stop, i) => {
    const dot = make('i')
    const at = make('span', { className: 'at' }, ...stop.times.map(() => make('span')))
    const name = make('span', { className: 'name', textContent: stop.name })
    const element = make('li', { className: `stop ${stop.kind}` }, dot, at, name)
    const gap = (n) => (Math.abs(places[i] - places[n]) / total) * width
    // Half of the room to each side, or what the name of an end leaves. An end
    // leaves its neighbour at least half of 64 pixels, and goes on a second line.
    const isEnd = !i || i === stops.length - 1
    const ending = (n) => Math.min(stops[n].name.length * 7.4, Math.max(64, gap(n) - 40))
    const half = (n) => (n < 0 || n >= stops.length ? 99 : n && n < stops.length - 1 ? gap(n) / 2 - 3 : gap(n) - ending(n))
    const room = isEnd ? gap(i ? i - 1 : 1) - 40 : 2 * Math.min(half(i - 1), half(i + 1))
    element.style.setProperty('--room', `${clamp(room, 64, 150)}px`)
    put(element, places[i])
    parts.stops.push({ ...stop, dot, spans: [...at.children], name, texts: stop.times.map(() => ''), a: places[i] / total, s: -1 })
  })
  trip.style.setProperty('--tall', `${Math.round(total * 33)}px`)
}

/** A time turns up like on a departure board: the digits tumble, then stand. */
function digits(text, from, at) {
  if (at < from) return ''
  if (at >= from + 0.5) return text
  return text.replace(/\d/g, (d, i) => (at > from + 0.18 + i * 0.07 ? d : Math.floor(chance(Math.floor(at * 22) + i * 13) * 10)))
}

function drawTrip() {
  const journey = show.journeys[option]
  const { rides } = journey
  const { ways, stops } = parts
  const firstWalk = 1.1
  const arrived = option ? rides.at(-1).known + 0.5 : show.foundAt
  const begun = (i) => (i === 0 ? firstWalk : i > rides.length ? arrived - 0.1 : rides[i - 1].known)
  ways.forEach((way, i) => {
    const p = smooth((now - begun(i)) / 0.55)
    if (p !== way.p) {
      way.p = p
      way.line.style.setProperty('--p', p)
      way.badge?.style.setProperty('--s', click((now - begun(i) - 0.25) / 0.4))
    }
  })
  const lock = option ? arrived : show.back
  stops.forEach((stop, i) => {
    const isEnd = i === 0 || i === stops.length - 1
    const at = i === 0 ? 0.3 : i === stops.length - 1 ? arrived + 0.1 : i === 1 ? firstWalk + 0.4 : begun(i - 1) + 0.4
    const s = isEnd ? (now >= at ? 1 + 0.35 * (1 - clamp((now - at) / 0.4)) : 0.8) : click((now - at) / 0.4)
    if (s !== stop.s) {
      stop.s = s
      stop.dot.style.setProperty('--s', now < at && !isEnd ? 0 : s)
      stop.dot.parentNode.classList.toggle('dim', now < at)
      stop.name.style.setProperty('--o', isEnd ? 1 : clamp((now - at) / 0.4))
    }
    stop.spans.forEach((span, n) => {
      // The arrival is what the search finds first. The rest comes from the way back.
      const from = i === stops.length - 1 ? arrived + 0.1 : lock + (1 - stop.a) * 1.1 - n * 0.1
      const text = digits(stop.times[n], from, now)
      if (text !== stop.texts[n]) span.textContent = stop.texts[n] = text
    })
  })
}

// ---- words ------------------------------------------------------------------

const sayLine = find('.say')
const moreLine = find('.more')
let told = ''
function drawWords() {
  const g = held >= 0 ? held : pinned
  let word = show.words[0]
  for (const w of show.words) if (w.at <= now) word = w
  const key = g === CORE ? 'core' : g >= 0 ? `g${g}` : word.text === null ? `end${option}` : `w${word.at}`
  if (key === told) return
  told = key
  if (g === CORE) {
    sayLine.textContent = 'The streets and the search'
    moreLine.textContent = 'The core holds no timetable. It asks.'
  } else if (g >= 0) {
    const n = networks[g]
    const calls = show.streams[g].map((s) => s.call)
    sayLine.textContent = n.name
    const whole = layout.narrow ? '' : `${number(n.stops)} stops, ${number(n.trips)} trips. `
    moreLine.textContent = whole + (!calls.length ? 'It cannot help here, so nobody asks it.' : `Asked about ${count(sum(calls, 'stops'), 'stop')}, it sent ${count(sum(calls, 'patterns'), 'line')}: ${size(sum(calls, 'bytes'))}.`)
  } else if (word.text === null) {
    const j = show.journeys[option]
    sayLine.textContent = `Leave at ${j.dep}, be there at ${j.arr}`
    moreLine.replaceChildren(layout.narrow ? '' : 'Found:', ...show.journeys.map((o, i) => {
      const button = make('button', { type: 'button', textContent: `${o.dep} to ${o.arr}` })
      button.setAttribute('aria-pressed', i === option)
      button.addEventListener('click', () => { option = i; buildTrip(); told = ''; paint(); moreLine.children[i].focus() })
      return button
    }))
  } else {
    sayLine.textContent = word.text
    moreLine.textContent = word.more
  }
}

// ---- the stage --------------------------------------------------------------

/** The network that stands out, or -1. */
const focused = () => { const g = held >= 0 ? held : pinned; return g === CORE ? -1 : g }
const index = (id) => networks.findIndex((n) => n.id === id)

function measure() {
  const width = root.clientWidth
  const narrow = width < 680
  root.classList.toggle('narrow', narrow)
  const around = narrow ? 0 : root.offsetTop + 380
  const height = narrow ? Math.round(clamp(width * 1.14, 390, 520)) : clamp(innerHeight - around, 430, 640)
  stage.style.height = `${height}px`
  const ratio = Math.min(devicePixelRatio || 1, 2)
  canvas.width = Math.round(width * ratio)
  canvas.height = Math.round(height * ratio)
  layout = { width, height, narrow, ratio, graphs: [] }
  const R = narrow ? width * 0.215 : clamp(height * 0.262, 100, 160)
  layout.core = narrow ? { x: width / 2, y: height * 0.515, r: R } : { x: width / 2, y: height - R - 34, r: R }
  const grain = narrow ? 1.95 : clamp(height / 165, 2.7, 3.5)
  const put = (id, x, y) => {
    const g = index(id)
    const seeds = Math.max(1, Math.round(networks[g].patterns / SEED))
    layout.graphs[g] = { x, y, seeds, grain, r: Math.max(5, grain * Math.sqrt(seeds) + 2) }
  }
  if (narrow) for (const [id, x, y] of RING) put(id, x * width, y * height + 6)
  else {
    const rx = Math.min(width / 2 - 52, 640), top = 52
    for (const [id, x, y] of ARCH) put(id, layout.core.x + x * rx, layout.core.y - y * (layout.core.y - top))
  }
  const { core } = layout
  Object.assign(buttons[CORE].style, { left: `${core.x}px`, top: `${core.y - R}px`, width: `${2 * R}px`, height: `${2 * R}px` })
  layout.graphs.forEach((g, i) => {
    g.angle = Math.atan2(g.y - core.y, g.x - core.x)
    g.px = core.x + Math.cos(g.angle) * core.r
    g.py = core.y + Math.sin(g.angle) * core.r
    // The link leaves downwards and meets the core straight on.
    const far = Math.hypot(g.x - g.px, g.y - g.py)
    g.far = far
    g.cx = g.px + Math.cos(g.angle) * far * 0.5 + (narrow ? 0 : (g.x - core.x) * 0.03)
    g.cy = g.py + Math.sin(g.angle) * far * 0.5 - (narrow ? 0 : far * 0.13 * Math.abs(Math.cos(g.angle)))
    const button = buttons[i]
    const line = narrow ? 15 : 18
    button.style.left = `${g.x}px`
    // The names stand outside, where no link goes.
    const isBelow = narrow && g.y > core.y + R
    button.classList.toggle('below', isBelow)
    button.style.top = `${g.y - g.r - (isBelow ? 6 : line + 5)}px`
    button.style.height = `${2 * g.r + line + 11}px`
  })
}

/** From the cells of the recording to the inside of the core. */
function frameMap() {
  const box = [Infinity, Infinity, -Infinity, -Infinity]
  for (const it of show.journeys) for (const leg of it.legs) leg.line.forEach((v, i) => {
    box[i % 2] = Math.min(box[i % 2], v)
    box[2 + (i % 2)] = Math.max(box[2 + (i % 2)], v)
  })
  const { r } = layout.core
  const scale = (1.42 * r) / Math.max(7, Math.hypot(box[2] - box[0], box[3] - box[1]))
  const mx = (box[0] + box[2]) / 2, my = (box[1] + box[3]) / 2
  const map = { scale, x: (x) => (x - mx) * scale, y: (y) => (y - my) * scale, layers: [], ghost: null, grain: clamp(scale * 0.22, 1.5, 3.2) }
  show.map = map

  // Stops of one network that fall on the same pixel are one dot. At a large scale
  // the cells of the recording would make a grid, so the dots move a little in theirs.
  const jitter = scale > 2.5 ? 0.9 : 0
  const spot = (x, y, i) => [map.x(x + jitter * (chance(i) - 0.5)), map.y(y + jitter * (chance(i * 1.7) - 0.5))]
  const dots = (list) => {
    const used = new Set(), out = []
    list.forEach((stop, i) => {
      const [x, y] = spot(stop.x, stop.y, i)
      if (Math.hypot(x, y) > r - 5) return
      const key = Math.round(x * 1.1) * 4096 + Math.round(y * 1.1)
      if (used.has(key)) return
      used.add(key)
      out.push({ x, y, at: stop.at })
    })
    return out
  }
  map.dots = show.stops.map((list) => dots([...list].sort((a, b) => a.at - b.at)))
  const side = Math.ceil(2 * r * layout.ratio)
  const sheet = () => { const c = make('canvas', { width: side, height: side }); const p = c.getContext('2d'); p.setTransform(layout.ratio, 0, 0, layout.ratio, side / 2, side / 2); return { c, p } }
  map.ghost = sheet()
  map.ghost.p.fillStyle = colour.ghost
  networks.forEach((n) => {
    const all = []
    for (let i = 0; i < n.points.length; i += 2) all.push({ x: n.points[i], y: n.points[i + 1] })
    for (const d of dots(all)) map.ghost.p.fillRect(d.x - map.grain / 3, d.y - map.grain / 3, map.grain / 1.5, map.grain / 1.5)
  })
  map.layers = networks.map((_, g) => ({ ...sheet(), done: 0, colour: colour[g] }))
  for (const ball of show.balls) [ball.tx, ball.ty] = inside(map.x(ball.x), map.y(ball.y), r)
  for (const it of show.journeys) for (const leg of it.legs) {
    leg.path = []
    let long = 0
    for (let i = 0; i < leg.line.length; i += 2) {
      const x = map.x(leg.line[i]), y = map.y(leg.line[i + 1])
      if (i) long += Math.hypot(x - leg.path.at(-1)[0], y - leg.path.at(-1)[1])
      leg.path.push([x, y, long])
    }
  }
}
const inside = (x, y, r) => { const far = Math.hypot(x, y), most = r - 7; return far > most ? [(x * most) / far, (y * most) / far] : [x, y] }

function readColours() {
  const probe = make('i')
  root.append(probe)
  const read = (name) => { probe.style.color = `var(--m-${name})`; return getComputedStyle(probe).color }
  colour = { paper: read('paper'), core: read('core'), ink: read('ink'), quiet: read('quiet'), rule: read('rule'), ghost: read('ghost') }
  networks.forEach((n, i) => { colour[i] = read(n.id) })
  probe.remove()
}

const dot = (x, y, r) => { pen.beginPath(); pen.arc(x, y, r, 0, 7); pen.fill() }

/** A place on the link of `g`: 0 at the timetable, 1 at the edge of the core. */
function onLink(g, u, x = g.x, y = g.y) {
  const v = 1 - u
  return [v * v * x + 2 * v * u * g.cx + u * u * g.px, v * v * y + 2 * v * u * g.cy + u * u * g.py]
}

function draw() {
  const { width, height, ratio, core, graphs, narrow } = layout
  const focus = focused()
  const lit = (g) => (focus < 0 || focus === g ? 1 : 0.16)
  pen.setTransform(ratio, 0, 0, ratio, 0, 0)
  pen.clearRect(0, 0, width, height)
  const done = smooth((now - show.end + 0.4) / 0.9) // the end: the data goes quiet, the journey stays

  // Links.
  const busy = networks.map((_, g) => show.streams[g].reduce((most, s) => Math.max(most, clamp((now - s.from + 0.1) / 0.3) * clamp((s.end + 0.3 - now) / 0.5)), 0))
  pen.lineCap = 'round'
  graphs.forEach((g, i) => {
    const on = show.takesPart[i]
    pen.beginPath()
    const from = Math.min(0.5, (g.r + 6) / g.far / 1.05)
    pen.moveTo(...onLink(g, from))
    pen.quadraticCurveTo(mix(g.cx, g.px, from), mix(g.cy, g.py, from), g.px, g.py)
    pen.globalAlpha = lit(i) * (on ? 1 : 0.55)
    pen.strokeStyle = colour.rule
    pen.lineWidth = 1.25
    pen.setLineDash(on ? [] : [2, 6])
    pen.stroke()
    pen.setLineDash([])
    if (busy[i] > 0) {
      pen.globalAlpha = lit(i) * busy[i] * 0.55
      pen.strokeStyle = colour[i]
      pen.lineWidth = 1.5
      pen.stroke()
    }
  })

  // Timetables: one dot for every twenty lines. Those that the core has got are lit.
  graphs.forEach((g, i) => {
    let got = 0, wake = 9
    for (const s of show.streams[i]) got += (s.call.patterns ?? 0) * clamp((now - s.from) / (s.to - s.from))
    for (const a of show.asks) if (a.g === i && now >= a.at + a.out) wake = Math.min(wake, now - a.at - a.out)
    const share = Math.ceil(got / SEED - 0.001)
    const turn = now * 0.05 * (i % 2 ? 1 : -1)
    const on = show.takesPart[i]
    const front = wake * 130
    pen.fillStyle = on ? colour[i] : colour.ghost
    const bead = g.grain * 0.58
    for (let k = 0; k < g.seeds; k++) {
      const far = g.seeds === 1 ? 0 : g.grain * Math.sqrt(k + 0.5)
      const angle = k * 2.399963 + turn
      const near = clamp(1 - Math.abs(front - far) / 14)
      const isLit = k < share
      pen.globalAlpha = lit(i) * (isLit ? 1 : on ? 0.4 + 0.6 * near : 0.9)
      dot(g.x + Math.cos(angle) * far, g.y + Math.sin(angle) * far, (g.seeds === 1 ? 4 : bead) * (1 + 0.45 * near + (isLit ? 0.12 : 0)))
    }
  })

  // The balls that are on their way, and how hard they push at the edge of the core.
  const push = networks.map(() => 0)
  const flying = []
  const time = show.still ?? now
  for (const ball of show.balls) {
    if (ball.at > time) break
    const age = (time - ball.at) / (BACK * ball.pace)
    if (age >= 1) continue
    const g = graphs[ball.g]
    const cross = 0.68
    let x, y, r = ball.r * (narrow ? 0.82 : 1.08)
    if (age < cross) {
      const u = age / cross
      const eased = u * (0.45 + 0.55 * u)
      const home = Math.sqrt(chance(ball.seed * 2.3)) * g.r * 0.75
      const turn = chance(ball.seed * 4.9) * 6.283;
      [x, y] = onLink(g, eased, g.x + Math.cos(turn) * home, g.y + Math.sin(turn) * home)
      const wide = ball.lane * Math.sin(Math.PI * u) ** 0.8 * (narrow ? 9 : 15) + ball.lane * 7 * u
      x += -Math.sin(g.angle) * wide
      y += Math.cos(g.angle) * wide
      r *= clamp(u * 6, 0.3, 1)
    } else {
      const u = (age - cross) / (1 - cross)
      const slow = 1 - (1 - u) ** 2
      const sx = g.px - Math.sin(g.angle) * ball.lane * 7, sy = g.py + Math.cos(g.angle) * ball.lane * 7
      const mx = core.x + Math.cos(g.angle) * core.r * 0.55, my = core.y + Math.sin(g.angle) * core.r * 0.55
      const v = 1 - slow
      x = v * v * sx + 2 * v * slow * mx + slow * slow * (core.x + ball.tx)
      y = v * v * sy + 2 * v * slow * my + slow * slow * (core.y + ball.ty)
      r *= mix(1, 0.6, u)
    }
    push[ball.g] += Math.exp(-(((age - cross) / 0.07) ** 2)) * 1.5
    flying.push(ball.g, x, y, r)
  }
  for (const ask of show.asks) push[ask.g] += 5 * Math.exp(-(((time - ask.at - 0.08) / 0.11) ** 2))

  // The core, with its map inside.
  traceSkin(push)
  pen.globalAlpha = 1
  pen.fillStyle = colour.core
  pen.fill()
  drawMap(focus, done)
  pen.globalAlpha = 1
  pen.strokeStyle = colour.ink
  pen.lineWidth = narrow ? 2 : 2.5
  traceSkin(push)
  pen.stroke()

  for (let k = 0; k < flying.length; k += 4) {
    pen.globalAlpha = lit(flying[k])
    pen.fillStyle = colour[flying[k]]
    dot(flying[k + 1], flying[k + 2], flying[k + 3])
  }
  // Questions, in ink because they are the core's.
  pen.fillStyle = colour.ink
  for (const ask of show.asks) {
    const u = (time - ask.at) / ask.out
    if (u < 0 || u > 1) continue
    const g = graphs[ask.g]
    const eased = smooth(u) * 0.6 + u * 0.4
    pen.globalAlpha = lit(ask.g)
    pen.strokeStyle = colour.ink
    pen.lineWidth = 2
    pen.beginPath()
    for (let n = 0; n <= 6; n++) {
      const [x, y] = onLink(g, 1 - Math.max(0, eased - 0.16 * (1 - u) * (n / 6)))
      n ? pen.lineTo(x, y) : pen.moveTo(x, y)
    }
    pen.stroke()
    const [x, y] = onLink(g, 1 - eased)
    dot(x, y, (narrow ? 3 : 4) + Math.sqrt(ask.stops) * (narrow ? 0.05 : 0.075))
  }
  pen.globalAlpha = 1
}

/** The edge of the core: a skin that gives way where data comes in. */
function traceSkin(push) {
  const steps = 120
  const { core, graphs } = layout
  pen.beginPath()
  for (let k = 0; k <= steps; k++) {
    const angle = (k / steps) * Math.PI * 2
    let r = core.r + 1.1 * Math.sin(angle * 3 + now * 0.9) + 0.9 * Math.sin(angle * 5 - now * 1.3)
    for (let i = 0; i < 10; i++) {
      if (push[i] < 0.05) continue
      const away = Math.abs(((angle - graphs[i].angle + 9.4248) % 6.2832) - 3.1416)
      if (away < 0.6) r += Math.min(11, push[i]) * Math.exp(-((away / 0.19) ** 2)) - Math.min(3, push[i] * 0.3) * Math.exp(-(((away - 0.33) / 0.12) ** 2))
    }
    const x = core.x + Math.cos(angle) * r, y = core.y + Math.sin(angle) * r
    k ? pen.lineTo(x, y) : pen.moveTo(x, y)
  }
}

/** Inside the core: the stops as the search gets to them, and the journey over them. */
function drawMap(focus, done) {
  const { core, ratio, narrow } = layout
  const { map } = show
  const half = map.ghost.c.width / ratio / 2
  const paste = (sheet) => pen.drawImage(sheet.c, core.x - half, core.y - half, 2 * half, 2 * half)
  pen.globalAlpha = 1
  paste(map.ghost)
  map.dots.forEach((dots, g) => {
    const layer = map.layers[g]
    const settled = now - 0.5
    if (layer.done && dots[layer.done - 1].at > settled) {
      layer.p.clearRect(-half, -half, 2 * half, 2 * half)
      layer.done = 0
    }
    layer.p.fillStyle = colour[g]
    while (layer.done < dots.length && dots[layer.done].at <= settled) {
      const d = dots[layer.done++]
      layer.p.fillRect(d.x - map.grain / 2, d.y - map.grain / 2, map.grain, map.grain)
    }
    const alpha = focus >= 0 ? (focus === g ? 1 : 0.08) : mix(0.85, 0.32, done)
    pen.globalAlpha = alpha
    paste(layer)
    pen.fillStyle = colour[g]
    for (let i = layer.done; i < dots.length && dots[i].at <= now; i++) {
      const s = map.grain + 2.2 * (1 - (now - dots[i].at) / 0.5)
      pen.fillRect(core.x + dots[i].x - s / 2, core.y + dots[i].y - s / 2, s, s)
    }
  })

  const journey = show.journeys[option]
  const { rides } = journey
  pen.lineJoin = 'round'
  pen.globalAlpha = focus >= 0 ? 0.25 : 1
  let ride = -1
  const arrived = option ? rides.at(-1).known + 0.5 : show.foundAt
  const trace = (path, p) => {
    const until = path.at(-1)[2] * p
    pen.beginPath()
    path.forEach(([x, y, far], i) => {
      if (!i) return pen.moveTo(core.x + x, core.y + y)
      const [ax, ay, was] = path[i - 1]
      if (was > until) return
      const t = far > until ? (until - was) / (far - was || 1) : 1
      pen.lineTo(core.x + mix(ax, x, t), core.y + mix(ay, y, t))
    })
  }
  for (const pass of [0, 1]) {
    ride = -1
    for (const leg of journey.legs) {
      if (leg.mode === 'walk') continue
      ride++
      const p = smooth((now - rides[ride].known) / 0.7)
      if (!p) continue
      trace(leg.path, p)
      const thick = (narrow ? 2.5 : 3) + (narrow ? 1 : 1.5) * done
      pen.strokeStyle = pass ? colour[leg.g] : colour.core
      pen.globalAlpha = focus >= 0 && focus !== leg.g ? 0.2 : 1
      pen.lineWidth = pass ? thick : thick + 4
      pen.stroke()
    }
  }
  pen.globalAlpha = focus >= 0 ? 0.4 : 1
  const mark = (x, y, r, on) => {
    pen.fillStyle = on ? colour.ink : colour.quiet
    dot(core.x + x, core.y + y, r + 2)
    pen.fillStyle = colour.core
    dot(core.x + x, core.y + y, r)
  }
  journey.legs.forEach((leg) => {
    if (leg.mode === 'walk' || leg === rides.at(-1) || now < leg.known + 0.6) return
    mark(leg.path.at(-1)[0], leg.path.at(-1)[1], 1.4, true)
  })
  const a = [map.x(show.plan.origin[0]), map.y(show.plan.origin[1])]
  const b = [map.x(show.plan.destination[0]), map.y(show.plan.destination[1])]
  const ring = (t) => (t > 0 && t < 1 ? 1 + 1.4 * Math.sin(Math.PI * t) : 1)
  mark(...a, 3.2 * ring((now - 0.3) / 0.5), true)
  mark(...b, 3.2 * ring((now - (now > arrived - 0.2 ? arrived : 0.6)) / 0.5), true)
  // The names, until the first answers cover them and once more at the end.
  const said = Math.max(clamp((now - 0.4) / 0.4) * clamp((show.asks[0].at + 1.6 - now) / 0.5), done)
  if (said > 0) {
    pen.globalAlpha = said * (focus >= 0 ? 0.2 : 1)
    pen.font = `650 ${narrow ? 11 : 13}px ${getComputedStyle(root).fontFamily}`
    pen.lineWidth = 4
    pen.strokeStyle = colour.core
    pen.fillStyle = colour.ink
    for (const [p, name, side] of [[a, show.journey.from, a[1] > b[1] ? 1 : -1], [b, show.journey.to, a[1] > b[1] ? -1 : 1]]) {
      pen.textAlign = 'center'
      // Beside the place, and never over the edge of the core.
      const dy = p[1] + (side > 0 ? 19 : -11)
      const most = Math.max(0, Math.sqrt(Math.max(0, core.r ** 2 - (Math.abs(dy - 4) + 4) ** 2)) - pen.measureText(name).width / 2 - 7)
      const x = core.x + clamp(p[0], -most, most), y = core.y + dy
      pen.strokeText(name, x, y)
      pen.fillText(name, x, y)
    }
  }
}

// ---- the time line: how much data arrives when, in the colours of the networks

let pulse = null
function buildPulse() {
  const width = wave.clientWidth, height = 48, ratio = Math.min(devicePixelRatio || 1, 2)
  wave.width = width * ratio
  wave.height = height * ratio
  const bins = Math.floor(width / 4)
  const table = networks.map(() => new Float32Array(bins))
  for (const ball of show.balls) {
    const at = ((ball.at + BACK * 0.68) / show.length) * bins
    for (let k = -3; k <= 3; k++) {
      const b = Math.floor(at) + k
      if (b >= 0 && b < bins) table[ball.g][b] += Math.exp(-((b + 0.5 - at) ** 2) / 1.6) * ball.r
    }
  }
  const total = (b) => table.reduce((all, row) => all + row[b], 0)
  let most = 1
  for (let b = 0; b < bins; b++) most = Math.max(most, total(b))
  const paintInto = () => {
    const c = make('canvas', { width: wave.width, height: wave.height })
    const p = c.getContext('2d')
    p.scale(ratio, ratio)
    for (let b = 0; b < bins; b++) {
      const all = total(b)
      const tall = all ? 3 + (height - 9) * Math.sqrt(all / most) : 0
      let y = height / 2 - tall / 2
      table.forEach((row, g) => {
        const h = (row[b] / (all || 1)) * tall
        p.fillStyle = colour[g]
        p.fillRect(b * 4, y, 3, h)
        y += h
      })
    }
    return c
  }
  pulse = { c: paintInto(), ratio, width, height }
  range.max = show.length.toFixed(2)
}
function drawPulse() {
  const p = wave.getContext('2d')
  const x = Math.round(clamp(now / show.length) * wave.width)
  p.clearRect(0, 0, wave.width, wave.height)
  p.fillStyle = colour.rule
  p.fillRect(0, wave.height / 2 - 0.5 * pulse.ratio, wave.width, pulse.ratio)
  p.globalAlpha = 0.28
  p.drawImage(pulse.c, 0, 0)
  p.globalAlpha = 1
  p.clearRect(0, 0, x, wave.height)
  p.fillStyle = colour.ink
  p.fillRect(0, wave.height / 2 - 0.75 * pulse.ratio, x, 1.5 * pulse.ratio)
  if (x > 0) p.drawImage(pulse.c, 0, 0, x, wave.height, 0, 0, x, wave.height)
}

// ---- running ----------------------------------------------------------------

function paint() {
  draw()
  drawTrip()
  drawWords()
  drawPulse()
  range.value = Math.min(now, show.length)
  const isBusy = networks.map((_, g) => show.streams[g].some((s) => now > s.from - 0.1 && now < s.end))
  const focus = focused()
  trip.classList.toggle('done', now > show.end)
  buttons.forEach((b, g) => {
    if (g === CORE) return
    b.classList.toggle('away', focus >= 0 && focus !== g)
    b.classList.toggle('busy', isBusy[g])
    b.classList.toggle('on', focus === g)
    b.classList.toggle('out', !show.takesPart[g])
  })
}

function tick(time) {
  frame = 0
  const passed = Math.min(0.05, (time - last) / 1000)
  last = time
  now += passed
  if (now > show.length + REST) { now = 0; if (option) { option = 0; buildTrip() } }
  // The end fades away before the next beginning.
  const fade = Math.min(clamp((show.length + REST - now) / 0.5), clamp(now / 0.4))
  stage.style.opacity = trip.style.opacity = fade
  paint()
  run()
}
function run() {
  if (!playing || !seen || document.hidden || frame) return
  frame = requestAnimationFrame(tick)
}
function start() { last = performance.now(); run() }
function play(on) {
  playing = on
  playButton.setAttribute('aria-label', on ? 'Pause' : 'Play')
  playButton.querySelector('path').setAttribute('d', on ? 'M5 3h3.5v14H5zM11.5 3H15v14h-3.5z' : 'M6 2.5 17 10 6 17.5z')
  if (on) {
    show.still = undefined
    if (now >= show.length) now = 0
    start()
  } else {
    cancelAnimationFrame(frame)
    frame = 0
  }
}
function jump(to) {
  show.still = undefined
  now = clamp(to, 0, show.length)
  stage.style.opacity = trip.style.opacity = 1
  paint()
}
function hold(g) {
  held = g
  if (!playing) paint()
}

function arrange() {
  measure()
  frameMap()
  buildTrip()
  buildPulse()
  told = ''
  paint()
}

/** The journey on the stage in words, for who cannot see it. */
function describe() {
  const { plan, journey: { from, to } } = show
  const { dep, arr, rides } = show.journeys[option]
  const list = rides.map((r) => `${r.route} at ${r.dep} from ${tidy(r.frm)}`).join(', ')
  canvas.setAttribute('aria-label', `The core and ten timetables in a plan from ${from} to ${to}`)
  find('.motion-alt').textContent = `One core and ten timetables, each in a process of its own. In this recorded plan from ${from} to ${to} the core asks which lines leave near the start, rides them, and asks again about every stop it reaches. It asks ${count(Object.keys(plan.asked).length, 'timetable')} in ${count(plan.calls, 'call')}. The journey it finds leaves at ${dep} and arrives at ${arr}: ${list}. The real plan took ${plan.ms} milliseconds.`
}

let wanted
async function open(journey) {
  wanted = journey
  const plan = await load(journey.id)
  if (wanted !== journey) return // another one was chosen in the meantime
  option = 0
  pinned = held = -1
  show = direct(plan, journey)
  now = 0
  find('.motion-real').textContent = `In reality ${plan.ms}\u00a0ms`
  for (const b of find('.motion-journeys').children) b.setAttribute('aria-pressed', b.value === journey.id)
  if (calm.matches) {
    // One picture that says it all: the data of the busiest moment and the journey.
    now = show.length
    const heavy = show.streams.flat().reduce((a, b) => (b.call.bytes > a.call.bytes ? b : a))
    show.still = heavy.from + 1.3
  }
  arrange()
  play(!calm.matches)
}

let buttons = []
async function begin() {
  ({ networks } = await load('networks'))
  readColours()
  buttons = [...networks.map((n) => SHORT[n.id]), 'Core'].map((name, g) => {
    const b = make('button', { type: 'button', textContent: name })
    b.addEventListener('pointerenter', (e) => e.pointerType === 'mouse' && hold(g))
    b.addEventListener('pointerleave', () => hold(-1))
    b.addEventListener('focus', () => b.matches(':focus-visible') && hold(g))
    b.addEventListener('blur', () => { pinned = -1; hold(-1) })
    b.addEventListener('click', () => { pinned = pinned === g ? -1 : g; hold(-1) })
    return b
  })
  // In the order in which they stand, for the keyboard.
  find('.motion-graphs').append(buttons[CORE], ...ARCH.map(([id]) => buttons[index(id)]))
  buttons[CORE].className = 'heart'
  buttons[CORE].replaceChildren(make('span', { textContent: 'Core' }))
  find('.motion-journeys').append(...JOURNEYS.map((j) => {
    const b = make('button', { type: 'button', value: j.id, textContent: j.label })
    b.addEventListener('click', () => open(j))
    return b
  }))
  playButton.addEventListener('click', () => play(!playing))
  range.addEventListener('input', () => { play(false); jump(Number(range.value)); range.setAttribute('aria-valuetext', sayLine.textContent) })
  root.addEventListener('keydown', (e) => { if (e.key === 'Escape') { pinned = -1; hold(-1) } })
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { readColours(); arrange() })
  document.addEventListener('visibilitychange', () => (document.hidden ? 0 : start()))
  new IntersectionObserver(([entry]) => { seen = entry.isIntersecting; if (seen) start() }, { threshold: 0.15 }).observe(stage)
  await document.fonts?.ready
  await open(JOURNEYS.find((j) => `#${j.id}` === location.hash) ?? JOURNEYS[0])
  let width = root.clientWidth
  new ResizeObserver(() => { if (root.clientWidth !== width) { width = root.clientWidth; arrange() } }).observe(root)
  root.motion = { jump, play, direct: () => show } // for tests
}
begin().catch((error) => { root.classList.add('plain'); throw error })
