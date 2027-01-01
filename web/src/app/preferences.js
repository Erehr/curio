// Settings (`S.ui`): saved, passed between the windows, kept per library where asked, and opened.
import { toRaw } from 'vue'
import { call, errorText } from '../platform/ipc.js'
import { BUILTIN } from '../shared/theme.js'
import { isBuiltinLayout, LAYOUT_V, defaultArrangement, DEFAULT_FOR, defaultDisplay } from '../layout/layouts.js'
import { DEFAULT_KEYS } from './shortcuts.js'
import { S, DEFAULT_UI } from './state.js'
import { toast } from './notify.js'
import { refreshTheme } from './appearance.js'
import { refreshSidebarSoon } from '../sidebar/sidebar.js'

export function openPrefs(tab = null) {
  if (S.prefsWindow) {
    if (tab) S.dialogs.prefsTab = tab
    S.dialogs.prefs = true
    return
  }
  // a browser has no other windows: there Settings opens over the library
  if (!S.can.app) {
    if (tab) S.dialogs.prefsTab = tab
    S.dialogs.prefs = true
    return
  }
  flushUi()
  call('open_prefs_window', { tab: tab || S.dialogs.prefsTab }).catch((e) => toast(errorText(e), 'error'))
}

// ------------------------------------------------------------------ settings + theme

const clone = (v) => JSON.parse(JSON.stringify(v))
const isObj = (v) => !!v && typeof v === 'object' && !Array.isArray(v)
// keys in one order, so two copies of a setting compare by what they hold
const sortedKeys = (v) => (Array.isArray(v) ? v.map(sortedKeys) : v && typeof v === 'object' ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, sortedKeys(v[k])])) : v)
const sameValue = (a, b) => JSON.stringify(sortedKeys(a)) === JSON.stringify(sortedKeys(b))
// nested objects patched per key so unknown entries or values from newer builds stay untouched
const PATCH_OBJECTS = new Set(['keys', 'layouts', 'layoutFor', 'display', 'picker', 'textView', 'notifySoundEvents', 'searchScope', 'folderViews'])
function patchObject(stored, base, current, depth = 0, recurseChildren = false) {
  const out = isObj(stored) ? clone(stored) : {}
  const keys = new Set([...Object.keys(base || {}), ...Object.keys(current || {})])
  for (const k of keys) {
    if (k in current) {
      if (base && k in base && sameValue(current[k], base[k])) continue
      const recurse = depth === 0 ? PATCH_OBJECTS.has(k) : recurseChildren
      if (recurse && isObj(out[k]) && isObj(base?.[k]) && isObj(current[k])) {
        out[k] = patchObject(out[k], base[k], current[k], depth + 1, k === 'layouts' || k === 'display' || k === 'folderViews')
      } else {
        out[k] = clone(current[k])
      }
    } else {
      delete out[k]
    }
  }
  return out
}

// the settings files keep the name `grid` for what is `display` here, so that older versions and this one share it
const fromFile = (o) => {
  if (!isObj(o) || !('grid' in o)) return o
  const { grid, ...rest } = o
  return { display: grid, ...rest }
}
const toFile = (o) => {
  if (!isObj(o) || !('display' in o)) return o
  const { display, ...rest } = o
  return { ...rest, grid: display }
}

// Settings are shared by this program's windows: each change is passed on right away, and kept on
// disk a moment later. Stored copies stay separate from the coerced live `S.ui` so unknown keys and
// values from newer builds survive a save unless explicitly replaced.
export const WINDOW_ID = Math.random().toString(36).slice(2)
const SYNC_MS = 30
const SAVE_MS = 600
let saveTimer = null
let syncTimer = null
let storedUi = null
let usedBase = null
let storedLibLayout = null
let usedLibBase = null

const liveSharedOf = (ui) => {
  const { sharedLayout, ...rest } = ui
  return sharedLayout ? { ...rest, ...sharedLayout } : rest
}
const buildStoredUi = (ui) => {
  const live = liveSharedOf(ui)
  return storedUi && usedBase ? patchObject(storedUi, usedBase, live) : clone(live)
}
const buildStoredLib = (ui) => {
  const live = libraryUi(ui)
  return storedLibLayout && usedLibBase ? patchObject(storedLibLayout, usedLibBase, live) : clone(live)
}

export function loadUi(file) {
  const raw = fromFile(file)
  storedUi = isObj(raw) ? clone(raw) : null
  const merged = mergeUi(raw || {})
  usedBase = clone(liveSharedOf(merged))
  return merged
}

export function receiveUi(json) {
  const parsed = JSON.parse(json)
  const ui = isObj(parsed?.ui) ? parsed.ui : parsed
  const merged = mergeUi(ui)
  if (isObj(parsed?.stored)) {
    storedUi = clone(parsed.stored)
    usedBase = clone(liveSharedOf(merged))
  }
  if (isObj(parsed?.libStored)) {
    storedLibLayout = clone(parsed.libStored)
    usedLibBase = libraryUi(merged)
  }
  return merged
}

export function sendUi() {
  syncTimer = null
  const raw = toRaw(S.ui)
  const payload = { ui: raw, stored: buildStoredUi(raw), libStored: raw.sharedLayout && S.libOpen ? buildStoredLib(raw) : null }
  call('ui_sync', { from: WINDOW_ID, json: JSON.stringify(payload) }).catch(() => {})
}
export function saveUi() {
  clearTimeout(saveTimer)
  saveTimer = setTimeout(writeUi, SAVE_MS)
  if (!syncTimer) syncTimer = setTimeout(sendUi, SYNC_MS)
}

// what Settings › Layout can keep for each library (library_json `layout`); while it does, S.ui.sharedLayout holds every library's own
const LIBRARY_UI = ['layouts', 'layoutFor', 'display', 'pinnedFilters', 'phoneSize', 'phoneRail', 'phoneFilterbar']
const libraryUiJson = (ui) => JSON.stringify(Object.fromEntries(LIBRARY_UI.map((k) => [k, ui[k]])))
const libraryUi = (ui) => JSON.parse(libraryUiJson(ui))
let libraryUiSaved = ''

/** The settings file gets the shared layout, and the library its own, while each library keeps one. */
function writeUi() {
  clearTimeout(saveTimer)
  saveTimer = null
  const raw = toRaw(S.ui)
  const nextStored = buildStoredUi(raw)
  const jobs = [writeShared(nextStored, usedBase)]
  storedUi = nextStored
  usedBase = clone(liveSharedOf(raw))
  if (raw.sharedLayout && S.libOpen) {
    const nextLib = buildStoredLib(raw)
    const libFile = toFile(nextLib)
    const json = JSON.stringify(libFile)
    if (json !== libraryUiSaved) {
      libraryUiSaved = json
      storedLibLayout = nextLib
      usedLibBase = libraryUi(raw)
      jobs.push(call('library_json', { name: 'layout', set: libFile }))
    }
  }
  return Promise.all(jobs.map((p) => p.catch(() => {})))
}

/** `base`: the settings here as they were last saved or read. */
async function writeShared(stored, base) {
  const others = await call('ui_settings_save', { json: JSON.stringify(toFile(stored)) })
  if (!others) return
  // another library's window saved first, and nothing was written: what changed here since goes on top of that
  usedBase = base
  await takeSaved(others)
  await writeUi()
}

/** Saves what waits to be saved now: another library's window may be coming to the front. */
export function saveWaiting() {
  if (saveTimer) writeUi()
}

/** These settings with the open library's own layout in the shared one's place, while each library keeps one; one it hasn't got yet starts as the shared one. */
export async function withLibraryUi(ui) {
  if (!ui.layoutPerLibrary || !S.libOpen) {
    storedLibLayout = null
    usedLibBase = null
    return ui
  }
  const sharedLayout = ui.sharedLayout || libraryUi(ui)
  const own = fromFile(await call('library_json', { name: 'layout', set: null }).catch(() => null))
  const out = mergeUi({ ...ui, ...libraryUi(sharedLayout), ...(own || {}), sharedLayout })
  storedLibLayout = isObj(own) ? clone(own) : null
  usedLibBase = libraryUi(out)
  libraryUiSaved = own ? JSON.stringify(toFile(own)) : ''
  return out
}

// the shape of this window's own main window, never another's
const OWN_UI = ['aspect']

/** The settings another library's window saved since this program last read or wrote them, taken when this window comes to the front. */
export async function pickUpUi() {
  if (!S.ready || saveTimer) return
  const others = await call('ui_settings_changed').catch(() => null)
  if (others) await takeSaved(others)
}

/** Takes what another library's window changed in the settings file (`text`, before that `base`). Changes made here and not saved yet stay on top. */
async function takeSaved({ text, base }) {
  let file, before
  try {
    file = fromFile(JSON.parse(text))
    before = base ? fromFile(JSON.parse(base)) : {}
  } catch {
    return
  }
  const own = Object.fromEntries(OWN_UI.filter((k) => storedUi && k in storedUi).map((k) => [k, storedUi[k]]))
  storedUi = { ...clone(file), ...own }
  const merged = buildStoredUi(toRaw(S.ui))
  // as saved, without the changes made here: another window may save again before they are
  usedBase = clone(liveSharedOf(mergeUi(storedUi)))
  const changed = [...new Set([...Object.keys(file), ...Object.keys(before)])].filter((k) => !OWN_UI.includes(k) && !sameValue(file[k], before[k]))
  if (!changed.length) return
  const next = { ...toRaw(S.ui) }
  // the switch for a layout in each library, turned on or off there: the file holds the layout every library shares
  const flipped = changed.includes('layoutPerLibrary') && !!merged.layoutPerLibrary !== !!next.layoutPerLibrary
  if (flipped && merged.layoutPerLibrary) next.sharedLayout = libraryUi(merged)
  else if (flipped) {
    delete next.sharedLayout
    for (const k of LIBRARY_UI) next[k] = merged[k]
  }
  for (const k of changed) {
    if (LIBRARY_UI.includes(k) && next.sharedLayout) next.sharedLayout = { ...next.sharedLayout, [k]: merged[k] }
    else if (k in merged) next[k] = merged[k]
    else delete next[k]
  }
  const waiting = saveTimer
  const ui = flipped && merged.layoutPerLibrary ? await withLibraryUi(mergeUi(next)) : mergeUi(next)
  // a change made here meanwhile wins, and what the other window changed is kept in the file
  if (saveTimer !== waiting) {
    storedUi = merged
    usedBase = clone(liveSharedOf(toRaw(S.ui)))
    return
  }
  S.ui = ui
  sendUi()
  refreshTheme()
  refreshSidebarSoon(250)
}

/** Settings › Layout: a layout for each library, or one for all. What is on show stays, as this library's own or as everyone's. */
export function setLayoutPerLibrary(on) {
  if (on && S.libOpen) S.ui.sharedLayout = libraryUi(S.ui)
  else delete S.ui.sharedLayout
  S.ui.layoutPerLibrary = on
  saveUi()
}
// the settings as another window last sent them, so passing them on again can be skipped
let receivedUi = ''
export const uiFromElsewhere = () => JSON.stringify(S.ui) === receivedUi
/** The settings on show came from another window. */
export function markReceived() {
  receivedUi = JSON.stringify(S.ui)
}

/** Every setting back to its default; themes the person made and the recently used lists stay. */
export function resetSettings() {
  const own = Object.fromEntries(Object.entries(S.ui.layouts).filter(([n]) => !isBuiltinLayout(n)))
  if (S.ui.themeFile) call('clear_theme_file').catch(() => {})
  const keep = { customThemes: S.ui.customThemes, recents: S.ui.recents, aspect: S.ui.aspect, layouts: own }
  S.ui = { ...mergeUi({}), ...keep }
  saveUi()
  refreshTheme()
}
const alongside = new Set()
/** Has `flushUi` run `save` too, for a page that saves its own a moment after typing stops; answers how to end that. */
export function flushWith(save) {
  alongside.add(save)
  return () => alongside.delete(save)
}
/** Saves the settings now: before another window reads them, or another library is opened here. */
export async function flushUi() {
  await Promise.all([writeUi(), ...[...alongside].map((save) => save())])
}
export function mergeUi(ui) {
  const def = DEFAULT_UI()
  const out = { ...def, ...ui, picker: { ...def.picker, ...(ui.picker || {}) }, textView: { ...def.textView, ...(ui.textView || {}) }, notifySoundEvents: { ...def.notifySoundEvents, ...(ui.notifySoundEvents || {}) } }
  // themes that no longer come with the program
  const known = (n) => BUILTIN[n] || out.customThemes?.[n]
  if (!known(out.darkTheme)) out.darkTheme = 'Dark'
  if (!known(out.lightTheme)) out.lightTheme = 'Light'
  if (!['cover', 'folder', 'icon'].includes(out.folderPreview)) out.folderPreview = def.folderPreview
  // shortcuts of actions this version doesn't have; plugins' stay, for a plugin that is off or not yet loaded
  out.keys = Object.fromEntries(Object.entries(out.keys || {}).filter(([id]) => id in DEFAULT_KEYS || id.startsWith('plugin:')))
  out.layouts = Object.fromEntries(Object.entries(out.layouts || {}).filter(([, l]) => l?.zonesV === LAYOUT_V).map(([n, l]) => [n, knownModes({ ...defaultArrangement(), ...l })]))
  // how files are encoded and their genres are widgets for every kind since 1.7.0; put once where the old ones were, so removing them stays saved
  if (!out.detailsWidgetMigrated) {
    for (const l of Object.values(out.layouts)) for (const zones of [l.zones, ...Object.values(l.screens || {})]) withDetails(zones)
    out.detailsWidgetMigrated = true
  }
  // Series was offered on audio too before Album was a widget
  for (const l of Object.values(out.layouts)) {
    const audio = l.screens?.audio || {}
    for (const [zone, ids] of Object.entries(audio)) if (Array.isArray(ids) && ids.includes('curio.reader.series')) audio[zone] = [...new Set(ids.map((id) => (id === 'curio.reader.series' ? 'audio.album' : id)))]
  }
  out.layoutFor = { ...DEFAULT_FOR, ...out.layoutFor }
  for (const slot of ['horizontal', 'vertical']) if (!out.layouts[out.layoutFor[slot]] && !isBuiltinLayout(out.layoutFor[slot])) out.layoutFor[slot] = DEFAULT_FOR[slot]
  // display.view became display.layout in 1.4.0, globally and in each folder's own view
  for (const d of [ui.display, ...Object.values(out.folderViews || {}).flatMap((lib) => Object.values(lib || {}))]) {
    if (d?.view && !d.layout) d.layout = d.view
    if (d) delete d.view
  }
  out.display = { ...defaultDisplay(), ...(out.display || {}), ...(ui.display || {}) }
  out.display.group = { ...defaultDisplay().group, ...(out.display.group || {}) }
  if (!DISPLAY_LAYOUTS.includes(out.display.layout)) out.display.layout = defaultDisplay().layout
  // the name was outside the columns until 1.1.0, always first; migrate once so hiding Name stays saved
  if (!out.listNameColumnMigrated) {
    if (!(out.display.listCols || []).some((c) => c.id === 'name')) out.display.listCols = [{ id: 'name', w: 300 }, ...(out.display.listCols || [])]
    out.listNameColumnMigrated = true
  } else if (!out.display.listCols?.length) {
    out.display.listCols = defaultDisplay().listCols
  }
  // preview moved out of the name column into its own default column; migrate once so hiding Preview stays saved
  if (!out.listPreviewColumnMigrated) {
    if (out.display.listCols?.some((c) => c.id === 'name') && !out.display.listCols.some((c) => c.id === 'preview')) {
      out.display.listCols = [{ id: 'preview', w: 90 }, ...out.display.listCols]
    }
    for (const libViews of Object.values(out.folderViews || {})) {
      for (const v of Object.values(libViews || {})) {
        if (Array.isArray(v?.listCols) && v.listCols.some((c) => c.id === 'name') && !v.listCols.some((c) => c.id === 'preview')) {
          v.listCols = [{ id: 'preview', w: 90 }, ...v.listCols]
        }
      }
    }
    out.listPreviewColumnMigrated = true
  }
  // dimensions and note were separate flags before cardFields
  if (!Array.isArray(ui.display?.cardFields)) {
    const legacy = []
    if (out.display.showInfo) legacy.push('dimensions')
    if (out.display.showNote) legacy.push('note')
    out.display.cardFields = legacy
  }
  if (Array.isArray(out.pinnedFilters) && out.pinnedFilters.includes('pages')) out.pinnedFilters = [...new Set(out.pinnedFilters.map((id) => (id === 'pages' ? 'field:pages' : id)))]
  return out
}

// the widget beside one about videos or audio that lists the rest of their series or album
const LISTS = { 'video.info': 'curio.reader.series', 'audio.tags': 'audio.album' }
const RENAMED_WIDGETS = { 'audio.info': 'w.details', 'curio.reader.genres': 'w.genres' }
function withDetails(zones) {
  for (const [zone, ids] of Object.entries(zones || {})) {
    if (!Array.isArray(ids)) continue
    const now = ids.map((id) => RENAMED_WIDGETS[id] || id)
    for (const about of Object.keys(LISTS)) {
      const at = now.indexOf(about)
      if (at < 0) continue
      if (!now.includes('w.details')) now.splice(at + 1, 0, 'w.details')
      if (!now.includes(LISTS[about])) now.splice(at + 1, 0, LISTS[about])
      if (!now.includes('w.genres')) now.splice(at, 0, 'w.genres')
    }
    zones[zone] = [...new Set(now)]
  }
}

const DISPLAY_LAYOUTS = ['grid', 'justified', 'masonry', 'list', 'spectrum']
const DOCK_LAYOUTS = ['column', 'grid', 'masonry', 'row']
/** A mode this version doesn't have (a renamed one) would leave the grid empty. */
function knownModes(l) {
  if (!DOCK_LAYOUTS.includes(l.dockLayout)) l.dockLayout = defaultArrangement().dockLayout
  return l
}
