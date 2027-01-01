// The API's window operations (src/core/api/operations/mod.rs, `in_window`): the main window does what a call asks and answers it, and tells what it shows for the API's events.
import { watch } from 'vue'
import { getCurrentWindow } from '../platform/windowFrame.js'
import { call, on } from '../platform/ipc.js'
import { openedNow } from '../platform/fileUrls.js'
import { pageOps, remote } from '../platform/webBridge.js'
import { openPluginPage } from '../plugins/pluginActions.js'
import { S, emptyFilters, sameLibrary } from './state.js'
import { afterOpen, switching } from './boot.js'
import { saveUi, flushUi } from './preferences.js'
import { byTouch } from '../shared/touch.js'
import { filterByField, filterByTag, listInView, scopeTitle, setScope, showAll } from '../library/navigation.js'
import { viewKey } from '../layout/widgets.js'
import { fullQuery } from '../filters/query.js'
import { ensureCells, ensureItems, indexOf, requestSearch, searched } from '../library/results.js'
import { cardInfo } from '../display/cardInfo.js'
import { clampSize } from '../display/cardSize.js'
import { badgeShown, L } from '../layout/arrangement.js'
import { loadDetail, selectOnly } from '../library/selection.js'
import { toast } from './notify.js'
import { viewerFile, itemFiles, loadViewerFiles } from '../viewer/session.js'

class Refused extends Error {
  constructor(code, message) {
    super(message)
    this.code = code
  }
}

const SHOW = { smart: 'smartFolder', root: 'location', rootdir: 'locationFolder', roots: 'locations' }

// asked for with row numbers of one library, or answered with them; the others ask or tell the person something, whatever is open
const OF_LIBRARY = new Set(['selection.set', 'view.get', 'view.show', 'view.setSearch', 'view.showWith', 'view.showItems', 'view.cards', 'view.setFilters', 'selection.menu', 'viewer.open', 'viewer.close', 'viewer.current', 'ui.pickTags', 'ui.pickFolders', 'ui.pickField'])
const CATCH_UP_MS = 5000

const another = () => new Refused('library_closed', 'Another library was opened meanwhile. Try again.')

/** Waits until the page shows the library a call is about, as it may still be on its way there. Every library numbers its rows from 1, so in another one the call would act on something else. */
async function shows(opened) {
  const by = Date.now() + CATCH_UP_MS
  let went = false
  for (;;) {
    if (switching()) went = true
    else if (openedNow() === opened) return
    // it left that library, or never comes to it
    else if (went || Date.now() > by) throw another()
    await new Promise((r) => setTimeout(r, 20))
  }
}

/** What `f` answers, unless the page goes to another library until then. */
async function here(f) {
  const same = sameLibrary()
  const got = await f()
  if (!same()) throw another()
  return got
}

/** How cards look here, as set in Display. */
function displayState() {
  const l = L()
  return { size: clampSize(l.size, l.layout), name: !!l.showName, extension: !!l.showExt, badge: badgeShown(l), fields: [...(l.cardFields || [])] }
}

/** What the window shows, as view.get answers and view.changed tells. */
function viewState() {
  const sc = S.scope
  return { show: SHOW[sc.kind] || sc.kind, id: (sc.kind !== 'listed' && sc.ids) || sc.id || null, path: sc.path ?? null, name: scopeTitle(), search: S.search, query: fullQuery(), count: S.results.total ?? S.results.ids.length, view: S.view, sample: { text: S.ui.fontSample?.text || '' }, display: displayState() }
}

/** Where the pointer was last, for ui.menu. */
export const pointer = { x: 0, y: 0 }

/** The menu of the items selected on a View plugin's page, which App.vue holds there. */
export const itemMenu = { show: null }

const CARDS_MS = 4000
/** The rows of these items and what their card fields need, once both are here. */
async function rowsShown(ids) {
  const by = Date.now() + CARDS_MS
  for (;;) {
    ensureItems(ids)
    ensureCells(ids)
    if (ids.every((id) => S.items.has(id) && S.cells.has(id)) || Date.now() > by) return
    await new Promise((r) => setTimeout(r, 15))
  }
}

/** Asks the person (app/ApiAsk.vue); resolves with the answer, or null when cancelled. */
function ask(call, what) {
  if (S.apiAsk) throw new Refused('busy', 'The window is already asking something')
  return new Promise((resolve) => (S.apiAsk = { ...what, call, resolve }))
}

/** Answers what the window is asking; null when the person doesn't want to say. */
export function answerAsked(v) {
  const a = S.apiAsk
  if (!a) return
  S.apiAsk = null
  a.resolve(v)
}

/** Asks the person over this window, as a page's question is asked: a tool's own confirmation or folder pick. */
export const askHere = (what) => ask(null, what)

function filterInResults(ids) {
  if (!ids.length) return []
  const want = new Set(ids)
  const found = new Set()
  for (const id of S.results.ids) if (want.has(id) && found.add(id).size === want.size) break
  return found.size === want.size ? [...ids] : ids.filter((id) => found.has(id))
}

// back from a View page, items it selected that the grid doesn't show are let go, so no key acts on what can't be seen
watch(() => S.view, (v, was) => {
  if (!was?.startsWith('view:') || v.startsWith('view:')) return
  const kept = filterInResults(S.selected)
  if (kept.length === S.selected.length) return
  S.selected = kept
  loadDetail()
})

const OPS = {
  'library.switch': async ({ path }) => {
    await flushUi()
    await call('open_library', { path })
    await afterOpen()
    return {}
  },
  // a View plugin's page is what the window shows, so the items it lists can be selected; the grid's are those in its results
  'selection.set': ({ ids }) => {
    const shown = S.view.startsWith('view:') ? ids : filterInResults(ids)
    const last = shown.length ? indexOf(shown[shown.length - 1]) : null
    S.selected = shown
    S.anchor = last
    S.focus = last
    if (last != null) S.revealAt = last
    if (byTouch() && !S.view.startsWith('view:')) S.picking = shown.length > 1 ? 'many' : shown.length === 1 && 'one'
    loadDetail()
    return { selected: shown.length, notShown: ids.length - shown.length }
  },
  'selection.menu': async () => {
    if (S.selected.length) await itemMenu.show?.({ type: 'contextmenu', clientX: pointer.x, clientY: pointer.y })
    return { success: true }
  },
  'view.get': () => viewState(),
  'view.cards': async ({ ids }) => {
    await rowsShown(ids)
    return ids.map((id) => cardInfo(id))
  },
  'view.show': async ({ kind, id }) => {
    setScope(kind, id)
    await searched()
    return viewState()
  },
  'view.setSample': ({ text }) => {
    S.ui.fontSample = { text: text ?? S.ui.fontSample?.text ?? '' }
    saveUi()
    return viewState()
  },
  'view.setDisplay': ({ size }) => {
    const l = L()
    l.size = clampSize(size, l.layout)
    saveUi()
    return viewState()
  },
  'view.setSearch': async ({ text }) => {
    S.search = text
    requestSearch()
    await searched()
    if (S.queryError) throw new Refused('bad_request', S.queryError)
    return viewState()
  },
  'view.showItems': async ({ ids, title, plugin, view }) => {
    const v = S.contrib.views?.find((x) => x.plugin === plugin && (view == null || x.id === view))
    if (!v) throw new Refused('not_found', `${plugin} has no view ${view ?? ''}`.trim())
    const shown = listInView(viewKey(v), ids && { ids, title })
    if (shown && ids) await searched()
    return { shown }
  },
  'view.showWith': async ({ tag, field, value }) => {
    if (tag != null) filterByTag(tag)
    else filterByField(field, value)
    await searched()
    return viewState()
  },
  'view.setFilters': async (f) => {
    Object.assign(S.filters, emptyFilters(), f)
    requestSearch()
    await searched()
    return viewState()
  },
  // `file`: one of the files grouped into the item, shown in its place when the viewer steps through it (loadViewerFiles)
  'viewer.open': async ({ id, file }) => {
    let i = indexOf(id)
    if (i == null) {
      showAll()
      await here(searched)
      i = indexOf(id)
    }
    if (i == null) throw new Refused('not_found', 'The item is in the trash or hidden by a locked filter')
    const [row] = await here(() => call('item_summaries', { ids: [id] }).catch(() => []))
    if (row && row.status !== 'Ok') throw new Refused('failed', row.status === 'Offline' ? "The item's storage is offline" : "The item's file is missing")
    if (!S.scope.view) S.view = 'grid'
    selectOnly(id, i)
    S.viewer = { index: i, id }
    // the files are read again, as the file may have been grouped in just now
    if (file != null) {
      await here(() => loadViewerFiles(id, row?.parts))
      if (S.viewer?.id === id && itemFiles().includes(file)) S.viewer.file = file
    }
    return {}
  },
  'viewer.close': () => {
    const open = !!S.viewer
    S.viewer = null
    return { closed: open }
  },
  'viewer.current': () => ({ id: S.viewer?.id ?? null, file: viewerFile() }),
  'ui.notify': ({ text, kind }) => {
    toast(text, kind)
    return {}
  },
  'ui.confirm': (a, id) => ask(id, { kind: 'confirm', ...a }).then((ok) => ({ ok: !!ok })),
  'ui.prompt': (a, id) => ask(id, { kind: 'prompt', ...a }).then((value) => ({ value })),
  'ui.pickTags': (a, id) => ask(id, { kind: 'tags', ...a }).then((tags) => ({ tags })),
  'ui.pickFolders': (a, id) => ask(id, { kind: 'folders', ...a }).then((folders) => ({ folders })),
  'ui.pickField': (a, id) => ask(id, { kind: 'field', ...a }).then((key) => ({ key })),
  'ui.pickColor': (a, id) => ask(id, { kind: 'color', ...a }).then((color) => ({ color })),
  'ui.menu': (a, id) => ask(id, { kind: 'menu', ...a }).then((choice) => ({ id: choice })),
  // not an operation of its own: a browser extension asking for a token (core/api/pair.rs); the answer is the libraries allowed, none for all
  'pair.ask': (a, id) => ask(id, { kind: 'pair', ...a }).then((libraries) => (libraries ? { ok: true, libraries } : { ok: false })),
  // not an operation of its own: an address a plugin takes over opens its page (core/api/operations/mod.rs, hand_over)
  'plugin.open': async ({ plugin, opens, run }) => {
    await openPluginPage(plugin, opens, run || {})
    return { success: true }
  },
}

const KIND = Object.fromEntries(Object.entries(SHOW).map(([kind, what]) => [what, kind]))
const rowsOf = async (uids) => (await call('item_summaries_by_uid', { uids })).map((r) => r.id)
async function summaryOf(uid) {
  const [row] = await call('item_summaries_by_uid', { uids: [uid] })
  if (!row) throw new Refused('not_found', 'There is no such item')
  return row
}
const rowOf = async (uid) => (await summaryOf(uid)).id

// what Curio's tools and widgets ask of the library's window, where that is this page; the arguments are the API's, as src/core/api/operations/windows.rs takes them
const PAGE_OPS = {
  'view.get': OPS['view.get'],
  'view.show': ({ what, id = 0 }) => OPS['view.show']({ kind: KIND[what] || what, id }),
  'selection.set': async ({ ids }) => OPS['selection.set']({ ids: await rowsOf(ids) }),
  'viewer.open': async ({ id }) => {
    const row = await summaryOf(id)
    return OPS['viewer.open'](row.part_of == null ? { id: row.id } : { id: row.part_of, file: row.id })
  },
  'item.open': async ({ id }) => call('open_item_window', { ids: [await rowOf(id)] }),
}

/** Answers the API's calls for this window: the main window all of them, a Window plugin's window the questions its page asks. */
export async function serveWindowApi() {
  if (S.itemWindow) return
  if (remote) Object.assign(pageOps, PAGE_OPS)
  const me = getCurrentWindow().label
  pointer.x = innerWidth / 2
  pointer.y = innerHeight / 3
  window.addEventListener('pointermove', (e) => ((pointer.x = e.clientX), (pointer.y = e.clientY)), { passive: true })
  await on('api-window', async ({ id, op, args, to }) => {
    if ((to || 'main') !== me) return
    const reply = (r) => call('api_window_reply', { id, ...r }).catch(() => {})
    try {
      const f = OPS[op]
      if (!f) throw new Refused('unknown_operation', `The window can't do ${op}`)
      const of = args?.opened && OF_LIBRARY.has(op)
      if (of) await shows(args.opened)
      const ask = () => f(args || {}, id)
      reply({ ok: (await (of ? here(ask) : ask())) ?? {} })
    } catch (e) {
      reply({ error: { code: e?.code || 'failed', message: String(e?.message ?? e) } })
    }
  })
  // the caller stopped waiting
  await on('api-window-cancel', (id) => S.apiAsk?.call === id && answerAsked(null))
  // a plugin window, a tool's and Settings answer only what is asked of them
  if (S.pluginWindow || S.prefsWindow || S.toolWindow) return
  call('api_window_ready').catch(() => {})
  // what is shown, once its search is done; a change to the items alone isn't one
  let told = null
  let timer = null
  // a search that finds the same items leaves resultsVer as it is, so its end counts too
  watch([() => S.resultsVer, () => S.searching, () => S.view, () => S.startup.current, () => JSON.stringify([S.ui.fontSample, displayState()])], () => {
    clearTimeout(timer)
    timer = setTimeout(() => {
      if (S.searching || !S.libOpen) return
      const v = viewState()
      const key = JSON.stringify([S.startup.current, v.show, v.id, v.path, v.search, v.query, v.view, v.sample, v.display])
      if (key === told) return
      told = key
      call('window_shown', { what: 'view', value: v }).catch(() => {})
    }, 200)
  })
  watch([() => S.viewer?.id ?? null, viewerFile], ([id, file]) => call('window_shown', { what: 'viewer', value: { id, file } }).catch(() => {}))
}
