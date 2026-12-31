// Which layout the window shows: its screen, the zones of that screen's arrangement, and the folder view's own.
import { computed, reactive, ref } from 'vue'
import { isBuiltinLayout, DEFAULT_FOR, LAYOUT_V, BUILTIN_LAYOUTS, defaultArrangement, isArrangeKey, phoneArrangement } from './layouts.js'
import { baseOf, screenKey, viewKey, PIN_BOTTOM, pluginToolbar, screenDefaults, QUICK, PIN_TOP, placePart, itemInspector, ITEM_SCREENS, defaultZones, isItemScreen } from './widgets.js'
import { kindOf } from '../formats/index.js'
import { S, isMainWindow } from '../app/state.js'
import { viewerFile } from '../viewer/session.js'
import { saveUi } from '../app/preferences.js'
import { windowed } from '../platform/webBridge.js'
import { rem } from '../shared/rem.js'

// of a phone's arrangement only the Library's icons and the filter bar are a choice; an opened item takes the icons' room
const phoneLayout = reactive({
  ...phoneArrangement(),
  get library() {
    return S.ui.phoneRail && !S.viewer
  },
  set library(on) {
    S.ui.phoneRail = on
  },
  get filterbar() {
    return S.ui.phoneFilterbar
  },
  set filterbar(on) {
    S.ui.phoneFilterbar = on
  },
})

/** The layout chosen for a window shape, stored the first time it is used so everyday changes have somewhere to go. */
function arrangement(aspect) {
  if (aspect === 'phone') return phoneLayout
  const slot = aspect === 'vertical' ? 'vertical' : 'horizontal'
  let name = S.ui.layoutFor[slot]
  if (!S.ui.layouts[name] && !isBuiltinLayout(name)) name = S.ui.layoutFor[slot] = DEFAULT_FOR[slot]
  if (S.ui.layouts[name]?.zonesV !== LAYOUT_V) S.ui.layouts[name] = isBuiltinLayout(name) ? BUILTIN_LAYOUTS[name]() : defaultArrangement()
  return S.ui.layouts[name]
}

/** The panel settings of one window shape. */
export const panelsFor = (aspect) => arrangement(aspect)

/** Whether cards show their format on a corner. */
export const badgeShown = (l) => l.extBadge !== false && l.extBadge !== 'none'

// the view settings a library's All view and each folder, smart folder or location can have of their own
const FOLDER_VIEW_KEYS = ['layout', 'size', 'sort', 'group', 'showName', 'showExt', 'extBadge', 'cardFields', 'listCols', 'listAutoFit']
const FOLDER_VIEW_SET = new Set(FOLDER_VIEW_KEYS)
const LIB_VIEW_KEY = 'all'
const folderParent = computed(() => new Map(S.sidebar.folders.map((f) => [f.id, f.parent_id ?? null])))
const smartParent = computed(() => new Map(S.sidebar.smart.map((s) => [s.id, s.parent_id ?? null])))
const ownViews = () => S.ui.folderViews?.[S.startup.current || '']
const normDir = (p) => String(p || '').replace(/\\/g, '/').replace(/^\/+|\/+$/g, '')

/** Override keys from a folder, smart folder or location up to its topmost ancestor (excluding `'all'`). */
function scopeChain(sc = S.scope) {
  if (!sc || sc.ids) return []
  if (sc.view) return [sc.view]
  if (sc.kind === 'folder' && sc.path == null && sc.id != null) {
    const out = []
    for (let id = sc.id, n = 0; id != null && n < 64; n++, id = folderParent.value.get(id)) out.push(String(id))
    return out
  }
  if ((sc.kind === 'smart' || sc.kind === 'smartBucket') && sc.id != null) {
    const out = []
    if (sc.kind === 'smartBucket' && sc.path != null) out.push(`smartBucket:${sc.id}:${sc.path}`)
    for (let id = sc.id, n = 0; id != null && n < 64; n++, id = smartParent.value.get(id)) out.push(`smart:${id}`)
    return out
  }
  if ((sc.kind === 'root' || sc.kind === 'rootdir') && sc.id != null) {
    const out = []
    if (sc.kind === 'rootdir' && sc.path) {
      const parts = normDir(sc.path).split('/').filter(Boolean)
      for (let i = parts.length; i >= 1; i--) out.push(`rootdir:${sc.id}:${parts.slice(0, i).join('/')}`)
    }
    out.push(`root:${sc.id}`)
    return out
  }
  return []
}

function scopeLabel(key) {
  if (key.startsWith('smart:')) {
    const id = Number(key.slice(6))
    return S.sidebar.smart.find((s) => s.id === id)?.name || null
  }
  if (key.startsWith('root:')) {
    const id = Number(key.slice(5))
    return S.sidebar.roots.find((r) => r.id === id)?.label || null
  }
  if (key.startsWith('rootdir:')) {
    const rest = key.slice(8)
    const slash = rest.indexOf(':')
    const dir = slash >= 0 ? rest.slice(slash + 1) : ''
    return dir.split('/').filter(Boolean).pop() || null
  }
  const id = Number(key)
  return Number.isFinite(id) ? S.sidebar.folders.find((f) => f.id === id)?.name || null : null
}

/** Whether the scope shown has a layout of its own, and whose it follows once that goes: an ancestor's name, or null for All's. */
export function folderViewState() {
  const chain = scopeChain()
  if (!chain.length) return null
  const own = ownViews()
  if (!own?.[chain[0]]) return null
  const from = chain.slice(1).find((k) => own[k])
  return { inherits: from == null ? null : scopeLabel(from) }
}

/** Drops the views of folders, smart folders and locations the library no longer has: a new one may get a deleted one's number. */
export function dropGoneViews() {
  const own = ownViews()
  if (!own || S.sidebar.library !== S.startup.current) return
  const has = { folder: new Set(S.sidebar.folders.map((f) => f.id)), smart: new Set(S.sidebar.smart.map((s) => s.id)), root: new Set(S.sidebar.roots.map((r) => r.id)) }
  const kinds = { smart: 'smart', smartBucket: 'smart', root: 'root', rootdir: 'root' }
  const gone = Object.keys(own).filter((key) => {
    if (key === LIB_VIEW_KEY) return false
    const [kind, id] = key.includes(':') ? key.split(':') : ['folder', key]
    const set = has[kind === 'folder' ? 'folder' : kinds[kind]]
    return !!set && !set.has(Number(id))
  })
  if (!gone.length) return
  for (const key of gone) delete own[key]
  saveUi()
}

/** The scope shown follows its parent's layout again, or All's. */
export function resetFolderView() {
  const chain = scopeChain()
  const own = ownViews()
  if (!chain.length || !own?.[chain[0]]) return
  delete own[chain[0]]
  saveUi()
}

/** Whether what is shown comes in an order of its own, which sorting or grouping would break: Recently used, Random and what a View plugin lists. */
export const ownOrder = (sc = S.scope) => ['recent', 'random', 'listed'].includes(sc.kind)
const OWN_SORT = { key: 'own', field: '', desc: false }
const NO_GROUP = { key: 'none', field: '', desc: false }
/** A setting as it applies to a scope, for those that can't follow it there; the setting itself stays. Spectrum orders by colour, so a View plugin's page or list shows as Masonry. */
const applied = (k, v, sc, page = false) => {
  if (k === 'layout') return v === 'spectrum' && (page || sc.kind === 'listed') ? 'masonry' : v
  if (k === 'sort') return ownOrder(sc) ? OWN_SORT : v
  if (k === 'group') return ownOrder(sc) ? NO_GROUP : v
  return v
}

// what L() reads and writes: the arrangement keys go to the layout of the shape on show, a scope's own view settings to that scope, the rest to the view every layout shares
const routed = new WeakMap()
export const L = () => {
  const d = S.ui.display
  let r = routed.get(d)
  if (!r) {
    const kept = (k) => {
      if (isArrangeKey(k)) return arrangement(currentAspect())[k]
      if (k === 'size' && S.phone) return S.ui.phoneSize
      if (FOLDER_VIEW_SET.has(k)) {
        const own = ownViews()
        if (own) {
          for (const key of scopeChain()) if (own[key]?.[k] !== undefined) return own[key][k]
          if (own[LIB_VIEW_KEY]?.[k] !== undefined) return own[LIB_VIEW_KEY][k]
        }
      }
      return d[k]
    }
    r = new Proxy(d, {
      get: (_t, k) => applied(k, kept(k), S.scope, S.view.startsWith('view:')),
      set: (t, k, v) => {
        if (isArrangeKey(k)) arrangement(currentAspect())[k] = v
        else if (k === 'size' && S.phone) S.ui.phoneSize = v
        else if (FOLDER_VIEW_SET.has(k) && S.startup.current) {
          // a scope's or library's first change snapshots all view keys as shown now, so changes above it no longer reach it
          const chain = scopeChain()
          const slot = chain[0] ?? LIB_VIEW_KEY
          const lib = (S.ui.folderViews ||= {})[S.startup.current] ||= {}
          if (!lib[slot]) lib[slot] = Object.fromEntries(FOLDER_VIEW_KEYS.filter((key) => kept(key) !== undefined).map((key) => [key, JSON.parse(JSON.stringify(kept(key)))]))
          lib[slot][k] = v
          // mirror to display when Per-library layout is on so the library's layout.json stays current
          if (!chain.length && S.ui.layoutPerLibrary) t[k] = v
        } else t[k] = v
        return true
      },
    })
    routed.set(d, r)
  }
  return r
}

const routedShown = new WeakMap()
/** The display layout for the results currently on screen (`S.resultsScope`), so switching scopes keeps the old layout until the new scope's results arrive. */
export const shownL = () => {
  const d = S.ui.display
  let r = routedShown.get(d)
  if (!r) {
    r = new Proxy(d, {
      get: (t, k, rec) => {
        const sc = S.resultsScope || S.scope
        if (isArrangeKey(k)) return arrangement(currentAspect())[k]
        if (k === 'size' && S.phone) return S.ui.phoneSize
        if (FOLDER_VIEW_SET.has(k)) {
          const own = ownViews()
          if (own) {
            for (const key of scopeChain(sc)) if (own[key]?.[k] !== undefined) return applied(k, own[key][k], sc)
            if (own[LIB_VIEW_KEY]?.[k] !== undefined) return applied(k, own[LIB_VIEW_KEY][k], sc)
          }
        }
        return applied(k, Reflect.get(t, k, rec), sc)
      },
      set: (_t, k, v) => {
        L()[k] = v
        return true
      },
    })
    routedShown.set(d, r)
  }
  return r
}

/** The shape being shown: the window's own, unless the edit mode picked the other one. */
export const currentAspect = () => S.editAspect || (S.prefsWindow ? S.ui.aspect : S.phone ? 'phone' : S.windowAspect)

export const mainZones = () => arrangement(currentAspect()).zones

const viewerScreenByExt = computed(() => {
  const map = new Map()
  for (const v of S.contrib.viewers || []) {
    const k = screenKey(v)
    for (const ext of v.exts || []) if (!map.has(ext)) map.set(ext, k)
  }
  return map
})

/** The screen of an item's kind. */
export function screenOfItem(it) {
  // a viewer plugin's page gets its plugin's screen for these files
  const v = it && viewerScreenByExt.value.get(String(it.ext).toLowerCase())
  if (v) return v
  const k = kindOf(it)
  return k === 'video' || k === 'audio' ? k : k === 'image' || k === 'none' ? 'image' : 'other'
}

/** What kind of thing is on show. */
export function liveScreen() {
  if (S.viewer) {
    // the item may come after the viewer opened, as one opened through the API before the grid loaded it
    void S.itemsVer
    return screenOfItem(S.items.get(viewerFile()) || S.items.get(S.viewer.id))
  }
  if (S.view === 'tags') return 'tags'
  return S.scope.kind === 'folder' || S.scope.kind === 'folders' ? 'folder' : 'main'
}
export const currentScreen = () => (S.customize && S.editScreen) || liveScreen()

function screenStore() {
  return (arrangement(currentAspect()).screens ||= {})
}

// held sideways a phone has room for all of a viewer's toolbar
const PHONE_ROOMY_REM = 46
const phoneRoom = computed(() => (!S.phone ? null : windowWidth.value >= rem(PHONE_ROOMY_REM) ? 'roomy' : 'tight'))

/** What a screen starts as: a Format plugin's with its declared toolbar and Curio's item Inspector with the widgets it asks for. */
function defaultsOf(screen) {
  const v = screen.includes('/') && S.contrib.viewers?.find((x) => screenKey(x) === screen)
  const zones = v ? { ...mainZones(), toolbar: pluginToolbar(v, S.contrib, phoneRoom.value), filterbar: [], inspector: [PIN_TOP, ...itemInspector(v.screen.inspector || []), PIN_BOTTOM] } : screenDefaults(screen.includes('/') ? 'other' : screen, mainZones(), phoneRoom.value)
  return S.phone && isItemScreen(screen) ? withPlugins(zones) : zones
}

// a phone's layout isn't edited, so its Inspector takes the widgets plugins bring by itself
function withPlugins(zones) {
  const own = S.contrib.widgets.filter((w) => w.defaultVisible && !w.plugin.startsWith('builtin.') && !zones.inspector.includes(w.id)).map((w) => w.id)
  return own.length ? { ...zones, inspector: [...zones.inspector.filter((id) => id !== PIN_BOTTOM), ...own, PIN_BOTTOM] } : zones
}

const isRowId = (k) => k === 'row' || k.startsWith('row@')
const libRowsOf = (main) => new Set((main.library || []).filter(isRowId))

// the Library sidebar (and any rows inside it) is shared across every screen, so editing it in Folder or Image never diverges from Main
function withSharedLibrary(main, screenZones) {
  const out = { ...screenZones, library: main.library }
  for (const id of libRowsOf(main)) out[id] = main[id] || []
  return out
}

function screenOnly(main, zones) {
  const skip = new Set(['library', ...libRowsOf(main)])
  return Object.fromEntries(Object.entries(zones).filter(([k]) => !skip.has(k)))
}

function zonesOf(screen) {
  const main = mainZones()
  if (screen === 'main') return main
  return withSharedLibrary(main, screenStore()[screen] || defaultsOf(screen))
}

/** The screens of the selected items' kinds, in the grid; none when nothing is selected or an item is open. */
function selectionScreens() {
  if (S.viewer || S.view === 'tags' || !S.selected.length) return []
  void S.itemsVer
  const kinds = new Set()
  const maxKinds = ITEM_SCREENS.length + (S.contrib.viewers?.length || 0)
  for (const id of S.selected) {
    const it = S.items.get(id)
    if (it && kinds.add(screenOfItem(it)).size >= maxKinds) break
  }
  return kinds.size ? [...kinds] : ['image']
}

/** View plugins' pages this layout hasn't had yet sit with the library's own views, after the last of them. Changing the layout makes them a part of it (`editZones`), so one removed there stays away. */
function withViews(zones) {
  const had = new Set([...Object.values(zones).flat().map(baseOf), ...(arrangement(currentAspect()).viewsOffered || [])])
  const views = (S.contrib.views || []).map(viewKey).filter((k) => !had.has(k))
  if (!views.length || !zones.library) return zones
  const lib = zones.library
  const at = Math.max(...QUICK.map((q) => lib.indexOf(q)))
  const i = at >= 0 ? at + 1 : Math.max(0, lib.indexOf(PIN_TOP) + 1)
  return { ...zones, library: [...lib.slice(0, i), ...views, ...lib.slice(i)] }
}

const screenZones = computed(() => withViews(zonesOf(currentScreen())))

/** The widgets to show now. Items selected in the grid get the Inspector of their kind's screen, as an open one does; items of several kinds, the widgets those screens share. */
const mergedZones = computed(() => {
  const z = screenZones.value
  const kinds = S.customize ? [] : selectionScreens()
  if (!kinds.length) return z
  const lists = kinds.map((k) => zonesOf(k))
  const inspector = lists[0].inspector.filter((id) => lists.every((l) => l.inspector.includes(id)))
  const out = { ...z, inspector }
  // a row placed in the Inspector holds what the first kind's screen put in it
  for (const id of inspector) if (isRowId(id)) out[id] = lists[0][id] || []
  return out
})

export const activeZones = () => mergedZones.value
export const activeZone = (name) => mergedZones.value[name] || []

/** The same, ready to be changed: a screen gets its own copy for toolbar, filterbar and Inspector, while the Library sidebar always edits `main`. */
export function editZones() {
  const screen = currentScreen()
  const main = mainZones()
  const layout = arrangement(currentAspect())
  Object.assign(main, withViews(main))
  layout.viewsOffered = [...new Set([...(layout.viewsOffered || []), ...(S.contrib.views || []).map(viewKey)])]
  if (screen === 'main') return main
  const store = screenStore()
  if (!store[screen]) store[screen] = screenOnly(main, JSON.parse(JSON.stringify(defaultsOf(screen))))
  const sc = store[screen]
  delete sc.library
  const inMain = (k) => k === 'library' || (isRowId(k) && ((main.library || []).includes(k) || (k in main && !(k in sc))))
  const owner = (k) => (inMain(k) ? main : sc)
  return new Proxy(sc, {
    ownKeys: () => [...new Set([...Object.keys(sc).filter((k) => !inMain(k)), 'library', ...libRowsOf(main)])],
    getOwnPropertyDescriptor: (_, k) => Object.getOwnPropertyDescriptor(owner(k), k),
    has: (_, k) => k in owner(k),
    get: (_, k) => owner(k)[k],
    set: (_, k, v) => {
      owner(k)[k] = v
      return true
    },
    deleteProperty: (_, k) => {
      delete owner(k)[k]
      return true
    },
  })
}

/** Moves a widget on the screen being changed. A row takes what it holds along: the Library's rows are kept with `main`, the Inspector's with their screen. */
export function movePart(zones, id, zone, index) {
  const held = isRowId(id) ? zones[id] : null
  if (held) delete zones[id]
  placePart(zones, id, zone, index)
  if (held) zones[id] = held
}

export function setEditAspect(a) {
  S.editAspect = a === S.windowAspect ? null : a
}

export function dockSide() {
  return L().inspectorDock
}

export function resetZones() {
  const screen = currentScreen()
  const layout = arrangement(currentAspect())
  if (screen !== 'main') delete screenStore()[screen]
  else {
    layout.zones = defaultZones()
    delete layout.viewsOffered
  }
  saveUi()
}

// ---------------------------------------------------------------- the window's shape
// a phone's short side; a window this narrow has one's room on any device
const PHONE_PX = 600
const coarse = window.matchMedia('(pointer: coarse)')
const isPhone = () => !windowed && (window.innerWidth < PHONE_PX || (coarse.matches && Math.min(screen.width, screen.height) < PHONE_PX))

const windowWidth = ref(window.innerWidth)
// the grid beside both sidebars needs this much
const GRID_MIN_PX = 360
/** How wide a sidebar is as its icons. */
export const railWidth = () => Math.round(rem(3.5))
const fullWidth = (shown, w) => (shown ? w : 0)
// an Inspector docked under the grid or merged into the Library takes no width of its own
const inspectorBeside = () => L().inspector && !L().merged && dockSide() !== 'bottom'
/** A window too narrow for the grid beside both sidebars shows the Inspector as its icons, then the Library too, without changing either setting. */
export const inspectorNarrow = computed(() => inspectorBeside() && windowWidth.value - fullWidth(L().library && !L().libraryCompact, L().libraryWidth) - fullWidth(!L().inspectorCompact, L().inspectorWidth) < GRID_MIN_PX)
export const libraryNarrow = computed(() => !L().merged && windowWidth.value - fullWidth(L().library, L().libraryWidth) - fullWidth(inspectorBeside(), railWidth()) < GRID_MIN_PX)

let shapeWatched = false
/** Keep track of the window's shape. */
export function watchWindowShape() {
  const check = () => {
    windowWidth.value = window.innerWidth
    if (isPhone() !== S.phone) {
      S.phone = !S.phone
      S.drawer = null
      document.documentElement.classList.toggle('phone', S.phone)
      // a phone's layout is fixed
      if (S.phone) S.customize = false
    }
    const a = window.innerWidth >= window.innerHeight ? 'horizontal' : 'vertical'
    if (a !== S.windowAspect) S.windowAspect = a
    // Settings reads the main window's shape from here
    if (isMainWindow() && S.ui.aspect !== a) {
      S.ui.aspect = a
      saveUi()
    }
  }
  check()
  if (shapeWatched) return
  shapeWatched = true
  window.addEventListener('resize', check)
}

/** How far a finger has pulled the Inspector up from the bottom of a phone's screen, in px; null while none does. */
export const pulled = ref(null)
/** Has it go with the finger. On a phone held sideways it comes from the side, once the finger lifts. */
export function pullInspector(px) {
  if (window.innerWidth < window.innerHeight) pulled.value = px
}
/** The finger let go of it, far enough for it to stay or not. */
export function letGoInspector(stays) {
  if (stays) S.drawer = 'inspector'
  pulled.value = null
}

const savedPanels = {}
const toggleDrawer = (name) => (S.drawer = S.drawer === name ? null : name)

/** Shows or hides the Library's icons beside a phone's grid. */
export function togglePhoneRail() {
  S.ui.phoneRail = !S.ui.phoneRail
  S.drawer = null
  saveUi()
}

/** Expanded → compact (icons only) → hidden → expanded. */
export function cycleLibrary() {
  if (S.phone) return toggleDrawer('library')
  delete savedPanels[currentAspect()]
  const l = L()
  if (!l.library) {
    l.library = true
    l.libraryCompact = false
  } else if (!l.libraryCompact) l.libraryCompact = true
  else {
    l.library = false
    l.libraryCompact = false
  }
  saveUi()
}

/** Expanded → icons only → hidden → expanded, as the Library; docked under the grid it has no icons-only form. */
export function cycleInspector() {
  if (S.phone) return toggleDrawer('inspector')
  delete savedPanels[currentAspect()]
  const l = L()
  if (!l.inspector) {
    l.inspector = true
    l.inspectorCompact = false
  } else if (!l.inspectorCompact && dockSide() !== 'bottom') l.inspectorCompact = true
  else {
    l.inspector = false
    l.inspectorCompact = false
  }
  saveUi()
}

/** Hide whichever sidebars are open and remember them for the next press; when both are already hidden, show both. */
export function togglePanels() {
  if (S.phone) return toggleDrawer('library')
  const a = currentAspect()
  const l = L()
  if (l.library || l.inspector) {
    savedPanels[a] = { library: !!l.library, inspector: !!l.inspector }
    l.library = false
    l.inspector = false
  } else {
    const prev = savedPanels[a]
    delete savedPanels[a]
    const restore = prev && (prev.library || prev.inspector)
    l.library = restore ? prev.library : true
    l.inspector = restore ? prev.inspector : true
  }
  saveUi()
}

// Collapsed panel widgets register here so shortcuts (such as Ctrl+F for v.search) can open or close their popover programmatically.
const collapsedWidgets = new Map()
export function registerCollapsed(baseId, handle) {
  if (!baseId) return () => {}
  let set = collapsedWidgets.get(baseId)
  if (!set) collapsedWidgets.set(baseId, (set = new Set()))
  set.add(handle)
  return () => {
    set.delete(handle)
    if (!set.size) collapsedWidgets.delete(baseId)
  }
}
export function openCollapsed(baseId) {
  for (const h of collapsedWidgets.get(baseId) || []) {
    if (h.open()) return true
  }
  return false
}
export function closeCollapsed(baseId) {
  let closed = false
  for (const h of collapsedWidgets.get(baseId) || []) {
    if (h.close()) closed = true
  }
  return closed
}
