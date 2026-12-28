// What a page's scripts find of a browser where Curio runs them without a window (mod.rs): a window with its messages, timers, addresses and the page's own files. Nothing is drawn, so whatever draws is missing.
// `outside` is Curio's side, `page` says what the page is. Answers what Curio calls: `hear(text)`, `turn()`, `next()`, `loaded()`, `leave()`.
;(function (outside, page) {
  'use strict'

  const define = (name, value) => Object.defineProperty(globalThis, name, { value, writable: true, configurable: true })
  const report = (e) => outside.log('error', e && e.stack ? `${e}\n${e.stack}` : String(e))

  // ------------------------------------------------------------------ events
  class Event {
    constructor(type, init = {}) {
      this.type = String(type)
      this.cancelable = !!init.cancelable
      this.defaultPrevented = false
      this.stopped = false
    }
    preventDefault() {
      if (this.cancelable) this.defaultPrevented = true
    }
    stopPropagation() {}
    stopImmediatePropagation() {
      this.stopped = true
    }
  }
  class CustomEvent extends Event {
    constructor(type, init = {}) {
      super(type, init)
      this.detail = init.detail ?? null
    }
  }
  class EventTarget {
    #heard = new Map()
    addEventListener(type, fn, options) {
      if (!fn) return
      const list = this.#heard.get(type) || []
      if (!list.some((l) => l.fn === fn)) this.#heard.set(type, [...list, { fn, once: !!options?.once }])
    }
    removeEventListener(type, fn) {
      this.#heard.set(type, (this.#heard.get(type) || []).filter((l) => l.fn !== fn))
    }
    dispatchEvent(event) {
      event.target ??= this
      for (const { fn, once } of this.#heard.get(event.type) || []) {
        if (event.stopped) break
        if (once) this.removeEventListener(event.type, fn)
        try {
          if (typeof fn === 'function') fn.call(this, event)
          else fn.handleEvent(event)
        } catch (e) {
          report(e)
        }
      }
      return !event.defaultPrevented
    }
  }
  for (const [name, value] of Object.entries({ Event, CustomEvent, EventTarget })) define(name, value)

  // ------------------------------------------------------------------ addresses
  class URLSearchParams {
    #pairs = []
    #changed = null
    constructor(init = '', changed = null) {
      if (typeof init === 'string') this.#pairs = JSON.parse(outside.query(init.replace(/^\?/, '')))
      else if (init && typeof init[Symbol.iterator] === 'function') this.#pairs = [...init].map(([k, v]) => [String(k), String(v)])
      else if (init) this.#pairs = Object.entries(init).map(([k, v]) => [k, String(v)])
      this.#changed = typeof changed === 'function' ? changed : null
    }
    #put(pairs) {
      this.#pairs = pairs
      this.#changed?.(this.toString())
    }
    get size() {
      return this.#pairs.length
    }
    get(name) {
      return this.#pairs.find(([k]) => k === String(name))?.[1] ?? null
    }
    getAll(name) {
      return this.#pairs.filter(([k]) => k === String(name)).map(([, v]) => v)
    }
    has(name, value) {
      return this.#pairs.some(([k, v]) => k === String(name) && (value === undefined || v === String(value)))
    }
    append(name, value) {
      this.#put([...this.#pairs, [String(name), String(value)]])
    }
    set(name, value) {
      const at = this.#pairs.findIndex(([k]) => k === String(name))
      if (at < 0) return this.append(name, value)
      this.#put(this.#pairs.filter(([k], i) => i <= at || k !== String(name)).map((p, i) => (i === at ? [p[0], String(value)] : p)))
    }
    delete(name, value) {
      this.#put(this.#pairs.filter(([k, v]) => k !== String(name) || (value !== undefined && v !== String(value))))
    }
    sort() {
      this.#put([...this.#pairs].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
    }
    forEach(fn, self) {
      for (const [k, v] of this.#pairs) fn.call(self, v, k, this)
    }
    entries() {
      return this.#pairs.map((p) => [...p])[Symbol.iterator]()
    }
    keys() {
      return this.#pairs.map(([k]) => k)[Symbol.iterator]()
    }
    values() {
      return this.#pairs.map(([, v]) => v)[Symbol.iterator]()
    }
    [Symbol.iterator]() {
      return this.entries()
    }
    toString() {
      return outside.unquery(JSON.stringify(this.#pairs))
    }
  }

  const read = (href, base) => {
    const parts = outside.address(String(href), base === undefined ? '' : String(base))
    if (!parts) throw new TypeError(`Invalid URL: ${href}`)
    return JSON.parse(parts)
  }
  class URL {
    #parts
    #params = null
    constructor(href, base) {
      this.#parts = read(href, base)
    }
    static canParse(href, base) {
      return !!URL.parse(href, base)
    }
    static parse(href, base) {
      try {
        return new URL(href, base)
      } catch {
        return null
      }
    }
    get searchParams() {
      this.#params ??= new URLSearchParams(this.#parts.search, (text) => (this.#parts = JSON.parse(outside.change(this.#parts.href, 'search', text))))
      return this.#params
    }
    part(name) {
      return this.#parts[name]
    }
    change(name, value) {
      this.#parts = name === 'href' ? read(value) : JSON.parse(outside.change(this.#parts.href, name, String(value)))
      if (name === 'href' || name === 'search') this.#params = null
    }
    toString() {
      return this.#parts.href
    }
    toJSON() {
      return this.#parts.href
    }
  }
  const { part, change } = URL.prototype
  delete URL.prototype.part
  delete URL.prototype.change
  for (const name of ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) {
    Object.defineProperty(URL.prototype, name, { get() { return part.call(this, name) }, set(v) { change.call(this, name, v) }, enumerable: true, configurable: true })
  }
  Object.defineProperty(URL.prototype, 'origin', { get() { return part.call(this, 'origin') }, enumerable: true, configurable: true })
  define('URL', URL)
  define('URLSearchParams', URLSearchParams)

  // ------------------------------------------------------------------ timers
  const timers = new Map()
  let timer = 0
  const start = (fn, ms, args, again) => {
    const every = Math.max(0, Number(ms) || 0)
    timers.set(++timer, { at: Date.now() + every, every: again ? Math.max(4, every) : 0, fn, args })
    return timer
  }
  define('setTimeout', (fn, ms, ...args) => start(fn, ms, args, false))
  define('setInterval', (fn, ms, ...args) => start(fn, ms, args, true))
  define('clearTimeout', (id) => void timers.delete(id))
  define('clearInterval', (id) => void timers.delete(id))
  if (typeof queueMicrotask !== 'function') define('queueMicrotask', (fn) => void Promise.resolve().then(fn).catch(report))

  // ------------------------------------------------------------------ text and bytes
  class TextEncoder {
    encoding = 'utf-8'
    encode(text = '') {
      return new Uint8Array(outside.encode(String(text)))
    }
  }
  // whole texts alone: a letter split between two pieces is lost
  class TextDecoder {
    encoding = 'utf-8'
    decode(bytes) {
      return bytes ? outside.decode(ArrayBuffer.isView(bytes) ? bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) : bytes) : ''
    }
  }
  define('TextEncoder', TextEncoder)
  define('TextDecoder', TextDecoder)
  define('btoa', (text) => {
    const bytes = Uint8Array.from(String(text), (c) => c.charCodeAt(0))
    if ([...String(text)].some((c) => c.charCodeAt(0) > 255)) throw new TypeError('btoa takes characters up to U+00FF')
    return outside.base64(bytes.buffer)
  })
  define('atob', (text) => {
    const bytes = outside.unbase64(String(text).replace(/\s/g, ''))
    if (!bytes) throw new TypeError('That isn\'t base64')
    return Array.from(new Uint8Array(bytes), (b) => String.fromCharCode(b)).join('')
  })
  define('crypto', {
    randomUUID: () => outside.uuid(),
    getRandomValues: (into) => {
      new Uint8Array(into.buffer, into.byteOffset, into.byteLength).set(new Uint8Array(outside.random(into.byteLength)))
      return into
    },
  })

  // ------------------------------------------------------------------ the page
  define('fetch', async (what, init = {}) => {
    const address = new URL(typeof what === 'string' || what instanceof URL ? what : what.url, page.address).href
    if (init.method && init.method !== 'GET') throw new TypeError('Without a window a page only reads files')
    const asked = Object.entries(init.headers || {}).find(([name]) => name.toLowerCase() === 'range')?.[1]
    const [, from, to] = /^bytes=(\d+)-(\d*)$/.exec(asked || '') || []
    const file = outside.file(address, from ? Number(from) : -1, to ? Number(to) : -1)
    if (!file) throw new TypeError(`Without a window a page reads only the plugin's and the library's files, not ${address}. Other sites answer net.request`)
    const { status, type, bytes } = file
    const headers = { 'content-type': type, 'content-length': String(bytes.byteLength) }
    const text = async () => outside.decode(bytes)
    return {
      ok: status < 300, status, statusText: '', url: address,
      headers: { get: (name) => headers[String(name).toLowerCase()] ?? null, has: (name) => String(name).toLowerCase() in headers },
      text, json: async () => JSON.parse(await text()), arrayBuffer: async () => bytes,
    }
  })

  const window = new EventTarget()
  for (const name of ['addEventListener', 'removeEventListener', 'dispatchEvent']) define(name, window[name].bind(window))
  const parent = { postMessage: (message) => outside.said(JSON.stringify(message)) }
  define('window', globalThis)
  define('self', globalThis)
  define('parent', parent)
  define('location', new URL(page.address))
  define('navigator', { userAgent: page.agent, language: page.language, languages: [page.language], onLine: true })

  const document = new EventTarget()
  const root = { lang: page.language, style: { setProperty() {}, getPropertyValue: () => '' }, dataset: {}, classList: { add() {}, remove() {}, toggle: () => false, contains: () => false }, toggleAttribute: () => false }
  Object.assign(document, { documentElement: root, body: null, title: '', readyState: 'loading', hidden: true, visibilityState: 'hidden', querySelector: () => null, querySelectorAll: () => [], getElementById: () => null })
  define('document', document)

  const line = (level) => (...all) => outside.log(level, all.map((x) => (typeof x === 'string' ? x : x instanceof Error ? `${x}\n${x.stack}` : JSON.stringify(x) ?? String(x))).join(' '))
  define('console', { log: line('info'), info: line('info'), debug() {}, warn: line('warn'), error: line('error'), trace() {}, assert() {} })

  // ------------------------------------------------------------------ what the engine lacks
  if (typeof Intl !== 'object') {
    // languages with one form for every number; the others here tell one from the rest
    const plain = (lang) => /^(zh|ja|ko|vi|th|id|ms)\b/.test(String(lang ?? ''))
    class PluralRules {
      constructor(lang) {
        this.lang = lang
      }
      select(n) {
        return !plain(this.lang) && n === 1 ? 'one' : 'other'
      }
      resolvedOptions() {
        return { locale: this.lang, pluralCategories: plain(this.lang) ? ['other'] : ['one', 'other'] }
      }
    }
    // letters in the order of their code points, without regard to marks and case where that is asked for or nothing else tells two apart
    const bare = (text) => text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase()
    class Collator {
      constructor(lang, { numeric = false, sensitivity = 'variant' } = {}) {
        const order = (x, y) => (x < y ? -1 : x > y ? 1 : 0)
        const pieces = (text) => (numeric ? text.split(/(\d+)/) : [text])
        this.compare = (a, b) => {
          const [x, y] = [String(a), String(b)]
          const [p, q] = [pieces(bare(x)), pieces(bare(y))]
          for (let i = 0; i < Math.min(p.length, q.length); i++) {
            const found = (i % 2 ? Number(p[i]) - Number(q[i]) : 0) || order(p[i], q[i])
            if (found) return found
          }
          return p.length - q.length || (sensitivity === 'base' ? 0 : order(x, y))
        }
      }
    }
    class NumberFormat {
      constructor(lang, { minimumFractionDigits = 0, maximumFractionDigits = Math.max(3, minimumFractionDigits) } = {}) {
        this.format = (n) => {
          const [whole, part = ''] = Number(n).toFixed(maximumFractionDigits).split('.')
          return [whole, part.replace(/0+$/, '').padEnd(minimumFractionDigits, '0')].filter(Boolean).join('.')
        }
      }
    }
    define('Intl', { PluralRules, Collator, NumberFormat })
  }
  if (typeof structuredClone !== 'function') {
    const copy = (v, seen) => {
      if (typeof v === 'function' || typeof v === 'symbol') throw new TypeError('That can\'t be cloned')
      if (v === null || typeof v !== 'object') return v
      if (seen.has(v)) return seen.get(v)
      const keep = (made) => (seen.set(v, made), made)
      if (v instanceof Date) return keep(new Date(v))
      if (v instanceof ArrayBuffer || ArrayBuffer.isView(v)) return keep(v.slice())
      if (v instanceof Map) return [...v].reduce((m, [k, x]) => m.set(copy(k, seen), copy(x, seen)), keep(new Map()))
      if (v instanceof Set) return [...v].reduce((s, x) => s.add(copy(x, seen)), keep(new Set()))
      const made = keep(Array.isArray(v) ? [] : {})
      for (const k of Object.keys(v)) made[k] = copy(v[k], seen)
      return made
    }
    define('structuredClone', (v) => copy(v, new Map()))
  }
  if (typeof AbortController !== 'function') {
    class AbortSignal extends EventTarget {
      aborted = false
      reason = undefined
      throwIfAborted() {
        if (this.aborted) throw this.reason
      }
      static timeout(ms) {
        const c = new AbortController()
        setTimeout(() => c.abort(new Error('It took too long')), ms)
        return c.signal
      }
    }
    class AbortController {
      signal = new AbortSignal()
      abort(reason = new Error('Aborted')) {
        if (this.signal.aborted) return
        Object.assign(this.signal, { aborted: true, reason })
        this.signal.dispatchEvent(new Event('abort'))
      }
    }
    define('AbortSignal', AbortSignal)
    define('AbortController', AbortController)
  }

  return {
    hear(text) {
      dispatchEvent(Object.assign(new Event('message'), { data: JSON.parse(text), source: parent, origin: 'curio' }))
    },
    /** Runs the timers that are due. */
    turn() {
      const now = Date.now()
      const due = [...timers].filter(([, t]) => t.at <= now).sort(([, a], [, b]) => a.at - b.at)
      for (const [id, t] of due) {
        if (!timers.has(id)) continue
        if (t.every) t.at = now + t.every
        else timers.delete(id)
        try {
          t.fn(...t.args)
        } catch (e) {
          report(e)
        }
      }
    },
    /** In how many milliseconds a timer is due, or -1. */
    next() {
      return timers.size ? Math.max(0, Math.min(...[...timers.values()].map((t) => t.at)) - Date.now()) : -1
    },
    loaded() {
      document.readyState = 'complete'
      document.dispatchEvent(new Event('DOMContentLoaded'))
      dispatchEvent(new Event('load'))
    },
    leave() {
      dispatchEvent(new Event('pagehide'))
    },
  }
})
