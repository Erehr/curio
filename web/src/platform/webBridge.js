// A library on another computer, or one the app for Android keeps on its phone and asks the same way. Its commands, files and events come from there (src/core/remote/), so the rest of the window runs unchanged.
// In a browser no Tauri stands behind the page: this takes its place under `@tauri-apps/api`, and what belongs to the device is done here. A window of Curio's and the app for Android ask through this device's own door (src/core/remote/client.rs), and leave to their shell what belongs to this device.
// Imported first by main.js, before anything asks which window it is in.
import { languages } from '../shared/i18n.js'
import { pagesFor } from './webPages.js'

const shell = window.__TAURI_INTERNALS__
/** Whether the page runs in a browser rather than in a window of Curio's. */
export const browser = !shell
/** Whether it is the app for Android (src/android/): one page filling the screen as in a browser, with a shell that keeps the settings, the computers and libraries of the phone. */
export const android = !browser && /Android/.test(navigator.userAgent)
/** Whether it is a window on a desktop, with a frame of its own and others beside it. */
export const windowed = !browser && !android

// a window of Curio's says in its address whose library it shows, `<computer>.<library>`, and where it asks for it (src/desktop/network.rs)
const given = new URLSearchParams(browser ? '' : location.search)
const door = given.get('door')?.match(/^http:\/\/127\.0\.0\.1:\d+\/\w+$/)?.[0]
const place = door ? given.get('network')?.match(/^([\w-]+)\.([\w-]+)$/) : null

/** Whether the library is asked for as one on another computer is; in the app always. */
export const remote = browser || android || !!place
/** Whether the library is one the app keeps on its phone (src/android/host.rs), whose owner this window is. */
export const onPhone = android && place?.[1] === 'here'
/** Whether plugins' hidden pages do their work in this window (plugins/pageJobs.js): those of a library kept on this computer or phone. */
export const runsPages = !remote || onPhone

/** The library this page shows, in a browser from its address (`/l/<library>/`); without one the page signs in or offers the libraries. */
const library = (place ? place[2] : browser && location.pathname.match(/^\/l\/([\w-]+)\//)?.[1]) || null

/** Where plugins' pages come from. */
export const pagesOrigin = place ? new URL(door).origin : location.origin
const ROOT = place ? `${door}/${place[1]}/r/v1` : '/r/v1'
const BASE = `${ROOT}/l/${library}`
/** Where the library's files are read from. */
export const remoteMedia = `${BASE}/media`

// the opening of the library the ids on this page come from, and how many had been given out by the newest answer (`Ctx::seen` in src/core/library/mod.rs); they stay good while the computer still knows it and has lost none of them
let opened = null
/** The opening the ids on this page are good for, as the app's shell sends it with them. */
export const openedAs = () => opened
/** Keeps what an answer says of the ids in it, unless a newer one came before it. */
function note(seen) {
  if (!seen) return
  const [[at, ids], [was, had]] = [seen, opened || ''].map((s) => s.split('-'))
  if (at !== was || Number(ids) > Number(had)) opened = seen
}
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
  note(r.headers.get('X-Curio-Opened'))
  if (r.ok) return json ? r.json() : r.arrayBuffer()
  const e = json ? await r.json() : { code: 'failed', message: `${r.status} ${r.statusText}` }
  throw typeof e === 'object' ? { ...e, status: r.status } : e
}

const post = (body) => ({ method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body ?? {}) })

let beforeAnew = () => {}
/** `note` is called before the page starts anew on the library it shows. */
export const onStartAnew = (note) => (beforeAnew = note)

/** The page starts anew where what it shows is no longer its to show: the ids may mean other items since a backup was restored or Curio updated, or this device or library was taken off the list. */
function leaveIfOver(code) {
  if (!opened) return
  if (code === 'reopened') beforeAnew()
  if (code === 'reopened' || code === 'sign_in' || (code === 'not_shared' && !browser)) location.reload()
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
  /** Sends the piece that begins at `offset`; `onSent` hears how much of it has left. */
  piece: async (id, offset, piece, onSent, signal) => sendPiece(id, offset, piece instanceof Blob ? piece : await piece.blob(), onSent, signal),
}

// only this kind of request tells how much of it has left
function sendPiece(id, offset, piece, onSent, signal) {
  return new Promise((ok, fail) => {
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
  })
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

/** What a page asks before its library: `{ step: 'signIn', computer }`, `{ step: 'libraries', computer, libraries }`, `{ step: 'choose' }` in the app, `{ step: 'problem', error }`, or null when the library is there to show. */
export async function arrive() {
  if (android && !library) return { step: 'choose' }
  try {
    if (library) {
      follow()
      start = await ask('/start')
      note(start.opened)
      return null
    }
    return await atTheDoor()
  } catch (e) {
    stopFollowing()
    if (!browser) return { step: 'problem', error: e }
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

/** The language chosen in Settings, null for none or one this build doesn't carry; `saved` are the settings where the browser doesn't keep them. */
function chosenLanguage(saved) {
  try {
    const { language } = JSON.parse(saved ?? localStorage.getItem(SETTINGS))
    return languages().includes(language) ? language : null
  } catch {
    return null
  }
}

/** Has the browser save what an address of this computer's gives. */
function saveAs(url, name = '') {
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
}

// browsers drop the downloads after the tenth begun within a second
const SAVE_GAP_MS = 150
/** Saves items' files on this device; resolves to how many, or to nothing where the person or the browser sees to it. */
export async function saveItems(ids) {
  if (!browser) return shell.invoke('network_save', { ids })
  for (const id of ids) {
    const url = `${remoteMedia}/o/${id}?save=1`
    // answered once few enough are on their way, as they would take every connection the window has
    while (ids.length > 1 && (await fetch(url, { method: 'HEAD' })).status === 202);
    saveAs(url)
    await new Promise((ok) => setTimeout(ok, SAVE_GAP_MS))
  }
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

async function startFacts() {
  const s = start || (await ask('/start'))
  start = null
  note(s.opened)
  // what changes while the page reads the library for the first time has to reach it
  await Promise.race([following, new Promise((ok) => setTimeout(ok, FOLLOW_FIRST_MS))])
  // the addresses of files name the opening alone, so what a browser keeps of them stays good as items are added
  return { ...s, opened: s.opened.split('-')[0] }
}

// a remote window arranges itself without moving the panels of the others
const LAYOUT_KEY = `curio.layout.${place ? place[0] : library}`

/** Commands about this window or device rather than the library. Those that answer nothing have nothing to do in a browser. */
const own = {
  async startup() {
    const s = await startFacts()
    document.title = `${s.name} - Curio`
    return { ...s, safeMode: false, libraries: [s.current], libGen: 1, problems: [], warnings: [], platform: 'web', mediaBase: null, configDir: '', portable: false, materials: [] }
  },
  startup_painted: () => null,
  language: () => ({ system: ownLanguage(), current: chosenLanguage() }),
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
    const shown = { ...c, windows: c.windows.filter(here), actions: c.actions.filter((a) => a.opens && here(a)), downloaders: onPhone ? c.downloaders : downloadersHere(c.downloaders), views: c.views.filter(here), viewers: c.viewers.filter(here), viewerTools: c.viewerTools.filter(here), viewerKeys: c.viewerKeys.filter(here), widgets: c.widgets.filter((w) => !w.page || here(w)) }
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
  library_json: ({ name, set }) => {
    if (name !== 'layout') return command('library_json', { name, set })
    if (set !== undefined) localStorage.setItem(LAYOUT_KEY, JSON.stringify(set))
    return JSON.parse(localStorage.getItem(LAYOUT_KEY) || 'null')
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
  origin: pagesOrigin,
  connect,
  library,
  opened: () => opened,
  addresses: (plugins) => request(`${ROOT}/pages/${library}?plugins=${encodeURIComponent(plugins)}`),
  uids: async (ids) => (ids.length ? (await command('item_summaries', { ids })).map((r) => r.uid) : []),
  refused: leaveIfOver,
  unreachable,
  emit,
  hears: (event) => !!listeners.get(event)?.size,
  open: { address: (args) => inPlace('open_url', args), items: (args) => inPlace('open_item_window', args) },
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
const RETRY_MOST_MS = 10000
/** How long the first read waits for the events; without them the page still works. */
const FOLLOW_FIRST_MS = 3000
/** How long the connection may be gone before the window says so; a phone waking up or changing networks has it back in less. */
const LOST_MS = 6000
/** How long the computer may be silent before a connection to it counts as dead; it says that it is there every 25 s (`PING` in src/core/remote/service.rs). */
const SILENT_MS = 60000
/** The same where a dead one is likely: the page woke up, or the network came back. */
const SILENT_AWAKE_MS = 35000
const LOOK_MS = 5000
let events = null
let stopped = false
let tries = 0
let retry = null
let lost = null
let heard = null
const following = new Promise((ok) => (heard = ok))

const connections = new Set()

/** A connection to an address of the library's computer: `told` hears each message, `ended` that it is over, unless it was closed here. */
function connect(path, told, ended) {
  const url = new URL(path, location.href)
  url.protocol = url.protocol.replace('http', 'ws')
  const s = new WebSocket(url)
  const c = {
    heard: Date.now(),
    close() {
      connections.delete(c)
      s.onmessage = s.onclose = null
      s.close()
    },
    end() {
      c.close()
      ended()
    },
  }
  s.onmessage = ({ data }) => {
    c.heard = Date.now()
    told(JSON.parse(data))
  }
  s.onclose = c.end
  connections.add(c)
  return c
}

/** Ends the connections that heard nothing for `most`: where the way to the computer is gone, a browser may never say so. */
function endSilent(most) {
  for (const c of connections) if (Date.now() - c.heard > most) c.end()
}

/** Follows the library's events. After a gap everything on show is read again, since nothing is sent twice. */
function follow() {
  clearTimeout(retry)
  if (events || stopped) return
  let ready = false
  const told = (e) => {
    if (e.kind === 'here') return
    if (e.kind !== 'ready') return emit('lib', e)
    ready = true
    tries = 0
    forgive()
    // while the computer is away its copy on this device answers, as it was then; `barred` when Android may be what keeps the app from that computer
    emit('link', { lost: false, copy: e.copy || null, barred: !!e.barred })
    heard()
    // the library was read before this connection
    if (opened) {
      note(e.opened)
      emit('lib', { kind: 'missed' })
    }
  }
  const ended = () => {
    events = null
    if (!document.hidden) miss()
    // a browser doesn't say why it was refused
    if (!ready && opened) ask('/start').catch(() => {})
    const wait = Math.min(RETRY_MOST_MS, RETRY_MS * 2 ** tries++)
    retry = setTimeout(follow, wait * (0.7 + Math.random() * 0.6))
  }
  events = connect(`${BASE}/events${opened ? `?opened=${opened}` : ''}`, told, ended)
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
  events?.close()
}

/** Tries the connection now rather than when its turn comes. */
const reconnect = () => {
  tries = 0
  follow()
}

/** One command of the page: about this window or device it is done here, anything else on the computer with the library. */
async function inPlace(cmd, args) {
  if (cmd === 'api') {
    if (!browser && SHELL_OPS.test(args.op)) return shell.invoke(cmd, args)
    if (pageOps[args.op]) return pageOps[args.op](args.args ?? {})
    return onPhone ? shell.invoke(cmd, args) : command(args.op, args.args)
  }
  if (onPhone && OWNER.has(cmd)) return shell.invoke('owner', { name: cmd, args: args ?? {} })
  const here = (!browser && (byShell[cmd] ?? (toShell.has(cmd) && ((a) => shell.invoke(cmd, a))))) || own[cmd]
  return here ? here(args ?? {}) : command(cmd, args)
}

// ------------------------------------------------------------------ in a window of Curio's

/** What the shell does whichever library is open: this computer's settings, windows, dialogs and list of libraries. */
const SHELL = new Set(['language', 'app_config', 'ui_settings_load', 'ui_settings_save', 'ui_settings_changed', 'ui_sync', 'theme_shown', 'window_look', 'reveal_window', 'quit_app', 'new_window', 'open_prefs_window', 'read_theme_file', 'pick_theme_file', 'clear_theme_file', 'save_text', 'pick_text_file', 'open_url', 'library_list', 'library_order', 'open_library', 'open_library_dialog', 'new_library', 'network_libraries', 'network_op', 'network_copy', 'network_transfer', 'auto_transfer', 'network_files', 'network_clipboard', 'handed_over', 'sharing_settings', 'sharing_op', 'api_window_ready', 'take_drops', 'media_codecs_found'])
const SHELL_OPS = /^(library\.(open|forget|place|rename|setLook)|clipboard\.\w+|app\.fonts)$/

const inShell = {
  async startup() {
    const [here, there] = await Promise.all([shell.invoke('startup'), startFacts()])
    const facts = { ...here, ...there, version: here.version, safeMode: false, libraries: [], libGen: 1, mediaBase: null }
    return onPhone ? facts : { ...facts, current: hereAs, problems: [], warnings: [] }
  },
  // two computers may have a library at the same path, and what this window keeps by it is not to mix
  sidebar: async (args) => ({ ...(await command('sidebar', args)), library: hereAs }),
  open_item_window: async ({ ids }) => {
    const rows = new Map((await command('item_summaries', { ids })).map((r) => [r.id, r.uid]))
    return shell.invoke('network_items', { uids: ids.map((id) => rows.get(id)).filter(Boolean) })
  },
  // the shell asks this window too, by numbers of its own (webPages.js)
  api_window_reply: (args) => (args.id < 0 ? own.api_window_reply(args) : shell.invoke('api_window_reply', args)),
}
const hereAs = place && `network:${place[0]}`

// ------------------------------------------------------------------ in the app for Android

/** What the app's shell does (src/android/); anything else about the device is done as in a browser. */
const PHONE = new Set(['startup_painted', 'app_config', 'api_token_op', 'api_window_ready', 'ui_settings_load', 'ui_settings_save', 'library_list', 'library_order', 'open_library', 'new_library', 'delete_library', 'move_library', 'open_library_folder', 'backup_restore', 'network_libraries', 'network_op', 'network_copy', 'network_transfer', 'auto_transfer', 'network_save', 'share', 'open_item', 'open_url', 'phone_look', 'phone_fullscreen', 'local_network', 'app_settings', 'qr_read', 'shared_list', 'shared_send', 'shared_links', 'shared_drop', 'sending_state', 'sending_op', 'storage_access', 'storage_folders', 'pick', 'media_codecs_found', 'plugin_add', 'plugin_settings_set', 'downloader_toggle'])

/** What it does for a library of the phone alone, whose window this is (src/core/session/owner.rs). */
const OWNER = new Set(['library_settings', 'maintenance', 'backup_list', 'managed_orphans', 'file_ops', 'transfer', 'location_dir_op', 'root_op', 'import_clashes', 'cancel_import', 'auto_import_get', 'auto_import_save', 'auto_import_allow', 'auto_import_run', 'plugin_list', 'plugin_op', 'plugin_settings_get', 'page_jobs', 'page_job_done', 'page_reads', 'page_read_done', 'downloads_page_claim', 'downloads_page_unopened', 'downloads_concurrency_set'])

const inPhone = {
  // before a library is there the shell alone has something to say
  startup: () => (opened ? inShell.startup() : shell.invoke('startup')),
  sidebar: (args) => (onPhone ? command('sidebar', args) : inShell.sidebar(args)),
  language: async () => ({ system: ownLanguage(), current: chosenLanguage(await shell.invoke('ui_settings_load')) }),
  api_window_reply: inShell.api_window_reply,
  // an item opens in the one page there is
  open_item_window: async ({ ids }) => {
    const [row] = await command('item_summaries', { ids: ids.slice(0, 1) })
    if (row) await pageOps['viewer.open']?.({ id: row.uid })
  },
  theme_shown: ({ theme }) => {
    const look = { color: solid(theme.tokens.bg), dark: theme.dark }
    if (look.color === looked?.color && look.dark === looked.dark) return null
    looked = look
    return shell.invoke('phone_look', look)
  },
}
let looked = null

/** A colour of the theme, written in any way CSS has, as #rrggbb. */
function solid(color) {
  const g = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d')
  g.fillStyle = color
  g.fillRect(0, 0, 1, 1)
  return `#${[...g.getImageData(0, 0, 1, 1).data.slice(0, 3)].map((n) => n.toString(16).padStart(2, '0')).join('')}`
}

const byShell = android ? inPhone : inShell
const toShell = android ? PHONE : SHELL
const bridged = !!place || android

/** In a window of Curio's on another computer's library and in the app, what `platform/ipc.js` calls instead of the shell. */
export const invokeThere = bridged ? inPlace : null
/** The library's events, and what plugins' pages ask of this window, come from the bridge there; the shell tells of the rest. */
const BRIDGED = ['lib', 'link', 'api-window', 'plugin-event']
export function listenThere(event, fn) {
  if (!bridged || !BRIDGED.includes(event)) return null
  const id = ++lastId
  callbacks.set(id, fn)
  plugin['plugin:event|listen']({ event, handler: id })
  return () => {
    plugin['plugin:event|unlisten']({ event, eventId: id })
    callbacks.delete(id)
  }
}

/** Shows what is open now, after a library of this computer took this one's place. */
export const startAnew = () => (place && !android ? location.replace('/') : location.reload())

if (browser) {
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
      return inPlace(cmd, args)
    },
  }
}

if (remote) {
  // a phone taken out of the pocket, or a network that came back, needn't wait for the next try
  const sooner = () => {
    if (!library || document.hidden) return
    endSilent(SILENT_AWAKE_MS)
    if (events) return
    miss()
    reconnect()
  }
  setInterval(() => endSilent(SILENT_MS), LOOK_MS)
  addEventListener('online', sooner)
  document.addEventListener('visibilitychange', () => {
    // nobody is told meanwhile, and a clock stopped with the page would run out the moment it is back
    if (document.hidden) forgive()
    else sooner()
  })
}
