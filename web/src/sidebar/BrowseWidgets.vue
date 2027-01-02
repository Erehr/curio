<script setup>
import { t } from '../shared/i18n.js'
import { computed, onMounted, reactive, ref, watch } from 'vue'
import { listedRoot, sideClick, sideSelected, sideTargets, sideMenuClosed, deleteSide, startNewFolder, finishNewFolder, newFolderListed, rootIcon, LOOK_COLORS, colorName, sideScoped, sideItemInScope, folderInScope, rootDirsMap, loadRootDirs, focusSide, sideCurrent, intoView, treeRowStyle, treeCaretLeft, treeGuides, createLocationDir, renameLocationDir, deleteLocationDir, locationDirToLibrary } from './sidebar.js'
import { tagColor } from '../tags/tags.js'
import { tagTree } from '../tags/tagGroups.js'
import { dragTags, tagMenu, tagRows, useTagGroups } from '../tags/tagEditing.js'
import TagGroupRow from '../tags/TagGroupRow.vue'
import { smartOpen, rootOpen, folderOpen, tagGroupOpen, S } from '../app/state.js'
import { openPrefs, saveUi } from '../app/preferences.js'
import { L, cycleLibrary, togglePhoneRail } from '../layout/arrangement.js'
import { setScope, filterByTag, showTags, showView, shownView } from '../library/navigation.js'
import { awayText, keepEntry } from '../library/offline.js'
import { autoTransferEntry } from '../library/autoTransfer.js'
import { edit, isFavorite, toggleFavorite, reorderFavorites } from '../library/edits.js'
import { run, toast } from '../app/notify.js'
import { addLocation, deleteLibrary, openLibrary, openLibraryFolder, refreshLibraries, relocateRoot, addPaths, addPicked } from '../library/lifecycle.js'
import { afterOpen } from '../app/boot.js'
import { requestSearch } from '../library/results.js'
import { toggleOnTop } from '../app/windowChrome.js'
import { call, errorText } from '../platform/ipc.js'
import { android, browser, signOut } from '../platform/webBridge.js'
import { setLocationAccess } from '../library/phoneStorage.js'
import { beginDrag, finalIndex } from '../app/dragDrop.js'
import { parseLocationTarget, isFullLocation, dirDropText } from '../app/drops.js'
import { fmtSize } from '../library/itemSelectors.js'
import { fuzzy } from '../shared/text.js'
import { byTouch } from '../shared/touch.js'
import AppIcon from '../shared/AppIcon.vue'
import { WIDGETS } from '../layout/widgets.js'
import AppSearchField from '../shared/AppSearchField.vue'
import AppHighlight from '../shared/AppHighlight.vue'
import AppMenu from '../shared/AppMenu.vue'
import Popover from 'openvue/popover'
import InputText from 'openvue/inputtext'
import BrowseWidgetsSideScope from './BrowseWidgetsSideScope.vue'
import BrowseWidgetsFolderNode from './BrowseWidgetsFolderNode.vue'
import { shortcutLabel, withKey } from '../app/shortcuts.js'
import { openTool } from '../tools/tools.js'
import { openDownloads } from '../tools/downloads.js'
import { placePlugins, pluginEntries } from '../plugins/pluginActions.js'

// Everything for finding your way around a library: lists in a sidebar, or an icon with a menu
// when the part sits in a toolbar or in the compact sidebar.
// `popup`: the one list of a phone's sheet, which its heading doesn't fold
const props = defineProps({ id: String, mode: { type: String, default: 'panel' }, popup: Boolean })
const lay = computed(() => L())
// the menu forms always show as an icon with a menu, wherever they are put
const listId = computed(() => props.id.replace(/^m\./, ''))
const isMenuForm = computed(() => props.id.startsWith('m.'))
const isList = computed(() => props.mode === 'panel' && !isMenuForm.value)
const rail = computed(() => props.mode === 'rail')
const q = computed(() => S.sideFilter)
const LISTS = ['favorites', 'libraries', 'quick', 'smart', 'folders', 'tags', 'taggroups', 'locations', 'panels']
const fmt = (n) => (n == null ? '' : Number(n).toLocaleString())
// a list's count, left out when there is nothing to count
const cnt = (n) => (n ? fmt(n) : '')

const menu = ref()
const mainMenu = ref()
const addMenu = ref()
const libMenu = ref()
const rowMenu = ref()
const addLibMenu = ref()
const libraries = computed(() => S.libraries)
const renaming = ref(null)
const newName = ref('')

onMounted(() => {
  if (['libswitcher', 'libcard', 'libraries', 'b.libswitch', 'm.libraries'].includes(props.id) && !S.libraries.length) refreshLibraries()
})

// ---------------------------------------------------------------- quick items
const quick = computed(() => {
  const c = S.sidebar.counts || {}
  return [
    { kind: 'all', label: t('sidebar.quick.all'), icon: 'inbox', count: c.all, drop: 'all' },
    { kind: 'favorites', label: t('sidebar.quick.favorites'), icon: 'heart', count: c.favorites },
    { kind: 'uncategorized', label: t('sidebar.quick.uncategorized'), icon: 'folder-question', count: c.uncategorized, drop: 'uncategorized' },
    { kind: 'untagged', label: t('sidebar.quick.untagged'), icon: 'bookmark-question', count: c.untagged },
    { kind: 'recent', label: t('sidebar.quick.recent'), icon: 'clock', count: c.recent },
    { kind: 'random', label: t('sidebar.quick.random'), icon: 'arrows-shuffle' },
    { kind: 'missing', label: t('sidebar.quick.missing'), icon: 'alert-triangle', count: c.missing, warn: true, hidden: !(c.missing > 0 || S.sidebar.folders.some((f) => f.missing)) },
    { kind: 'tags', label: t('sidebar.quick.tags'), icon: 'bookmark', count: c.tags },
    { kind: 'trash', label: t('sidebar.quick.trash'), icon: 'trash', count: c.trash, drop: 'trash' },
  ]
})
// this widget, when it is one of the views above
const trashItems = () => [{ label: t('sidebar.trash.empty'), icon: 'trash-x', command: edit.emptyTrash }]
const recentItems = () => [{ label: t('sidebar.recent.clear'), icon: 'trash-x', disabled: !(S.sidebar.counts?.recent > 0), command: () => run('clear_used') }]
const quickMenu = (kind) => (kind === 'trash' ? trashItems() : kind === 'recent' ? recentItems() : null)
// a View plugin's page is a view like Tags
const viewItem = (v) => ({ kind: `view:${v.plugin}/${v.id}`, label: v.title, icon: v.icon || 'puzzle', pluginView: true })
const qItem = computed(() => {
  if (props.id.startsWith('view:')) {
    const v = S.contrib.views?.find((x) => `view:${x.plugin}/${x.id}` === props.id)
    return v ? viewItem(v) : null
  }
  return props.id.startsWith('q.') ? quick.value.find((x) => x.kind === props.id.slice(2)) : null
})
function clickQuick(item, fromPanel = false) {
  if (fromPanel) focusSide('quick:' + item.kind)
  S.sideSel = { kind: null, ids: [], anchor: null }
  if (item.pluginView) showView(item.kind)
  else if (item.kind === 'tags') showTags()
  else setScope(item.kind)
}
const isActive = (item) => (item.pluginView ? shownView() === item.kind : item.kind === 'tags' ? S.view === item.kind : S.view === 'grid' && S.scope.kind === item.kind)

// ---------------------------------------------------------------- menus
const libName = computed(() => curLib.value.name || (S.startup.current || '').split(/[\\/]/).pop()?.replace(/\.curio$/, '') || t('sidebar.library'))
function newWindow(path = null) {
  call('new_window', { path }).catch((e) => toast(errorText(e), 'error'))
}
function forgetLibrary(l) {
  // another computer's comes back with a switch in Settings
  if (l.computer) return call('network_op', { op: 'show', id: l.computer.id, library: l.id, show: false }).then(() => toast(t('sidebar.forgottenNetwork', { name: l.name }))).catch((e) => toast(errorText(e), 'error'))
  call('library.forget', { library: l.path })
    .then(async () => {
      toast(t('sidebar.forgotten', { name: l.name }))
      if (l.current) await afterOpen()
      else refreshLibraries()
    })
    .catch((e) => toast(errorText(e), 'error'))
}
const forgetItem = (l) => ({ label: t('sidebar.menu.removeFromList'), icon: 'playlist-x', visible: !l.openElsewhere && !(android && l.current), command: () => forgetLibrary(l) })
// the app for Android closes a library to rename it, where a computer's window would hold on to it
const renameItem = (l) => ({ label: t('sidebar.menu.rename'), icon: 'cursor-text', visible: (!l.current || android) && !l.openElsewhere && l.exists, command: () => (S.dialogs.libName = { mode: 'rename', path: l.path, name: l.name, current: l.current }) })
const askDelete = (l) => (S.dialogs.confirm = { title: t('sidebar.deleteLibrary.title', { name: l.name }), body: t('sidebar.deleteLibrary.body'), okLabel: t('sidebar.deleteLibrary.ok'), ok: () => deleteLibrary(l) })
const askNewLibrary = () => (S.dialogs.libName = { mode: 'new', name: t('sidebar.newLibraryName') })
// a row switches to its library, its button gives the library's own options and dragging it reorders them, as its row in the Library does; the switcher and the Libraries menu are the same list
const refreshLibMenus = () => {
  libMenu.value?.refresh()
  menu.value?.refresh()
}
const libItems = () => {
  refreshLibraries()
  return [
    ...libraries.value.map((l, i) => ({ label: l.name, icon: l.icon || 'books', color: l.color, count: l.computer?.name, current: l.current, command: () => libClick(l), ...(S.can.network && { more: libOptions(l), ...(libraries.value.length > 1 && { drop: 'lib:' + i, drag: (e, row) => dragLib(e, l, i, refreshLibMenus, row) }) }) })),
    { separator: true },
    ...libAddItems(),
  ]
}
// imports land in the folder shown
const addPick = async (kind, move = false, title = null) => {
  const p = await call('pick', { kind, ...(title ? { title } : {}) })
  if (p) addPaths(p, true, null, move)
}
const addItems = () => [
  { label: t('sidebar.menu.importFolder'), icon: 'folder-share', visible: S.can.folders, command: () => (S.can.files ? addPick('folder') : addPicked(true)) },
  { label: t('sidebar.menu.addLocation'), icon: 'folder-plus', visible: S.can.manage, command: addLocation },
  { label: t('sidebar.menu.importFiles'), icon: 'copy', command: () => (S.can.files ? addPick('files') : addPicked()) },
  { label: t('sidebar.menu.importLinks'), icon: 'world-download', command: () => openDownloads() },
  { separator: true },
  { label: t('sidebar.menu.moveFolder'), icon: 'folder-up', visible: S.can.files, command: () => addPick('folder', true, t('sidebar.menu.moveFolder')) },
  { label: t('sidebar.menu.moveFiles'), icon: 'file-arrow-right', visible: S.can.files, command: () => addPick('files', true, t('sidebar.menu.moveFiles')) },
  { separator: true },
  { label: t('sidebar.menu.importEagle'), icon: 'file-import', visible: S.can.files, command: () => run('import_dot_library', { copy: true }) },
  { label: t('sidebar.menu.addEagle'), icon: 'file-import', visible: S.can.files, command: () => run('import_dot_library', { copy: false }) },
]
function exportSel(kind) {
  run('export', { kind, ids: S.selected.length ? [...S.selected] : Array.from(new Set(S.results.ids)) })
}
// this device needs a new invitation afterwards
const askSignOut = () => (S.dialogs.confirm = { title: t('sidebar.signOut.title'), body: t('sidebar.signOut.body'), okLabel: t('sidebar.menu.signOut'), ok: signOut })
const mainItems = () => [
  { label: t('sidebar.menu.settings'), icon: 'settings', shortcut: shortcutLabel(S.ui.keys, 'app.settings'), command: () => openPrefs() },
  { label: t('sidebar.menu.editLayout'), icon: 'layout-board', visible: !S.phone, command: () => (S.customize = true) },
  { label: t('sidebar.menu.fields'), icon: 'forms', visible: S.can.manage, command: () => { openPrefs('fields') } },
  { label: t('sidebar.menu.plugins'), icon: 'puzzle', visible: S.can.files, command: () => { openPrefs('plugins') } },
  { label: t('sidebar.menu.duplicates'), icon: 'copy-check', command: () => openTool('duplicates') },
  { label: t('sidebar.menu.downloads'), icon: 'world-download', shortcut: shortcutLabel(S.ui.keys, 'links.add'), command: () => openDownloads() },
  // a phone's toolbar has no room for the Plugins button
  { label: t('sidebar.menu.plugins'), icon: 'puzzle-2', visible: S.phone && !!pluginEntries().length, items: S.phone ? pluginEntries() : [] },
  { separator: true },
  { label: t('sidebar.menu.newWindow'), icon: 'app-window', visible: S.can.app, command: () => newWindow() },
  { label: t('sidebar.menu.onTop'), icon: 'pin', checked: S.onTop, visible: S.can.app, command: toggleOnTop },
  { separator: true },
  { label: t('sidebar.menu.exportJson'), icon: 'file-export', visible: S.can.files, command: () => exportSel('json') },
  { label: t('sidebar.menu.exportCsv'), icon: 'table-export', visible: S.can.files, command: () => exportSel('csv') },
  { label: t('sidebar.menu.exportSidecars'), icon: 'files', visible: S.can.files, command: () => exportSel('sidecar-folder') },
  { separator: true },
  { label: t('sidebar.menu.signOut'), icon: 'logout', visible: browser, command: askSignOut },
  { label: t('sidebar.menu.quit'), icon: 'power', shortcut: shortcutLabel(S.ui.keys, 'app.quit'), visible: S.can.app, command: () => call('quit_app').catch((e) => toast(errorText(e), 'error')) },
]

// a panel's filter is one of the filters, shown on the filter bar, not words in the search box
function usePanelFilter(f) {
  S.filters.preset = { label: f.label, query: f.query }
  requestSearch()
}

// ---------------------------------------------------------------- smart folders
const smartKids = (parent) => S.sidebar.smart.filter((s) => (s.parent_id ?? null) === parent)
const smartInScope = (sf) => sideItemInScope(sf.count ?? 0, null)
const smartVisible = (sf) => !sideScoped() || smartInScope(sf) || smartKids(sf.id).some(smartVisible)
const smartBucketsMap = reactive({})
const smartBuckets = (sf) => (smartBucketsMap[sf.id] || []).filter((x) => !q.value || fuzzy(bucketLabel(sf, x), q.value))
// a tree in the order they were dragged to; text filter shows matches flat, while Empty/Color filter preserves closed branches
const smart = computed(() => {
  if (q.value) return S.sidebar.smart.filter((s) => fuzzy(s.name, q.value) && smartInScope(s)).map((sf) => ({ sf, depth: 0, kids: false, tail: [], first: false }))
  const out = []
  const walk = (parent, depth, tail, afterBuckets = false) => {
    const list = smartKids(parent).filter(smartVisible)
    list.forEach((sf, i) => {
      const kids = smartKids(sf.id).some(smartVisible)
      const rowTail = depth ? [...tail, i === list.length - 1] : []
      out.push({ sf, depth, kids, tail: rowTail, first: i === 0 && !afterBuckets })
      if (kids && smartOpen[sf.id]) walk(sf.id, depth + 1, rowTail, !!(sf.group_by && smartBuckets(sf).length))
    })
  }
  walk(null, 0, [])
  return out
})
const smartOrder = computed(() => smart.value.map((r) => r.sf.id))
const smartBucketsSeq = new Map()
async function loadSmartBuckets(id) {
  const seq = (smartBucketsSeq.get(id) || 0) + 1
  smartBucketsSeq.set(id, seq)
  const list = (await call('smart_buckets', { id }).catch(() => null)) || []
  if (smartBucketsSeq.get(id) === seq) smartBucketsMap[id] = list
}
// another library's smart folders may have the same ids; an answer on its way is for the one before
watch(() => S.startup.current, () => {
  renaming.value = null
  for (const k of Object.keys(smartBucketsMap)) delete smartBucketsMap[k]
  for (const [id, seq] of smartBucketsSeq) smartBucketsSeq.set(id, seq + 1)
})
function toggleSmart(sf) {
  smartOpen[sf.id] = !smartOpen[sf.id]
  if (smartOpen[sf.id] && sf.group_by) loadSmartBuckets(sf.id)
}
const bucketLabel = (sf, b) => (sf.group_by === 'rating' ? (b.value === 'favorite' ? t('filters.bar.favorite') : b.value === 'explicit' ? t('filters.bar.explicit') : Number(b.value) ? t('filters.bar.stars', { n: Number(b.value) }) : t('filters.value.none')) : sf.group_by === 'kind' ? t(`filters.kindNames.${b.value}`) : b.label)
const bucketIcon = (sf, b) => (sf.group_by?.startsWith('year:') || sf.group_by?.startsWith('month:') ? 'calendar' : sf.group_by === 'rating' ? (b?.value === 'favorite' ? 'heart' : b?.value === 'explicit' ? 'shield-exclamation' : 'star') : sf.group_by === 'tag' ? 'bookmark' : 'folder')
function openBucket(sf, b) {
  focusSide(`bucket:${sf.id}:${b.value}`)
  S.sideSel = { kind: null, ids: [], anchor: null }
  setScope('smartBucket', sf.id, null, b.value)
}
watch(
  () => (isList.value && listId.value === 'smart' ? S.sidebar.smart : null),
  (list) => {
    if (!list) return
    for (const s of list) if (s.group_by && smartOpen[s.id]) loadSmartBuckets(s.id)
  },
  { immediate: true },
)
const newSmart = (parent = null) => (S.dialogs.smart = { id: null, name: t('filters.smart.newName'), query: '', parent })
function dragSmart(e, sf) {
  beginDrag(e, {
    drop: (target, zone) => {
      if (target === 'smart-root') return edit.smart('place', { id: sf.id, parent: null, before: null })
      const tid = Number(target.split(':')[1])
      if (zone === 'inside') {
        smartOpen[tid] = true
        return edit.smart('place', { id: sf.id, parent: tid, before: null })
      }
      const t = S.sidebar.smart.find((x) => x.id === tid)
      const sibs = smartKids(t?.parent_id ?? null).filter((x) => x.id !== sf.id)
      const at = sibs.findIndex((x) => x.id === tid)
      edit.smart('place', { id: sf.id, parent: t?.parent_id ?? null, before: zone === 'before' ? tid : sibs[at + 1]?.id ?? null })
    },
  }, sf.name, { zones: true, guides: treeGuides, accept: (t) => t === 'smart-root' || (t.startsWith('smart:') && Number(t.split(':')[1]) !== sf.id) })
}
function smartRowItems(sf) {
  const ids = sideTargets('smart', sf.id)
  const many = ids.length > 1
  return [
    { label: t('sidebar.menu.editRules'), icon: 'adjustments', visible: !many, command: () => (S.dialogs.smart = { ...sf }) },
    { label: t('sidebar.menu.newSubfolder'), icon: 'folder-plus', visible: !many, command: () => { smartOpen[sf.id] = true; newSmart(sf.id) } },
    { separator: true },
    placePlugins(ids.map((id) => ({ scope: 'smart', id }))),
    { separator: true },
    { label: isFavorite('smart', sf.id) ? t('sidebar.menu.unpin') : t('sidebar.menu.pin'), icon: isFavorite('smart', sf.id) ? 'pinned-off' : 'pin', visible: !many, command: () => toggleFavorite('smart', sf.id) },
    { label: t('sidebar.menu.rename'), icon: 'cursor-text', visible: !many, command: () => (renaming.value = { id: sf.id, name: sf.name }) },
    { label: t('sidebar.menu.autoTag'), icon: 'tag', shortcut: shortcutLabel(S.ui.keys, 'folder.defaultTags'), visible: !many, command: () => (S.dialogs.autoTag = { kind: 'smart', id: sf.id, name: sf.name, tags: [...(sf.auto_tags || [])] }) },
    { label: t('sidebar.menu.changeIcon'), icon: 'icons', visible: !many, command: () => (S.dialogs.icon = { kind: 'smart', id: sf.id, current: sf.icon }) },
    autoTransferEntry('smart', sf, many),
    keepEntry(ids.map((id) => ({ kind: 'smart', uid: S.sidebar.smart.find((x) => x.id === id)?.uid })).filter((c) => c.uid), many ? null : sf.name),
    { separator: true },
    { label: many ? t('sidebar.menu.deleteSmarts', { count: ids.length }) : smartKids(sf.id).length ? t('sidebar.menu.deleteWithSubfolders') : t('sidebar.menu.delete'), icon: 'trash', danger: true, shortcut: 'Delete', command: () => deleteSide('smart', ids) },
  ]
}
async function finishRename() {
  const r = renaming.value
  renaming.value = null
  if (!r || !r.name.trim()) return
  const sf = S.sidebar.smart.find((s) => s.id === r.id)
  await edit.smart('update', { id: r.id, name: r.name.trim(), query: sf?.query || '' })
}

// ---------------------------------------------------------------- folders
const topFolders = computed(() => S.sidebar.folders.filter((f) => f.parent_id == null))
function endNewFolder() {
  const name = newName.value
  newName.value = ''
  finishNewFolder(name)
}
function folderMenuItems(parent = null) {
  return S.sidebar.folders.filter((f) => (f.parent_id ?? null) === parent).map((f) => {
    const kids = folderMenuItems(f.id)
    return { label: f.name, icon: f.icon || 'folder', color: f.color, count: cnt(f.count), drop: 'folder:' + f.id, current: S.scope.kind === 'folder' && S.scope.id === f.id, items: kids.length ? kids : undefined, command: () => setScope('folder', f.id) }
  })
}

// ---------------------------------------------------------------- locations
const allRoots = computed(() => S.sidebar.roots.filter(listedRoot))
/** Directories of location `r` allowed by the sidebar filter's Empty / Color options (keeping ancestors of matching subdirectories). */
function filteredRootDirs(r) {
  const list = rootDirsMap[r.id] || []
  if (!sideScoped()) return list
  const color = r.color || null
  const o = S.sideScope
  if (o.colors.length && !o.colors.includes(color)) return []
  if (o.empty == null) return list
  if (o.empty === false) return list.filter(([, count]) => count > 0)
  // empty === true: keep empty dirs and their ancestor paths so closed branches stay reachable without force-expanding
  const keep = new Set()
  for (const [p, count] of list) {
    if (count !== 0) continue
    keep.add(p)
    let cur = p
    while (cur.includes('/')) {
      cur = cur.slice(0, cur.lastIndexOf('/'))
      keep.add(cur)
    }
  }
  return list.filter(([p]) => keep.has(p))
}
const rootInScope = (r) => sideItemInScope(r.asset_count ?? 0, r.color || null) || (S.sideScope.empty === true && filteredRootDirs(r).length > 0)
const roots = computed(() => allRoots.value.filter((r) => fuzzy(r.label, q.value) && (!sideScoped() || rootInScope(r))))
const rootOrder = computed(() => roots.value.map((r) => r.id))
// a location indexed in place lists the folders inside it; refreshed as locations are added or rescanned
function toggleRoot(r) {
  rootOpen[r.id] = !rootOpen[r.id]
  if (rootOpen[r.id]) loadRootDirs(r.id)
}
watch(
  () => (isList.value && listId.value === 'locations' ? allRoots.value.map((r) => `${r.id}:${r.asset_count}:${r.last_scan}`).join() : ''),
  (key) => {
    if (!key) return
    for (const r of allRoots.value) loadRootDirs(r.id)
  },
  { immediate: true },
)
const canOpen = (r) => filteredRootDirs(r).length > 0
/** The open part of a location's folder tree, as rows. */
function dirRows(r) {
  const list = filteredRootDirs(r)
  const parentOf = (p) => (p.includes('/') ? p.slice(0, p.lastIndexOf('/')) : '')
  const hasChild = new Set()
  for (const [p] of list) {
    const parent = parentOf(p)
    if (parent) hasChild.add(parent)
  }
  const shown = (p) => {
    for (let at = parentOf(p); at; at = parentOf(at)) if (!rootOpen[r.id + ':' + at]) return false
    return true
  }
  const visible = list.filter(([p]) => shown(p))
  const firstChild = new Map()
  const lastChild = new Map()
  for (const [p] of visible) {
    const parent = parentOf(p)
    if (!firstChild.has(parent)) firstChild.set(parent, p)
    lastChild.set(parent, p)
  }
  return visible.map(([p, count]) => {
    const parts = p.split('/')
    const tail = parts.map((_, i) => {
      const sub = parts.slice(0, i + 1).join('/')
      return lastChild.get(parentOf(sub)) === sub
    })
    return { path: p, count, name: parts.at(-1), depth: parts.length, kids: hasChild.has(p), tail, first: firstChild.get(parentOf(p)) === p }
  })
}
const dirActive = (r, d) => S.view === 'grid' && S.scope.kind === 'rootdir' && S.scope.id === r.id && S.scope.path === d.path

// the groups with the tags in them, or alone
const TAG_LISTS = ['tags', 'taggroups']
const withTags = computed(() => listId.value === 'tags')

// the folder, location, tag or tag group the view shows, wherever it was opened from (an item's folder in the Inspector, the breadcrumb, back and forward, a subfolder in the grid): its list opens down to it and scrolls its row into view
const REVEAL_TRIES = 20
const REVEAL_WAIT_MS = 50
watch(() => [S.scope.kind, S.scope.id, S.scope.path], async () => {
  if (props.mode !== 'panel') return
  if (S.sideFocus && S.sideKey && document.querySelector(`[data-side-nav="${CSS.escape(S.sideKey)}"]`)) return
  const { kind, id, path } = S.scope
  let row
  if (listId.value === 'folders' && kind === 'folder') {
    const parentOf = (f) => S.sidebar.folders.find((x) => x.id === f)?.parent_id ?? null
    for (let p = parentOf(id); p != null; p = parentOf(p)) folderOpen[p] = true
    row = `[data-drop="folder:${id}"]`
  } else if (listId.value === 'locations' && (kind === 'root' || kind === 'rootdir')) {
    if (kind === 'rootdir' && path) {
      rootOpen[id] = true
      const parts = path.split('/')
      for (let i = 1; i < parts.length; i++) rootOpen[id + ':' + parts.slice(0, i).join('/')] = true
      loadRootDirs(id)
    }
    row = kind === 'root' ? `[data-drop="root:${id}"]` : `[data-dir="${CSS.escape(id + ':' + path)}"]`
  } else if (TAG_LISTS.includes(listId.value) && kind === 'tagGroup') {
    for (const g of tagTree.value.trail(id).slice(0, -1)) tagGroupOpen[g.id] = true
    row = `[data-side-nav="tagGroup:${id}"]`
  } else if (withTags.value && kind === 'tag') {
    // a tag in several groups is listed in each: one already open will do, or else its first
    const groups = S.sidebar.tags.find((x) => x.id === id)?.group_ids || []
    const isOpen = (g) => tagTree.value.trail(g).every((x) => tagGroupOpen[x.id])
    if (!groups.length) tagGroupOpen.none = true
    else if (!groups.some(isOpen)) for (const g of tagTree.value.trail(groups[0])) tagGroupOpen[g.id] = true
    row = `[data-side-nav^="tag:${id}:"]`
  } else return
  // the opened rows are drawn first, and a location's folders come from disk
  for (let i = 0; i < REVEAL_TRIES; i++) {
    await new Promise((r) => setTimeout(r, REVEAL_WAIT_MS))
    const els = document.querySelectorAll(row)
    if (!els.length) continue
    for (const el of els) intoView(el)
    return
  }
}, { immediate: true })
function dirItems(r, d) {
  const plugins = placePlugins([{ scope: 'rootdir', id: r.id, path: d.path }])
  if (!S.can.manage) return [plugins]
  const full = r.access === 'organize'
  return [
    { label: t('sidebar.menu.reveal'), icon: 'folder-open', visible: S.can.reveal, command: () => run('location_dir_op', { op: 'reveal', root: r.id, path: d.path }) },
    { label: t('sidebar.menu.newSubfolder'), icon: 'folder-plus', visible: full, command: () => createLocationDir(r.id, d.path) },
    { label: t('sidebar.menu.rename'), icon: 'cursor-text', visible: full, command: () => renameLocationDir(r.id, d.path) },
    { separator: true },
    plugins,
    { separator: true },
    { label: t('sidebar.menu.moveIn'), icon: 'folder-up', visible: full, command: () => locationDirToLibrary(r.id, d.path, 'move') },
    { label: t('sidebar.menu.copyIn'), icon: 'copy-plus', disabled: !d.count, command: () => locationDirToLibrary(r.id, d.path, 'copy') },
    { separator: true, visible: full },
    { label: t('sidebar.menu.delete'), icon: 'trash', danger: true, visible: full, command: () => deleteLocationDir(r.id, d.path, d.count) },
  ]
}
function dragDir(e, r, d) {
  if (!S.can.manage) return
  const parent = d.path.includes('/') ? d.path.slice(0, d.path.lastIndexOf('/')) : ''
  beginDrag(e, { type: 'dir', root: r.id, path: d.path }, d.name, {
    accept: (t) => {
      if (t === 'folders-root' || t.startsWith('folder:')) return true
      const loc = parseLocationTarget(t)
      if (!loc || !isFullLocation(S.sidebar, loc.root)) return false
      if (loc.root === r.id && (loc.path === d.path || loc.path.startsWith(d.path + '/') || loc.path === parent)) return false
      return true
    },
    describe: (target, mods) => dirDropText(target, r.id, S.sidebar, { how: mods?.how }),
  })
}
function openDir(r, d) {
  focusSide(`dir:${r.id}:${d.path}`)
  S.sideSel = { kind: null, ids: [], anchor: null }
  setScope('rootdir', r.id, null, d.path)
}
function dragRoot(e, r) {
  if (!S.can.manage) return
  beginDrag(e, {
    drop: (target, zone) => {
      const tid = Number(target.split(':')[1])
      const list = allRoots.value.filter((x) => x.id !== r.id)
      const at = list.findIndex((x) => x.id === tid)
      run('root_op', { op: 'place', id: r.id, flag: null, before: zone === 'before' ? tid : list[at + 1]?.id ?? null })
    },
  }, r.label, { sort: true, accept: (t) => t.startsWith('root:') && Number(t.split(':')[1]) !== r.id })
}
const pinItem = (kind, id) => ({ label: isFavorite(kind, id) ? t('sidebar.menu.unpin') : t('sidebar.menu.pin'), icon: isFavorite(kind, id) ? 'pinned-off' : 'pin', command: () => toggleFavorite(kind, id) })
function rootRowItems(r) {
  const ids = sideTargets('root', r.id)
  const plugins = placePlugins([{ scope: 'roots', ids }])
  if (!S.can.manage) return ids.length > 1 ? [plugins] : [plugins, { separator: true }, pinItem('root', r.id), autoTransferEntry('location', r)]
  if (ids.length > 1) return [plugins, { separator: true }, { label: t('sidebar.menu.removeLocations', { count: ids.length }), icon: 'trash', danger: true, shortcut: 'Delete', command: () => deleteSide('root', ids) }]
  return [
    { label: t('sidebar.menu.rescan'), icon: 'refresh', command: () => run('location.rescan', { id: r.id }) },
    { label: t('sidebar.menu.reveal'), icon: 'folder-open', visible: S.can.reveal, command: () => run('root_op', { op: 'reveal', id: r.id, flag: null }) },
    { label: t('sidebar.menu.newFolder'), icon: 'folder-plus', visible: r.access === 'organize', command: () => createLocationDir(r.id, '') },
    { separator: true },
    plugins,
    { separator: true },
    { label: t('sidebar.menu.relocate'), icon: 'route', command: () => relocateRoot(r.id) },
    { label: t('sidebar.menu.moveIn'), icon: 'folder-up', visible: r.access === 'organize', disabled: !r.asset_count, command: () => locationDirToLibrary(r.id, '', 'move') },
    { label: t('sidebar.menu.copyIn'), icon: 'copy-plus', disabled: !r.asset_count, command: () => locationDirToLibrary(r.id, '', 'copy') },
    pinItem('root', r.id),
    { label: r.watch ? t('sidebar.menu.unwatch') : t('sidebar.menu.watch'), icon: r.watch ? 'eye-off' : 'eye', command: () => run('root_op', { op: 'watch', id: r.id, flag: !r.watch }) },
    { label: t('sidebar.menu.autoTag'), icon: 'tag', shortcut: shortcutLabel(S.ui.keys, 'folder.defaultTags'), command: () => (S.dialogs.autoTag = { kind: 'root', id: r.id, name: r.label, tags: [...(r.auto_tags || [])] }) },
    autoTransferEntry('location', r),
    {
      label: t('sidebar.menu.filesHere'), icon: r.access === 'read_only' ? 'lock' : r.access === 'organize' ? 'folders' : 'pencil',
      items: [['read_only', 'lock'], ['full', 'pencil'], ['organize', 'folders']].map(([v, icon]) => ({ label: t(`sidebar.access.${v}`), icon, current: r.access === v, command: () => setLocationAccess(r.id, v) })),
    },
    { separator: true },
    { label: t('sidebar.menu.icon'), icon: 'mood-smile', command: () => (S.dialogs.icon = { kind: 'root', id: r.id, current: r.icon }) },
    { dots: LOOK_COLORS.map(([n, c]) => ({ label: colorName(n), color: c, selected: (r.color || null) === c, command: () => edit.locationLook(r.id, { color: c }) })) },
    { separator: true },
    { label: t('sidebar.menu.removeFromLibrary'), icon: 'trash', danger: true, command: () => deleteSide('root', ids) },
  ]
}

// ---------------------------------------------------------------- tags
// a longer list than this ends in a row that opens the Tags view
const TAGS_SHOWN = 100
const byName = (a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base', numeric: true })
/** The most used of these tags and the one in view, by name. */
function someTags(list) {
  const used = list.filter((t) => t.count > 0).sort((a, b) => b.count - a.count)
  const tags = used.filter((x, i) => i < TAGS_SHOWN || (S.scope.kind === 'tag' && x.id === S.scope.id))
  return { tags: tags.sort(byName), more: used.length - tags.length }
}
const tagsByGroup = computed(() => {
  const m = new Map()
  for (const tag of S.sidebar.tags) for (const g of tag.group_ids?.length ? tag.group_ids : ['none']) m.has(g) ? m.get(g).push(tag) : m.set(g, [tag])
  return new Map([...m].map(([g, list]) => [g, someTags(list)]))
})
const NO_TAGS = { tags: [], more: 0 }
const tagsIn = (g) => tagsByGroup.value.get(g) || NO_TAGS
const groupEdits = useTagGroups({ keys: true })
const tagListRows = computed(() => {
  if (!TAG_LISTS.includes(listId.value)) return []
  const none = withTags.value ? tagsIn('none') : NO_TAGS
  if (q.value) {
    const groups = S.sidebar.tagGroups.filter((g) => fuzzy(g.name, q.value)).map((g) => ({ g, key: g.id, depth: 0, tail: [], first: false, kids: false }))
    const { tags, more } = withTags.value ? someTags(S.sidebar.tags.filter((x) => fuzzy(x.name, q.value))) : NO_TAGS
    return [...groups, ...tagRows(tags, more, 'all', 0, [])]
  }
  // with nothing to tell them apart from, tags in no group need no row of their own
  if (!S.sidebar.tagGroups.length) return [...groupEdits.rows(), ...tagRows(none.tags, none.more, 'none', 0, [])]
  return [...groupEdits.rows(withTags.value ? tagsIn : null), ...(none.tags.length ? [{ none: true, key: 'none' }, ...(tagGroupOpen.none ? tagRows(none.tags, none.more, 'none', 1, []) : [])] : [])]
})
const renamingTag = ref(null) // { id, name, key }
async function finishTagRename() {
  const r = renamingTag.value
  renamingTag.value = null
  if (r?.name.trim()) await edit.tag('rename', { id: r.id, name: r.name.trim() })
}
function clickTag(e, tag, key = `tag:${tag.id}`) {
  focusSide(key)
  S.sideSel = { kind: 'tag', ids: [tag.id], anchor: tag.id }
  if (e.ctrlKey || e.metaKey) filterByTag(tag.name, true)
  else setScope('tag', tag.id)
}
function clickTagGroup(g) {
  focusSide('tagGroup:' + g.id)
  S.sideSel = { kind: 'tagGroup', ids: [g.id], anchor: g.id }
  setScope('tagGroup', g.id)
}
const sideTagKey = (r) => `tag:${r.tag.id}:${r.parent}`
const renameTagRow = (r) => (renamingTag.value = { id: r.tag.id, name: r.tag.name, key: r.key })
const tagRowItems = (r) => tagMenu([r.tag], { here: typeof r.parent === 'number' ? r.parent : null, keys: true, rename: () => renameTagRow(r) })
function openTagMenu(e, kind, id, items) {
  sideTargets(kind, id)
  openRow(e, items)
}
// F2 with a tag or a group selected
watch(() => S.renameSide, (r) => {
  if (r?.id == null || !TAG_LISTS.includes(props.id)) return
  const row = r.kind === 'tag' ? tagListRows.value.find((x) => x.tag?.id === r.id) : null
  const g = r.kind === 'tagGroup' && tagTree.value.byId.get(r.id)
  if (!row && !g) return
  if (row) renameTagRow(row)
  else groupEdits.rename(g)
  S.renameSide = null
})
const tagMenuEntries = (parent = null) => {
  const tagEntries = ({ tags, more }, place) => [...tags.map((x) => ({ label: x.name, icon: 'hash', iconColor: tagColor(x), count: cnt(x.count), drop: 'tag:' + x.id, current: S.scope.kind === 'tag' && S.scope.id === x.id, command: () => setScope('tag', x.id) })), ...(more ? [{ label: t('sidebar.moreTags', { count: more }), icon: 'dots', command: () => showTags(place) }] : [])]
  const groups = tagTree.value.kidsOf(parent).map((g) => {
    const items = tagMenuEntries(g.id)
    return { label: g.name, icon: g.icon || 'bookmark', iconColor: tagTree.value.color(g.id), count: cnt(g.count), current: S.scope.kind === 'tagGroup' && S.scope.id === g.id, items: items.length ? items : undefined, command: () => setScope('tagGroup', g.id) }
  })
  return withTags.value ? [...groups, ...tagEntries(tagsIn(parent ?? 'none'), parent ?? 'none')] : groups
}

// ---------------------------------------------------------------- favorites
const favorites = computed(() =>
  (S.sidebar.favorites || [])
    .map((f) => {
      if (f.kind === 'folder') {
        const x = S.sidebar.folders.find((v) => v.id === f.id)
        return x && { ...f, name: x.name, icon: x.icon || 'folder', color: x.color, count: x.count, scopeCount: x.count ?? 0, drop: 'folder:' + x.id }
      }
      if (f.kind === 'smart') {
        const x = S.sidebar.smart.find((v) => v.id === f.id)
        return x && { ...f, name: x.name, icon: x.icon || 'layout-grid', scopeCount: x.count ?? 0 }
      }
      if (f.kind === 'root') {
        const x = S.sidebar.roots.find((v) => v.id === f.id && listedRoot(v))
        return x && { ...f, name: x.label, icon: rootIcon(x), color: x.color, count: x.asset_count, scopeCount: x.asset_count ?? 0 }
      }
      const x = S.sidebar.tags.find((v) => v.id === f.id)
      return x && { ...f, name: x.name, icon: 'hash', count: x.count, scopeCount: x.count ?? 0, drop: 'tag:' + x.id }
    })
    .filter(Boolean),
)
const shownFavorites = computed(() => favorites.value.filter((f) => (!q.value || fuzzy(f.name, q.value)) && (!sideScoped() || sideItemInScope(f.scopeCount, f.color || null))))
const favActive = (f) => S.view === 'grid' && S.scope.kind === f.kind && S.scope.id === f.id
function openFav(f, fromPanel = false) {
  if (fromPanel) focusSide(`fav:${f.kind}:${f.id}`)
  S.sideSel = { kind: null, ids: [], anchor: null }
  setScope(f.kind, f.id)
}
function favMenu(e, f) {
  openRow(e, [{ label: t('sidebar.menu.unpin'), icon: 'pinned-off', command: () => toggleFavorite(f.kind, f.id) }])
}
function dragFav(e, f, i) {
  beginDrag(e, {
    drop: (target, zone) => {
      const list = favorites.value.map(({ kind, id }) => ({ kind, id }))
      const [moved] = list.splice(i, 1)
      list.splice(finalIndex(i, target, zone), 0, moved)
      reorderFavorites(list)
    },
  }, f.name, { sort: true, lift: e.currentTarget.parentElement, accept: (t) => t.startsWith('fav:') && Number(t.split(':')[1]) !== i })
}

// ---------------------------------------------------------------- libraries
function dragLib(e, l, i, placed, row) {
  if (!S.can.network) return
  beginDrag(e, {
    drop: (target, zone) => {
      const paths = libraries.value.map((x) => x.path)
      paths.splice(i, 1)
      paths.splice(finalIndex(i, target, zone), 0, l.path)
      call('library_order', { paths }).then(refreshLibraries).then(placed).catch((err) => toast(errorText(err), 'error'))
    },
  }, l.name, { sort: true, lift: row, accept: (t) => t.startsWith('lib:') && Number(t.split(':')[1]) !== i })
}
function libClick(l) {
  if (l.current) return
  if (l.openElsewhere) newWindow(l.path)
  else openLibrary(l.path).then(refreshLibraries)
}
const setLibLook = (l, what, value) => call('library.setLook', { library: l.path, [what]: value ?? '' }).then(refreshLibraries).catch((e) => toast(errorText(e), 'error'))
const libOptions = (l) => l.computer ? [
  { label: t('sidebar.menu.openNewWindow'), icon: 'app-window', visible: S.can.app && !l.current && !l.openElsewhere, command: () => newWindow(l.path) },
  { separator: true },
  { label: t('sidebar.menu.removeFromList'), icon: 'playlist-x', visible: !l.current, command: () => forgetLibrary(l) },
] : [
  { label: t('sidebar.menu.openNewWindow'), icon: 'app-window', disabled: !l.exists, visible: S.can.app && !l.current && !l.openElsewhere, command: () => newWindow(l.path) },
  { separator: true },
  renameItem(l),
  { label: t('sidebar.menu.icon'), icon: 'mood-smile', command: () => (S.dialogs.icon = { kind: 'library', path: l.path, current: l.icon }) },
  { dots: LOOK_COLORS.map(([n, c]) => ({ label: colorName(n), color: c, selected: (l.color || null) === c, command: () => setLibLook(l, 'color', c) })) },
  { separator: true },
  forgetItem(l),
  // a phone has no file manager at hand to delete one with
  { label: t('sidebar.menu.deleteLibrary'), icon: 'trash', danger: true, visible: android, command: () => askDelete(l) },
]
function libMenuFor(e, l) {
  if (S.can.network) openRow(e, libOptions(l))
}
// the open library's own look, for the switcher and the card
const curLib = computed(() => libraries.value.find((l) => l.current) || {})
const libAddItems = () => !S.can.network ? [] : [
  { label: t('sidebar.menu.newLibrary'), icon: 'library-plus', visible: S.can.app || android, command: askNewLibrary },
  { label: t('sidebar.menu.openLibraryFolder'), icon: 'folder-open', visible: S.can.app || android, command: openLibraryFolder },
  { label: t('sidebar.menu.addNetworkLibrary'), icon: 'network', command: () => (S.dialogs.network = true) },
]

// F2 with a smart folder selected
watch(() => S.renameSide, (r) => {
  if (r?.kind === 'smart' && props.id === 'smart') {
    const sf = S.sidebar.smart.find((x) => x.id === r.id)
    if (sf) renaming.value = { id: sf.id, name: sf.name }
    S.renameSide = null
  }
})

// ---------------------------------------------------------------- right-click and rail menus
const rowItems = ref([])
function openRow(e, items) {
  rowItems.value = items
  rowMenu.value.show(e)
}
const barItems = () => {
  const list = menuEntries()
  // in the compact sidebar the menu is all there is of the section, so it names it, as the section's heading would
  return rail.value && label.value && menuCount.value != null ? [{ heading: true, label: t('sidebar.heading', { name: label.value, n: menuCount.value }) }, ...list] : list
}
const menuEntries = () => {
  switch (listId.value) {
    case 'favorites': return favorites.value.map((f) => ({ label: f.name, icon: f.icon, color: f.color, count: f.count != null ? fmt(f.count) : undefined, drop: f.drop, current: favActive(f), command: () => openFav(f) }))
    case 'libraries': return libItems()
    case 'quick': return quick.value.filter((x) => !x.hidden).map((x) => ({ label: x.label, icon: x.icon, count: cnt(x.count), drop: x.drop, current: isActive(x), more: quickMenu(x.kind) || undefined, command: () => clickQuick(x) }))
    case 'smart': {
      const tree = (parent) => smartKids(parent).map((s) => {
        const kids = tree(s.id)
        return { label: s.name, icon: s.icon || 'layout-grid', count: cnt(s.count), current: S.scope.kind === 'smart' && S.scope.id === s.id, items: kids.length ? kids : undefined, command: () => setScope('smart', s.id) }
      })
      return [...tree(null), { separator: true }, { label: t('sidebar.menu.newSmart'), icon: 'plus', command: () => newSmart() }]
    }
    case 'folders': return [...folderMenuItems(), { separator: true }, { label: t('sidebar.menu.newFolder'), icon: 'plus', shortcut: shortcutLabel(S.ui.keys, 'folder.new'), command: () => startNewFolder() }]
    case 'tags': case 'taggroups': return tagMenuEntries()
    case 'locations': return [...allRoots.value.map((r) => ({ label: r.label, icon: rootIcon(r), color: r.color, count: cnt(r.asset_count), current: S.scope.kind === 'root' && S.scope.id === r.id, command: () => setScope('root', r.id) })), { separator: true }, { label: t('sidebar.menu.addLocation'), icon: 'plus', visible: S.can.manage, command: () => addPick('folder', false) }]
    case 'panels': return S.contrib.panels.flatMap((p) => p.filters.map((f) => ({ label: f.label, icon: 'filter', command: () => usePanelFilter(f) })))
    case 'libswitcher': case 'libcard': return libItems()
    default: return []
  }
}
// what a section's menu would list; one with nothing to list has no icon in the compact sidebar
const menuCount = computed(() => {
  switch (listId.value) {
    case 'favorites': return favorites.value.length
    case 'quick': return quick.value.filter((x) => !x.hidden).length
    case 'smart': return S.sidebar.smart.length
    case 'folders': return S.sidebar.folders.length
    case 'tags': return S.sidebar.tags.length + S.sidebar.tagGroups.length
    case 'taggroups': return S.sidebar.tagGroups.length
    case 'locations': return allRoots.value.length
    case 'panels': return S.contrib.panels.reduce((n, x) => n + x.filters.length, 0)
    case 'libraries': return libraries.value.length
    default: return null
  }
})
const emptyMenu = computed(() => ['favorites', 'tags', 'taggroups', 'panels'].includes(listId.value) && menuCount.value === 0)
const label = computed(() => (LISTS.includes(listId.value) ? t(`sidebar.lists.${listId.value}`) : ['library', 'libcard'].includes(listId.value) ? libName.value : undefined))
// every widget has an icon of its own, which is all the compact sidebar shows of it
const icon = computed(() => ({ favorites: 'pin', libraries: 'books', quick: 'inbox', smart: 'layout-grid', folders: 'folder', tags: 'hash', taggroups: 'bookmarks', locations: 'device-desktop', panels: 'puzzle', library: 'books', libcard: 'books', libswitcher: 'books' })[listId.value] || WIDGETS[props.id]?.icon || 'point')
// ---------------------------------------------------------------- a section's heading folds it
const sectionState = computed(() => L().widgetState?.['list.' + props.id] || {})
const closed = computed(() => !props.popup && !!sectionState.value.collapsed && !q.value && !sideScoped())
// the filter's options, as the search's scope: only empty folders, only folders of some colours
const sideScopePop = ref()
// in the compact sidebar the options open inside its filter's popover, which another popover would close
const railScope = ref(false)
const clearSideScope = () => Object.assign(S.sideScope, { empty: null, colors: [] })
function toggleSection() {
  if (props.popup) return
  const l = L()
  l.widgetState ||= {}
  const st = (l.widgetState['list.' + props.id] ||= {})
  st.collapsed = !st.collapsed
  saveUi()
}
// the compact sidebar has no lists to narrow, so its filter lists what it finds above the box
const filterPop = ref()
// beside its button like the rail's hover menus, its bottom level with the button's, growing upwards as results come
function placeRailFilter() {
  const el = filterPop.value?.container
  const btn = document.getElementById('side-filter-btn')
  if (!el || !btn) return
  const r = btn.getBoundingClientRect()
  // on the right of the window it opens to the button's left
  const left = r.left > innerWidth / 2 ? Math.max(4, r.left - RAIL_POP_GAP - el.offsetWidth) : r.right + RAIL_POP_GAP
  el.style.insetInlineStart = el.style.left = left + window.scrollX + 'px'
  el.style.top = Math.max(4, r.bottom - el.offsetHeight) + window.scrollY + 'px'
}
const RAIL_POP_GAP = 6
// the popover aligns itself again whenever its content changes size: that alignment is this one
watch(filterPop, (p) => p && (p.alignOverlay = placeRailFilter))
// what the sidebar would show, as one list: with the options set, only the folders they let through
const railResults = computed(() => {
  const t = S.sideFilter.trim()
  const scoped = sideScoped()
  if (!t && !scoped) return []
  const hit = (name) => !t || fuzzy(name, t)
  const out = []
  for (const s of S.sidebar.smart) if (hit(s.name) && (!scoped || smartInScope(s))) out.push({ key: 's' + s.id, icon: s.icon || 'layout-grid', label: s.name, count: s.count, go: () => setScope('smart', s.id) })
  for (const f of S.sidebar.folders) if (hit(f.name) && folderInScope(f)) out.push({ key: 'f' + f.id, icon: f.icon || 'folder', color: f.color, label: f.name, count: f.count, go: () => setScope('folder', f.id) })
  if (!scoped) for (const g of S.sidebar.tagGroups) if (hit(g.name)) out.push({ key: 'tg' + g.id, icon: g.icon || 'bookmark', color: tagTree.value.color(g.id), label: g.name, count: g.count, go: () => setScope('tagGroup', g.id) })
  if (!scoped) for (const g of S.sidebar.tags) if (g.count > 0 && hit(g.name)) out.push({ key: 't' + g.id, icon: 'bookmark', color: tagColor(g), label: g.name, count: g.count, go: () => setScope('tag', g.id) })
  for (const r of allRoots.value) if (hit(r.label) && (!scoped || rootInScope(r))) out.push({ key: 'r' + r.id, icon: rootIcon(r), color: r.color, label: r.label, count: r.asset_count, go: () => setScope('root', r.id) })
  return out.slice(0, 60)
})
function pickRail(r) {
  if (!r) return
  r.go()
  filterPop.value.hide()
}
// beside the compact sidebar a menu opens on hover or on a click, as Settings › Layout says
const railHover = () => rail.value && S.ui.railOpen !== 'click'
function railEnter(e) {
  if (railHover() && e.pointerType !== 'touch') menu.value.hoverAt(e.currentTarget)
}
function railLeave(e) {
  if (railHover() && e.pointerType !== 'touch') menu.value.leave()
}
function railClick(e) {
  if (!rail.value || S.phone) menu.value.toggle(e)
  else if (!railHover() || byTouch()) menu.value.isOpen() ? menu.value.hide() : menu.value.hoverAt(e.currentTarget, true)
}
</script>

<template>
  <template v-if="id === 'b.menu'">
    <button class="icon-btn" v-tooltip.bottom="$t('sidebar.tips.menu')" @click="mainMenu.toggle($event)"><AppIcon name="menu-2" :size="18" /></button>
    <AppMenu ref="mainMenu" :model="mainItems" />
  </template>
  <template v-else-if="id === 'b.add'">
    <button class="icon-btn" v-tooltip.bottom="$t('sidebar.tips.add')" @click="addMenu.toggle($event)"><AppIcon name="plus" :size="18" /></button>
    <AppMenu ref="addMenu" :model="addItems" />
  </template>
  <template v-else-if="id === 'b.libswitch'">
    <button class="icon-btn" v-tooltip.bottom="withKey($t('sidebar.tips.switchLibrary'), 'library.choose')" @click="libMenu.toggle($event)"><AppIcon name="arrows-exchange" :size="18" /></button>
    <AppMenu ref="libMenu" :model="libItems" />
  </template>
  <button v-else-if="id === 'b.library'" class="icon-btn" v-tooltip.bottom="!lay.library ? $t('layout.tips.showLibrary') : lay.libraryCompact ? $t('sidebar.tips.hideLibrary') : $t('sidebar.tips.compact')" @click="S.phone ? togglePhoneRail() : cycleLibrary()"><AppIcon name="layout-sidebar" :size="18" /></button>

  <!-- icon with a menu: in a toolbar on click, in the compact sidebar on hover or on click -->
  <template v-else-if="!isList && !qItem && id !== 'libfilter'">
    <template v-if="!(rail && emptyMenu && !S.customize)">
      <button class="icon-btn" :class="{ 'rail-btn': rail || mode === 'bar', wide: mode === 'bar' && !isMenuForm }" :aria-label="label" v-tooltip.bottom="isMenuForm && !rail ? label : undefined" @click="railClick" @pointerenter="railEnter" @pointerleave="railLeave">
        <AppIcon :name="icon" :size="18" /><span v-if="mode === 'bar' && !isMenuForm">{{ label }}</span>
      </button>
      <AppMenu ref="menu" :model="barItems" />
    </template>
  </template>

  <template v-else-if="qItem">
    <template v-if="!qItem.hidden || S.customize">
      <button v-if="rail" class="icon-btn rail-btn" :class="{ on: isActive(qItem), warn: qItem.warn }" :data-drop="qItem.drop || undefined" v-tooltip.bottom="qItem.label" @click="clickQuick(qItem)" @contextmenu.prevent="quickMenu(qItem.kind) && openRow($event, quickMenu(qItem.kind))"><AppIcon :name="qItem.icon" :size="18" /></button>
      <div v-else class="item" :class="{ active: isActive(qItem), 'side-cur': sideCurrent('quick:' + qItem.kind), warn: qItem.warn, dim: qItem.hidden }" :data-side-nav="mode === 'panel' ? 'quick:' + qItem.kind : undefined" :data-drop="qItem.drop || undefined" @click="clickQuick(qItem, mode === 'panel')" @contextmenu.prevent="quickMenu(qItem.kind) && openRow($event, quickMenu(qItem.kind))">
        <AppIcon :name="qItem.icon" :size="18" />
        <span class="name">{{ qItem.label }}</span>
        <span v-if="qItem.count != null" class="count">{{ cnt(qItem.count) }}</span>
      </div>
    </template>
  </template>

  <template v-else-if="id === 'libfilter'">
    <div class="bottom" :class="{ bar: mode === 'bar' }">
      <template v-if="rail">
        <button id="side-filter-btn" class="icon-btn rail-btn" :class="{ on: sideScoped() }" v-tooltip.right="$t('sidebar.filter.tip')" @click="filterPop.toggle($event)"><AppIcon name="filter" :size="18" /></button>
        <!-- the same field and options as the open sidebar's, with what they find listed above it -->
        <Popover ref="filterPop" class="rail-filter" @show="placeRailFilter" @hide="(S.sideFilter = ''), (railScope = false)">
          <div v-if="S.sideFilter || sideScoped()" class="rail-results">
            <div v-for="r in railResults" :key="r.key" class="item" @click="pickRail(r)"><AppIcon :name="r.icon" :size="16" :style="{ color: r.color || undefined }" /><span class="name"><AppHighlight :text="r.label" :q="S.sideFilter" /></span><span class="count">{{ cnt(r.count) }}</span></div>
            <div v-if="!railResults.length" class="faint small none">{{ $t('sidebar.filter.none') }}</div>
          </div>
          <BrowseWidgetsSideScope v-if="railScope" class="rail-scope" />
          <AppSearchField id="side-filter" v-focus v-model="S.sideFilter" icon="filter" menu :menuOn="sideScoped()" :placeholder="$t('sidebar.filter.placeholder')" class="filter-box" @menu="railScope = !railScope" @menu-clear="clearSideScope" @keydown.enter="pickRail(railResults[0])" @keydown.esc="filterPop.hide()" />
        </Popover>
      </template>
      <template v-else>
        <AppSearchField id="side-filter" v-model="S.sideFilter" icon="filter" menu :menuOn="sideScoped()" :placeholder="$t('sidebar.filter.placeholder')" class="filter-box" :class="{ typed: !!S.sideFilter }" @menu="sideScopePop.toggle($event)" @menu-clear="clearSideScope" @keydown.esc="S.sideFilter = ''" />
        <Popover ref="sideScopePop"><BrowseWidgetsSideScope /></Popover>
      </template>
    </div>
  </template>

  <button v-else-if="id === 'libswitcher'" id="lib-switch" class="lib-switch" @click="libMenu.toggle($event)">
    <span class="lib-icon" :style="{ background: curLib.color || undefined }"><AppIcon :name="curLib.icon || 'books'" :size="14" /></span>
    <span class="ellipsis">{{ libName }}</span>
    <AppIcon v-if="awayText" name="plug-connected-x" :size="16" class="lib-away" v-tooltip.bottom="awayText" />
    <AppIcon name="selector" :size="14" class="faint" />
    <AppMenu ref="libMenu" :model="libItems" />
  </button>

  <button v-else-if="id === 'libcard'" class="lib-card" @click="libMenu.toggle($event)">
    <span class="lib-tile" :style="{ background: curLib.color || undefined }"><AppIcon :name="curLib.icon || 'books'" :size="20" /></span>
    <span class="lib-text"><span class="lib-name ellipsis">{{ libName }}</span><span class="lib-sum ellipsis">{{ $t('sidebar.libCard', { count: S.sidebar.counts?.all ?? 0, n: fmt(S.sidebar.counts?.all ?? 0), size: fmtSize(S.sidebar.counts?.size ?? 0) }) }}</span></span>
    <AppIcon v-if="awayText" name="plug-connected-x" :size="16" class="lib-away" v-tooltip.bottom="awayText" />
    <AppIcon name="selector" :size="14" class="faint" />
    <AppMenu ref="libMenu" :model="libItems" />
  </button>


  <template v-else-if="id === 'favorites'">
    <template v-if="shownFavorites.length">
      <div class="head row"><span class="sec-toggle" @click="toggleSection"><span class="section-title">{{ $t('sidebar.sections.favorites', { n: shownFavorites.length }) }}</span><AppIcon name="caret-right-filled" :size="11" class="sec-caret" :class="{ open: !closed }" /></span><span class="grow" /></div>
      <div v-for="(f, i) in closed ? [] : shownFavorites" :key="f.kind + f.id" class="fav-wrap" :data-drop="'fav:' + i">
        <div class="item" :class="{ active: favActive(f), 'side-cur': sideCurrent(`fav:${f.kind}:${f.id}`) }" :data-side-nav="`fav:${f.kind}:${f.id}`" :data-drop="f.drop || undefined" @click="openFav(f, true)" @pointerdown="!q && !sideScoped() && dragFav($event, f, i)" @contextmenu.prevent="favMenu($event, f)">
          <AppIcon :name="f.icon" :size="18" :style="{ color: f.color || undefined }" />
          <span class="name"><AppHighlight :text="f.name" :q="q" /></span>
          <span v-if="f.count != null" class="count">{{ cnt(f.count) }}</span>
        </div>
      </div>
    </template>
  </template>

  <template v-else-if="id === 'libraries'">
    <div class="head row"><span class="sec-toggle" @click="toggleSection"><span class="section-title">{{ $t('sidebar.sections.libraries', { n: libraries.length }) }}</span><AppIcon name="caret-right-filled" :size="11" class="sec-caret" :class="{ open: !closed }" /></span><span class="grow" />
      <button v-if="S.can.network" class="icon-btn mini" v-tooltip="$t('sidebar.tips.addLibrary')" @click="S.can.app ? addLibMenu.toggle($event) : (S.dialogs.network = true)"><AppIcon name="plus" :size="14" /></button></div>
    <AppMenu ref="addLibMenu" :model="libAddItems" />
    <div v-for="(l, i) in closed ? [] : libraries" :key="l.path" class="item" :class="{ active: l.current, dim: !l.exists }" :data-drop="'lib:' + i" v-tooltip.bottom="S.can.network ? { value: l.computer ? $t('sidebar.tips.onComputer', { computer: l.computer.name }) : String(l.path), showDelay: 600 } : undefined" @click="l.exists && libClick(l)" @pointerdown="dragLib($event, l, i)" @contextmenu.prevent="libMenuFor($event, l)">
      <AppIcon :name="l.icon || 'books'" :size="18" :style="{ color: l.color || undefined }" />
      <span class="name">{{ l.name }}</span>
      <AppIcon v-if="l.computer" name="network" :size="14" class="faint" />
      <AppIcon v-if="l.openElsewhere" name="app-window" :size="14" class="faint" v-tooltip="$t('sidebar.tips.openElsewhere')" />
    </div>
  </template>

  <template v-else-if="id === 'smart'">
    <div class="head row" data-drop="smart-root"><span class="sec-toggle" @click="toggleSection"><span class="section-title">{{ $t('sidebar.sections.smart', { n: S.sidebar.smart.length }) }}</span><AppIcon name="caret-right-filled" :size="11" class="sec-caret" :class="{ open: !closed }" /></span><span class="grow" />
      <button class="icon-btn mini" v-tooltip="$t('sidebar.tips.newSmart')" @click="newSmart()"><AppIcon name="plus" :size="14" /></button></div>
    <template v-for="{ sf, depth, kids, tail, first } in closed ? [] : smart" :key="sf.id">
      <div class="item tree" :data-depth="depth" :data-side-nav="'smart:' + sf.id" :class="{ active: sideSelected('smart', sf.id), 'side-cur': sideCurrent('smart:' + sf.id) }" :style="treeRowStyle(depth)" :data-drop="'smart:' + sf.id"
           @click="sideClick($event, 'smart', sf.id, smartOrder)" @dblclick="(kids || sf.group_by) && toggleSmart(sf)" @pointerdown="dragSmart($event, sf)" @contextmenu.prevent="openRow($event, smartRowItems(sf))">
        <span v-for="(g, gi) in treeGuides(depth, tail, !!(kids || sf.group_by), first)" :key="gi" class="guide" :class="g.cls" :style="{ left: g.left }" data-drag-skip />
        <span v-if="kids || sf.group_by" class="caret" :style="{ left: treeCaretLeft(depth) }" data-drag-skip @click.stop="toggleSmart(sf)" @dblclick.stop @pointerdown.stop><AppIcon :name="smartOpen[sf.id] ? 'caret-down-filled' : 'caret-right-filled'" :size="10" /></span>
        <AppIcon :name="sf.icon || 'layout-grid'" :size="18" />
        <InputText v-if="renaming && renaming.id === sf.id" v-focus v-model="renaming.name" class="field inline" @keydown.enter="finishRename" @keydown.esc="renaming = null" @blur="finishRename" @click.stop @pointerdown.stop />
        <span v-else class="name"><AppHighlight :text="sf.name" :q="q" /></span>
        <AppIcon v-if="sf.auto_tags?.length" name="tag" :size="12" class="auto-tag-ico" v-tooltip.bottom="$t('sidebar.tips.autoTags', { tags: sf.auto_tags.join(', ') })" />
        <span class="count">{{ cnt(sf.count) }}</span>
      </div>
      <template v-if="sf.group_by && smartOpen[sf.id]">
        <div v-for="(b, bi) in smartBuckets(sf)" :key="sf.id + ':' + b.value" class="item tree" :data-depth="depth + 1" :data-side-nav="`bucket:${sf.id}:${b.value}`" :class="{ active: S.view === 'grid' && S.scope.kind === 'smartBucket' && S.scope.id === sf.id && S.scope.path === b.value, 'side-cur': sideCurrent(`bucket:${sf.id}:${b.value}`) }" :style="treeRowStyle(depth + 1)" @click="openBucket(sf, b)">
          <span v-for="(g, gi) in treeGuides(depth + 1, [...tail, bi === smartBuckets(sf).length - 1 && !(kids && smartOpen[sf.id])], false, bi === 0)" :key="gi" class="guide" :class="g.cls" :style="{ left: g.left }" data-drag-skip />
          <template v-if="sf.group_by === 'rating' && Number(b.value) > 0">
            <span class="name stars" :aria-label="bucketLabel(sf, b)"><AppIcon v-for="n in 5" :key="n" name="star-filled" :size="15" :class="{ dim: n > Number(b.value) }" /></span>
          </template>
          <template v-else>
            <AppIcon :name="bucketIcon(sf, b)" :size="16" />
            <span class="name"><AppHighlight :text="bucketLabel(sf, b)" :q="q" /></span>
          </template>
          <span class="count">{{ cnt(b.count) }}</span>
        </div>
      </template>
    </template>
  </template>

  <template v-else-if="id === 'folders'">
    <div class="head row" data-drop="folders-root"><span class="sec-toggle" @click="toggleSection"><span class="section-title">{{ $t('sidebar.sections.folders', { n: S.sidebar.folders.length }) }}</span><AppIcon name="caret-right-filled" :size="11" class="sec-caret" :class="{ open: !closed }" /></span><span class="grow" />
      <button class="icon-btn mini" v-tooltip="withKey($t('sidebar.tips.newFolder'), 'folder.new')" @click="startNewFolder()"><AppIcon name="plus" :size="14" /></button></div>
    <BrowseWidgetsFolderNode v-for="(f, i) in closed ? [] : topFolders" :key="f.id" :folder="f" :depth="0" :filter="q" :first="i === 0" :tail="[]" />
    <div v-if="S.newFolder && S.newFolder.parent == null && !newFolderListed()" class="item tree" :style="treeRowStyle(0)">
      <AppIcon name="folder" :size="18" />
      <InputText v-if="S.newFolder.name == null" v-focus v-model="newName" class="field inline" :placeholder="$t('sidebar.folderName')" @keydown.enter="endNewFolder" @keydown.esc="newName = ''; S.newFolder = null" @blur="endNewFolder" />
      <span v-else class="name">{{ S.newFolder.name }}</span>
    </div>
  </template>

  <template v-else-if="TAG_LISTS.includes(id)">
    <div class="head row" data-drop="tgroup-root"><span class="sec-toggle" @click="toggleSection"><span class="section-title">{{ withTags ? $t('sidebar.sections.tags', { n: S.sidebar.tags.length }) : $t('sidebar.sections.taggroups', { n: S.sidebar.tagGroups.length }) }}</span><AppIcon name="caret-right-filled" :size="11" class="sec-caret" :class="{ open: !closed }" /></span><span class="grow" />
      <button class="icon-btn mini" v-tooltip="$t('tags.view.newGroup')" @click="groupEdits.add()"><AppIcon name="plus" :size="14" /></button></div>
    <div v-if="!closed" data-drop-list>
      <template v-for="r in tagListRows" :key="r.key">
        <TagGroupRow v-if="r.g || r.adding" :row="r" :edits="groupEdits" :q="q" :count="cnt(r.g?.count)" :active="!!r.g && sideSelected('tagGroup', r.g.id)" :data-side-nav="r.g ? 'tagGroup:' + r.g.id : undefined" :class="{ 'side-cur': r.g && sideCurrent('tagGroup:' + r.g.id) }" @choose="clickTagGroup(r.g)" @menu="openTagMenu($event, 'tagGroup', r.g.id, groupEdits.menu(r.g))" />
        <div v-else-if="r.none" class="item tree" :style="treeRowStyle(0)" data-drop="tgroup:none" @click="tagGroupOpen.none = !tagGroupOpen.none">
          <span class="caret" :style="{ left: treeCaretLeft(0) }"><AppIcon :name="tagGroupOpen.none ? 'caret-down-filled' : 'caret-right-filled'" :size="10" /></span>
          <AppIcon name="bookmark-question" :size="18" /><span class="name">{{ $t('tags.view.uncategorized') }}</span>
        </div>
        <div v-else class="item tree" :data-depth="r.depth" :style="treeRowStyle(r.depth)" :data-drag-with="r.together && r.depth ? '' : undefined" :data-side-nav="r.tag ? sideTagKey(r) : undefined" :data-drop="r.tag ? 'tag:' + r.tag.id : undefined"
             :class="{ active: r.tag && sideSelected('tag', r.tag.id), 'side-cur': r.tag && sideCurrent(sideTagKey(r)) }"
             @click="r.tag ? clickTag($event, r.tag, sideTagKey(r)) : showTags(r.parent)" @pointerdown="r.tag && dragTags($event, () => [r.tag])" @contextmenu.prevent="r.tag && openTagMenu($event, 'tag', r.tag.id, tagRowItems(r))">
          <span v-for="(g, gi) in treeGuides(r.depth, r.tail, false, r.first)" :key="gi" class="guide" :class="g.cls" :style="{ left: g.left }" data-drag-skip />
          <template v-if="r.tag">
            <AppIcon name="hash" :size="16" :style="{ color: tagColor(r.tag) || undefined }" />
            <InputText v-if="renamingTag?.key === r.key" v-model="renamingTag.name" v-focus class="field inline" @click.stop @pointerdown.stop @keydown.enter="finishTagRename" @keydown.esc="renamingTag = null" @blur="finishTagRename" />
            <span v-else class="name"><AppHighlight :text="r.tag.name" :q="q" /></span>
            <span class="count">{{ cnt(r.tag.count) }}</span>
          </template>
          <template v-else><AppIcon name="dots" :size="16" /><span class="name faint">{{ $t('sidebar.moreTags', { count: r.more }) }}</span></template>
        </div>
      </template>
    </div>
  </template>

  <template v-else-if="id === 'locations'">
    <div class="head row"><span class="sec-toggle" @click="toggleSection"><span class="section-title">{{ $t('sidebar.sections.locations', { n: roots.length }) }}</span><AppIcon name="caret-right-filled" :size="11" class="sec-caret" :class="{ open: !closed }" /></span><span class="grow" />
      <button v-if="S.can.manage" class="icon-btn mini" v-tooltip="$t('sidebar.tips.addLocation')" @click="addLocation()"><AppIcon name="plus" :size="14" /></button></div>
    <template v-for="r in closed ? [] : roots" :key="r.id">
    <div class="item tree" data-depth="0" :data-side-nav="'root:' + r.id" :class="{ active: sideSelected('root', r.id), 'side-cur': sideCurrent('root:' + r.id), warn: !r.online }" :style="treeRowStyle(0)" :data-drop="'root:' + r.id"
         v-tooltip.bottom="{ value: r.path + (S.scanning[r.id] ? '\n' + $t('sidebar.scanning') : r.online ? '' : '\n' + $t('sidebar.offline')), showDelay: 500 }"
         @click="sideClick($event, 'root', r.id, rootOrder)" @dblclick="!q && canOpen(r) && toggleRoot(r)" @pointerdown="!q && !sideScoped() && dragRoot($event, r)" @contextmenu.prevent="openRow($event, rootRowItems(r))">
      <span v-if="!q && canOpen(r)" class="caret" :style="{ left: treeCaretLeft(0) }" data-drag-skip @click.stop="toggleRoot(r)" @dblclick.stop @pointerdown.stop><AppIcon :name="rootOpen[r.id] ? 'caret-down-filled' : 'caret-right-filled'" :size="10" /></span>
      <AppIcon :name="rootIcon(r)" :size="18" :class="{ spinning: S.scanning[r.id] }" :style="{ color: r.online ? r.color || undefined : undefined }" />
      <span class="name"><AppHighlight :text="r.label" :q="q" /></span>
      <AppIcon v-if="r.auto_tags?.length" name="tag" :size="12" class="auto-tag-ico" v-tooltip.bottom="$t('sidebar.tips.autoTags', { tags: r.auto_tags.join(', ') })" />
      <span class="count">{{ cnt(r.asset_count) }}</span>
    </div>
    <template v-if="!q && rootOpen[r.id]">
      <div v-for="d in dirRows(r)" :key="d.path" class="item tree" data-drag-with :data-depth="d.depth" :data-side-nav="`dir:${r.id}:${d.path}`" :data-dir="r.id + ':' + d.path" :data-drop="`dir:${r.id}:${d.path}`" :class="{ active: dirActive(r, d), 'side-cur': sideCurrent(`dir:${r.id}:${d.path}`) }" :style="treeRowStyle(d.depth)" @click="openDir(r, d)" @dblclick="d.kids && (rootOpen[r.id + ':' + d.path] = !rootOpen[r.id + ':' + d.path])" @pointerdown="!q && dragDir($event, r, d)" @contextmenu.prevent="openRow($event, dirItems(r, d))">
        <span v-for="(g, gi) in treeGuides(d.depth, d.tail, d.kids, d.first)" :key="gi" class="guide" :class="g.cls" :style="{ left: g.left }" data-drag-skip />
        <span v-if="d.kids" class="caret" :style="{ left: treeCaretLeft(d.depth) }" data-drag-skip @click.stop="rootOpen[r.id + ':' + d.path] = !rootOpen[r.id + ':' + d.path]" @dblclick.stop @pointerdown.stop><AppIcon :name="rootOpen[r.id + ':' + d.path] ? 'caret-down-filled' : 'caret-right-filled'" :size="10" /></span>
        <AppIcon name="folder" :size="18" />
        <span class="name">{{ d.name }}</span>
        <span class="count">{{ cnt(d.count) }}</span>
      </div>
    </template>
    </template>
  </template>

  <template v-else-if="id === 'panels'">
    <template v-for="p in S.contrib.panels" :key="`${p.plugin}/${p.id}`">
      <div class="head row"><span class="section-title grow">{{ p.title }}</span></div>
      <div v-if="p.text" class="faint small pad">{{ p.text }}</div>
      <div v-for="f in p.filters" :key="f.label" class="item" @click="usePanelFilter(f)"><AppIcon name="filter" /><span class="name">{{ f.label }}</span></div>
    </template>
  </template>

  <AppMenu v-if="isList || qItem" ref="rowMenu" :model="() => rowItems" @hide="sideMenuClosed" />
</template>

<style scoped>
.rail-btn { flex: none; align-self: center; width: round(2.38rem, 1px); height: round(2.38rem, 1px); margin: 1px auto; display: flex; }
.rail-btn.wide { width: auto; padding: 0 calc(0.56rem * var(--g)); margin: 0; }
.rail-btn.warn { color: var(--warning); }
.lib-switch { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); margin: 0.14rem 0 calc(0.56rem * var(--g)); padding: calc(0.28rem * var(--g)) calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); border: 0; background: transparent; color: var(--text); font: inherit; font-weight: 500; font-size: 1rem; cursor: pointer; max-width: 100%; flex: none; transition: background-color var(--anim); }
.lib-switch:hover { background: var(--hover); }
.lib-card { display: flex; align-items: center; gap: calc(0.7rem * var(--g)); margin: 0.14rem 0 calc(0.56rem * var(--g)); padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(8px * var(--r)); border: 0; background: transparent; color: var(--text); font: inherit; text-align: left; cursor: pointer; flex: none; min-width: 0; transition: background-color var(--anim); }
.lib-card:hover { background: var(--hover); }
.lib-tile { flex: none; display: inline-flex; align-items: center; justify-content: center; width: round(2.38rem, 1px); height: round(2.38rem, 1px); border-radius: calc(8px * var(--r)); background: var(--accent); color: var(--accent-text); }
.lib-text { flex: 1; min-width: 0; display: flex; flex-direction: column; line-height: 1.3; }
.lib-name { font-weight: 600; font-size: 1rem; }
.lib-sum { font-size: 0.85rem; color: var(--text-faint); }
.lib-away { flex: none; color: var(--text-muted); }
.lib-icon { display: inline-flex; align-items: center; justify-content: center; width: round(1.54rem, 1px); height: round(1.54rem, 1px); border-radius: calc(6px * var(--r)); background: var(--accent); color: var(--accent-text); }
.item { position: relative; display: flex; align-items: center; gap: calc(0.56rem * var(--g)); height: round(2.1rem * var(--row), 1px); padding: 0 calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); color: var(--text); cursor: default; font-size: 1rem; }
.item .ico { color: var(--text-muted); }
.item:hover { background: var(--hover); }
.item.active { background: var(--active); }
.item.side-cur { box-shadow: inset 2px 0 0 var(--accent); }
.item.tree { z-index: 0; }
.item.tree::before { content: ''; position: absolute; top: 0; bottom: 0; left: var(--pill-left, 0); right: 0; border-radius: calc(6px * var(--r)); z-index: -1; pointer-events: none; }
.item.tree:hover { background: none; }
.item.tree:hover::before { background: var(--hover); }
.item.tree.active { background: none; }
.item.tree.active::before { background: var(--active); }
.item.tree.drop-hover::before { background: color-mix(in srgb, var(--accent) 22%, transparent); }
.item.tree.side-cur { box-shadow: none; }
.item.tree.side-cur::before { box-shadow: inset 2px 0 0 var(--accent); }
.item.dim { opacity: .5; }
.item.warn .ico, .item.warn .name { color: var(--warning); }
.item .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.stars { display: inline-flex; align-items: center; gap: 0.14rem; color: var(--text-muted); }
.stars .dim { opacity: 0.3; }
.auto-tag-ico { color: var(--text-faint); flex: none; opacity: 0.75; }
.caret { position: absolute; top: 0; bottom: 0; width: round(0.84rem, 1px); display: inline-flex; align-items: center; justify-content: center; color: var(--text-faint); cursor: pointer; transition: color var(--anim); }
.caret:hover { color: var(--text); }
.guide { position: absolute; top: 0; bottom: 0; width: 1px; background: color-mix(in srgb, var(--text) 16%, transparent); pointer-events: none; }
.guide.first { top: 0.14rem; }
.guide.top-gap { bottom: calc(50% + 0.49rem); }
.guide.bot-gap { top: calc(50% + 0.49rem); }
.guide.elbow { bottom: 50%; width: 0.49rem; background: none; border: solid color-mix(in srgb, var(--text) 16%, transparent); border-width: 0 0 1px 1px; border-bottom-left-radius: calc(5px * var(--r)); }
.head { margin: calc(1.12rem * var(--g)) 0 calc(0.28rem * var(--g)); padding: 0 0 0 calc(0.14rem * var(--g)); height: round(1.68rem, 1px); }
.sec-toggle { display: inline-flex; align-items: center; gap: calc(0.35rem * var(--g)); height: round(1.68rem, 1px); padding: 0 calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: default; white-space: nowrap; min-width: 0; transition: background-color var(--anim); }
.sec-toggle .section-title { transition: color var(--anim); }
.sec-toggle:hover { background: var(--hover); }
.sec-toggle:hover .section-title { color: var(--text); }
.sec-caret { opacity: 0; color: var(--text-muted); transition: opacity var(--anim), transform var(--anim); }
.sec-caret.open { transform: rotate(90deg); }
.sec-toggle:hover .sec-caret { opacity: 1; }
.icon-btn.mini { min-width: round(1.54rem, 1px); height: round(1.54rem, 1px); opacity: 0.8; }
.field.inline { padding: 0.14rem calc(0.42rem * var(--g)); height: round(1.68rem, 1px); }
.bottom { padding: calc(0.56rem * var(--g)) 0 calc(0.84rem * var(--g)); flex: none; }
/* in a row of widgets it takes the room left over, and gives it back when the sidebar narrows */
.bottom.bar { flex: 1 1 0; min-width: 0; padding: 0; }
.filter-box { flex: none; }
.rail .bottom { position: relative; display: flex; justify-content: center; padding: calc(0.42rem * var(--g)) 0; }
.rail .bottom.bar { flex: none; }
.rail-filter { width: round(19.58rem, 1px); }
.rail-scope { width: auto; margin: 0 calc(0.28rem * var(--g)) calc(0.7rem * var(--g)); padding-bottom: calc(0.7rem * var(--g)); border-bottom: 1px solid var(--border); }
.rail-results { max-height: min(29.37rem, 55vh); overflow-y: auto; margin-bottom: calc(0.42rem * var(--g)); }
.rail-results .none { padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)); }
.small { font-size: 0.85rem; }
.pad { padding: 0 calc(0.56rem * var(--g)) calc(0.28rem * var(--g)); }
</style>
