<script setup>
import { t } from '../shared/i18n.js'
import InputText from 'openvue/inputtext'
import InputGroup from 'openvue/inputgroup'
import InputGroupAddon from 'openvue/inputgroupaddon'
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import Select from 'openvue/select'
import ToggleSwitch from 'openvue/toggleswitch'
import Button from 'openvue/button'
import ButtonGroup from 'openvue/buttongroup'
import { badgeShown, L, cycleLibrary, cycleInspector, dockSide, folderViewState, inspectorNarrow, libraryNarrow, ownOrder, resetFolderView } from './arrangement.js'
import { openPrefs, saveUi } from '../app/preferences.js'
import { TAG_LAYOUTS, TAG_SORTS, setTagView } from '../tags/tags.js'
import { S } from '../app/state.js'
import { goBack, goForward, scopeTitle, setScope, showTags, shownView } from '../library/navigation.js'
import { tagTree } from '../tags/tagGroups.js'
import { requestSearch, reshuffle, viewRequest } from '../library/results.js'
import { shareItems } from '../library/shares.js'
import { SEARCH_SCOPES, plainWords, searchableFields, sortsBy, fitsView, ownerName, ownerIcon, groupFields, filterQuery } from '../filters/query.js'
import { call } from '../platform/ipc.js'
import { toggleOnTop, toggleWholeScreen } from '../app/windowChrome.js'
import { stepViewer, itemFiles, stepFile, viewerFile, viewerPosition } from '../viewer/session.js'
import { keyTip, shortcutLabel, withKey } from '../app/shortcuts.js'
import { atFit, closeViewer, customZoomProvider, effectiveRawMode, fit, flip, hasFit, hasZoom, isPicture, isRawItem, isText, isVideo, liveClip, oneToOne, openExternally, pairFile, revealItem, rotate, setDefaultRawMode, setRawMode, setTextMode, textAsWritten, textMode, textModes, textRendered, textView, toggleFit, stripSide, toggleStrip, toggleText, V, zoomDragValue, zoomLabel, zoomRaw, zoomStep, zoomSteps, zoomTo, zoomUnit, zoomValue } from '../viewer/viewerControls.js'
import { runUserAction } from '../actions/actions.js'
import { hasKeyboard } from '../shared/keys.js'
import AppIcon from '../shared/AppIcon.vue'
import AppSegments from '../shared/AppSegments.vue'
import AppGroupedList from '../shared/AppGroupedList.vue'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import PluginsMenu from '../plugins/PluginsMenu.vue'
import AppMenu from '../shared/AppMenu.vue'
import ItemMenu from '../library/ItemMenu.vue'
import ItemWidgets from '../library/ItemWidgets.vue'
import { keepUnderMenus } from '../shared/overlays.js'
import { subfoldersApply } from '../sidebar/sidebar.js'
import ActionButton from '../actions/ActionButton.vue'
import { openTool } from '../tools/tools.js'
import { DL, openDownloads } from '../tools/downloads.js'
import { openPluginWindow } from '../plugins/pluginActions.js'
import { viewKey } from './widgets.js'
import ToolbarWidgetsCardSize from './ToolbarWidgetsCardSize.vue'
import ToolbarWidgetsFieldList from './ToolbarWidgetsFieldList.vue'

// The small controls of the toolbar. Each can also sit in a sidebar.
const props = defineProps({ id: String, mode: { type: String, default: 'bar' } })
const lay = computed(() => L())
const displayPop = ref()
const fieldsPickerOpen = ref(false)
const histPop = ref()
const scopeList = ref()
const pluginMenu = ref()
const stacked = computed(() => props.mode !== 'bar')
const wide = computed(() => props.mode === 'panel')

// a View plugin's list has an order of its own, and Spectrum's is colour
const DISPLAY_LAYOUTS = computed(() => [['masonry', 'layout-dashboard'], ['justified', 'layout-rows'], ['grid', 'layout-grid'], ['list', 'list'], ['spectrum', 'color-filter']].filter(([value]) => value !== 'spectrum' || !shownView()).map(([value, icon]) => ({ value, icon, label: t(`layout.display.${value}`) })))
// the kinds of file the view holds, read as the layout menu opens: Sort by offers what every item there can have
const viewHolds = ref({ exts: null, kinds: null })
async function readViewHolds() {
  const r = await call('filter_facets', { req: viewRequest() }).catch(() => null)
  viewHolds.value = r ? { exts: new Set(Object.keys(r.exts || {})), kinds: new Set(Object.keys(r.kinds || {}).filter((k) => r.kinds[k] > 0)) } : { exts: null, kinds: null }
}
const TIMED = ['video', 'audio']
const sortItems = computed(() => {
  const current = sortValue.value
  const fits = (value, ok) => ok || value === current
  const kinds = viewHolds.value.kinds
  const base = [['imported', 'calendar-plus'], ['modified', 'calendar-event'], ['created', 'calendar'], ['name', 'letter-case'], ['ext', 'file-code'], ['size', 'file'], ['resolution', 'dimensions'], ['rating', 'star'], ['duration', 'clock'], ['random', 'arrows-shuffle']].map(([id, icon]) => ({ id, icon, label: t(`layout.sorts.${id}`) })).filter((s) => s.id !== 'duration' || fits(s.id, !kinds || [...kinds].every((k) => TIMED.includes(k))))
  // nothing reorders a folder's items by hand, so its order (an Eagle library's) stays listed only while in use
  if (current === 'manual') base.unshift({ id: 'manual', label: t('layout.sorts.manual'), icon: 'hand-move' })
  return base
})
const sortGroups = computed(() => {
  const current = sortValue.value
  const fits = (value, ok) => ok || value === current
  const fields = S.sidebar.fields.filter((f) => sortsBy(f) && fits('field:' + f.key, fitsView(f, viewHolds.value.exts, viewHolds.value.kinds)))
  const groups = groupFields(fields, 'field:')
  const seen = new Set(fields.map((f) => 'field:' + f.key))
  // a plugin's sort by a field switched off stays listed under its plugin, saying so
  for (const s of S.contrib.sorts || []) {
    if (!s.field || seen.has('field:' + s.field)) continue
    const fd = S.sidebar.fields.find((f) => f.key === s.field)
    if (!fits('field:' + s.field, fitsView(fd || {}, viewHolds.value.exts, viewHolds.value.kinds))) continue
    const owner = fd?.owner || s.plugin || 'plugin'
    let g = groups.find((x) => x.id === owner)
    if (!g) {
      g = { id: owner, label: ownerName(owner), icon: ownerIcon(owner), items: [] }
      groups.push(g)
    }
    g.items.push({ id: 'field:' + s.field, label: fd?.indexed === false ? t('layout.sorts.notIndexed', { name: s.label }) : s.label, icon: 'puzzle' })
  }
  return groups
})
const sortValue = computed({
  get: () => (lay.value.sort.key === 'field' ? 'field:' + lay.value.sort.field : lay.value.sort.key),
  set: (v) => {
    if (v.startsWith('field:')) lay.value.sort = { ...lay.value.sort, key: 'field', field: v.slice(6) }
    else lay.value.sort = { ...lay.value.sort, key: v, field: '' }
    saveUi()
  },
})
const DESC_GROUPS = new Set(['imported', 'modified', 'created', 'rating', 'size'])
const groupItems = computed(() =>
  [['none', 'minus'], ['kind', 'category'], ['ext', 'file-code'], ['imported', 'calendar-plus'], ['modified', 'calendar-event'], ['created', 'calendar'], ['rating', 'star'], ['size', 'file'], ['name', 'letter-case'], ['folder', 'folder'], ['location', 'device-desktop']].map(([id, icon]) => ({ id, icon, label: t(`layout.groupBy.${id}`) })),
)
const groupGroups = computed(() => {
  const current = groupValue.value
  const fits = (value, ok) => ok || value === current
  return groupFields(S.sidebar.fields.filter((f) => sortsBy(f) && fits('field:' + f.key, fitsView(f, viewHolds.value.exts, viewHolds.value.kinds))), 'field:')
})
const groupValue = computed({
  get: () => {
    const g = lay.value.group || { key: 'none', field: '' }
    return g.key === 'field' ? 'field:' + g.field : g.key || 'none'
  },
  set: (v) => {
    if (v.startsWith('field:')) {
      const key = v.slice(6)
      const f = S.sidebar.fields.find((x) => x.key === key)
      const desc = f?.type === 'date' || f?.type === 'datetime'
      lay.value.group = { key: 'field', field: key, desc }
    } else {
      lay.value.group = { key: v, field: '', desc: DESC_GROUPS.has(v) }
    }
    saveUi()
  },
})
const groupDesc = computed(() => !!lay.value.group?.desc)
function setGroupDesc(desc) {
  lay.value.group = { ...(lay.value.group || { key: 'none', field: '' }), desc }
  saveUi()
}
const CARD_TOGGLES = new Set(['showName', 'showExt'])
const toggles = ['showName', 'showExt', 'showSubfolders', 'subfolders']
// Spectrum draws no captions, and a list row always has its name and has columns for the rest: only the extension's toggle reaches it
const cardOff = (k) => CARD_TOGGLES.has(k) && (lay.value.layout === 'spectrum' || (lay.value.layout === 'list' && k !== 'showExt'))
const shownToggles = computed(() => toggles.filter((k) => !cardOff(k) && (k === 'showSubfolders' ? S.scope.kind !== 'folders' && subfoldersApply() : k !== 'subfolders' || subfoldersApply())))
// a sidebar as the toolbar's button cycles it: full, compact (its icons), hidden; the Inspector docked under the grid has no compact form, and in a narrow window that is all there is room for
const sideStates = (narrow, icons = true) => ['full', 'icons', 'hidden'].filter((v) => icons || v !== 'icons').map((value) => ({ value, label: t(`layout.sides.${value}`), disabled: narrow && value === 'full', tip: narrow && value === 'full' ? t('layout.sides.narrow') : undefined }))
// a phone brings the full one over the screen instead
const libraryStates = computed(() => sideStates(libraryNarrow.value).filter((s) => !S.phone || s.value !== 'full'))
const inspectorStates = computed(() => sideStates(inspectorNarrow.value, dockSide() !== 'bottom'))
const sideState = (shown, icons) => (!shown ? 'hidden' : icons ? 'icons' : 'full')
const libraryState = computed({ get: () => sideState(lay.value.library, lay.value.libraryCompact || libraryNarrow.value), set: (v) => { lay.value.library = v !== 'hidden'; if (!S.phone) lay.value.libraryCompact = v === 'icons'; saveUi() } })
const inspectorState = computed({ get: () => sideState(lay.value.inspector, (lay.value.inspectorCompact && dockSide() !== 'bottom') || inspectorNarrow.value), set: (v) => { lay.value.inspector = v !== 'hidden'; lay.value.inspectorCompact = v === 'icons'; saveUi() } })
function showInspector() {
  if (S.phone) return cycleInspector()
  lay.value.inspector = true
  saveUi()
}
const badgeModel = computed({ get: () => badgeShown(lay.value), set: (v) => { lay.value.extBadge = v; saveUi() } })
const ownView = computed(() => folderViewState())
const recentWords = computed(() => S.sidebar.history.filter(plainWords).slice(0, 6))
function pickHistory(h) {
  S.search = h
  requestSearch()
  histPop.value.hide()
}
// ---------------------------------------------------------------- one search box for whatever is on show
const inTags = computed(() => S.view === 'tags' && !S.viewer)
const searchable = computed(() => S.customize || !S.viewer)
const pluginView = computed(() => (shownView() && S.contrib.views?.find((v) => viewKey(v) === shownView())) || null)
// what comes in an order of its own names it in place of the choices
const ownSort = computed(() => {
  if (pluginView.value) return { label: pluginView.value.order || t('layout.pop.pluginOrder') }
  if (!ownOrder()) return null
  return S.scope.kind === 'random' ? { label: t('library.views.random'), icon: 'arrows-shuffle' } : { label: t('library.views.recent'), icon: 'clock' }
})
// its items are laid out by the page, so only what its cards say and how large they are is Curio's
const ownPage = computed(() => S.view.startsWith('view:') && pluginView.value?.query != null)
const searchedView = computed(() => (S.viewer || pluginView.value?.search == null ? null : pluginView.value))
// what is on show has a search of its own, and the library's stays as it is
const ownSearch = computed(() => inTags.value || !!searchedView.value)
const searchText = computed({
  get: () => (inTags.value ? S.tagSearch : searchedView.value ? S.viewSearch[shownView()] || '' : S.search),
  set: (v) => {
    if (inTags.value) S.tagSearch = v
    else if (searchedView.value) S.viewSearch[shownView()] = v
    else S.search = v
  },
})
function searchTyped() {
  if (!ownSearch.value) requestSearch(350)
}
// on a phone the title makes room for the number of items picked
const counting = computed(() => S.phone && S.picking === 'many')
// on a phone the box is its icon until it is wanted, and then takes the whole toolbar for as long as it holds anything or until items are picked
const searchOpen = ref(false)
const searchBox = ref()
const searchIcon = computed(() => S.phone && !searchOpen.value && (counting.value || !searchText.value))
watch(counting, () => (searchOpen.value = false))
/** The search is done as one types, so on a screen keyboard its key only puts the keyboard away. */
function searchEntered(e) {
  if (!ownSearch.value) requestSearch()
  if (!hasKeyboard) e.target.blur()
}
function openSearch() {
  searchOpen.value = true
  nextTick(() => searchBox.value?.$el?.focus())
}
function clearSearch() {
  searchOpen.value = false
  searchText.value = ''
  if (!ownSearch.value) requestSearch()
}
// search scope items and grouped searchable fields for AppGroupedList
const scopeItems = computed(() => SEARCH_SCOPES.map(([id, icon]) => ({ id, icon, label: t(`filters.scopes.${id}`) })))
const scopeGroups = computed(() => groupFields(searchableFields(), 'field:'))
const scopeChecked = computed(() => [...SEARCH_SCOPES.map(([id]) => id), ...searchableFields().map((f) => 'field:' + f.key)].filter((id) => scopeOn(id)))
function toggleGroup(g) {
  const on = g.items.some((it) => !scopeOn(it.id))
  S.ui.searchScope = { ...S.ui.searchScope, ...Object.fromEntries(g.items.map((it) => [it.id, on])) }
  saveUi()
  if (S.search.trim()) requestSearch()
}

// ---------------------------------------------------------------- the tag manager's controls
const tagView = computed(() => S.ui.tagView)
const tagSortPop = ref()

// ---------------------------------------------------------------- an opened item's controls
const rawMenu = ref()
const rawActual = computed(() => V.rawActual || effectiveRawMode.value || 'embedded')
const rawBadge = computed(() => t(`layout.raw.badge.${rawActual.value}`))
const rawTip = computed(() => {
  const actual = rawActual.value
  const req = effectiveRawMode.value || 'embedded'
  return actual !== req ? t(`layout.raw.fallback.${actual}`) : t(`layout.raw.tip.${actual}`)
})
const rawItems = computed(() => {
  const cur = effectiveRawMode.value || 'embedded'
  const def = S.ui.rawPreview || 'embedded'
  return [
    { label: t('settings.preview.image.raw.embedded'), icon: 'photo', current: cur === 'embedded', command: () => setRawMode('embedded') },
    { label: t('settings.preview.image.raw.matched'), icon: 'sun-high', current: cur === 'matched', command: () => setRawMode('matched') },
    { label: t('settings.preview.image.raw.decoded'), icon: 'camera', current: cur === 'decoded', command: () => setRawMode('decoded') },
    { separator: true },
    { label: t('layout.raw.saveDefault'), icon: 'check', disabled: cur === def, command: () => setDefaultRawMode(cur) },
  ]
})
const showTurn = computed(() => S.customize || isPicture.value || isVideo.value)
const showZoom = computed(() => S.customize || hasZoom.value)
const showFit = computed(() => S.customize || hasFit.value)
// the readout lists the steps; dragged with either button it scales smoothly, this many pixels right or up doubling the size as the viewer's right-button gesture does
const zoomMenu = ref()
const zoomItems = computed(() => {
  const unit = zoomUnit.value
  const custom = customZoomProvider.value?.zoom
  const extras = custom
    ? custom.menuItems || []
    : isPicture.value
      ? [
          { label: t('layout.tips.actualSize'), command: oneToOne },
          { label: t('layout.tips.fit'), shortcut: shortcutLabel(S.ui.keys, 'viewer.zoomReset'), command: fit },
        ]
      : []
  return [
    ...zoomSteps.value.map((p) => ({ label: `${p.toLocaleString()}${unit}`, current: p === zoomValue.value, command: () => zoomTo(p) })),
    ...(extras.length ? [{ separator: true }, ...extras] : []),
  ]
})
const fitIcon = computed(() => {
  const cf = customZoomProvider.value?.fit
  if (cf) return cf.icon()
  return isPicture.value && !atFit.value ? 'arrows-maximize' : 'circle-dashed-number-1'
})
const fitTip = computed(() => {
  const cf = customZoomProvider.value?.fit
  if (cf) return keyTip(cf.label(), [cf.shortcut?.() || ''])
  if (isPicture.value && !atFit.value) return withKey(t('layout.tips.fit'), 'viewer.zoomReset')
  if (isText.value) return withKey(t('layout.tips.actualSize'), 'viewer.zoomReset')
  return t('layout.tips.actualSize')
})
const DRAG_STILL_PX = 3
let endZoomDrag = null
onBeforeUnmount(() => endZoomDrag?.())
function zoomDrag(e) {
  if (S.customize || (e.button !== 0 && e.button !== 2)) return
  const el = e.currentTarget
  const sx = e.clientX
  const sy = e.clientY
  const start = zoomRaw()
  const prevCursor = document.documentElement.style.cursor
  let dragged = false
  const move = (ev) => {
    const by = ev.clientX - sx + sy - ev.clientY
    if (!dragged && Math.max(Math.abs(ev.clientX - sx), Math.abs(ev.clientY - sy)) < DRAG_STILL_PX) return
    if (!dragged) {
      zoomMenu.value?.hide()
      document.documentElement.style.cursor = 'ew-resize'
      el.style.cursor = 'ew-resize'
      try { el.setPointerCapture(e.pointerId) } catch {}
    }
    dragged = true
    zoomTo(zoomDragValue(start, by))
  }
  const clean = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    if (dragged) {
      document.documentElement.style.cursor = prevCursor
      el.style.cursor = ''
      try { el.releasePointerCapture(e.pointerId) } catch {}
    }
    endZoomDrag = null
  }
  const up = () => {
    const wasDragged = dragged
    clean()
    if (!wasDragged) zoomMenu.value.toggle({ currentTarget: el })
  }
  endZoomDrag?.()
  endZoomDrag = clean
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
// a JSON file's rendered view is its tree; while the toolbar is being arranged, Markdown's stand in
const RENDERED_ICON = { markdown: 'markdown', web: 'world', json: 'binary-tree' }
const MODE_ICON = { source: 'code', split: 'layout-columns' }
const TEXT_MODES = computed(() => (textModes.value.length ? textModes.value : ['rendered', 'source', 'split']).map((value) => {
  const tree = value === 'rendered' && textRendered.value === 'json'
  return { value, icon: value === 'rendered' ? RENDERED_ICON[textRendered.value] || 'markdown' : MODE_ICON[value], label: tree ? t('layout.textModes.tree') : t(`layout.textModes.${value}`) }
}))
const viewPos = computed(() => {
  void S.resultsVer
  return S.viewer ? viewerPosition() : { pos: 0, length: 1 }
})
const viewCount = computed(() => (S.viewer ? `${viewPos.value.away ? '-' : viewPos.value.pos + 1} / ${viewPos.value.length.toLocaleString()}` : '1 / 1'))
const viewedName = computed(() => {
  void S.itemsVer
  const it = S.viewer && S.items.get(viewerFile())
  return it?.title || it?.name
})
// the files of an item holding several, as the viewer steps through them
const fileAt = computed(() => itemFiles().indexOf(viewerFile()))
const itemMenu = ref()
const fileCount = computed(() => (itemFiles().length ? `${fileAt.value + 1} / ${itemFiles().length}` : '1 / 2'))
// the Files widget under the counter; it closes on a phone, which has no room for both, and for a link, whose page only shows with nothing over it
const filesPop = ref()
const filesOpen = ref(false)
watch(filesPop, keepUnderMenus)
watch(viewerFile, (id) => (S.phone || S.items.get(id)?.kind === 'link') && filesPop.value?.hide())
watch(() => itemFiles().length, (n) => n || filesPop.value?.hide())
const someRenamable = computed(() => {
  void S.itemsVer
  return S.selected.some((id) => { const x = S.items.get(id); return !x || x.managed || x.organize })
})
void V

// ---------------------------------------------------------------- breadcrumb
const crumbs = computed(() => {
  const out = []
  const { kind, id } = S.scope
  const here = (label, go = null) => out.push({ label, go })
  if (S.view === 'tags' || shownView()) here(scopeTitle())
  else if (kind === 'folder') {
    const chain = []
    let f = S.sidebar.folders.find((x) => x.id === id)
    while (f) {
      chain.unshift(f)
      f = S.sidebar.folders.find((x) => x.id === f.parent_id)
    }
    here(t('layout.crumbs.all'), () => setScope('all'))
    for (const x of chain) here(x.name, () => setScope('folder', x.id))
  } else if (kind === 'root' || kind === 'rootdir') {
    const r = S.sidebar.roots.find((x) => x.id === id)
    here(t('layout.crumbs.all'), () => setScope('all'))
    here(r?.label || t('library.views.root'), () => setScope('root', id))
    if (kind === 'rootdir' && S.scope.path) {
      const parts = S.scope.path.split('/').filter(Boolean)
      parts.forEach((p, i) => {
        const sub = parts.slice(0, i + 1).join('/')
        here(p, () => setScope('rootdir', id, null, sub))
      })
    }
  } else if (kind === 'tag') {
    here(t('layout.crumbs.allTags'), () => showTags())
    here(scopeTitle().replace(/^# /, ''))
  } else if (kind === 'tagGroup') {
    here(t('layout.crumbs.allTags'), () => showTags())
    for (const g of tagTree.value.trail(id)) here(g.name, () => setScope('tagGroup', g.id))
  } else if (kind === 'all') here(t('layout.crumbs.all'), () => setScope('all'))
  else {
    here(t('layout.crumbs.all'), () => setScope('all'))
    here(scopeTitle())
  }
  if (S.view === 'grid' && !S.viewer && (S.search.trim() || filterQuery())) here(t('layout.crumbs.results', { n: (S.results.total ?? S.results.ids.length).toLocaleString() }))
  if (S.viewer) {
    void S.itemsVer
    const it = S.items.get(S.viewer.id)
    // a file grouped into the item comes after it, and the item's crumb goes back to its own file
    const file = S.viewer.file != null ? S.items.get(S.viewer.file) : null
    if (it) here(it.title || it.name, file ? () => (S.viewer.file = null) : null)
    if (file) here(file.title || file.name)
  }
  return out
})
const lastCrumb = (i) => i === crumbs.value.length - 1

// ---------------------------------------------------------------- an action as a button
const actionOf = computed(() => (props.id.startsWith('action:') ? S.actions.find((a) => a.id === props.id.slice(7)) : null))
// a Window plugin's window as a button
const winOf = computed(() => (props.id.startsWith('win:') ? (S.contrib.windows || []).find((w) => `win:${w.plugin}/${w.id}` === props.id) : null))
// the text the list's Font sample column and the font viewer write, while a plugin gives the list that column
const fontColumn = computed(() => (S.contrib.columns || []).some((c) => c.render === 'font'))
const fontSampleText = computed({ get: () => S.ui.fontSample?.text || '', set: (v) => { S.ui.fontSample = { text: v }; saveUi() } })
const scopeOn = (k) => S.ui.searchScope?.[k] !== false
function toggleScope(k) {
  S.ui.searchScope = { ...S.ui.searchScope, [k]: !scopeOn(k) }
  saveUi()
  if (S.search.trim()) requestSearch()
}
const dlActive = computed(() => {
  const dl = DL.loaded ? DL.summary : S.status.downloads || {}
  return (dl.active || 0) + (dl.waiting || 0)
})
const dlFailed = computed(() => (DL.loaded ? DL.summary.failed : S.status.downloads?.failed) || 0)
</script>

<template>
  <button v-if="id === 'librarytoggle'" v-show="!lay.library || S.phone || S.customize" class="icon-btn" v-tooltip.bottom="$t('layout.tips.showLibrary')" @click="cycleLibrary"><AppIcon name="layout-sidebar" :size="18" /></button>

  <span v-else-if="id === 'nav'" class="row tight" :class="{ pad: stacked }">
    <template v-if="S.viewer">
      <button class="icon-btn step-btn" :disabled="viewPos.pos <= 0" v-tooltip.bottom="$t('layout.tips.previousItem')" @click="stepViewer(-1)"><AppIcon name="chevron-left" :size="18" /></button>
      <button class="icon-btn step-btn" :disabled="viewPos.pos >= viewPos.length - 1" v-tooltip.bottom="$t('layout.tips.nextItem')" @click="stepViewer(1)"><AppIcon name="chevron-right" :size="18" /></button>
    </template>
    <template v-else>
      <button class="icon-btn" :disabled="!S.back.length && S.view !== 'tags'" v-tooltip.bottom="withKey($t('layout.tips.back'), 'nav.back')" @click="goBack"><AppIcon name="chevron-left" :size="18" /></button>
      <button class="icon-btn" :disabled="!S.fwd.length" v-tooltip.bottom="withKey($t('layout.tips.forward'), 'nav.forward')" @click="goForward"><AppIcon name="chevron-right" :size="18" /></button>
    </template>
  </span>

  <span v-else-if="id === 'title'" class="row tight title-wrap" :class="{ pad: stacked }">
    <span class="title ellipsis">{{ !S.libOpen ? 'Curio' : counting ? $t('library.picking.count', { count: (S.selected.length || S.pickedSubs.length).toLocaleString() }) : scopeTitle() }}</span>
  </span>

  <nav v-else-if="id === 'breadcrumb'" class="crumbs" :class="{ pad: stacked }" :aria-label="$t('layout.crumbs.label')">
    <template v-for="(c, i) in crumbs" :key="i">
      <span v-if="i" class="crumb-sep">/</span>
      <button v-if="c.go && !lastCrumb(i)" class="crumb" @click="c.go()">{{ c.label }}</button>
      <span v-else class="crumb here ellipsis">{{ c.label }}</span>
    </template>
  </nav>

  <AppSegments v-else-if="id === 'tagview'" class="tag-seg" :modelValue="tagView.layout" :options="TAG_LAYOUTS" iconOnly @update:modelValue="(v) => setTagView('layout', v)" />

  <template v-else-if="id === 'tagsort'">
    <button class="icon-btn" v-tooltip.bottom="$t('layout.tags.sortTip')" @click="tagSortPop.toggle($event)"><AppIcon name="arrows-sort" :size="18" /></button>
    <Popover ref="tagSortPop">
      <div class="sort-menu">
        <div v-for="v in TAG_SORTS" :key="v" class="sort-row" :class="{ on: tagView.sort === v }" @click="setTagView('sort', v)">{{ $t(`layout.tags.sorts.${v}`) }}</div>
        <hr />
        <div class="section-title sort-title">{{ $t('layout.tags.groupBy') }}</div>
        <div class="sort-row" :class="{ on: tagView.groupBy === 'alphabet' }" @click="setTagView('groupBy', 'alphabet')">{{ $t('layout.tags.alphabet') }}</div>
        <div class="sort-row" :class="{ on: tagView.groupBy === 'groups' }" @click="setTagView('groupBy', 'groups')">{{ $t('layout.tags.groups') }}</div>
      </div>
    </Popover>
  </template>

  <button v-else-if="id === 'v.back'" class="icon-btn" v-tooltip.bottom="withKey($t('layout.tips.close'), 'item.open', 'Esc')" @click="S.viewer && closeViewer()"><AppIcon name="arrow-left" :size="18" /></button>
  <span v-else-if="id === 'v.count'" class="faint mono v-count">{{ viewCount }}</span>
  <span v-else-if="id === 'v.name'" class="row tight title-wrap" :class="{ pad: stacked }"><span class="title ellipsis">{{ viewedName || $t('layout.parts.v.name.label') }}</span></span>
  <span v-else-if="id === 'v.group'" v-show="S.customize || itemFiles().length" class="row tight v-group">
    <button class="icon-btn file-btn" :disabled="fileAt <= 0" v-tooltip.bottom="withKey($t('layout.tips.previousFile'), 'viewer.fileBack')" :aria-label="$t('layout.tips.previousFile')" @click="stepFile(-1)"><AppIcon name="chevron-left" :size="18" /></button>
    <button type="button" class="icon-btn mono v-files" :class="{ on: filesOpen }" v-tooltip.bottom="!filesOpen ? $t('layout.tips.files') : null" :aria-label="$t('layout.tips.files')" @click="itemFiles().length && filesPop.toggle($event)"><AppIcon name="files" :size="15" />{{ fileCount }}</button>
    <button class="icon-btn file-btn" :disabled="fileAt >= itemFiles().length - 1" v-tooltip.bottom="withKey($t('layout.tips.nextFile'), 'viewer.fileAhead')" :aria-label="$t('layout.tips.nextFile')" @click="stepFile(1)"><AppIcon name="chevron-right" :size="18" /></button>
    <Popover ref="filesPop" class="part-pop" @show="filesOpen = true" @hide="filesOpen = false"><div class="part-pop-body"><ItemWidgets id="w.parts" popup /></div></Popover>
  </span>
  <span v-else-if="id === 'v.zoom'" v-show="showZoom" class="v-zoom">
    <button type="button" class="icon-btn" :disabled="zoomValue <= zoomSteps[0]" v-tooltip.bottom="withKey($t('layout.tips.zoomOut'), 'cards.smaller')" @click="zoomStep(-1)"><AppIcon name="minus" :size="18" /></button>
    <button type="button" class="icon-btn mono pct" v-tooltip.bottom="$t('layout.tips.zoomLevel')" @pointerdown="zoomDrag" @click="(e) => e.detail === 0 && zoomMenu.toggle(e)" @contextmenu.prevent>{{ zoomLabel }}</button>
    <button type="button" class="icon-btn" :disabled="zoomValue >= zoomSteps[zoomSteps.length - 1]" v-tooltip.bottom="withKey($t('layout.tips.zoomIn'), 'cards.larger')" @click="zoomStep(1)"><AppIcon name="plus" :size="18" /></button>
    <AppMenu ref="zoomMenu" :model="zoomItems" />
  </span>
  <button v-else-if="id === 'v.reveal'" class="icon-btn" v-tooltip.bottom="$t('layout.tips.reveal')" @click="revealItem"><AppIcon name="folder-open" :size="19" /></button>
  <button v-else-if="id === 'v.open'" class="icon-btn" v-tooltip.bottom="withKey($t('layout.tips.openExternal'), 'item.openExternal')" @click="openExternally"><AppIcon name="external-link" :size="19" /></button>
  <button v-else-if="id === 'v.live'" v-show="S.customize || liveClip" class="icon-btn" :class="{ on: V.live }" v-tooltip.bottom="$t('layout.tips.live')" @click="V.live = !V.live"><AppIcon name="live-photo" :size="19" /></button>
  <button v-else-if="id === 'v.pair'" v-show="S.customize || pairFile" class="icon-btn" :class="{ on: V.alt }" v-tooltip.bottom="$t('layout.tips.pair')" @click="V.alt = !V.alt"><AppIcon name="switch-horizontal" :size="19" /></button>
  <template v-else-if="id === 'v.raw'">
    <button v-show="S.customize || isRawItem" type="button" class="icon-btn v-raw" :class="{ on: rawActual !== 'embedded' }" v-tooltip.bottom="rawTip" @click="rawMenu.toggle($event)"><AppIcon name="camera" :size="17" /><span class="v-raw-tag">{{ rawBadge }}</span></button>
    <AppMenu ref="rawMenu" :model="rawItems" />
  </template>
  <button v-else-if="id === 'v.flip'" v-show="showTurn" class="icon-btn" :class="{ on: V.flip }" v-tooltip.bottom="withKey($t('layout.tips.mirror'), 'viewer.flip')" @click="flip"><AppIcon name="flip-vertical" :size="19" /></button>
  <button v-else-if="id === 'v.rotate'" v-show="showTurn" class="icon-btn" v-tooltip.bottom="withKey($t('layout.tips.turn'), 'viewer.rotate')" @click="S.viewer && rotate()"><AppIcon name="rotate-clockwise-2" :size="19" /></button>
  <button v-else-if="id === 'v.fit'" v-show="showFit" class="icon-btn" v-tooltip.bottom="fitTip" @click="toggleFit"><AppIcon :name="fitIcon" :size="19" /></button>
  <AppSegments v-else-if="id === 't.mode'" v-show="S.customize || textModes.length" :modelValue="textMode" :options="TEXT_MODES" iconOnly @update:modelValue="(v) => v && setTextMode(v)" />
  <button v-else-if="id === 't.wrap'" v-show="S.customize || textAsWritten" class="icon-btn" :class="{ on: textView.wrap }" v-tooltip.bottom="withKey($t('layout.tips.wrap'), 'text.wrap')" @click="toggleText('wrap')"><AppIcon name="text-wrap" :size="19" /></button>
  <button v-else-if="id === 't.lines'" v-show="S.customize || textAsWritten" class="icon-btn" :class="{ on: textView.lines }" v-tooltip.bottom="withKey($t('layout.tips.lines'), 'text.lines')" @click="toggleText('lines')"><AppIcon name="list-numbers" :size="19" /></button>
  <button v-else-if="id === 't.colors'" v-show="S.customize || textAsWritten" class="icon-btn" :class="{ on: textView.colors }" v-tooltip.bottom="withKey($t('layout.tips.colors'), 'text.colors')" @click="toggleText('colors')"><AppIcon name="palette" :size="19" /></button>
  <button v-else-if="id === 'v.strip'" v-show="!S.itemWindow" class="icon-btn" :class="{ on: S.ui.viewerStrip }" v-tooltip.bottom="$t('layout.tips.strip')" @click="toggleStrip"><AppIcon :name="{ left: 'layout-sidebar', right: 'layout-sidebar-right' }[stripSide()] || 'layout-bottombar'" :size="19" /></button>
  <button v-else-if="id === 'v.share'" class="icon-btn" v-tooltip.bottom="$t('library.menu.items.share')" @click="S.viewer && shareItems([S.viewer.id])"><AppIcon name="share" :size="19" /></button>
  <template v-else-if="id === 'v.more'">
    <button class="icon-btn" v-tooltip.bottom="$t('layout.tips.itemMenu')" @click="S.viewer && itemMenu.show($event)"><AppIcon name="dots-vertical" :size="19" /></button>
    <ItemMenu ref="itemMenu" />
  </template>

  <button v-else-if="id === 'b.prefs'" class="icon-btn" v-tooltip.bottom="$t('layout.tips.settings')" @click="openPrefs()"><AppIcon name="settings" :size="18" /></button>
  <button v-else-if="id === 'b.edit'" class="icon-btn" v-tooltip.bottom="$t('layout.tips.editLayout')" @click="S.customize = true"><AppIcon name="layout-board" :size="18" /></button>
  <button v-else-if="id === 'shuffle' && (S.customize || (S.libOpen && S.scope.kind === 'random' && S.view === 'grid' && !S.viewer))" class="icon-btn" v-tooltip.bottom="$t('layout.tips.shuffle')" @click="reshuffle"><AppIcon name="refresh" :size="16" /></button>
  <button v-else-if="id === 'b.ontop'" class="icon-btn" :class="{ on: S.onTop }" v-tooltip.bottom="$t('layout.tips.onTop')" @click="toggleOnTop"><AppIcon :name="S.onTop ? 'pinned-filled' : 'pin'" :size="18" /></button>
  <button v-else-if="id === 'b.fullscreen'" class="icon-btn" v-tooltip.bottom="$t('layout.parts.b.fullscreen.label')" :aria-pressed="S.wholeScreen" @click="toggleWholeScreen"><AppIcon :name="S.wholeScreen ? 'arrows-minimize' : 'maximize'" :size="18" /></button>
  <button v-else-if="id === 'b.duplicates'" class="icon-btn" v-tooltip.bottom="$t('library.menu.items.findDuplicates')" @click="openTool('duplicates', S.selected, { action: 'find' })"><AppIcon name="copy-check" :size="18" /></button>
  <button v-else-if="id === 'b.rename'" class="icon-btn" :disabled="!S.customize && (S.selected.length < 2 || !someRenamable)" v-tooltip.bottom="withKey($t('library.menu.items.renameAll'), 'item.rename')" @click="openTool('rename', S.selected)"><AppIcon name="cursor-text" :size="18" /></button>
  <button v-else-if="id === 'b.compare'" class="icon-btn" :disabled="!S.customize && S.selected.length < 2" v-tooltip.bottom="$t('library.menu.items.compare')" @click="openTool('compare', S.selected.slice(0, 2))"><AppIcon name="layout-columns" :size="18" /></button>
  <button v-else-if="id === 'b.downloads'" class="icon-btn dl-tb-btn" :class="{ on: dlActive > 0, warn: !dlActive && dlFailed > 0 }" v-tooltip.bottom="withKey(dlActive ? `${$t('tools.titles.downloads')} (${dlActive.toLocaleString()})` : $t('tools.titles.downloads'), 'links.add')" @click="openDownloads()"><AppIcon name="world-download" :size="18" /><span v-if="dlActive || dlFailed" class="dl-tb-dot" /></button>
  <button v-else-if="id === 'b.inspector'" class="icon-btn" v-tooltip.bottom="!lay.inspector ? $t('layout.tips.showInspector') : lay.inspectorCompact || dockSide() === 'bottom' ? $t('layout.tips.hideInspector') : $t('layout.tips.compactInspector')" @click="cycleInspector"><AppIcon name="layout-sidebar-right" :size="18" /></button>

  <button v-else-if="winOf" class="icon-btn" :class="{ wide }" v-tooltip.bottom="winOf.title" @click="openPluginWindow(winOf.plugin, winOf.id)"><AppIcon :name="winOf.icon || 'app-window'" :size="18" /><span v-if="wide" class="action-name ellipsis">{{ winOf.title }}</span></button>
  <button v-else-if="actionOf" class="icon-btn" :class="{ wide }" v-tooltip.bottom="actionOf.name" @click="runUserAction(actionOf)"><AppIcon :name="actionOf.icon || 'bolt'" :size="18" /><span v-if="wide" class="action-name ellipsis">{{ actionOf.name }}</span></button>

  <ToolbarWidgetsCardSize v-else-if="id === 'zoom' && S.libOpen" class="zoom" :class="{ pad: stacked }" />

  <div v-else-if="id === 'spacer'" class="spacer" />

  <template v-else-if="id === 'plugins' && S.libOpen">
    <button id="plugins-btn" class="icon-btn" v-tooltip.bottom="$t('layout.tips.plugins')" @click="pluginMenu.toggle($event)"><AppIcon name="puzzle" :size="18" /></button>
    <PluginsMenu ref="pluginMenu" />
  </template>

  <ActionButton v-else-if="id === 'actions' && S.libOpen" />


  <template v-else-if="id === 'display'">
    <button id="display-btn" class="icon-btn" v-tooltip.bottom="$t('layout.tips.display')" @click="displayPop.toggle($event)"><AppIcon name="layout" :size="18" /></button>
    <Popover ref="displayPop" :closeOnEscape="!fieldsPickerOpen" @show="readViewHolds" @hide="fieldsPickerOpen = false">
      <div class="layout-pop">
        <div v-if="!ownPage" class="lp-row"><span>{{ $t('layout.pop.layout') }}</span>
          <div class="row">
            <button v-if="ownView" class="icon-btn" v-tooltip="$t('layout.pop.resetTo', { name: ownView.inherits || $t('layout.crumbs.all') })" @click="resetFolderView"><AppIcon name="restore" :size="18" /></button>
            <Select v-model="lay.layout" :options="DISPLAY_LAYOUTS" optionLabel="label" optionValue="value" class="lp-select" @change="saveUi">
              <template #value="{ value }"><span class="row"><AppIcon :name="DISPLAY_LAYOUTS.find((v) => v.value === value)?.icon || 'layout'" /> {{ DISPLAY_LAYOUTS.find((v) => v.value === value)?.label }}</span></template>
              <template #option="{ option }"><span class="row"><AppIcon :name="option.icon" /> {{ option.label }}</span></template>
            </Select>
          </div>
        </div>
        <div class="lp-row"><span>{{ $t('layout.pop.size') }}</span>
          <ToolbarWidgetsCardSize />
        </div>
        <hr v-if="!ownPage" />
        <template v-if="ownPage" />
        <div v-else-if="lay.layout === 'spectrum'" class="lp-row"><span>{{ $t('layout.pop.sortBy') }}</span>
          <InputGroup class="lp-sort">
            <Select :modelValue="'color'" :options="[{ value: 'color', label: $t('layout.pop.color'), icon: 'palette' }]" optionLabel="label" optionValue="value" class="lp-select" disabled>
              <template #value><span class="row"><AppIcon name="palette" /> {{ $t('layout.pop.color') }}</span></template>
            </Select>
            <InputGroupAddon><button class="addon-btn" :class="{ on: !lay.spectrumDark }" v-tooltip="$t('layout.pop.lightMiddle')" :aria-label="$t('layout.pop.lightMiddle')" @click="lay.spectrumDark = false; saveUi()"><AppIcon name="sort-ascending" :size="17" /></button></InputGroupAddon>
            <InputGroupAddon><button class="addon-btn" :class="{ on: lay.spectrumDark }" v-tooltip="$t('layout.pop.darkMiddle')" :aria-label="$t('layout.pop.darkMiddle')" @click="lay.spectrumDark = true; saveUi()"><AppIcon name="sort-descending" :size="17" /></button></InputGroupAddon>
          </InputGroup>
        </div>
        <div v-else-if="ownSort" class="lp-row"><span>{{ $t('layout.pop.sortBy') }}</span>
          <Select modelValue="own" :options="[{ value: 'own', label: ownSort.label }]" optionLabel="label" optionValue="value" class="lp-select" disabled>
            <template #value><span class="row"><AppIcon v-if="ownSort.icon" :name="ownSort.icon" /> {{ ownSort.label }}</span></template>
          </Select>
        </div>
        <div v-else class="lp-row"><span>{{ $t('layout.pop.sortBy') }}</span>
          <InputGroup class="lp-sort">
            <AppGroupedSelect v-model="sortValue" :items="sortItems" :groups="sortGroups" joined :showGroupHint="false" class="lp-select" @open-change="fieldsPickerOpen = $event" />
            <InputGroupAddon><button class="addon-btn" :class="{ on: !lay.sort.desc }" v-tooltip="$t('layout.pop.ascending')" :aria-label="$t('layout.pop.ascending')" @click="lay.sort = { ...lay.sort, desc: false }; saveUi()"><AppIcon name="sort-ascending" :size="17" /></button></InputGroupAddon>
            <InputGroupAddon><button class="addon-btn" :class="{ on: lay.sort.desc }" v-tooltip="$t('layout.pop.descending')" :aria-label="$t('layout.pop.descending')" @click="lay.sort = { ...lay.sort, desc: true }; saveUi()"><AppIcon name="sort-descending" :size="17" /></button></InputGroupAddon>
          </InputGroup>
        </div>
        <div v-if="lay.layout !== 'spectrum' && !ownSort" class="lp-row"><span>{{ $t('layout.pop.groupBy') }}</span>
          <InputGroup class="lp-sort">
            <AppGroupedSelect v-model="groupValue" :items="groupItems" :groups="groupGroups" joined :showGroupHint="false" class="lp-select" @open-change="fieldsPickerOpen = $event" />
            <InputGroupAddon><button class="addon-btn" :class="{ on: !groupDesc && groupValue !== 'none' }" :disabled="groupValue === 'none'" v-tooltip="$t('layout.pop.ascending')" :aria-label="$t('layout.pop.ascending')" @click="setGroupDesc(false)"><AppIcon name="sort-ascending" :size="17" /></button></InputGroupAddon>
            <InputGroupAddon><button class="addon-btn" :class="{ on: groupDesc && groupValue !== 'none' }" :disabled="groupValue === 'none'" v-tooltip="$t('layout.pop.descending')" :aria-label="$t('layout.pop.descending')" @click="setGroupDesc(true)"><AppIcon name="sort-descending" :size="17" /></button></InputGroupAddon>
          </InputGroup>
        </div>
        <template v-if="shownToggles.length || lay.layout !== 'spectrum'">
          <hr />
          <div v-for="k in shownToggles" :key="k" class="lp-row"><span>{{ S.scope.kind === 'tagGroup' && k === 'showSubfolders' ? $t('grid.subgroups.show') : S.scope.kind === 'tagGroup' && k === 'subfolders' ? $t('grid.subgroups.include') : $t(`layout.toggles.${k}`) }}</span><ToggleSwitch v-model="lay[k]" @change="saveUi" /></div>
          <div v-if="lay.layout !== 'spectrum' && lay.layout !== 'list'" class="lp-row"><span>{{ $t('layout.pop.badges') }}</span><ToggleSwitch v-model="badgeModel" /></div>
          <div v-if="lay.layout === 'list'" class="lp-row"><span>{{ $t('grid.header.autoFit') }}</span><ToggleSwitch v-model="lay.listAutoFit" @change="saveUi" /></div>
        </template>
        <template v-if="lay.layout !== 'spectrum'">
          <hr />
          <ToolbarWidgetsFieldList :mode="lay.layout === 'list' ? 'list' : 'card'" @picker-open="fieldsPickerOpen = $event" />
        </template>
        <hr />
        <div class="lp-row"><span>{{ $t('layout.pop.library') }}</span><AppSegments v-model="libraryState" :options="libraryStates" class="lp-side" /></div>
        <template v-if="!S.phone">
        <div class="lp-row"><span>{{ $t('layout.pop.inspector') }}</span><AppSegments v-model="inspectorState" :options="inspectorStates" class="lp-side" /></div>
        <ButtonGroup class="lp-edit">
          <Button :label="$t('layout.pop.edit')" severity="secondary" class="lp-edit-main" @click="S.customize = true; displayPop.hide()" />
          <Button severity="secondary" v-tooltip.bottom="$t('layout.pop.more')" :aria-label="$t('layout.pop.more')" @click="openPrefs('layout'); displayPop.hide()"><template #icon><AppIcon name="settings" :size="17" /></template></Button>
        </ButtonGroup>
        </template>
      </div>
    </Popover>
  </template>

  <button v-else-if="id === 'filtertoggle' && S.libOpen" class="icon-btn" :class="{ on: lay.filterbar }" v-tooltip.bottom="withKey($t('layout.tips.filters'), 'filters.toggle')" @click="lay.filterbar = !lay.filterbar; saveUi()"><AppIcon name="filter" :size="18" /></button>

  <button v-else-if="id === 'search' && S.libOpen && searchable && searchIcon" class="icon-btn" :aria-label="$t('layout.search.placeholder')" @click="openSearch"><AppIcon name="search" :size="18" /></button>
  <template v-else-if="id === 'search' && S.libOpen && searchable">
    <InputGroup class="search" :class="{ error: S.queryError && !ownSearch, stacked, over: S.phone }">
      <InputGroupAddon><button v-if="!ownSearch" class="addon-btn" v-tooltip.bottom="$t('layout.search.scope')" :aria-label="$t('layout.search.scope')" @click="histPop.toggle($event)"><AppIcon name="search" :size="16" /></button><AppIcon v-else name="search" :size="16" /></InputGroupAddon>
      <InputText id="search-box" ref="searchBox" v-model="searchText" :placeholder="searchedView?.search || $t('layout.search.placeholder')" autocomplete="off" spellcheck="false" enterkeyhint="search" @input="searchTyped" @keydown.enter="searchEntered" @keydown.esc="clearSearch" />
      <InputGroupAddon v-if="searchText || S.phone"><button class="addon-btn" :aria-label="$t('layout.search.clear')" @click="clearSearch"><AppIcon name="x" :size="14" /></button></InputGroupAddon>
    </InputGroup>
    <Popover ref="histPop" class="list-pop" @show="scopeList?.reset()">
      <AppGroupedList ref="scopeList" class="hist" mode="multi" groupToggle :items="scopeItems" :groups="scopeGroups" :modelValue="scopeChecked" maxHeight="42vh" @toggle="(it) => toggleScope(it.id)" @toggle-group="toggleGroup">
        <template #header><div class="section-title scope-title">{{ $t('layout.search.in') }}</div></template>
        <template v-if="recentWords.length" #footer>
          <div class="hist-foot">
            <div class="section-title scope-title">{{ $t('layout.search.recent') }}</div>
            <div v-for="h in recentWords" :key="h" class="hist-row ellipsis" @click="pickHistory(h)">{{ h }}</div>
          </div>
        </template>
      </AppGroupedList>
    </Popover>
  </template>

  <InputGroup v-else-if="id === 'fontsample' && S.libOpen && (fontColumn || S.customize)" class="search" :class="{ stacked }">
    <InputGroupAddon><AppIcon name="typography" :size="16" /></InputGroupAddon>
    <InputText v-model="fontSampleText" :placeholder="$t('layout.fontSample.placeholder')" :aria-label="$t('layout.fontSample.placeholder')" autocomplete="off" spellcheck="false" @keydown.esc="fontSampleText = ''" />
    <InputGroupAddon v-if="fontSampleText"><button class="addon-btn" :aria-label="$t('layout.fontSample.clear')" @click="fontSampleText = ''"><AppIcon name="x" :size="14" /></button></InputGroupAddon>
  </InputGroup>

  <button v-else-if="id === 'inspectortoggle' && S.libOpen" v-show="(!lay.inspector && !(S.phone && S.itemWindow)) || S.customize" class="icon-btn" v-tooltip.bottom="$t('layout.tips.showInspector')" @click="showInspector"><AppIcon :name="S.phone ? 'info-circle' : 'layout-sidebar-right'" :size="18" /></button>
</template>

<style scoped>
.tight { gap: calc(0.28rem * var(--g)); }
.crumbs { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); min-width: 0; margin-left: calc(0.56rem * var(--g)); font-size: 1.08rem; }
.crumb { border: 0; padding: 0.14rem calc(0.28rem * var(--g)); border-radius: calc(5px * var(--r)); background: transparent; color: var(--text-muted); font: inherit; cursor: pointer; white-space: nowrap; transition: background-color var(--anim), color var(--anim); }
.crumb:hover { background: var(--hover); color: var(--text); }
.crumb.here { padding: 0.14rem calc(0.28rem * var(--g)); color: var(--text); font-weight: 500; max-width: 30vw; }
.crumb-sep { color: var(--text-faint); }
.sort-menu { width: round(15.38rem, 1px); font-size: 1rem; }
.sort-row { display: flex; align-items: center; height: round(2.1rem, 1px); padding: 0 calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: default; }
.sort-row:hover { background: var(--hover); }
.sort-row.on { background: var(--selection); }
.sort-title { padding: calc(0.28rem * var(--g)) calc(0.56rem * var(--g)); }
.v-count { margin-left: calc(0.42rem * var(--g)); white-space: nowrap; }
.v-group { margin-left: calc(0.56rem * var(--g)); }
.v-files { gap: calc(0.28rem * var(--g)); white-space: nowrap; }
.v-zoom { display: inline-flex; align-items: center; gap: 1px; }
.v-raw { gap: calc(0.28rem * var(--g)); padding: 0 calc(0.42rem * var(--g)); }
.v-raw-tag { font-size: 0.78rem; font-weight: 600; letter-spacing: 0.02em; white-space: nowrap; }
.pct { min-width: round(3.64rem, 1px); justify-content: center; touch-action: none; }
.icon-btn.wide { width: 100%; justify-content: flex-start; gap: calc(0.56rem * var(--g)); padding: 0 calc(0.56rem * var(--g)); }
.action-name { min-width: 0; }
.pad { padding: calc(0.28rem * var(--g)) 0; flex: 1; min-width: 0; }
.title-wrap.pad .title, .crumbs.pad { margin-left: 0; }
.spacer { flex: 1; min-width: round(0.56rem, 1px); }
.title { font-weight: 500; font-size: 1.08rem; margin-left: calc(0.56rem * var(--g)); max-width: 30vw; }
.title-wrap { min-width: 0; }
.zoom.pad { display: flex; }
.zoom.card-size :deep(.p-slider) { width: round(6.99rem, 1px); }
.zoom.card-size.pad :deep(.p-slider) { flex: 1; }
.dl-tb-btn { position: relative; }
.dl-tb-btn.warn { color: var(--warning); }
.dl-tb-dot { position: absolute; top: 0.28rem; right: 0.28rem; width: 0.35rem; height: 0.35rem; border-radius: var(--round); background: var(--accent); }
.dl-tb-btn.warn .dl-tb-dot { background: var(--warning); }
/* narrows with the window, down to a small box, before the toolbar wraps it onto a row of its own */
.search { flex: 1 1 9.79rem; width: auto; max-width: 18.18rem; height: var(--control-h); margin-left: calc(0.42rem * var(--g)); }
.search.stacked { flex: 1; width: auto; max-width: none; margin: calc(0.28rem * var(--g)) 0; }
.search .p-inputtext { min-width: 0; }
/* a phone's toolbar gives its whole width to it */
.search.over { align-items: center; position: absolute; z-index: 2; inset: 0 0 auto 0; width: auto; max-width: none; height: round(3.36rem * var(--row), 1px); margin: 0; padding: 0.42rem var(--pane-pad); background: var(--bg); }
.search.error :is(.p-inputtext, .p-inputgroupaddon) { border-color: var(--danger); }
.hist { width: round(18.18rem, 1px); }
.scope-title { padding: calc(0.42rem * var(--g)) calc(0.63rem * var(--g)) calc(0.14rem * var(--g)); }
.hist-foot { border-top: 1px solid var(--border); padding: calc(0.28rem * var(--g)); display: flex; flex-direction: column; gap: 1px; }
.hist-row { padding: calc(0.35rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: pointer; font-size: 0.85rem; }
.hist-row:hover { background: var(--hover); }
.layout-pop { width: round(23.08rem, 1px); display: flex; flex-direction: column; gap: calc(0.7rem * var(--g)); padding: calc(0.28rem * var(--g)); max-height: calc(100dvh - 5rem); overflow: hidden auto; }
.layout-pop > * { flex: none; }
.lp-row { display: flex; align-items: center; justify-content: space-between; gap: calc(0.7rem * var(--g)); }
.lp-select { min-width: round(10.49rem, 1px); }
hr { border: 0; border-top: 1px solid var(--border); margin: 0.14rem 0; width: 100%; }
.lp-sort { width: auto; flex: none; }
.lp-edit { display: flex; }
.lp-edit-main { flex: 1; }
/* parted as a split button's halves */
.lp-edit .p-button + .p-button { border-inline-start: 1px solid var(--surface); }
</style>
