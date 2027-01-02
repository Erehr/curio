// Subtitles as the lines a video shows: read from SubRip, WebVTT and ASS text, which keep their times and styles in different ways.

const time = (h, m, s) => Number(h || 0) * 3600 + Number(m) * 60 + Number(String(s).replace(',', '.'))
const TIMES = /(?:(\d+):)?(\d{1,2}):(\d{1,2}[.,]\d{1,3})\s*-->\s*(?:(\d+):)?(\d{1,2}):(\d{1,2}[.,]\d{1,3})(.*)/

/** SubRip and WebVTT: blocks with a line of times. */
function readBlocks(text) {
  const out = []
  for (const block of text.split(/\n[ \t]*\n+/)) {
    const lines = block.split('\n')
    const at = lines.findIndex((l) => TIMES.test(l))
    if (at < 0) continue
    const m = TIMES.exec(lines[at])
    const said = lines.slice(at + 1).join('\n').trim()
      .replace(/\{\\an([1-9])\}/g, '')
      .replace(/\{\\([ibu])0\}|\{\/([ibu])\}/g, (_, a, b) => `</${a || b}>`)
      .replace(/\{\\?([ibu])1?\}/g, '<$1>')
      .replace(/<\/?font[^>]*>/gi, '')
    const top = /\{\\an[789]\}/.test(block)
    if (said) out.push({ start: time(m[1], m[2], m[3]), end: time(m[4], m[5], m[6]), text: said, settings: top ? 'line:0' : (m[7].match(/\b(?:line|position|align|size|vertical):\S+/g) || []).join(' ') })
  }
  return out
}

const escaped = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

/** What a file's styles say of the lines that use them. SSA counts places in its own way, which `old` marks. */
function readStyles(text) {
  const styles = new Map()
  const old = /^\[V4 Styles\]/mi.test(text)
  const section = /^\[V4\+? Styles\+?\][^\n]*\n([\s\S]*?)(?=^\[|(?![\s\S]))/mi.exec(text)?.[1] || ''
  let format = []
  for (const line of section.split('\n')) {
    const [, kind, rest] = /^(Format|Style):\s*(.*)$/i.exec(line) || []
    if (!kind) continue
    const values = rest.split(',').map((v) => v.trim())
    if (kind.toLowerCase() === 'format') format = values.map((v) => v.toLowerCase())
    else {
      const of = (k) => values[format.indexOf(k)]
      styles.set(of('name')?.replace(/^\*/, ''), { place: placed(Number(of('alignment')), old), i: Number(of('italic')) !== 0, b: Number(of('bold')) !== 0, u: Number(of('underline') || 0) !== 0 })
    }
  }
  return styles
}

/** Top, middle or bottom, from a number laid out as on a keypad or as SSA has them. */
const placed = (n, old) => (old ? (n >= 9 ? 'middle' : n >= 5 ? 'top' : 'bottom') : n >= 7 ? 'top' : n >= 4 ? 'middle' : 'bottom')
const LINE = { top: 'line:0', middle: 'line:45%', bottom: '' }

/** One line's text with its italics, bold and underlines; null when it only draws shapes. */
function readLine(raw, style, size) {
  const on = { i: style.i, b: style.b, u: style.u }
  let place = style.place
  let at = null
  let drawing = false
  let out = ''
  for (const part of raw.split(/(\{[^}]*\})/)) {
    if (!part.startsWith('{')) {
      if (drawing) continue
      if (part) {
        const tags = ['b', 'i', 'u'].filter((t) => on[t])
        out += tags.map((t) => `<${t}>`).join('') + escaped(part.replace(/\\[Nn]/g, '\n').replace(/\\h/g, '\u00a0')) + tags.reverse().map((t) => `</${t}>`).join('')
      }
      continue
    }
    for (const [, tag, value] of part.matchAll(/\\(an?|pos|move|p|r|[ibu])(?=[\d(\\}-])(\([^)]*\)|-?\d*)/g)) {
      if (tag === 'an') place = placed(Number(value))
      else if (tag === 'a') place = placed(Number(value), true)
      else if (tag === 'p') drawing = Number(value) > 0
      else if (tag === 'r') Object.assign(on, { i: style.i, b: style.b, u: style.u })
      else if (tag === 'pos' || tag === 'move') at = value.slice(1, -1).split(',').map(Number)
      else on[tag] = Number(value) > 0
    }
  }
  if (!out.replace(/<[^>]*>/g, '').trim()) return null
  const share = (v, whole) => Math.round(Math.min(95, Math.max(5, (v / whole) * 100)))
  // a sign stands about where the picture has it
  const settings = at && size.every((n) => n > 0) && at.slice(0, 2).every(Number.isFinite) ? `line:${Math.min(85, share(at[1], size[1]))}% position:${share(at[0], size[0])}%` : LINE[place]
  return { text: out.trim(), settings }
}

/** ASS and SSA: what is said, italics and the like, and the rough place of signs; fonts, colors and effects are left out. */
function readAss(text) {
  const styles = readStyles(text)
  const plain = { place: 'bottom', i: false, b: false, u: false }
  const size = ['PlayResX', 'PlayResY'].map((k) => Number(new RegExp(`^${k}:\\s*(\\d+)`, 'mi').exec(text)?.[1] || 0))
  let format = ['layer', 'start', 'end', 'style', 'name', 'marginl', 'marginr', 'marginv', 'effect', 'text']
  const events = text.search(/^\[Events\]/mi)
  const out = []
  for (const line of (events < 0 ? text : text.slice(events)).split('\n')) {
    const [, kind, rest] = /^(Format|Dialogue):\s*(.*)$/i.exec(line) || []
    if (!kind) continue
    if (kind.toLowerCase() === 'format') {
      format = rest.split(',').map((v) => v.trim().toLowerCase())
      continue
    }
    const values = rest.split(',')
    // commas belong to the text, which comes last
    const of = (k) => (k === 'text' ? values.slice(format.length - 1).join(',') : values[format.indexOf(k)]?.trim())
    const [start, end] = ['start', 'end'].map((k) => /^(\d+):(\d+):(\d+(?:\.\d+)?)$/.exec(of(k) || '')).map((m) => m && time(m[1], m[2], m[3]))
    const said = start != null && end > start && readLine(of('text'), styles.get(of('style')?.replace(/^\*/, '')) || plain, size)
    if (said) out.push({ start, end, ...said })
  }
  out.sort((a, b) => a.start - b.start)
  // signs are drawn in layers and animated by many lines in a row that say the same
  const kept = []
  const last = new Map()
  for (const c of out) {
    const same = last.get(c.text)
    if (same && c.start <= same.end + 0.05) same.end = Math.max(same.end, c.end)
    else {
      kept.push(c)
      last.set(c.text, c)
    }
  }
  return kept
}

/** The lines of a subtitle file as `{ start, end, text, settings }`, in seconds and WebVTT's markup. */
export function readSubtitles(text) {
  const body = text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n')
  return /^\[(?:Script Info|Events|V4\+? Styles)\]/mi.test(body) ? readAss(body) : readBlocks(body)
}

const stamp = (s) => {
  const ms = Math.max(0, Math.round(s * 1000))
  const two = (n) => String(n).padStart(2, '0')
  return `${two(Math.floor(ms / 3600000))}:${two(Math.floor(ms / 60000) % 60)}:${two(Math.floor(ms / 1000) % 60)}.${String(ms % 1000).padStart(3, '0')}`
}

/** A subtitle file's text as WebVTT, the one kind a video shows by itself. WebVTT stays as it is, with its own styles. */
export function toVtt(text) {
  const body = text.replace(/^\uFEFF/, '')
  if (/^WEBVTT/.test(body)) return body
  return `WEBVTT\n\n${readSubtitles(body).map((c) => `${stamp(c.start)} --> ${stamp(c.end)} ${c.settings}\n${c.text.replace(/\n{2,}/g, '\n')}`).join('\n\n')}\n`
}

/** A line as the cue of a track that is filled piece by piece. */
export function cueOf(c) {
  const cue = new VTTCue(c.start, c.end, c.text)
  for (const part of c.settings.split(/\s+/)) {
    const [k, v] = part.split(':')
    const n = parseFloat(v)
    if (k === 'line' && Number.isFinite(n)) Object.assign(cue, { snapToLines: !v.includes('%'), line: n })
    else if (k === 'position' && Number.isFinite(n)) cue.position = n
    else if (k === 'align' && ['start', 'center', 'end', 'left', 'right'].includes(v)) cue.align = v
  }
  return cue
}

// what some programs write in place of ISO 639's other three letters
const LETTERS = { alb: 'sqi', arm: 'hye', baq: 'eus', bur: 'mya', chi: 'zho', cze: 'ces', dut: 'nld', fre: 'fra', geo: 'kat', ger: 'deu', gre: 'ell', ice: 'isl', mac: 'mkd', mao: 'mri', may: 'msa', per: 'fas', rum: 'ron', slo: 'slk', tib: 'bod', wel: 'cym' }

/** A language's name in the window's own language. */
export function languageName(code, locale) {
  const known = LETTERS[code] || code
  try {
    const name = new Intl.DisplayNames([locale], { type: 'language', fallback: 'none' }).of(known)
    return name ? name.replace(/^\p{Ll}/u, (c) => c.toUpperCase()) : code
  } catch {
    return code
  }
}
