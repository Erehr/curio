// JSON read into a tree for the text viewer: keys in the file's order (JSON.parse moves number-like ones first), numbers as written (a long one keeps its digits), and comments and trailing commas allowed, as JSONC files have.

// a node: { t: 'o', e: [[key, node]] } | { t: 'a', e: [node] } | { t: 's' | 'n' | 'l', v: text as written }

const MAX_DEPTH = 1000
const PRIMITIVE = /-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null/y

/** The tree of `text`, or null when it isn't JSON. */
export function parseJson(text) {
  let i = 0
  const n = text.length
  const fail = () => {
    throw new SyntaxError(`JSON at ${i}`)
  }
  function space() {
    for (;;) {
      const c = text.charCodeAt(i)
      if (c === 32 || c === 10 || c === 13 || c === 9 || c === 0xfeff) i++
      else if (c === 47 && text[i + 1] === '/') {
        const e = text.indexOf('\n', i)
        i = e < 0 ? n : e + 1
      } else if (c === 47 && text[i + 1] === '*') {
        const e = text.indexOf('*/', i + 2)
        if (e < 0) fail()
        i = e + 2
      } else return
    }
  }
  function string() {
    const start = i++
    for (;;) {
      const c = text[i++]
      if (c === '"') break
      if (c === '\\') i++
      else if (c === undefined || c === '\n') fail()
    }
    return text.slice(start, i)
  }
  function value(depth) {
    if (depth > MAX_DEPTH) fail()
    space()
    const c = text[i]
    if (c === '{' || c === '[') {
      const obj = c === '{'
      const close = obj ? '}' : ']'
      const e = []
      i++
      space()
      while (text[i] !== close) {
        if (obj) {
          if (text[i] !== '"') fail()
          const k = string()
          space()
          if (text[i++] !== ':') fail()
          e.push([k, value(depth + 1)])
        } else e.push(value(depth + 1))
        space()
        if (text[i] === ',') {
          i++
          space()
        } else if (text[i] !== close) fail()
      }
      i++
      return { t: obj ? 'o' : 'a', e }
    }
    if (c === '"') return { t: 's', v: string() }
    PRIMITIVE.lastIndex = i
    const m = PRIMITIVE.exec(text)
    if (!m) fail()
    i += m[0].length
    return { t: /^[tfn]/.test(m[0]) ? 'l' : 'n', v: m[0] }
  }
  try {
    const root = value(0)
    space()
    return i === n ? root : null
  } catch {
    return null
  }
}

/** How many nodes there are under a node, counted no further than `limit`. */
export function countNodes(node, limit) {
  let count = 0
  const stack = [node]
  while (stack.length && count < limit) {
    const x = stack.pop()
    count++
    if (x.e) for (const c of x.e) stack.push(Array.isArray(c) ? c[1] : c)
  }
  return count
}

/** The tree as JSON text indented by two spaces, its keys, strings and numbers as the file wrote them. */
export function printJson(node) {
  const out = []
  const walk = (n, pad) => {
    if (n.t !== 'o' && n.t !== 'a') return out.push(n.v)
    if (!n.e.length) return out.push(n.t === 'o' ? '{}' : '[]')
    const inner = pad + '  '
    out.push(n.t === 'o' ? '{\n' : '[\n')
    n.e.forEach((m, i) => {
      out.push(inner)
      if (n.t === 'o') {
        out.push(m[0], ': ')
        walk(m[1], inner)
      } else walk(m, inner)
      out.push(i < n.e.length - 1 ? ',\n' : '\n')
    })
    out.push(pad, n.t === 'o' ? '}' : ']')
  }
  walk(node, '')
  return out.join('')
}
