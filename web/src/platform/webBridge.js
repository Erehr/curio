// In a browser no Tauri stands behind the page. This takes its place under `@tauri-apps/api`, so the rest of the window runs unchanged: the library's commands, files and events come from the computer that shares it (src/core/remote/), and what belongs to this device is done here.
// Imported first by main.js, before anything asks which window it is in.
import { languages } from '../shared/i18n.js'
import { pagesFor } from './webPages.js'

/** Whether the page runs in a browser, its library on another device. */
export const remote = !window.__TAURI_INTERNALS__

/** The library this page shows, from its address (`/l/<library>/`); without one the page signs in or offers the libraries. */
const library = remote ? location.pathname.match(/^\/l\/([\w-]+)\//)?.[1] || null : null

const ROOT = '/r/v1'
const BASE = `${ROOT}/l/${library}`
/** Where the library's files are read from. */
export const remoteMedia = `${BASE}/media`

// the opening of the library the ids on this page come from; they stay good while the computer still knows it
let opened = null
const SETTINGS = 'curio.ui'

const unreachable = () => ({ code: 'unreachable', message: "The computer with this library can't be reached", said: [{ id: 'library.remote.unreachable' }] })

/** One request of the computer; what fails is thrown as the shell throws it, a text or `{ code, message, said }`, the latter with the answer's `status`. */
async function request(path, init = {}) {
  let r
  try {
    r = await fetch(path, init)
  } catch {
    throw unreachable()
  }
  const json = r.headers.get('Content-Type')?.includes('json')
  if (r.ok) return json ? r.json() : r.arrayBuffer()
  const e = json ? await r.json() : { code: 'failed', message: `${r.status} ${r.statusText}` }
  throw typeof e === 'object' ? { ...e, status: r.status } : e
}

const post = (body) => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body ?? {}) })

/** The page starts anew where what it shows is no longer its to show: the ids may mean other items since a backup was restored or Curio updated, or this device or library was taken off the list. */
function leaveIfOver(code) {
  if (!opened) return
  if (code === 'reopened' || code === 'sign_in') location.reload()
  else if (code === 'not_shared') location.assign('/')
}

async function ask(path, init = {}) {
  try {
    return await request(BASE + path, { ...init, headers: { ...init.headers, ...(opened && { 'X-Curio-Opened': opened }) } })
  } catch (e) {
    leaveIfOver(e.code)
    throw e
  }
}

const command = (name, args) => ask(`/call/${name}`, post(args))

/** How long a piece may make no progress before it is sent again. */
const STALLED_MS = 45000

/** Files sent to the library (src/core/remote/uploads.rs). Each answers where the upload stands: `{ id, offset, size, state, item, outcome, error }`. */
export const uploads = {
  begin: (what) => ask('/uploads', post(what)),
  state: (id) => ask(`/uploads/${id}`),
  cancel: (id) => ask(`/uploads/${id}`, { method: 'DELETE' }),
  /** Sends the piece that begins at `offset`; `onSent` hears how much of it has left. Only this kind of request tells of that. */
  piece: (id, offset, piece, onSent, signal) => new Promise((ok, fail) => {
    const x = new XMLHttpRequest()
    let stalled = null
    const going = () => {
      clearTimeout(stalled)
      stalled = setTimeout(() => x.abort(), STALLED_MS)
    }
    const stop = () => x.abort()
    x.open('PATCH', `${BASE}/uploads/${id}`)
    x.responseType = 'json'
    x.setRequestHeader('Content-Type', 'application/offset+octet-stream')
    x.setRequestHeader('Upload-Offset', offset)
    if (opened) x.setRequestHeader('X-Curio-Opened', opened)
    x.upload.onprogress = (e) => {
      going()
      onSent(e.loaded)
    }
    x.onload = () => {
      if (x.status >= 200 && x.status < 300 && x.response) return ok(x.response)
      const e = { code: 'failed', message: `${x.status} ${x.statusText}`, ...x.response, status: x.status }
      leaveIfOver(e.code)
      fail(e)
    }
    x.onerror = x.onabort = () => fail(unreachable())
    x.onloadend = () => {
      clearTimeout(stalled)
      signal.removeEventListener('abort', stop)
    }
    signal.addEventListener('abort', stop)
    going()
    x.send(piece)
  }),
}

// ------------------------------------------------------------------ signing in

const libraryPage = (id) => `/l/${encodeURIComponent(id)}/`

/** The libraries this device may open. */
export const sharedLibraries = () => request(`${ROOT}/libraries`)
export const enterLibrary = (id) => location.assign(libraryPage(id))

/** Signs this device in with the code shown or a link's secret. */
export const signIn = (code, name) => request(`${ROOT}/pair`, post({ code, name }))

export async function signOut() {
  await request(`${ROOT}/leave`, post()).catch(() => {})
  location.assign('/')
}

/** What a page asks before its library: `{ step: 'signIn', computer }`, `{ step: 'libraries', computer, libraries }`, `{ step: 'problem', error }`, or null when the library is there to show. */
export async function arrive() {
  try {
    if (library) {
      follow()
      start = await ask('/start')
      opened = start.opened
      return null
    }
    return await atTheDoor()
  } catch (e) {
    stopFollowing()
    if (e.code === 'sign_in') return atTheDoor().catch((error) => ({ step: 'problem', error }))
    if (e.code !== 'not_shared') return { step: 'problem', error: e }
    location.replace('/')
    return new Promise(() => {})
  }
}

async function atTheDoor() {
  const hub = await request(`${ROOT}/hello`)
  return hub.signedIn ? { step: 'libraries', computer: hub.name, libraries: await sharedLibraries() } : { step: 'signIn', computer: hub.name }
}

// ------------------------------------------------------------------ commands

const ownLanguage = () => {
  const known = languages()
  const asked = navigator.languages.flatMap((l) => [l, l.split('-')[0]])
  return asked.find((l) => known.includes(l)) || 'en'
}

/** Has the browser save what an address of this computer's gives. */
export function saveAs(url, name = '') {
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
}

// what the first read of the library gave, until the window asks for it
let start = null

// Curio's own formats are drawn by the window itself
const ownPage = (x) => x.plugin.startsWith('builtin.')

/** The downloader plugins switched on, with the options this device may choose (src/core/session/downloaders.rs); `more` when the computer has others. */
const downloadersHere = (all) => all.filter((d) => d.enabled).map((d) => {
  const options = d.options.filter((o) => o.kind === 'select' || o.kind === 'boolean')
  return { ...d, options, settings: null, more: !!d.settings || options.length < d.options.length }
})

// what `contributions` gave the plugins to open, for the toolbar's Plugins menu
let pluginsShown = []

/** The API's window operations, which this page answers itself; app/windowRequests.js fills them in. */
export const pageOps = {}

/** Commands about this window or device rather than the library. Those that answer nothing have nothing to do in a browser. */
const own = {
  async startup() {
    const s = start || (await ask('/start'))
    start = null
    opened = s.opened
    // what changes while the page reads the library for the first time has to reach it
    await Promise.race([following, new Promise((ok) => setTimeout(ok, FOLLOW_FIRST_MS))])
    document.title = `${s.name} - Curio`
    return { ...s, safeMode: false, libraries: [s.current], libGen: 1, problems: [], warnings: [], platform: 'web', mediaBase: null, configDir: '', portable: false, materials: [] }
  },
  startup_painted: () => null,
  language: () => ({ system: ownLanguage() }),
  library_list: async () => (await sharedLibraries()).map((l) => ({ path: libraryPage(l.id), id: l.id, name: l.name, icon: l.icon, color: l.color, current: l.id.toLowerCase() === library?.toLowerCase(), openElsewhere: false, exists: l.available })),
  // the page is gone before anything could be done after this
  open_library: ({ path }) => new Promise(() => location.assign(path)),
  // an item's own window is a tab
  open_item_window: async ({ ids }) => {
    const rows = new Map((await command('item_summaries', { ids })).map((r) => [r.id, r.uid]))
    window.open(`./?${new URLSearchParams({ items: ids.map((id) => rows.get(id)).filter(Boolean).join(','), lib: library })}`, '_blank')
  },
  contributions: async () => {
    const c = await command('contributions')
    await pages.find(c.elsewhere)
    const here = (x) => ownPage(x) || !!pages.base(x.plugin)
    const shown = { ...c, windows: c.windows.filter(here), actions: c.actions.filter((a) => a.opens && here(a)), downloaders: downloadersHere(c.downloaders), views: c.views.filter(here), viewers: c.viewers.filter(here), viewerTools: c.viewerTools.filter(here), viewerKeys: c.viewerKeys.filter(here), widgets: c.widgets.filter((w) => !w.page || here(w)) }
    pluginsShown = pages.plugins(shown)
    return shown
  },
  plugin_list: () => pluginsShown,
  ui_settings_load: () => localStorage.getItem(SETTINGS),
  ui_settings_save: ({ json }) => localStorage.setItem(SETTINGS, json),
  ui_settings_changed: () => null,
  ui_sync: () => null,
  save_text: ({ name, content }) => {
    const url = URL.createObjectURL(new Blob([content], { type: 'text/plain' }))
    saveAs(url, name)
    setTimeout(() => URL.revokeObjectURL(url), 60000)
    return true
  },
  pick_text_file: () => new Promise((ok) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.onchange = async () => ok({ name: input.files[0].name, text: await input.files[0].text() })
    input.oncancel = () => ok(null)
    input.click()
  }),
  open_url: ({ url }) => void window.open(url, '_blank', 'noopener'),
  // a remote window arranges itself without moving the panels of the others
  library_json: ({ name, set }) => {
    if (name !== 'layout') return command('library_json', { name, set })
    const key = `curio.layout.${library}`
    if (set !== undefined) localStorage.setItem(key, JSON.stringify(set))
    return JSON.parse(localStorage.getItem(key) || 'null')
  },
  // another window can't be dropped on from a tab
  pointer_over_other_window: () => false,
  page_jobs: () => [],
  page_reads: () => [],
}
for (const name of ['window_look', 'theme_shown', 'reveal_window', 'media_codecs_found', 'take_drops', 'api_window_ready', 'viewer_page']) own[name] = () => null

// ------------------------------------------------------------------ in Tauri's place

const callbacks = new Map()
let lastId = 0
// event name to the ids of its listeners' callbacks
const listeners = new Map()

function emit(event, payload) {
  for (const id of listeners.get(event) || []) callbacks.get(id)?.({ event, id, payload })
}

const pages = pagesFor({
  base: BASE,
  library,
  opened: () => opened,
  addresses: (plugins) => request(`${ROOT}/pages/${library}?plugins=${encodeURIComponent(plugins)}`),
  uids: async (ids) => (ids.length ? (await command('item_summaries', { ids })).map((r) => r.uid) : []),
  refused: leaveIfOver,
  unreachable,
  emit,
  hears: (event) => !!listeners.get(event)?.size,
  open: { address: own.open_url, items: own.open_item_window },
})
Object.assign(own, pages.commands)
/** The address of a plugin's files on this device, without a slash at the end. */
export const pageBase = pages.base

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
  'plugin:window|close': () => window.close(),
}

// ------------------------------------------------------------------ events

const RETRY_MS = 1000
const RETRY_MOST_MS = 30000
/** How long the first read waits for the events; without them the page still works. */
const FOLLOW_FIRST_MS = 3000
/** How long the connection may be gone before the window says so; a phone waking up or changing networks has it back in less. */
const LOST_MS = 6000
let socket = null
let stopped = false
let tries = 0
let retry = null
let lost = null
let heard = null
const following = new Promise((ok) => (heard = ok))

/** Follows the library's events. After a gap everything on show is read again, since nothing is sent twice. */
function follow() {
  clearTimeout(retry)
  if (socket || stopped) return
  let ready = false
  const s = (socket = new WebSocket(`${location.origin.replace(/^http/, 'ws')}${BASE}/events${opened ? `?opened=${opened}` : ''}`))
  s.onmessage = ({ data }) => {
    const e = JSON.parse(data)
    if (e.kind !== 'ready') return emit('lib', e)
    ready = true
    tries = 0
    forgive()
    emit('link', { lost: false })
    heard()
    // the library was read before this connection
    if (opened) {
      opened = e.opened
      emit('lib', { kind: 'missed' })
    }
  }
  s.onclose = () => {
    socket = null
    if (stopped) return
    if (!document.hidden) miss()
    // a browser doesn't say why it was refused
    if (!ready && opened) ask('/start').catch(() => {})
    const wait = Math.min(RETRY_MOST_MS, RETRY_MS * 2 ** tries++)
    retry = setTimeout(follow, wait * (0.7 + Math.random() * 0.6))
  }
}

const miss = () => (lost ??= setTimeout(() => emit('link', { lost: true }), LOST_MS))
function forgive() {
  clearTimeout(lost)
  lost = null
}

function stopFollowing() {
  stopped = true
  clearTimeout(retry)
  forgive()
  socket?.close()
}

/** Tries the connection now rather than when its turn comes. */
export const reconnect = () => {
  tries = 0
  follow()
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
      if (cmd === 'api') return pageOps[args.op] ? pageOps[args.op](args.args ?? {}) : command(args.op, args.args)
      if (own[cmd]) return own[cmd](args ?? {})
      return command(cmd, args)
    },
  }
  // a phone taken out of the pocket, or a network that came back, needn't wait for the next try
  const sooner = () => {
    if (!library || socket || document.hidden) return
    miss()
    reconnect()
  }
  addEventListener('online', sooner)
  document.addEventListener('visibilitychange', () => {
    // nobody is told meanwhile, and a clock stopped with the page would run out the moment it is back
    if (document.hidden) forgive()
    else sooner()
  })
}
