// In a browser no Tauri stands behind the page. This takes its place under `@tauri-apps/api`, so the rest of the window runs unchanged: the library's commands, files and events come from the computer that shares it (src/core/remote/), and what belongs to this device is done here.
// Imported first by main.js, before anything asks which window it is in.
import { languages } from '../shared/i18n.js'

/** The library this page shows, from its address (`/l/<library>/`), when it runs in a browser. */
const library = window.__TAURI_INTERNALS__ ? null : location.pathname.match(/^\/l\/([\w-]+)\//)?.[1] || null

/** Whether the library is on another device. */
export const remote = !!library

const BASE = `/r/v1/l/${library}`
/** Where the library's files are read from. */
export const remoteMedia = `${BASE}/media`

// the opening of the library the ids on this page come from
let opened = null
const SETTINGS = 'curio.ui'

/** One request of the library; what fails is thrown as the shell throws it, a text or `{ code, message, said }`. */
async function ask(path, init = {}) {
  let r
  try {
    r = await fetch(BASE + path, { ...init, headers: { ...init.headers, ...(opened && { 'X-Curio-Opened': opened }) } })
  } catch {
    throw { code: 'unreachable', message: "The computer with this library can't be reached" }
  }
  const json = r.headers.get('Content-Type')?.includes('json')
  if (r.ok) return json ? r.json() : r.arrayBuffer()
  const e = json ? await r.json() : { code: 'failed', message: `${r.status} ${r.statusText}` }
  // the ids shown here may mean other items now
  if (e.code === 'reopened') location.reload()
  throw e
}

const command = (name, args) => ask(`/call/${name}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(args ?? {}) })

const ownLanguage = () => {
  const known = languages()
  const asked = navigator.languages.flatMap((l) => [l, l.split('-')[0]])
  return asked.find((l) => known.includes(l)) || 'en'
}

/** Commands about this window or device rather than the library. Those that answer nothing have nothing to do in a browser. */
const own = {
  async startup() {
    // what changes while the page reads the library for the first time has to reach it
    await Promise.race([following, new Promise((ok) => setTimeout(ok, FOLLOW_FIRST_MS))])
    const s = await ask('/start')
    opened = s.opened
    document.title = `${s.name} - Curio`
    return { ...s, safeMode: false, libraries: [s.current], libGen: 1, problems: [], warnings: [], platform: 'web', mediaBase: null, configDir: '', portable: false, materials: [] }
  },
  startup_painted: () => null,
  language: () => ({ system: ownLanguage() }),
  library_list: async () => {
    const s = await ask('/start')
    return [{ path: s.current, id: s.libraryId, name: s.name, icon: null, color: null, current: true, openElsewhere: false, exists: true }]
  },
  ui_settings_load: () => localStorage.getItem(SETTINGS),
  ui_settings_save: ({ json }) => localStorage.setItem(SETTINGS, json),
  ui_settings_changed: () => null,
  ui_sync: () => null,
  open_url: ({ url }) => void window.open(url, '_blank', 'noopener'),
  // a remote window arranges itself without moving the panels of the others
  library_json: ({ name, set }) => {
    if (name !== 'layout') return command('library_json', { name, set })
    const key = `curio.layout.${library}`
    if (set !== undefined) localStorage.setItem(key, JSON.stringify(set))
    return JSON.parse(localStorage.getItem(key) || 'null')
  },
  downloads_list: () => ({ records: [] }),
  page_jobs: () => [],
  page_reads: () => [],
}
for (const name of ['window_look', 'theme_shown', 'window_shown', 'reveal_window', 'set_selection', 'media_codecs_found', 'take_drops', 'api_window_ready', 'api_window_reply', 'viewer_page']) own[name] = () => null

const callbacks = new Map()
let lastId = 0
// event name to the ids of its listeners' callbacks
const listeners = new Map()

function emit(event, payload) {
  for (const id of listeners.get(event) || []) callbacks.get(id)?.({ event, id, payload })
}

/** What the page asks of its window, as far as a browser's tab can do it. */
const plugin = {
  'plugin:event|listen': ({ event, handler }) => {
    if (!listeners.has(event)) listeners.set(event, new Set())
    listeners.get(event).add(handler)
    return handler
  },
  'plugin:event|unlisten': ({ event, eventId }) => void listeners.get(event)?.delete(eventId),
  'plugin:event|emit': ({ event, payload }) => emit(event, payload),
  'plugin:event|emit_to': ({ event, payload }) => emit(event, payload),
  'plugin:window|set_fullscreen': ({ value }) => (value ? document.documentElement.requestFullscreen?.() : document.fullscreenElement && document.exitFullscreen()),
  'plugin:window|is_fullscreen': () => !!document.fullscreenElement,
}

// ------------------------------------------------------------------ events

const RETRY_MS = 1000
const RETRY_MOST_MS = 30000
/** How long the first read waits for the events; without them the page still works. */
const FOLLOW_FIRST_MS = 3000
let socket = null
let tries = 0
let retry = null
let heard = null
const following = new Promise((ok) => (heard = ok))

/** Follows the library's events. After a gap everything on show is read again, since nothing is sent twice. */
function follow() {
  clearTimeout(retry)
  if (socket) return
  const s = (socket = new WebSocket(`${location.origin.replace(/^http/, 'ws')}${BASE}/events`))
  s.onmessage = ({ data }) => {
    const e = JSON.parse(data)
    if (e.kind !== 'ready') return emit('lib', e)
    if (opened && e.opened !== opened) return location.reload()
    tries = 0
    heard()
    // the library was read before this connection
    if (opened) emit('lib', { kind: 'missed' })
  }
  s.onclose = () => {
    socket = null
    const wait = Math.min(RETRY_MOST_MS, RETRY_MS * 2 ** tries++)
    retry = setTimeout(follow, wait * (0.7 + Math.random() * 0.6))
  }
}

if (remote) {
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: (event, id) => listeners.get(event)?.delete(id) }
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
    transformCallback(callback, once) {
      const id = ++lastId
      callbacks.set(id, (v) => {
        if (once) callbacks.delete(id)
        return callback?.(v)
      })
      return id
    },
    unregisterCallback: (id) => callbacks.delete(id),
    convertFileSrc: (path) => path,
    async invoke(cmd, args) {
      if (cmd.startsWith('plugin:')) return plugin[cmd]?.(args) ?? null
      if (cmd === 'api') return command(args.op, args.args)
      if (own[cmd]) return own[cmd](args ?? {})
      return command(cmd, args)
    },
  }
  follow()
  // a phone taken out of the pocket, or a network that came back, needn't wait for the next try
  const sooner = () => {
    if (!socket && !document.hidden) follow()
  }
  addEventListener('online', sooner)
  document.addEventListener('visibilitychange', sooner)
}
