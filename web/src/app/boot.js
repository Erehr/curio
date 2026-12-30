// A window's start, the switch to another library, and what it picks up again when it takes the focus.
import { markRaw, nextTick, toRaw } from 'vue'
import { getCurrentWindow, getCurrentWebview } from '../platform/windowFrame.js'
import { t } from '../shared/i18n.js'
import { call, on, saidText } from '../platform/ipc.js'
import { setMediaBase, setOpened } from '../platform/fileUrls.js'
import { forgetImages } from '../formats/imagePool.js'
import { answerAsked, serveWindowApi } from './windowRequests.js'
import { cancelDrag, carriedDrag } from './dragDrop.js'
import { dropAction } from './drops.js'
import { carryHere } from '../library/transfers.js'
import { S, folderOpen, isMainWindow, smartOpen, rootOpen, tagGroupOpen } from './state.js'
import { onPageDrops, onPagePaste, ownFiles } from '../platform/pageFiles.js'
import { android, arrive, browser, onStartAnew, remote, runsPages } from '../platform/webBridge.js'
import { installBackButton } from './backButton.js'
import { toast } from './notify.js'
import { clearSelection, loadDetail, selectOnly } from '../library/selection.js'
import { followKept } from '../library/offline.js'
import { followTransfers } from '../library/transfers.js'
import { backToPlace, notedPlace, notePlace, resetFilters } from '../library/navigation.js'
import { loadList, loadLists } from '../library/libraryLists.js'
import { resetResults, requestSearch, reshapeSoon, patchCardMeta, searchSoon, invalidateItems } from '../library/results.js'
import { edit } from '../library/edits.js'
import { dropGoneViews, watchWindowShape, shownL } from '../layout/arrangement.js'
import { cardFieldsFor } from '../display/listColumns.js'
import { loadThemeFile, refreshTheme } from './appearance.js'
import { pickUpUi, saveWaiting, openPrefs, withLibraryUi, sendUi, loadUi, receiveUi, WINDOW_ID, markReceived } from './preferences.js'
import { refreshSidebar, refreshSidebarSoon, clearRootDirs } from '../sidebar/sidebar.js'
import { refreshLibraries, openLibrary, saveLinks, addBrought, addPaths, folderShown, pollStatus } from '../library/lifecycle.js'
import { followPhone } from '../library/shares.js'
import { refreshDownloads, refreshDownloadThumbs, claimPageDownloads, notifyPageCancel } from '../tools/downloads.js'
import { dropOnTool, newRun } from '../tools/tools.js'
import { invalidateSeries } from '../reader/seriesState.js'

window.addEventListener('focus', async () => {
  await pickUpUi()
  loadThemeFile()
})
window.addEventListener('blur', saveWaiting)

/** The library opened with problems (damaged database, rejected restore): say so, offer the backups. */
function offerRestore(problems) {
  if (!problems?.length || !isMainWindow()) return
  S.dialogs.confirm = {
    title: t('app.restore.title'),
    body: t('app.restore.body', { problems: problems.join(' ') }),
    ok: () => openPrefs('backup'),
  }
}

function showWarnings(warnings) {
  if (!warnings?.length || !isMainWindow()) return
  toast(warnings.join(' '), 'error')
}

let openingPath = null
let openingPromise = null
export function afterOpen(target = null) {
  if (target && openingPath === target && openingPromise) return openingPromise
  openingPath = target
  const p = runAfterOpen().finally(() => {
    if (openingPromise === p) {
      openingPromise = null
      openingPath = null
    }
  })
  openingPromise = p
  return p
}
/** Whether the page is on its way to another library. */
export const switching = () => !!openingPromise

/** Leaves the field being typed in without the blur or change it saves on, which would write to the library opened now. */
function leaveField() {
  const field = document.activeElement
  if (!field?.matches('input, textarea')) return
  const unheard = (e) => e.stopImmediatePropagation()
  for (const type of ['blur', 'change']) window.addEventListener(type, unheard, true)
  field.blur()
  for (const type of ['blur', 'change']) window.removeEventListener(type, unheard, true)
}

/** Takes away the questions, notices with Undo, menus, pickers and drags of the library before: they hold its row numbers, which are other items, folders and tags in the next one. */
function letGoOfLibrary() {
  S.libVer++
  leaveField()
  cancelDrag()
  for (const k of Object.keys(S.dialogs)) if (k !== 'prefs' && k !== 'prefsTab') S.dialogs[k] = null
  S.toasts = S.toasts.filter((x) => !x.undo)
  answerAsked(null)
  // closes every menu, list and picker, as a press in a plugin's page does
  window.dispatchEvent(new CustomEvent('curio-frame-down'))
}

// each opening counts up, so one overtaken by a later switch stops where it is
let openSeq = 0
async function runAfterOpen() {
  const seq = ++openSeq
  letGoOfLibrary()
  refreshLibraries()
  const st = await call('startup')
  if (seq !== openSeq) return
  setMediaBase(st.mediaBase)
  setOpened(st.opened)
  forgetImages()
  S.startup = { ...S.startup, ...st, current: st.current }
  S.libOpen = !!st.current
  offerRestore(st.problems)
  showWarnings(st.warnings)
  resetResults()
  clearRootDirs()
  clearSelection()
  resetFilters()
  S.search = ''
  S.back = []
  S.fwd = []
  S.scanning = {}
  S.viewer = null
  S.view = 'grid'
  S.viewRun = null
  S.tagFocus = null
  S.tagPlace = 'all'
  S.tagTitle = ''
  S.tagSearch = ''
  S.viewSearch = {}
  S.viewLists = {}
  S.sideKey = null
  S.sideFocus = false
  S.sideFilter = ''
  S.sideScope = { empty: null, colors: [] }
  S.newFolder = null
  for (const map of [folderOpen, smartOpen, rootOpen, tagGroupOpen]) {
    for (const k of Object.keys(map)) delete map[k]
  }
  S.scrollTo = 0
  invalidateSeries()
  S.scope = { kind: 'all', id: 0 }
  S.sideSel = { kind: null, ids: [], anchor: null }
  S.sidebar = { counts: {}, folders: [], tags: [], tagGroups: [], smart: [], roots: [], fields: [], history: [], favorites: [] }
  if (!S.libOpen) return
  // the sidebar starts at once, beside the layout and the search, rather than after them
  const sidebar = refreshSidebar()
  if (S.prefsWindow) {
    refreshTheme()
    await sidebar
    return
  }
  // this library's own layout, which the app's other windows take too
  if (S.ui.layoutPerLibrary) {
    const ui = await withLibraryUi(toRaw(S.ui))
    if (seq !== openSeq) return
    S.ui = ui
    sendUi()
  }
  await loadLists()
  if (seq !== openSeq) return
  refreshTheme()
  requestSearch()
  await sidebar
  if (seq !== openSeq) return
  if (!S.itemWindow && !S.pluginWindow && !S.toolWindow) {
    dropGoneViews()
    refreshDownloads().then(claimPageDownloads)
  }
}

// ------------------------------------------------------------------ boot

function takeUi(saved) {
  try {
    if (saved) S.ui = loadUi(JSON.parse(saved))
  } catch {
    /* defaults */
  }
}

let following = false
function followSystemTheme() {
  if (following) return
  following = true
  const dark = window.matchMedia('(prefers-color-scheme: dark)')
  S.systemDark = dark.matches
  dark.addEventListener('change', (e) => {
    S.systemDark = e.matches
    refreshTheme()
  })
}

/** Shows the window once its page has drawn what there is now. */
const reveal = (mounted) => mounted.then(() => nextTick(() => requestAnimationFrame(() => requestAnimationFrame(() => call('reveal_window').catch(() => {})))))

/** Kept while the window or tab lives, over the page that each library loads: that one was shown here. */
const SHOWN_KEY = 'curio.shown'
/** How long a window waits for another computer before it shows Curio's logo: longer after another library was shown, or the logo would flash between the two. The app for Android is in view from the start. */
const WAIT_SHOWN_MS = sessionStorage.getItem(SHOWN_KEY) ? 3000 : android ? 0 : 400

/** With the library on another computer: whether it is there to show. Without it the page signs in, offers the libraries, or says why there is none. */
async function atLibrary(mounted) {
  const dress = async () => {
    takeUi(await call('ui_settings_load').catch(() => null))
    followSystemTheme()
    refreshTheme()
  }
  let waiting = null
  if (!browser) {
    refreshLibraries()
    await dress()
    waiting = setTimeout(() => {
      S.remoteStart = { step: 'wait' }
      reveal(mounted)
    }, WAIT_SHOWN_MS)
    if (android) {
      watchWindowShape()
      installBackButton()
      await followPhone()
    }
  }
  // the first word on the link may come while the library is still arriving
  await on('link', ({ lost, copy = null, barred = false }) => {
    S.linkLost = lost
    if (!lost) Object.assign(S, { copyFrom: copy, linkBarred: barred })
  })
  const start = await arrive().finally(() => clearTimeout(waiting))
  if (!start) {
    // the logo stays until the library is there to draw (`boot`)
    sessionStorage.setItem(SHOWN_KEY, '1')
    followKept()
    return true
  }
  S.remoteStart = start
  if (browser) await dress()
  reveal(mounted)
  return false
}

export async function boot(mounted = Promise.resolve()) {
  if (remote && !(await atLibrary(mounted))) return
  const qs = new URLSearchParams(location.search)
  const plugin = qs.get('plugin')
  const tool = qs.get('tool')
  const prefsTab = qs.get('prefs')
  const only = qs.get('items')
  const expectedLib = qs.get('lib')
  const [st, saved, toolInfo, pluginInfo] = await Promise.all([
    call('startup'),
    call('ui_settings_load').catch(() => null),
    tool ? call('tool_window_info').catch(() => null) : Promise.resolve(null),
    plugin ? call('plugin_window_info').catch(() => null) : Promise.resolve(null),
  ])
  // Secondary windows bound to a library close if that library already switched away before boot finished.
  if ((only && expectedLib && st.libraryId && expectedLib !== st.libraryId) || (tool && !toolInfo) || (plugin && !pluginInfo)) {
    getCurrentWindow().close().catch(() => {})
    return
  }
  setMediaBase(st.mediaBase)
  setOpened(st.opened)
  S.startup = st
  S.libOpen = !!st.current
  if (plugin) S.pluginWindow = { plugin: pluginInfo.plugin, page: pluginInfo.page, title: pluginInfo.title, run: pluginInfo.run }
  if (tool) {
    S.toolWindow = true
    S.tool = newRun(tool, toolInfo.run)
  }
  if (only) S.itemWindow = true
  if (prefsTab) {
    S.prefsWindow = true
    S.dialogs.prefsTab = prefsTab
    S.dialogs.prefs = true
  }
  offerRestore(st.problems)
  showWarnings(st.warnings)
  takeUi(saved)
  S.ui = await withLibraryUi(toRaw(S.ui))
  followSystemTheme()
  refreshTheme()
  loadThemeFile()
  watchWindowShape()
  if (browser) installBackButton()
  // another window of this program changed a setting
  on('ui-sync', (m) => {
    if (m.from === WINDOW_ID) return
    S.ui = receiveUi(m.json)
    markReceived()
    refreshTheme()
    loadThemeFile()
    // a plugin may have been switched
    refreshSidebarSoon(250)
  })
  on('prefs-tab', (tab) => {
    if (S.prefsWindow) S.dialogs.prefsTab = tab
  })
  // what this or another window of the app changed that every window shows
  on('event', (e) => {
    if (e.name === 'library.listChanged') refreshLibraries()
  })
  on('library-switched', (path) => {
    if (S.itemWindow || S.toolWindow || S.pluginWindow) {
      getCurrentWindow().close().catch(() => {})
      return
    }
    if (S.startup.current !== path) afterOpen(path)
  })
  on('lib', (ev) => {
    // the connection to a library on another device was gone for a while: anything may have changed
    if (ev.kind === 'missed') {
      ev = { kind: 'changed', ids: [...S.items.keys()], structure: true, requery: true }
      if (S.tool?.tool === 'downloads') refreshDownloads()
      loadLists()
    }
    if (ev.kind === 'changed') {
      invalidateSeries()
      if (ev.ids?.length) invalidateItems(ev.ids)
      if (ev.ids?.includes(S.selected[S.selected.length - 1])) loadDetail()
      if (ev.structure) {
        refreshSidebarSoon(250)
      }
      // what's shown follows every change; a sort set to random would deal again, so it waits
      const lay = shownL()
      const needCardMeta = !!ev.ids?.length && cardFieldsFor(lay).length > 0
      if (ev.requery && lay.sort.key !== 'random') searchSoon(150)
      else if (ev.reshaped && lay.sort.key !== 'random') reshapeSoon()
      else if (needCardMeta) patchCardMeta(ev.ids)
    } else if (ev.kind === 'thumbs') {
      invalidateItems(ev.ids)
      if (S.tool?.tool === 'downloads') refreshDownloadThumbs(ev.ids)
      if (cardFieldsFor(shownL()).includes('colors')) patchCardMeta(ev.ids)
    } else if (ev.kind === 'scan') {
      if (ev.done) delete S.scanning[ev.location]
      else S.scanning[ev.location] = true
    } else if (ev.kind === 'downloads') {
      if (S.tool?.tool === 'downloads') refreshDownloads()
      else if (isMainWindow() && runsPages) refreshDownloads().then(claimPageDownloads)
      // the status tells a window on another computer's library what runs; while something does it is asked for often anyway
      else if (isMainWindow() && !S.status.jobs?.length) pollStatus()
    } else if (ev.kind === 'download-cancel') {
      if (isMainWindow()) notifyPageCancel(ev.items)
    } else if (ev.kind === 'downloaders') {
      refreshSidebarSoon(50)
    } else if (ev.kind === 'list') {
      loadList(ev.name)
    } else if (ev.kind === 'status') {
      pollStatus()
      setTimeout(pollStatus, 100)
    } else if (ev.text) {
      if ((ev.kind === 'done' || ev.kind === 'error') && S.status.import) pollStatus()
      // settings-triggered backup/maintenance/orphan results go to Settings while it is open; all other library notices show in the main window alone
      const forHere = ev.target === 'prefs' ? S.prefsWindow : isMainWindow()
      if (forHere && !document.hidden) {
        toast(saidText(ev.said, ev.text), ev.kind === 'error' || ev.kind === 'warn' ? ev.kind : 'info', undefined, null, ev.kind === 'error' ? 'error' : ev.target === 'prefs' ? 'other' : 'import')
      }
    }
  })
  if (isMainWindow()) followTransfers()
  // files dragged in from outside: show where they would land, and open a folder held over
  let lastFolderEl = null
  let expandTimer = null
  const folderAt = (p) => {
    if (!p?.position) return null
    const r = window.devicePixelRatio || 1
    const el = document.elementFromPoint(p.position.x / r, p.position.y / r)
    return el?.closest?.('[data-drop^="folder:"]') || null
  }
  const markFolder = (el) => {
    if (el === lastFolderEl) return
    lastFolderEl?.classList.remove('drop-hover')
    lastFolderEl = el
    el?.classList.add('drop-hover')
    clearTimeout(expandTimer)
    if (el) {
      const id = Number(el.dataset.drop.split(':')[1])
      expandTimer = setTimeout(() => (folderOpen[id] = true), 600)
    }
    const here = folderShown()
    const id = el ? Number(el.dataset.drop.split(':')[1]) : here
    S.fileDrag = { ...S.fileDrag, folder: id != null ? S.sidebar.folders.find((f) => f.id === id)?.name || null : null }
  }
  const WEB_ADDRESS = /^https?:\/\//i
  const isLibrary = (paths) => paths?.length === 1 && /\.curio[\\/]?$/i.test(paths[0])
  const endFileDrag = () => {
    clearTimeout(expandTimer)
    lastFolderEl?.classList.remove('drop-hover')
    lastFolderEl = null
    S.fileDrag = null
  }
  const enter = (p) => {
    lastFolderEl = null
    const drag = (S.fileDrag = { folder: null, library: isLibrary(p?.paths), handed: false, moving: false, at: null })
    // only what another library handed over can move out of it
    if (!browser && p?.paths?.length && !drag.library) call('handed_over', { paths: p.paths }).then(({ from }) => S.fileDrag && (S.fileDrag.handed = !!from && from !== S.libraries.find((l) => l.current)?.path)).catch(() => {})
    if (S.pluginWindow || S.toolWindow) {
      // the window comes to the front, so what is dropped on it is seen landing there
      getCurrentWindow().setFocus().catch(() => {})
      return
    }
    const el = folderAt(p)
    if (el) markFolder(el)
    else {
      const here = folderShown()
      S.fileDrag.folder = here != null ? S.sidebar.folders.find((f) => f.id === here)?.name || null : null
    }
  }
  // links go to Downloads while it is open
  const takeBrought = async (brought, folder) => {
    const { files, urls } = await brought
    if (S.tool?.tool === 'downloads' && !files.length && urls.length) dropOnTool({ urls })
    else addBrought(brought, folder)
  }
  const drop = (p) => {
    const el = folderAt(p) || lastFolderEl
    endFileDrag()
    if (p.brought) return takeBrought(p.brought, el ? Number(el.dataset.drop.split(':')[1]) : folderShown())
    // what a browser drops as an address: Linux hands it on among the paths, Windows apart from them
    const urls = [...(p?.urls || []), ...(p?.paths || []).filter((x) => WEB_ADDRESS.test(x))]
    const paths = (p?.paths || []).filter((x) => !WEB_ADDRESS.test(x))
    if (!paths.length && !urls.length) return
    // a single library dropped on the window opens rather than being imported
    if (isLibrary(paths)) return openLibrary(paths[0])
    if (S.pluginWindow) {
      if (!paths.length) return toast(t('app.dropLinksOnLibrary'), 'warn')
      return import('../plugins/bridge.js').then((b) => b.dropFilesOnWindow(paths, p.position))
    }
    if (S.toolWindow) {
      if (S.tool.tool === 'downloads' && urls.length) return dropOnTool({ urls })
      if (!paths.length) return toast(t('app.dropLinksOnLibrary'), 'warn')
      return import('../tools/tools.js').then((x) => x.dropFilesOnTool(paths, p.position))
    }
    const folder = el ? Number(el.dataset.drop.split(':')[1]) : folderShown()
    const moving = dropAction(p.keys) === 'move'
    if (remote && paths.length) return addBrought(ownFiles(paths), folder, moving)
    if (urls.length) saveLinks(urls, folder)
    if (paths.length) p.made ? addPaths(paths, true, folder) : dropOwnOrAdd(paths, folder, moving)
  }
  // files of this library that come from elsewhere, as from Explorer, are not added again: on a folder their items join it
  const dropOwnOrAdd = async (paths, folder, moving) => {
    const known = await call('items_at_paths', { paths }).catch(() => ({ ids: [], rest: paths }))
    if (known.ids.length && folder != null) edit.folder('add', { id: folder, ids: known.ids })
    if (moving && known.rest.length) {
      const { from, items, rest } = await call('handed_over', { paths: known.rest })
      if (from) carryHere({ from, items }, folder, true)
      known.rest = rest
    }
    // copied in, a folder with all its subfolders: locations are made only with Add location
    if (known.rest.length) addPaths(known.rest, true, folder)
  }
  const overPage = (p) => (S.toolWindow ? import('../tools/tools.js').then((x) => x.dragOverTool(p?.position)) : S.pluginWindow && import('../plugins/bridge.js').then((b) => b.dragOverWindow(p?.position)))
  const fileDrag = (p) => {
    // a drag of this window's own that comes back over it goes on as the drag it was
    const own = carriedDrag()
    if (own) {
      const r = window.devicePixelRatio || 1
      const at = p.position && [p.position.x / r, p.position.y / r, p.keys]
      return p.type === 'leave' || !at ? own.out() : p.type === 'drop' ? own.drop(...at) : own.over(...at)
    }
    // Settings and an item's window show no place to drop on, so nothing is added from them unseen
    if (S.prefsWindow || S.itemWindow) return
    if (p.type === 'enter') (enter(p), overPage(p))
    else if (p.type === 'over') S.pluginWindow || S.toolWindow ? overPage(p) : markFolder(folderAt(p))
    else if (p.type === 'leave') (endFileDrag(), overPage(null))
    else if (p.type === 'drop') (drop(p), overPage(null))
    if (S.fileDrag && p.position) {
      const r = window.devicePixelRatio || 1
      S.fileDrag.moving = S.fileDrag.handed && dropAction(p.keys) === 'move'
      // over a folder the pointer says it, not the middle of the window
      S.fileDrag.at = lastFolderEl && { x: p.position.x / r, y: p.position.y / r }
    }
  }
  // this window's own drops only: an app-wide listener would also hear those on the app's other windows
  getCurrentWebview().onDragDropEvent(({ payload: p }) => fileDrag(p)).catch(() => {})
  // where Curio's own drop target takes Tauri's place, it tells what it was given as drop-in
  getCurrentWebview().listen('drop-in', ({ payload: p }) => fileDrag(p)).then(() => call('take_drops')).catch(() => {})
  getCurrentWebview().listen('drag-done', () => carriedDrag()?.end()).catch(() => {})
  if (remote && !S.itemWindow) {
    // a window of Curio's is told of drops by the shell
    if (browser) onPageDrops(fileDrag)
    onPagePaste((brought) => takeBrought(brought))
  }
  pollStatus()
  if (only && S.libOpen) {
    const uids = only.split(',').filter(Boolean)
    const rows = await call('item_summaries_by_uid', { uids }).catch(() => [])
    const byUid = new Map(rows.map((r) => [r.uid, r]))
    const ordered = uids.map((u) => byUid.get(u)).filter(Boolean)
    if (!ordered.length) {
      getCurrentWindow().close().catch(() => {})
      return
    }
    for (const r of ordered) S.items.set(r.id, r)
    S.itemsVer++
    const ids = ordered.map((r) => r.id)
    S.itemWindow = true
    S.results = markRaw({ ids: Uint32Array.from(ids), aspects: new Float32Array(ids.length).fill(1) })
    S.resultsVer++
    refreshSidebar().catch(() => {})
    // their shortcuts work here too
    loadList('actions')
    selectOnly(ids[0], 0)
    S.viewer = { index: 0, id: ids[0] }
  } else if (only) {
    getCurrentWindow().close().catch(() => {})
    return
  } else if (S.libOpen && (S.toolWindow || S.pluginWindow)) {
    refreshSidebar().catch(() => {})
  } else if (S.libOpen && S.prefsWindow) {
    refreshSidebar().catch(() => {})
  } else if (S.libOpen) {
    const place = remote && notedPlace()
    if (!place) requestSearch()
    await Promise.all([refreshSidebar(), loadLists()])
    if (place) backToPlace(place)
    if (remote) onStartAnew(() => notePlace())
    // Android may end the app while it is out of sight
    if (android) document.addEventListener('visibilitychange', () => document.hidden && S.libOpen && notePlace(localStorage))
    dropGoneViews()
    if (S.contrib.themeVariables && Object.keys(S.contrib.themeVariables).length) refreshTheme()
  }
  serveWindowApi().catch(() => {})
  S.remoteStart = null
  S.ready = true
  reveal(mounted)
}
