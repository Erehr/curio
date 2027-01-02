// The sidebar's lists and what selecting in them does.
import { nextTick, reactive, watch } from 'vue'
import { call, errorText } from '../platform/ipc.js'
import { onPhone } from '../platform/webBridge.js'
import { setPagedExts } from '../formats/index.js'
import { t } from '../shared/i18n.js'
import { rem } from '../shared/rem.js'
import { byTouch } from '../shared/touch.js'
import { removeGroups, removeTags } from '../tags/tagEditing.js'
import { tagTree } from '../tags/tagGroups.js'
import { S, folderOpen, rootOpen, sameLibrary, smartOpen, tagGroupOpen } from '../app/state.js'
import { spacingScale } from '../app/appearance.js'
import { toast, run, playNotifySound } from '../app/notify.js'
import { selectShown } from '../library/selection.js'
import { invalidateItems, searched, indexOf } from '../library/results.js'
import { setScope, resetFilters, showTags, showView } from '../library/navigation.js'
import { edit } from '../library/edits.js'
import { openPicker } from '../tags/tags.js'
import { L, openCollapsed } from '../layout/arrangement.js'
import { localizeContrib, localizeFields } from '../plugins/pluginText.js'

/** Settings is a window of its own. */
/** Locations the user added: files linked one by one get a hidden location per folder, the library's own store is reached through its folders. */
/** The colours a folder, location or library can be given. */
/** Whether a sidebar folder, smart folder, location, subdir or pinned entry passes the sidebar filter's Empty / Color options. */
export function sideItemInScope(count, color = null) {
  const o = S.sideScope
  // empty: true keeps only empty items, false leaves them out
  return (o.empty == null || (count === 0) === o.empty) && (!o.colors.length || o.colors.includes(color || null))
}
/** A folder the sidebar filter's options let through; its name is matched separately. */
export const folderInScope = (f) => sideItemInScope(f.count ?? 0, f.color || null)
// Cached subfolder lists per location id (`[[path, count], ...]`), shared by the sidebar and the grid's Subfolders section.
export const rootDirsMap = reactive({})
const rootDirsStamp = new Map()
const rootDirsPending = new Map()
const rootStamp = (id) => {
  const r = S.sidebar.roots.find((x) => x.id === id)
  return r ? `${r.asset_count}:${r.last_scan}` : ''
}
// counts up when the library changes, so a list asked for in the one before is dropped
let rootDirsGen = 0
export function clearRootDirs() {
  rootDirsGen++
  for (const k of Object.keys(rootDirsMap)) delete rootDirsMap[k]
  rootDirsStamp.clear()
  rootDirsPending.clear()
}
export async function loadRootDirs(id, force = false) {
  const stamp = rootStamp(id)
  if (!force && rootDirsMap[id] && rootDirsStamp.get(id) === stamp) return rootDirsMap[id]
  if (rootDirsPending.has(id)) return rootDirsPending.get(id)
  const gen = rootDirsGen
  const p = call('root_dirs', { id })
    .then((list) => {
      if (gen !== rootDirsGen) return list
      rootDirsMap[id] = list
      rootDirsStamp.set(id, stamp)
      return list
    })
    .catch(() => rootDirsMap[id] || [])
    .finally(() => rootDirsPending.delete(id))
  rootDirsPending.set(id, p)
  return p
}
/** Direct child directories inside a location (at root when `base` is empty), sorted by name. */
export function directRootDirs(rootId, base = '') {
  const list = rootDirsMap[rootId] || []
  const prefix = base ? base.replace(/^\/+|\/+$/g, '') + '/' : ''
  const out = []
  for (const [p, count] of list) {
    if (prefix) {
      if (!p.startsWith(prefix)) continue
      const rest = p.slice(prefix.length)
      if (!rest || rest.includes('/')) continue
      out.push({ path: p, name: rest, count })
    } else if (p && !p.includes('/')) {
      out.push({ path: p, name: p, count })
    }
  }
  return out
}
/** Whether any of these folders has folders inside it, so Include subfolders changes what shows. */
export const hasSubfolders = (ids) => S.sidebar.folders.some((f) => f.parent_id != null && ids.includes(f.parent_id))
/** The view shows a folder, several folders, a location directory or a tag group with others inside. */
export const subfoldersApply = () => {
  if (S.scope.kind === 'folder') return hasSubfolders([S.scope.id])
  if (S.scope.kind === 'folders') return hasSubfolders(S.scope.ids || [])
  if (S.scope.kind === 'tagGroup') return tagTree.value.kidsOf(S.scope.id).length > 0
  if (S.scope.kind === 'root') return directRootDirs(S.scope.id, '').length > 0
  if (S.scope.kind === 'rootdir') return directRootDirs(S.scope.id, S.scope.path || '').length > 0
  return false
}
export const sideScoped = () => S.sideScope.empty != null || S.sideScope.colors.length > 0
// each look colour's id and value; its name is `sidebar.colors.<id>` in the catalogs
export const LOOK_COLORS = [['none', null], ['accent', 'var(--accent)'], ['red', '#e5686b'], ['orange', '#ef9a3d'], ['yellow', '#e9c944'], ['green', '#4fc57c'], ['teal', '#38bdc9'], ['blue', '#4a90e2'], ['purple', '#a98bea'], ['pink', '#e784b4']]
export const colorName = (id) => t(`sidebar.colors.${id}`)
const DRIVE_ICONS = { network: 'cloud-network', removable: 'usb', read_only_media: 'disc' }
/** A location's own icon, else one for the kind of drive it is on; offline always shows as such, and a scan under way as a spinner. */
export const rootIcon = (r) => (S.scanning[r.id] ? 'loader-2' : !r.online ? 'plug-connected-x' : r.icon || DRIVE_ICONS[r.hint] || (onPhone ? 'device-mobile' : 'device-desktop'))

// Sidebar tree geometry shared by Folders, Smart folders and Locations: depth 0 aligns flush with flat sidebar items (.item padding-left 0.56rem * --g), with its expand caret sitting in the pane's left gutter (--pane-pad).
const TREE_PAD = 0.56
const TREE_INDENT = 1.4
const TREE_GUIDE = 0.63
const TREE_PILL_PAD = 0.35
const TREE_CARET = 0.84
const TREE_CARET_ROOT = 0.64
const PANE_PAD = 1
const treePx = (n) => Math.round(rem(n)) + 'px'
const treeBase = () => TREE_PAD * spacingScale()
export const treeRowStyle = (depth) => {
  const pad = treeBase() + depth * TREE_INDENT
  return {
    paddingLeft: treePx(pad),
    '--pill-left': depth === 0 ? '0px' : treePx(pad - TREE_PILL_PAD),
  }
}
export const treeCaretLeft = (depth) => {
  if (depth === 0) {
    const gutter = Math.round(rem(PANE_PAD) * spacingScale())
    return Math.max(-gutter, -Math.round(rem(TREE_CARET_ROOT))) + 'px'
  }
  return treePx(treeBase() + TREE_GUIDE + (depth - 1) * TREE_INDENT - TREE_CARET / 2)
}
/** Vertical tree guide segments for one row, leaving a clean gap around a row's own expand triangle. */
export function treeGuides(depth, tail, hasCaret, isFirst) {
  const out = []
  const base = treeBase()
  for (let d = 1; d <= depth; d++) {
    const left = treePx(base + TREE_GUIDE + (d - 1) * TREE_INDENT)
    if (d < depth) {
      if (!tail[d - 1]) out.push({ left, cls: '' })
      continue
    }
    const isLast = !!tail[d - 1]
    if (hasCaret) {
      if (!isFirst) out.push({ left, cls: 'top-gap' })
      if (!isLast) out.push({ left, cls: 'bot-gap' })
    } else if (isLast) {
      out.push({ left, cls: isFirst ? 'elbow first' : 'elbow' })
    } else {
      out.push({ left, cls: isFirst ? 'first' : '' })
    }
  }
  return out
}

export function listedRoot(r) {
  return r.listed
}

// the answers as Rust gives them, so plugins' text can be shown again in another language
let rawFields = null
let rawContrib = null

// each refresh counts up, so an answer overtaken by a later one, or from the library before a switch, is dropped
let sidebarSeq = 0
export async function refreshSidebar() {
  if (!S.libOpen) return
  const seq = ++sidebarSeq
  try {
    const before = rootAccessKey()
    const [sidebar, contrib] = await Promise.all([call('sidebar', { sent: Date.now() }), call('contributions')])
    if (seq !== sidebarSeq || sidebar.library !== S.startup.current) return
    rawFields = sidebar.fields
    S.sidebar = { ...sidebar, fields: localizeFields(rawFields) }
    const ids = new Set(sidebar.roots.map((r) => String(r.id)))
    for (const k of Object.keys(rootDirsMap)) {
      if (!ids.has(k)) {
        delete rootDirsMap[k]
        rootDirsStamp.delete(Number(k))
      } else {
        loadRootDirs(Number(k), true)
      }
    }
    // cached items carry their location's read-only flag
    if (before !== null && before !== rootAccessKey()) invalidateItems([...S.items.keys()])
    rawContrib = contrib
    S.contrib = localizeContrib(rawContrib)
    setPagedExts(S.contrib.pageThumbExts)
  } catch (e) {
    toast(errorText(e), 'error')
  }
}

/** Plugins' text in the language the window shows now. */
export function retranslatePlugins() {
  if (rawFields && S.sidebar) S.sidebar.fields = localizeFields(rawFields)
  if (rawContrib) S.contrib = localizeContrib(rawContrib)
}

function rootAccessKey() {
  return S.sidebar?.roots ? S.sidebar.roots.map((r) => `${r.id}:${r.access}`).join() : null
}

/** Open or close every folder (or the given ones): closed if any were open. */
export function setAllFoldersOpen(ids = null) {
  const list = ids || S.sidebar.folders.map((f) => f.id)
  const open = !list.some((id) => folderOpen[id])
  for (const id of list) folderOpen[id] = open
}

// ------------------------------------------------------------------ sidebar selection

/** Folders in the order they appear, for Shift + click. */
export function visibleFolderOrder() {
  const out = []
  const walk = (parent) => {
    for (const f of S.sidebar.folders) {
      if ((f.parent_id ?? null) !== parent) continue
      out.push(f.id)
      if (folderOpen[f.id]) walk(f.id)
    }
  }
  walk(null)
  return out
}

function showSideSelection() {
  const { kind, ids } = S.sideSel
  if (!ids.length) return setScope('all')
  if (ids.length === 1 || kind === 'smart') return setScope(kind, ids[ids.length - 1])
  setScope(kind === 'folder' ? 'folders' : 'roots', 0, [...ids])
}

/**
 * A click on a folder, smart folder or location:
 * Ctrl adds the current one and the clicked one, or removes the clicked one unless it is the last;
 * Shift adds everything from the current one to the clicked one to what is already selected.
 * Ctrl or Shift selections show a fresh view, without the search or filters.
 */
/** Scrolls the scrollable container holding `el` just enough to show it, and nothing else on the page. */
export function intoView(el) {
  let box = el?.parentElement
  while (box && !/(auto|scroll)/.test(getComputedStyle(box).overflowY)) box = box.parentElement
  if (!box) return
  const r = el.getBoundingClientRect()
  const b = box.getBoundingClientRect()
  if (r.top < b.top) box.scrollTop -= b.top - r.top
  else if (r.bottom > b.bottom) box.scrollTop += r.bottom - b.bottom
}

/** Gives the sidebar keyboard focus on a specific navigable row key (`data-side-nav`). */
export function focusSide(key) {
  S.sideFocus = true
  S.sideKey = key
  if (document.activeElement && document.activeElement !== document.body) document.activeElement.blur?.()
}

export const sideCurrent = (key) => S.sideFocus && S.sideKey === key

function sideRows() {
  return [...document.querySelectorAll('.zone.panel [data-side-nav]')].filter((el) => el.offsetParent !== null)
}

function parseSideKey(key) {
  if (!key) return null
  const i = key.indexOf(':')
  if (i < 0) return null
  const kind = key.slice(0, i)
  const rest = key.slice(i + 1)
  if (kind === 'fav') {
    const j = rest.indexOf(':')
    return { kind: 'fav', targetKind: rest.slice(0, j), id: Number(rest.slice(j + 1)) }
  }
  if (kind === 'bucket' || kind === 'dir') {
    const j = rest.indexOf(':')
    return { kind, id: Number(rest.slice(0, j)), path: rest.slice(j + 1) }
  }
  if (kind === 'quick') return { kind: 'quick', view: rest }
  // a tag is listed once in each of its groups
  return { kind, id: Number(kind === 'tag' ? rest.split(':')[0] : rest) }
}

function activateSideKey(key, rows, shift = false) {
  const p = parseSideKey(key)
  if (!p) return
  const prev = parseSideKey(S.sideKey)
  S.sideFocus = true
  S.sideKey = key
  if (shift && prev && prev.kind === p.kind && (p.kind === 'folder' || p.kind === 'smart' || p.kind === 'root')) {
    const order = rows.map((el) => parseSideKey(el.dataset.sideNav)).filter((x) => x?.kind === p.kind).map((x) => x.id)
    const anchor = S.sideSel.kind === p.kind && S.sideSel.anchor != null ? S.sideSel.anchor : prev.id
    const a = order.indexOf(anchor)
    const b = order.indexOf(p.id)
    if (a >= 0 && b >= 0) {
      S.sideSel = { kind: p.kind, ids: order.slice(Math.min(a, b), Math.max(a, b) + 1), anchor }
      S.search = ''
      resetFilters()
      return showSideSelection()
    }
  }
  if (['folder', 'smart', 'root', 'tag', 'tagGroup'].includes(p.kind)) {
    S.sideSel = { kind: p.kind, ids: [p.id], anchor: p.id }
    return setScope(p.kind, p.id)
  }
  S.sideSel = { kind: null, ids: [], anchor: null }
  if (p.kind === 'quick') {
    if (p.view.startsWith('view:')) showView(p.view)
    else if (p.view === 'tags') showTags()
    else setScope(p.view)
  } else if (p.kind === 'fav') {
    setScope(p.targetKind, p.id)
  } else if (p.kind === 'bucket') {
    setScope('smartBucket', p.id, null, p.path)
  } else if (p.kind === 'dir') {
    setScope('rootdir', p.id, null, p.path)
  }
}

function selectSideRow(el, rows, shift = false) {
  if (!el) return
  activateSideKey(el.dataset.sideNav, rows, shift)
  intoView(el)
}

function activeRowIndex(rows) {
  if (S.sideKey) {
    const i = rows.findIndex((el) => el.dataset.sideNav === S.sideKey)
    if (i >= 0) return i
  }
  return rows.findIndex((el) => el.classList.contains('active'))
}

/** Handles Arrow keys while the sidebar has focus; returns false only when no sidebar panel is visible. */
export function stepSidebar(dx, dy, shift = false) {
  const rows = sideRows()
  if (!rows.length) {
    S.sideFocus = false
    return false
  }
  const idx = activeRowIndex(rows)
  if (dy !== 0) {
    const next = idx < 0 ? (dy > 0 ? 0 : rows.length - 1) : Math.max(0, Math.min(rows.length - 1, idx + dy))
    if (next !== idx) selectSideRow(rows[next], rows, shift)
    return true
  }
  if (idx < 0) return true
  const curEl = rows[idx]
  const cur = parseSideKey(curEl.dataset.sideNav)
  if (!cur) return true
  const depth = Number(curEl.dataset.depth || 0)
  const nextEl = rows[idx + 1]
  const next = nextEl ? parseSideKey(nextEl.dataset.sideNav) : null
  const nextDepth = nextEl ? Number(nextEl.dataset.depth || 0) : 0
  const narrowed = !!S.sideFilter

  if (dx > 0) {
    if (cur.kind === 'folder') {
      const hasKids = S.sidebar.folders.some((f) => f.parent_id === cur.id)
      if (!hasKids) return true
      if (!narrowed && !folderOpen[cur.id]) folderOpen[cur.id] = true
      else if (next?.kind === 'folder' && nextDepth > depth) selectSideRow(nextEl, rows)
    } else if (cur.kind === 'smart') {
      const sf = S.sidebar.smart.find((x) => x.id === cur.id)
      const hasKids = !!sf && (S.sidebar.smart.some((x) => x.parent_id === cur.id) || !!sf.group_by)
      if (!hasKids) return true
      if (!S.sideFilter && !smartOpen[cur.id]) smartOpen[cur.id] = true
      else if ((next?.kind === 'smart' || next?.kind === 'bucket') && nextDepth > depth) selectSideRow(nextEl, rows)
    } else if (cur.kind === 'tagGroup') {
      if (!tagGroupOpen[cur.id]) tagGroupOpen[cur.id] = true
      else if (nextDepth > depth) selectSideRow(nextEl, rows)
    } else if (cur.kind === 'root') {
      const hasKids = !S.sideFilter && (rootDirsMap[cur.id]?.length ?? 0) > 0
      if (!hasKids) return true
      if (!rootOpen[cur.id]) {
        rootOpen[cur.id] = true
        loadRootDirs(cur.id)
      } else if (next?.kind === 'dir' && next.id === cur.id) selectSideRow(nextEl, rows)
    } else if (cur.kind === 'dir') {
      const hasKids = directRootDirs(cur.id, cur.path).length > 0
      if (!hasKids) return true
      const k = cur.id + ':' + cur.path
      if (!rootOpen[k]) rootOpen[k] = true
      else if (next?.kind === 'dir' && next.id === cur.id && nextDepth > depth) selectSideRow(nextEl, rows)
    }
    return true
  }

  if (dx < 0) {
    let parentKey = null
    if (cur.kind === 'folder') {
      const hasKids = S.sidebar.folders.some((f) => f.parent_id === cur.id)
      if (!narrowed && hasKids && folderOpen[cur.id]) {
        folderOpen[cur.id] = false
        return true
      }
      const f = S.sidebar.folders.find((x) => x.id === cur.id)
      if (f?.parent_id != null) parentKey = 'folder:' + f.parent_id
    } else if (cur.kind === 'smart') {
      const sf = S.sidebar.smart.find((x) => x.id === cur.id)
      const hasKids = !!sf && (S.sidebar.smart.some((x) => x.parent_id === cur.id) || !!sf.group_by)
      if (!S.sideFilter && hasKids && smartOpen[cur.id]) {
        smartOpen[cur.id] = false
        return true
      }
      if (sf?.parent_id != null) parentKey = 'smart:' + sf.parent_id
    } else if (cur.kind === 'tagGroup') {
      if (!S.sideFilter && tagGroupOpen[cur.id]) {
        tagGroupOpen[cur.id] = false
        return true
      }
      const parent = S.sidebar.tagGroups.find((x) => x.id === cur.id)?.parent_id
      if (parent != null) parentKey = 'tagGroup:' + parent
    } else if (cur.kind === 'tag') {
      parentKey = 'tagGroup:' + curEl.dataset.sideNav.split(':')[2]
    } else if (cur.kind === 'bucket') {
      parentKey = 'smart:' + cur.id
    } else if (cur.kind === 'root') {
      if (!S.sideFilter && rootOpen[cur.id] && (rootDirsMap[cur.id]?.length ?? 0) > 0) {
        rootOpen[cur.id] = false
        return true
      }
    } else if (cur.kind === 'dir') {
      const k = cur.id + ':' + cur.path
      if (directRootDirs(cur.id, cur.path).length > 0 && rootOpen[k]) {
        rootOpen[k] = false
        return true
      }
      const slash = cur.path.lastIndexOf('/')
      parentKey = slash > 0 ? `dir:${cur.id}:${cur.path.slice(0, slash)}` : `root:${cur.id}`
    }
    if (parentKey) {
      const pEl = rows.find((el) => el.dataset.sideNav === parentKey)
      if (pEl) selectSideRow(pEl, rows)
    }
    return true
  }
  return true
}

/** Jumps to the first (`edge < 0`) or last (`edge > 0`) navigable sidebar row. */
export function jumpSidebar(edge) {
  const rows = sideRows()
  if (!rows.length) {
    S.sideFocus = false
    return false
  }
  selectSideRow(edge < 0 ? rows[0] : rows[rows.length - 1], rows)
  return true
}

export function sideClick(e, kind, id, order) {
  focusSide(`${kind}:${id}`)
  const sel = S.sideSel
  const current = sel.kind === kind ? sel.anchor : S.scope.kind === kind ? S.scope.id : null
  const base = sel.kind === kind ? sel.ids : S.scope.kind === kind ? [S.scope.id] : []
  const fresh = () => {
    S.search = ''
    resetFilters()
  }
  if (e.ctrlKey || e.metaKey) {
    if (base.includes(id)) {
      if (base.length < 2) return
      S.sideSel = { kind, ids: base.filter((x) => x !== id), anchor: current }
    } else {
      S.sideSel = { kind, ids: [...base, id], anchor: id }
    }
    fresh()
    return showSideSelection()
  }
  if (e.shiftKey && order && current != null) {
    const a = order.indexOf(current)
    const b = order.indexOf(id)
    if (a >= 0 && b >= 0) {
      const range = order.slice(Math.min(a, b), Math.max(a, b) + 1)
      S.sideSel = { kind, ids: [...base, ...range.filter((x) => !base.includes(x))], anchor: current }
      fresh()
      return showSideSelection()
    }
  }
  S.sideSel = { kind, ids: [id], anchor: id }
  setScope(kind, id)
}

export function sideSelected(kind, id) {
  const s = S.sideSel
  if (s.kind === kind && s.ids.length) return s.ids.includes(id)
  return S.view === 'grid' && S.scope.kind === kind && S.scope.id === id
}

/** The ids a right-click on this row should act on. */
export function sideTargets(kind, id) {
  const s = S.sideSel
  if (s.kind === kind && s.ids.includes(id) && s.ids.length > 1) return [...s.ids]
  // no key follows a finger, so the row it held is marked only while its menu is open
  before = byTouch() ? { sel: s, held: `${kind}:${id}` } : null
  S.sideSel = { kind, ids: [id], anchor: id }
  return [id]
}
let before = null
/** The menu of a row closed. */
export function sideMenuClosed() {
  const s = S.sideSel
  if (before && s.ids.length === 1 && `${s.kind}:${s.ids[0]}` === before.held && !(S.scope.kind === s.kind && S.scope.id === s.ids[0])) S.sideSel = before.sel
  before = null
}

/** These rows of a sidebar tree and all under them. */
export function withInside(rows, ids) {
  const all = new Set(ids)
  for (let before = -1; before !== all.size; ) {
    before = all.size
    for (const r of rows) if (all.has(r.parent_id)) all.add(r.id)
  }
  return all
}

// the views of a sidebar entry; several folders or locations selected are one of `folders` or `roots`
const SHOWS = { folder: ['folder'], smart: ['smart', 'smartBucket'], root: ['root', 'rootdir'] }
/** Delete the selected folders, smart folders, locations, tags or tag groups (asks first). */
export function deleteSide(kind, ids) {
  if (kind === 'tag') return removeTags(S.sidebar.tags.filter((x) => ids.includes(x.id)))
  if (kind === 'tagGroup') return removeGroups(S.sidebar.tagGroups.filter((x) => ids.includes(x.id)))
  const n = ids.length
  const nameOf = (id) => (kind === 'folder' ? S.sidebar.folders : kind === 'smart' ? S.sidebar.smart : S.sidebar.roots).find((x) => x.id === id)
  const one = n === 1 ? nameOf(ids[0])?.name || nameOf(ids[0])?.label : null
  // the view may show something inside what goes: a subfolder, a smart folder's group, a folder of a location
  const gone = kind === 'root' ? new Set(ids) : withInside(kind === 'folder' ? S.sidebar.folders : S.sidebar.smart, ids)
  const here = sameLibrary()
  const leave = () => {
    if (!here()) return
    S.sideSel = { kind: null, ids: [], anchor: null }
    const { kind: shown, id, ids: several } = S.scope
    if ((SHOWS[kind].includes(shown) && gone.has(id)) || (shown === kind + 's' && several?.some((i) => gone.has(i)))) setScope('all')
  }
  if (kind === 'folder') {
    // nothing in it and no subfolders: gone at once, as there is nothing to lose
    if (ids.every((id) => nameOf(id)?.count === 0 && !S.sidebar.folders.some((f) => f.parent_id === id))) {
      ;(async () => {
        for (const id of ids) if (here()) await edit.folder('delete', { id })
        leave()
      })()
      return
    }
    S.dialogs.confirm = {
      title: one ? t('sidebar.delete.folder', { name: one }) : t('sidebar.delete.folders', { count: n }),
      body: t('sidebar.delete.folderBody'),
      okLabel: t('sidebar.delete.ok'),
      ok: async () => {
        for (const id of ids) if (here()) await edit.folder('delete', { id })
        leave()
      },
    }
  } else if (kind === 'smart') {
    S.dialogs.confirm = {
      title: one ? t('sidebar.delete.smart', { name: one }) : t('sidebar.delete.smarts', { count: n }),
      body: t('sidebar.delete.smartBody'),
      okLabel: t('sidebar.delete.ok'),
      ok: async () => {
        for (const id of ids) if (here()) await edit.smart('delete', { id })
        leave()
        playNotifySound('deleteFolder')
      },
    }
  } else {
    S.dialogs.confirm = {
      title: one ? t('sidebar.delete.location', { name: one }) : t('sidebar.delete.locations', { count: n }),
      body: t('sidebar.delete.locationBody'),
      okLabel: t('sidebar.delete.remove'),
      ok: async () => {
        for (const id of ids) if (here()) await run('location.remove', { id })
        leave()
      },
    }
  }
}

/** Move folders under `parent` (null = the top), before `before` when given. A folder of the same name already there asks first: merge into it, keep both (the moved one is numbered) or cancel. */
export async function moveFolders(ids, parent, before) {
  const here = sameLibrary()
  for (const id of ids) {
    if (!here()) return
    const f = S.sidebar.folders.find((x) => x.id === id)
    if (!f) continue
    const name = f.name.toLowerCase()
    const clash = (f.parent_id ?? null) !== parent && S.sidebar.folders.find((x) => x.id !== id && (x.parent_id ?? null) === parent && x.name.toLowerCase() === name)
    const how = clash
      ? await new Promise((resolve) => {
          S.dialogs.choice = {
            title: t('sidebar.clash.title', { name: clash.name }),
            body: t('sidebar.clash.body', { name: f.name }),
            choices: [
              { label: t('sidebar.clash.merge'), value: 'merge', severity: 'primary' },
              { label: t('sidebar.clash.keep'), value: 'keep', severity: 'secondary' },
            ],
            pick: resolve,
            cancel: () => resolve(null),
          }
        })
      : 'keep'
    if (how === 'merge') await edit.folder('merge', { id, parent: clash.id })
    else if (how && before !== undefined) await edit.folder('place', { id, parent, before })
    else if (how) await edit.folder('move', { id, parent })
  }
}

/** Asks which folder these folders should move into. */
export const moveFoldersTo = (ids) => openPicker('folders', null, { ids: [], onPick: (r) => moveFolders(ids.filter((id) => id !== r.id), r.id) })

/** Shows a place (`{ kind: 'folder' | 'root' | 'rootdir' | 'all', id, path }`) with the item selected in it, scrolled into view. */
export async function showItemIn(id, at) {
  if (at.kind === 'folder') {
    for (let p = S.sidebar.folders.find((f) => f.id === at.id)?.parent_id; p != null; p = S.sidebar.folders.find((f) => f.id === p)?.parent_id) folderOpen[p] = true
    setScope('folder', at.id)
  } else if (at.kind === 'rootdir') {
    // the location's tree opens down to the folder
    rootOpen[at.id] = true
    const parts = at.path.split('/')
    for (let i = 1; i < parts.length; i++) rootOpen[at.id + ':' + parts.slice(0, i).join('/')] = true
    setScope('rootdir', at.id, null, at.path)
  } else if (at.kind === 'root') setScope('root', at.id)
  else setScope('all')
  await searched()
  const i = indexOf(id)
  if (i == null) return toast(t('sidebar.hiddenByFilters'), 'info')
  selectShown(id, i)
  S.revealAt = i
}

/** Runs `close` once what to look at is chosen in what lies over a phone's screen. What it gives handles the clicks there, as the view already shown is chosen too, though nothing changes by it. */
export function onChosen(close) {
  watch(() => [S.scope, S.view, S.tool, S.dialogs.prefs], close)
  return (e) => e.target.closest('.item.active, .part-panels .item') && !e.target.closest('.caret') && nextTick(close)
}

/** Show the name box for a new folder. */
export function startNewFolder(parent = null) {
  const l = L()
  if (S.phone) {
    if (S.drawer !== 'library' && !openCollapsed('folders')) S.drawer = 'library'
  } else if (!l.library || l.libraryCompact) {
    l.library = true
    l.libraryCompact = false
  }
  for (let p = parent; p != null; p = S.sidebar.folders.find((f) => f.id === p)?.parent_id) folderOpen[p] = true
  S.newFolder = { parent, name: null }
}

const NEW_FOLDER_SHOWN_MS = 3000
/** The name box was left: the folder is made, and its name stays where the box was until the sidebar lists it. */
export async function finishNewFolder(name) {
  const t = S.newFolder
  name = (name || '').trim()
  if (!t || t.name != null) return
  if (!name) {
    S.newFolder = null
    return
  }
  S.newFolder = { parent: t.parent, name }
  const done = () => S.newFolder?.name === name && (S.newFolder = null)
  try {
    await edit.folder('create', { name, parent: t.parent })
  } catch {
    done()
  }
  setTimeout(done, NEW_FOLDER_SHOWN_MS)
}
/** Whether the folder just named is listed yet. */
export const newFolderListed = () => !!S.newFolder?.name && S.sidebar.folders.some((f) => (f.parent_id ?? null) === S.newFolder.parent && f.name === S.newFolder.name)

// ------------------------------------------------------------------ location folder operations & cross-moves

const dirBase = (p) => (p ? p.split('/').pop() : '')
const dirParent = (p) => (p && p.includes('/') ? p.slice(0, p.lastIndexOf('/')) : '')
const rootLabel = (id) => S.sidebar.roots.find((r) => r.id === id)?.label || t('sidebar.locations.location')

function rewriteOpenKeys(rootId, oldPath, newPath) {
  const oldPrefix = `${rootId}:${oldPath}`
  const childPrefix = `${oldPrefix}/`
  const updates = []
  for (const k of Object.keys(rootOpen)) {
    if (k === oldPrefix) updates.push([k, `${rootId}:${newPath}`, rootOpen[k]])
    else if (k.startsWith(childPrefix)) updates.push([k, `${rootId}:${newPath}/${k.slice(childPrefix.length)}`, rootOpen[k]])
  }
  for (const [k] of updates) delete rootOpen[k]
  for (const [, nk, v] of updates) rootOpen[nk] = v
}

function updateScopeAfterDirMove(fromRoot, fromPath, toRoot, toPath) {
  if (S.scope.kind !== 'rootdir' || S.scope.id !== fromRoot) return
  const cur = S.scope.path || ''
  if (cur === fromPath) setScope('rootdir', toRoot, null, toPath)
  else if (cur.startsWith(fromPath + '/')) setScope('rootdir', toRoot, null, toPath + cur.slice(fromPath.length))
}

/** Create a subfolder on disk inside a Full-access location. */
export function createLocationDir(rootId, parentPath = '') {
  S.dialogs.name = {
    title: t('sidebar.locations.newFolderTitle'),
    name: t('library.newFolderName'),
    file: true,
    okLabel: t('common.create'),
    done: async (name) => {
      const r = await run('location_dir_op', { op: 'create', root: rootId, path: parentPath, name })
      rootOpen[rootId] = true
      if (parentPath) rootOpen[`${rootId}:${parentPath}`] = true
      await loadRootDirs(rootId, true)
      if (r?.path) toast(t('sidebar.locations.created', { name: dirBase(r.path) }))
    },
  }
}

/** Rename a subfolder on disk inside a Full-access location. */
export function renameLocationDir(rootId, path) {
  const current = dirBase(path)
  S.dialogs.name = {
    title: t('grid.subfolders.renameTitle'),
    name: current,
    file: true,
    okLabel: t('common.save'),
    done: async (name) => {
      if (!name || name === current) return
      const r = await run('location_dir_op', { op: 'rename', root: rootId, path, name })
      if (r?.path && r.path !== path) {
        rewriteOpenKeys(rootId, path, r.path)
        updateScopeAfterDirMove(rootId, path, rootId, r.path)
        toast(t('library.renamed', { name: current, to: dirBase(r.path) }))
      }
      await loadRootDirs(rootId, true)
    },
  }
}

/** Move a location subfolder (and its files on disk) to the OS Recycle Bin after confirmation. */
export function deleteLocationDir(rootId, path, count = 0) {
  const name = dirBase(path)
  S.dialogs.confirm = {
    title: t('sidebar.locations.deleteTitle', { name }),
    body: !count ? (onPhone ? t('sidebar.locations.deleteEmptyPhone') : t('sidebar.locations.deleteBodyEmpty')) : onPhone ? t('sidebar.locations.deleteCountPhone', { count }) : t('sidebar.locations.deleteBodyCount', { count }),
    okLabel: onPhone ? t('sidebar.locations.deleteOkPhone') : t('sidebar.locations.deleteOk'),
    ok: async () => {
      await run('location_dir_op', { op: 'delete', root: rootId, path })
      if (S.scope.kind === 'rootdir' && S.scope.id === rootId && (S.scope.path === path || S.scope.path?.startsWith(path + '/'))) {
        const up = dirParent(path)
        if (up) setScope('rootdir', rootId, null, up)
        else setScope('root', rootId)
      }
      await loadRootDirs(rootId, true)
      toast(onPhone ? t('sidebar.locations.deletedPhone', { name }) : t('sidebar.locations.deleted', { name }), 'info', undefined, null, 'deleteFolder')
    },
  }
}

/** Delete several folders of one location (`{ path }`) from disk, asking once. */
export function deleteLocationDirs(rootId, dirs) {
  const n = dirs.length
  S.dialogs.confirm = {
    title: t('sidebar.delete.folders', { count: n }),
    body: onPhone ? t('sidebar.locations.deleteManyPhone') : t('sidebar.locations.deleteMany'),
    okLabel: onPhone ? t('sidebar.delete.ok') : t('sidebar.locations.deleteOk'),
    ok: async () => {
      try {
        for (const d of dirs) await run('location_dir_op', { op: 'delete', root: rootId, path: d.path })
      } finally {
        await loadRootDirs(rootId, true)
      }
      toast(onPhone ? t('sidebar.locations.deletedManyPhone', { count: n }) : t('sidebar.locations.deletedMany', { count: n }), 'info', undefined, null, 'deleteFolder')
    },
  }
}

/** Move a subfolder within or between Full-access locations on disk. */
export async function moveLocationDir(fromRoot, fromPath, toRoot, toPath = '') {
  const name = dirBase(fromPath)
  const dest = toPath ? dirBase(toPath) : rootLabel(toRoot)
  const r = await run('location_dir_op', { op: 'move', root: fromRoot, path: fromPath, toRoot, toPath })
  if (r?.path) {
    if (fromRoot === toRoot) rewriteOpenKeys(fromRoot, fromPath, r.path)
    updateScopeAfterDirMove(fromRoot, fromPath, toRoot, r.path)
    rootOpen[toRoot] = true
    if (toPath) rootOpen[`${toRoot}:${toPath}`] = true
    await loadRootDirs(fromRoot, true)
    if (toRoot !== fromRoot) await loadRootDirs(toRoot, true)
    toast(t('sidebar.locations.moved', { name, to: dest }))
  }
}

/** Copy a location's folder, with all in it, to another place with Full access; it stays where it is. */
export async function copyLocationDir(fromRoot, fromPath, toRoot, toPath = '') {
  const r = await run('location_dir_op', { op: 'copy', root: fromRoot, path: fromPath, toRoot, toPath })
  if (!r?.path) return
  rootOpen[toRoot] = true
  if (toPath) rootOpen[`${toRoot}:${toPath}`] = true
  await loadRootDirs(toRoot, true)
  toast(t('sidebar.locations.copied', { name: dirBase(fromPath), to: toPath ? dirBase(toPath) : rootLabel(toRoot) }))
}

/** Takes a folder of a location into the library's folders, under `targetFolder` when given; an empty `fromPath` takes the whole location, which then goes. `how` is link (the files stay the location's), copy or move. */
export async function locationDirToLibrary(fromRoot, fromPath, how, targetFolder = null, quiet = false) {
  const whole = !fromPath
  const name = whole ? rootLabel(fromRoot) : dirBase(fromPath)
  const targetName = targetFolder != null ? S.sidebar.folders.find((f) => f.id === targetFolder)?.name : null
  const exec = async () => {
    const here = sameLibrary()
    const r = await run('location_dir_op', { op: 'to_library', root: fromRoot, path: fromPath, folder: targetFolder, moveFiles: how === 'move', copyFiles: how === 'copy' })
    if (!here()) return
    const gone = whole ? r?.removed : how === 'move'
    if (gone && ['root', 'rootdir'].includes(S.scope.kind) && S.scope.id === fromRoot && (whole || S.scope.path === fromPath || S.scope.path?.startsWith(fromPath + '/'))) {
      if (whole) S.sideSel = { kind: null, ids: [], anchor: null }
      if (r?.folder != null) setScope('folder', r.folder)
      else if (whole) setScope('all')
      else setScope('root', fromRoot)
    }
    if (!r?.removed) await loadRootDirs(fromRoot, true)
    await refreshSidebar()
    if (quiet) return
    if (whole && !r?.removed) toast(t('sidebar.locations.stays', { name }))
    else if (how === 'move') toast(targetName ? t('sidebar.locations.movedToLibFolder', { name, to: targetName }) : t('sidebar.locations.movedToLib', { name }))
    else if (how === 'copy') toast(t('sidebar.locations.copiedToLib', { name }))
    else toast(targetName ? t('sidebar.locations.linkedToLibFolder', { name, to: targetName }) : t('sidebar.locations.linkedToLib', { name }))
  }
  const count = whole ? S.sidebar.roots.find((r) => r.id === fromRoot)?.asset_count ?? 0 : (rootDirsMap[fromRoot] || []).find(([p]) => p === fromPath)?.[1] ?? 0
  if (!whole && (how !== 'move' || !count)) return exec()
  S.dialogs.confirm = {
    title: how === 'move' ? t('sidebar.locations.moveToLibTitle', { name }) : t('sidebar.locations.copyToLibTitle', { name }),
    body: whole ? t(`sidebar.locations.${how}AllToLibBody`, { count }) : t('sidebar.locations.moveToLibBody', { count }),
    okLabel: how === 'move' ? t('library.moveIn.ok') : t('sidebar.locations.copyOk'),
    okSeverity: 'primary',
    ok: exec,
  }
}

/** Copy one or more Library folders (and their assets) onto disk inside a Full-access location, or with `moveFiles` move them there. */
export function libraryFolderToLocation(folderIds, toRoot, toPath = '', moveFiles = false) {
  const ids = [...new Set(folderIds)].filter((id) => S.sidebar.folders.some((f) => f.id === id))
  if (!ids.length) return
  const dest = toPath ? dirBase(toPath) : rootLabel(toRoot)
  const names = ids.map((id) => S.sidebar.folders.find((f) => f.id === id)?.name || '')
  const totalCount = ids.reduce((n, id) => n + (S.sidebar.folders.find((f) => f.id === id)?.count || 0), 0)
  const exec = async () => {
    let lastPath = null
    let anyRemoved = false
    const here = sameLibrary()
    for (const fid of ids) {
      if (!here()) return
      const r = await run('location_dir_op', { op: 'from_library', root: toRoot, path: toPath, folder: fid, moveFiles })
      if (r?.path) lastPath = r.path
      if (r?.removedAll) anyRemoved = true
    }
    rootOpen[toRoot] = true
    if (toPath) rootOpen[`${toRoot}:${toPath}`] = true
    if (anyRemoved && S.scope.kind === 'folder' && ids.includes(S.scope.id) && lastPath) {
      setScope('rootdir', toRoot, null, lastPath)
    }
    await loadRootDirs(toRoot, true)
    await refreshSidebar()
    const [one, many] = [{ name: names[0], to: dest }, { count: ids.length, to: dest }]
    if (moveFiles) toast(ids.length === 1 ? t('sidebar.locations.moved', one) : t('sidebar.locations.movedMany', many))
    else toast(ids.length === 1 ? t('sidebar.locations.copied', one) : t('sidebar.locations.copiedMany', many))
  }
  if (moveFiles && totalCount > 0) {
    S.dialogs.confirm = {
      title: ids.length === 1 ? t('sidebar.locations.moveFromLibTitle', { name: names[0], to: dest }) : t('sidebar.locations.moveFromLibTitleMany', { count: ids.length, to: dest }),
      body: t('sidebar.locations.moveFromLibBody', { count: totalCount, to: dest }),
      okLabel: t('library.moveIn.ok'),
      okSeverity: 'primary',
      ok: exec,
    }
  } else {
    exec()
  }
}

let sidebarTimer = null
/** Refreshes the sidebar `ms` after the first of the changes asking for it: a steady stream of them, as a scan sends, refreshes it every `ms` rather than never. */
export function refreshSidebarSoon(ms) {
  if (sidebarTimer) return
  sidebarTimer = setTimeout(() => {
    sidebarTimer = null
    refreshSidebar()
  }, ms)
}
