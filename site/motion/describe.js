// What every step of a recorded plan means, in words. The page and its plain text
// version, which build.mjs writes, both use it.

const number = (n) => n.toLocaleString('en-GB')
const count = (n, one, many = `${one}s`) => `${number(n)} ${n === 1 ? one : many}`
const sum = (calls, key) => calls.reduce((total, c) => total + (c[key] ?? 0), 0)

const words = (n) => ['no', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten'][n] ?? number(n)
const times = (n) => ({ 1: 'once more', 2: 'twice more' })[n] ?? `${words(n)} times more`

function list(names) {
  if (names.length < 2) return names.join('')
  return `${names.slice(0, -1).join(', ')} and ${names.at(-1)}`
}

export function size(bytes) {
  if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`
  return bytes >= 1000 ? `${Math.round(bytes / 1000)} kB` : `${bytes} bytes`
}

/** What one network was asked in a step, and what it sent. */
export function exchange(kind, call) {
  const got = `${count(call.patterns ?? 0, 'line')} with ${count(call.trips ?? 0, 'trip')}, ${size(call.bytes)}`
  switch (kind) {
    case 'calendar':
      return `Yes, with these services (${size(call.bytes)}).`
    case 'shapes':
      return `The way of ${count(call.rides, 'ride')}: ${size(call.bytes)}.`
    case 'more':
      return `More hours for ${count(call.stops, 'stop')}: ${got}.`
    default: {
      const calls = call.calls > 1 ? ` in ${call.calls} calls` : ''
      return `Which lines leave from ${count(call.stops, 'stop')}${calls}? ${call.patterns ? got : 'None that the core did not have'}.`
    }
  }
}

/** The title, a short label and the text of step `i` of a recording. */
export function describe(recording, i, networks) {
  const steps = recording.steps
  const step = steps[i]
  const calls = step.calls ?? []
  const asked = sum(calls, 'stops')
  const lines = sum(calls, 'patterns')
  const roles = steps.find((s) => s.kind === 'choose').roles
  const named = (role) => networks.filter((n) => roles[n.id] === role).map((n) => n.name)

  switch (step.kind) {
    case 'streets':
      return {
        label: 'Streets',
        title: 'On the streets',
        text: `The core looks at its street map. ${count(step.access.length, 'stop')} can be reached on foot from ${recording.start}, and ${number(step.egress.length)} from ${recording.end}. No graph is needed for this.`,
      }
    case 'choose': {
      const [ends, bridges] = [named('endpoint'), named('bridge')]
      const out = networks.length - ends.length - bridges.length
      const between = bridges.length
        ? ` ${list(bridges)} ${bridges.length > 1 ? 'have' : 'has'} stops inside the ellipse between them and could carry part of the way.`
        : ' No other network could carry part of the way.'
      const rest = out === 1 ? 'The other one hears' : `The other ${words(out)} hear`
      return {
        label: 'Who',
        title: 'Who takes part',
        text: `Those stops belong to ${list(ends)}.${between} ${rest} nothing of this plan.`,
      }
    }
    case 'calendar':
      return {
        label: 'Day',
        title: 'Do you run today?',
        text: `The core asks ${calls.length === 1 ? 'the network' : calls.length === 2 ? 'both networks' : `all ${words(calls.length)} networks`} at once which services run on this day. It keeps the answers for the next plans.`,
      }
    case 'round': {
      const others = steps.filter((o) => o.kind === 'round')
      const ends = step === others.at(-1) && (step.found || !lines)
      const isFound = step.found && step.found !== steps[i - 1].found
      const wasFound = step.found && !isFound
      const text = [
        step.k === 1 && `Which lines leave from the ${count(asked, 'stop')} near the origin in the next hours? ${count(lines, 'line')} ${lines === 1 ? 'does' : 'do'}, and the core rides them all.`,
        step.k === 2 && `Those lines, and walks from where they stop, lead to ${count(asked, 'stop')} that nobody has asked about yet. ${calls.length === 1 ? 'The network that owns them is' : `The ${number(calls.length)} networks that own them are`} asked at the same time, each about its own stops only. ${count(lines, 'more line')} come back.`,
        step.k > 2 && `With ${words(step.k - 1)} rides the core gets to ${count(asked, 'more stop')}. It asks ${count(calls.length, 'network')}, and ${lines ? `gets ${count(lines, 'new line')}` : 'there is no line that it does not have already'}.`,
        step.k === 3 && 'What it has already is never sent again.',
        isFound && `The destination is reached, at ${step.found} so far. From now on what arrives much later is not followed any more.`,
        wasFound && !ends && `Nothing beats ${step.found} yet.`,
        ends && 'Nothing new comes out of it, so the rounds end here.',
      ]
      return { label: `${step.k}`, title: `Round ${step.k}`, text: text.filter(Boolean).join(' ') }
    }
    case 'more':
      return {
        label: 'Hours',
        title: 'More hours',
        text: `The timetable that the core has loaded ends at ${step.from}, and the destination is not reached yet. So it asks for the hours until ${step.until}, with one call to each network for all ${count(asked, 'stop')} that it has met.`,
      }
    case 'again':
      return {
        label: 'Again',
        title: 'The rounds again',
        text: `The search starts over with the longer day. It asks only about ${count(asked, 'stop')} that it had not met, and this time it arrives, at ${step.found}.`,
      }
    case 'back':
      return {
        label: 'Back',
        title: 'And now backward',
        text: `The core knows a way that arrives at ${step.arrivals.at(-1)}. But when is the latest that you can leave? The same rounds run back from the destination and find out. They need no call, because every line is already here.`,
      }
    case 'later': {
      const total = sum(calls, 'calls')
      const cost = total ? `Only ${count(total, 'call')} ${total === 1 ? 'goes' : 'go'} out, for stops that nobody has asked about before.` : 'It has all the lines that this takes, so no call goes out.'
      return {
        label: 'Later',
        title: 'Later departures',
        text: `One option is not enough. The core repeats the search ${times(step.searches)}, each time from a little after the last departure it found. ${cost}`,
      }
    }
    case 'shapes':
      return {
        label: 'Way',
        title: 'The way on the map',
        text: `Only now, for the ${count(sum(calls, 'rides'), 'ride')} of the answer, the core asks for the exact way, the delays and the alerts.`,
      }
    case 'answer': {
      const [best] = recording.itineraries
      const used = new Set(best.legs.filter((l) => l.mode !== 'walk').map((l) => l.g)).size
      return {
        label: 'Answer',
        title: `Leave at ${best.dep}, arrive at ${best.arr}`,
        text: `${best.transfers ? count(best.transfers, 'change') : 'No change'}, over ${words(used)} ${used === 1 ? 'network' : 'networks'}. It took ${count(recording.calls, 'call')} and ${size(recording.bytes)} of timetable. In reality all of this is over in about ${recording.ms} milliseconds.`,
      }
    }
  }
  throw new Error(`unknown step ${step.kind}`)
}

/** A title at the start of a line of text. */
export const sentence = (title) => (title.endsWith('?') ? title : `${title}.`)

const NAMES = { bus: 'Bus', tram: 'Tram', rail: 'Train', ferry: 'Ferry' }

/** The rides of a journey, one line each. */
export function rides(itinerary, networks) {
  return itinerary.legs
    .filter((leg) => leg.mode !== 'walk')
    .map((leg) => ({ ...leg, line: `${NAMES[leg.mode]} ${leg.route}`, network: networks[leg.g].name }))
}

export function textVersion(recording, networks, escape) {
  const steps = recording.steps.map((step, i) => {
    const { title, text } = describe(recording, i, networks)
    const calls = (step.calls ?? []).map((c) => `<li>${escape(networks[c.g].name)}: ${escape(exchange(step.kind, c))}</li>`)
    return `<li><strong>${escape(sentence(title))}</strong> ${escape(text)}${calls.length ? `<ul>${calls.join('')}</ul>` : ''}</li>`
  })
  const legs = rides(recording.itineraries[0], networks).map(
    (r) => `<li>${r.dep} ${escape(r.frm)}, ${escape(r.line)} (${escape(r.network)}) to ${escape(r.to)}, ${r.arr}</li>`,
  )
  return `<details><summary>${escape(recording.title)}, in words</summary><ol>${steps.join('')}</ol><p>The journey:</p><ul>${legs.join('')}</ul></details>`
}
