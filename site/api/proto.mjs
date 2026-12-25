// Parse the public API definitions and their comments. Reject syntax outside
// the subset of Protocol Buffers used by these files.

/** Read services, messages and enums from the `{name: text}` map in `files`. */
export function readProto(files) {
  const types = new Map()
  const services = []
  for (const [file, text] of Object.entries(files)) {
    const open = [] // enclosing messages, enums and services
    let comment = []
    for (const [n, raw] of text.split('\n').entries()) {
      const line = raw.trim()
      const around = open.at(-1)
      const note = comment.join('\n').trim()
      let m
      if (line.startsWith('//')) {
        comment.push(line.replace(/^\/\/ ?/, ''))
        continue
      }
      if (!line || /^(syntax|package|import) /.test(line)) {
        comment = []
        continue
      }
      if (line === '}') open.pop()
      else if ((m = /^(message|enum) (\w+) \{(\})?$/.exec(line))) {
        const name = around ? `${around.name}.${m[2]}` : m[2]
        const type = { kind: m[1], name, file, note, fields: [], inside: [] }
        types.set(name, type)
        around?.inside.push(type)
        if (!m[3]) open.push(type)
      } else if ((m = /^service (\w+) \{$/.exec(line))) {
        const service = { kind: 'service', name: m[1], file, note, methods: [] }
        services.push(service)
        open.push(service)
      } else if ((m = /^rpc (\w+)\((\w+)\) returns \((\w+)\);$/.exec(line)) && around?.kind === 'service') {
        around.methods.push({ name: m[1], request: m[2], response: m[3], service: around.name, note })
      } else if ((m = /^(repeated |optional )?([\w.]+) (\w+) = (\d+);$/.exec(line)) && around?.kind === 'message') {
        around.fields.push({ name: m[3], type: m[2], label: (m[1] ?? '').trim(), note })
      } else if ((m = /^(\w+) = (\d+);$/.exec(line)) && around?.kind === 'enum') {
        around.fields.push({ name: m[1], note })
      } else throw new Error(`${file}:${n + 1}: cannot read ${line}`)
      comment = []
    }
  }
  // Resolve nested types relative to their scope. Within OwnVehicle, `Use` resolves to OwnVehicle.Use.
  for (const type of types.values()) {
    for (const field of type.fields) {
      if (!field.type || SCALARS.has(field.type)) continue
      const scope = type.name.split('.')
      while (scope.length && !types.has([...scope, field.type].join('.'))) scope.pop()
      field.ref = [...scope, field.type].join('.')
      if (!types.has(field.ref)) throw new Error(`${type.name}.${field.name}: unknown type ${field.type}`)
    }
  }
  return { types, services }
}

const SCALARS = new Set(['string', 'bool', 'double', 'float', 'int32', 'uint32', 'int64', 'uint64', 'bytes'])

/** Convert a field name to its JSON spelling. */
export const jsonName = (name) => name.replace(/_(\w)/g, (_, c) => c.toUpperCase())

/** Reject examples containing unknown fields or enum values. */
export function checkExample(types, name, value, at = name) {
  const type = types.get(name)
  if (type.kind === 'enum') {
    if (!type.fields.some((f) => f.name === value)) throw new Error(`${at}: ${name} has no ${value}`)
    return
  }
  for (const [key, inner] of Object.entries(value)) {
    const field = type.fields.find((f) => jsonName(f.name) === key)
    if (!field) throw new Error(`${at}: ${name} has no field ${key}`)
    if ((field.label === 'repeated') !== Array.isArray(inner)) throw new Error(`${at}.${key}: ${name} is not so`)
    if (field.ref) for (const one of [inner].flat()) checkExample(types, field.ref, one, `${at}.${key}`)
  }
}
