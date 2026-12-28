// Opening libraries and items, importing and exporting, and the status of work in the background.
import { call, errorText } from '../platform/ipc.js'
import { pickFiles, readClipboard } from '../platform/pageFiles.js'
import { android, onPhone, remote, startAnew } from '../platform/webBridge.js'
import { allFiles } from './phoneStorage.js'
import { S, sameLibrary } from '../app/state.js'
import { t } from '../shared/i18n.js'
import { closeToast, toast, run } from '../app/notify.js'
import { openMedia } from '../formats/playerState.js'
import { remember } from './edits.js'
import { carryHere } from './transfers.js'
import { addFiles, askClash } from './uploads.js'
import { flushUi } from '../app/preferences.js'
import { afterOpen } from '../app/boot.js'

/** Another program comes in front of the window: what plays in the viewer pauses. */
const pausePlayer = () => openMedia()?.pause()

/** Opens an item in the app the system has for it, or with `reveal` shows it in the file manager. */
export async function openItem(id, how = 'open') {
  if (how === 'open') pausePlayer()
  try {
    if (!android) return await call('open_item', { id, how })
    const url = how === 'open' && (await webLink(id))
    if (url) return await call('open_url', { url })
    await whileFetching(call('open_item', { id, how }))
    call('mark_used', { id }).catch(() => {})
  } catch (e) {
    toast(errorText(e), 'error')
  }
}

/** Opens a link of an item in the browser. */
export function openLink(url) {
  pausePlayer()
  return call('open_url', { url })
}

/** The address of a web link; null for any other item. */
export const webLink = async (id) => (['url', 'webloc'].includes(S.items.get(id)?.ext) ? (await call('asset_detail', { id })).asset.source_url : null)

/** Says what the window waits for when the files of another computer take a while. */
export async function whileFetching(work) {
  let notice = null
  const slow = setTimeout(() => (notice = toast(t('library.share.getting'), 'doing', WAITING_MS, null, 'none')), SLOW_MS)
  try {
    return await work
  } finally {
    clearTimeout(slow)
    if (notice) closeToast(notice)
  }
}

/** The folder being looked at, where new files go unless told otherwise. */
export const folderShown = () => (S.scope.kind === 'folder' && S.view === 'grid' ? S.scope.id : null)

/** Adds what a browser gives the page (`platform/pageFiles.js`), to the folder shown as it was given; `moving` takes assets another library handed over out of it. */
export async function addBrought(brought, folder = folderShown(), moving = false) {
  const { files, urls = [], assets, unreadable } = await brought
  if (assets) carryHere(assets, folder, moving)
  if (unreadable) toast(t('library.uploads.unreadable'), 'error')
  if (files.length) addFiles(files, folder)
  else if (urls.length) saveLinks(urls, folder)
}

/** Adds files the person picks in the browser, or all of a folder's. */
export const addPicked = (folder = false) => addBrought(pickFiles({ folder }).then((files) => ({ files })))

/** Paste what the clipboard holds: files, a picture, a link or a path. In a folder, it lands there. */
export function pasteClipboard() {
  const folder = folderShown()
  if (remote) {
    return readClipboard()
      .then((got) => (got.files.length || got.urls.length || got.assets ? addBrought(got, folder) : toast(t('library.nothingToPaste'), 'error')))
      // the person said no to the browser's question
      .catch(() => {})
  }
  call('import_clipboard', { folder })
    .then((r) => {
      if (r === 'image') toast(t('library.imagePasted'), 'info', undefined, null, 'import')
      else if (/^https?:\/\//.test(r.trim())) saveLinks([r.trim()], folder)
      else if (r.startsWith('files\n')) addPaths(r.split('\n').slice(1), true, folder)
      else if (r.trim()) addPaths([r.trim()], true, folder)
      else toast(t('library.nothingToPaste'), 'error')
    })
    .catch((err) => toast(errorText(err), 'error'))
}

/** The folder the person picks, or null. */
export const pickFolder = async (title) => (await call('pick', { kind: 'folder', ...(title && { title }) }))?.[0] ?? null

/** The folders to import from the person picks, only `one` of them if so. A phone's are offered with the photos in them, except those `known`. */
export async function pickSources(known, one = false) {
  if (onPhone) return new Promise((done) => (S.dialogs.phoneFolders = { known, one, done }))
  const folder = await pickFolder()
  return folder ? [folder] : []
}

/** Has the person pick a folder as a location. A phone's are offered with the photos in them. */
export async function addLocation() {
  if (onPhone) return (S.dialogs.phoneFolders = {})
  const folder = await pickFolder()
  if (folder) importPaths([folder], false, null)
}

/** Copies of the items' files in a folder the person picks. */
export async function exportFiles(ids) {
  const folder = await pickFolder(t('library.exportTo'))
  if (!folder) return
  const r = await run('item.export', { ids, folder })
  toast(t('library.exported', { count: r.count }))
}

/** Moves the items' files into a folder the person picks, which is a location then. */
export async function moveFilesOut(ids) {
  const dir = await pickFolder(t('library.moveFilesTo'))
  if (dir) await run('transfer', { action: 'to_folder', ids, dir })
}

/** A location's folder was moved or its drive letter changed: the person shows where it is now. */
export async function relocateRoot(id) {
  const path = await pickFolder(t('library.locateFolder'))
  if (path) await run('location.relocate', { id, path })
}

/** How many items a query finds; throws the parser's message when it doesn't parse. */
export async function countOf(query) {
  const r = await call('query.validate', { query })
  if (!r.valid) throw r.error
  return r.count
}

/** Downloads, or links for web pages; the window says "Saved …" once each is in. `into`: another library than the open one, for the app for Android. */
export function saveLinks(urls, folder, into = null) {
  toast(into ? t('library.savingLinksTo', { count: urls.length, library: into.name }) : t('library.savingLinks', { count: urls.length }), 'doing', undefined, null, 'import')
  return (into ? call('shared_links', { urls, library: into.path }) : call('item.add.fromUrls', { urls, folders: folder != null ? [folder] : [] }))
    .then((r) => {
      // addresses a plugin takes over went to it
      if (r?.handed?.length) toast(t('library.handed', { count: r.handed.length }), 'info', undefined, null, 'import')
      for (const e of r?.errors || []) toast(errorText(e), 'error')
      return r
    })
    .catch((e) => toast(errorText(e), 'error'))
}

export async function addPaths(paths, copy, folder = null, move = false) {
  if (!paths?.length) return
  if (!S.libOpen) await startFirstLibrary()
  const target = folder ?? folderShown()
  await importPaths(paths, copy, target, move)
}

/** Import into `folder` (null = the library's top level). Existing names follow the library's import clash setting; in Ask mode, byte-identical files are skipped automatically. */
export async function importPaths(paths, copy, folder, move = false) {
  const intoStore = copy || move
  const go = async (clash, skipIdentical = false) => {
    await run('item.add.fromPaths', { paths, copy: intoStore, move, folders: folder != null ? [folder] : [], onClash: clash ?? null, skipIdentical })
    if (folder != null) remember('folders', folder)
    pollStatus()
  }
  if (!intoStore) return go('keep')
  const here = sameLibrary()
  const c = await call('import_clashes', { paths, copy: intoStore, folder }).catch(() => ({ count: 0, identical: 0, names: [], policy: 'keep' }))
  // meant for the library before, and its folder
  if (!here()) return
  const policy = c.policy || 'skip'
  if (policy === 'skip') return go('skip')
  if (policy === 'keep') return go('keep')
  if (policy === 'replace') return go('replace')
  if (!c.count) return go(c.identical ? 'skip' : 'keep')
  askClash(c.count, c.names, folder, (v) => go(v, true))
}

// How often to ask how background work is going: quickly while an import has a progress bar to fill.
const POLL_MS = remote ? 5000 : 1000
const POLL_IMPORT_MS = remote ? 1000 : 200
let pollTimer = null
// asked by its timer and by events at once, so answers may overlap: an older one never replaces a newer, and only one timer goes on
let pollAsked = 0
let pollShown = 0
export async function pollStatus() {
  clearTimeout(pollTimer)
  const seq = ++pollAsked
  try {
    // a browser's tab in the background, or a phone in a pocket, has nobody to show it to
    if (S.libOpen && !(remote && document.hidden)) {
      const status = await call('status')
      if (seq > pollShown) {
        pollShown = seq
        S.status = status
        // a scan's end isn't told again to a window that was cut off
        const now = status.scanning || []
        if (now.length !== Object.keys(S.scanning).length || now.some((id) => !S.scanning[id])) S.scanning = Object.fromEntries(now.map((id) => [id, true]))
      }
    }
  } catch {
    /* ignore */
  }
  clearTimeout(pollTimer)
  pollTimer = setTimeout(pollStatus, S.status?.import || S.status?.jobs?.length ? POLL_IMPORT_MS : POLL_MS)
}

/** What a first drop on the Welcome page lands in: a new library in Curio's own folder. */
async function startFirstLibrary() {
  await flushUi()
  await run('new_library', { name: t('library.firstName'), choose: false })
  await afterOpen()
}

/** Read this computer's library list again; any window changing it says so with `library.listChanged`. */
let libsPending = null
export function refreshLibraries() {
  if (libsPending) return libsPending
  libsPending = call('library_list')
    .then((list) => {
      S.libraries = list
    })
    .catch(() => {})
    .finally(() => {
      libsPending = null
    })
  return libsPending
}

/** The libraries of this computer, without those of others: only their files are here to copy, move and look after. */
export const ownLibraries = () => S.libraries.filter((l) => !l.computer)

/** Deletes a library the app for Android keeps on its phone. */
export async function deleteLibrary({ path }) {
  const page = await run('delete_library', { path })
  if (page) location.replace(page)
  else refreshLibraries()
}

/** How long another computer may take before a notice says what the window waits for. */
const SLOW_MS = 700
/** Longer than any library or file takes: the notice goes once there is an answer. */
const WAITING_MS = 600_000
let chosen = 0

/** Open a library here; if another window has it, that window comes forward instead. What the window shows stays until the library is open, and for good when it can't be. */
export async function openLibrary(path) {
  const mine = ++chosen
  const computer = S.libraries.find((l) => l.path === path)?.computer?.name
  let notice = null
  const slow = computer && setTimeout(() => (notice = toast(t('library.network.waiting', { computer }), 'doing', WAITING_MS, null, 'none')), SLOW_MS)
  try {
    await flushUi()
    // on another computer's library the window has another page
    const page = await call('open_library', { path })
    if (page) return location.replace(page)
    await afterOpen(path)
  } catch (e) {
    // the app for Android has to be let into its folder first
    if (e.code === 'storage_access' && mine === chosen && (await allFiles())) return openLibrary(path)
    // one chosen after it is on its way instead
    if (mine === chosen) toast(errorText(e), computer ? 'error' : 'info')
  } finally {
    clearTimeout(slow)
    if (notice) closeToast(notice)
  }
}

/** Has the person pick a library's folder, and shows it. */
export async function openLibraryFolder() {
  await flushUi()
  if (!android) return (await run('open_library_dialog')) && startAnew()
  const page = (await allFiles()) && (await run('open_library_folder'))
  if (page) location.replace(page)
}
