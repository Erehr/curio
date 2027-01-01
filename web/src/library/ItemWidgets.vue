<script setup>
import AppWidgetHeading from '../shared/AppWidgetHeading.vue'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import InputText from 'openvue/inputtext'
import InputGroup from 'openvue/inputgroup'
import InputGroupAddon from 'openvue/inputgroupaddon'
import Textarea from 'openvue/textarea'
import { tagTint, openPicker, folderPath, folderPathTip } from '../tags/tags.js'
import { S } from '../app/state.js'
import { L } from '../layout/arrangement.js'
import { saveUi } from '../app/preferences.js'
import { beginDrag, cancelDrag } from '../app/dragDrop.js'
import { acceptItemDrop, itemDropText } from '../app/drops.js'
import { dragItems } from '../app/itemDrag.js'
import { edit } from './edits.js'
import { setScope, filterByTag, filterByFolder } from './navigation.js'
import { ensureItems, requestSearch } from './results.js'
import { run, toast } from '../app/notify.js'
import { openItem, openLink, exportFiles } from './lifecycle.js'
import { loadDetail } from './selection.js'
import { inFileOrder, itemFiles, openFile, showFile, viewerFile } from '../viewer/session.js'
import { call, errorText } from '../platform/ipc.js'
import { copyText } from '../platform/clipboard.js'
import { shortcutLabel, withKey } from '../app/shortcuts.js'
import { widgetInfo, baseOf } from '../layout/widgets.js'
import AppIcon from '../shared/AppIcon.vue'
import AppChip from '../shared/AppChip.vue'
import AppRating from '../shared/AppRating.vue'
import AppMenu from '../shared/AppMenu.vue'
import FieldEditor from './FieldEditor.vue'
import ItemHistogram from './ItemHistogram.vue'
import ItemPreview from '../formats/ItemPreview.vue'
import ReaderReadingWidget from '../reader/ReaderReadingWidget.vue'
import ReaderSeriesWidget from '../reader/ReaderSeriesWidget.vue'
import { KIND_ICON, fitBox, fmtTime, isDirectSvg, thumbOf } from '../formats/index.js'
import { asset as a, detail as d, fieldValues as values, fmtDate, fmtSize, hasDimensions, pageCount, selectedIds as ids, userFields, pluginFieldsOf, widgetEmpty } from './itemSelectors.js'
import { t } from '../shared/i18n.js'
import { numberText, percentText } from '../shared/numbers.js'

// The widgets about one selected item. Each is its own entry in the edit window, and any of them can
// be placed anywhere in a sidebar, more than once. (Plugins add theirs through their manifest.)
// `popup`: opened from its icon, so it shows in full whatever its heading's folded state in a sidebar
const props = defineProps({ id: String, popup: Boolean })
const type = computed(() => baseOf(props.id))
const info = computed(() => widgetInfo(props.id, S.contrib, S.sidebar.fields))

// Remembered per placed widget: closed or open, and the preview's or note's height.
const state = computed(() => L().widgetState?.[props.id] || {})
function setWidgetState(key, value) {
  const l = L()
  l.widgetState ||= {}
  const st = (l.widgetState[props.id] ||= {})
  st[key] = value
}
const COLLAPSED_FIRST = new Set(['exif.camera', 'w.file'])
const collapsed = computed(() => !props.popup && (state.value.collapsed ?? COLLAPSED_FIRST.has(type.value)))
function toggleCollapsed() {
  setWidgetState('collapsed', !collapsed.value)
  saveUi()
}
const histMode = computed(() => (S.ui.histogramMode === 'luma' ? 'luma' : 'rgb'))
const histModeTip = computed(() => t(histMode.value === 'luma' ? 'inspector.histogram.showRgb' : 'inspector.histogram.showLuma'))
function toggleHistMode() {
  S.ui.histogramMode = histMode.value === 'luma' ? 'rgb' : 'luma'
  saveUi()
}
const HEADED = new Set(['w.histogram', 'w.tags', 'w.folders', 'w.properties', 'w.fields', 'w.file', 'w.parts'])
const headed = computed(() => HEADED.has(type.value) || (!!info.value?.plugin && !info.value.headless) || !!info.value?.field)
const heading = computed(() => (HEADED.has(type.value) ? t(`inspector.headings.${type.value.slice(2)}`) : info.value?.label))
// the files grouped into the item, as the viewer steps through them
const parts = computed(() => inFileOrder(d.value?.parts || []))
const inViewer = computed(() => S.viewer?.id === a.value?.id && itemFiles().length > 0)
const steppable = (p) => p.id === a.value?.id || p.rule === 'user'
const shownFile = (p) => inViewer.value && viewerFile() === p.id
// a click shows a file in the open viewer; elsewhere it takes a double click to open one, as in the grid
const clickPart = (p, e) => inViewer.value && !e.target.closest('button') && showFile(p.id)
const openPart = (p, e) => !S.viewer && steppable(p) && parts.value.some((x) => x.rule === 'user') && !e.target.closest('button') && (S.ui.doubleClick === 'app' && S.can.outside ? openItem(p.id, 'open') : openFile(a.value.id, p.id))
const detachPart = (p) => run('item.detach', { id: p.id }, t('inspector.parts.detached', { name: p.name }))
// a file a rule grouped belongs to its main file, and one that draws the item's thumbnail has to stay beside it
const canBeMain = (p) => p.rule === 'user' && p.status === 'Ok' && a.value?.status === 'Ok' && !a.value.deleted && !parts.value.some((x) => x.cover)
const makeMain = (p) => run('item.setMain', { id: p.id }, t('inspector.parts.mainDone', { name: p.name })).then(requestSearch, () => {})
const forgetPart = (p) => run('item.forgetFile', { id: p.id }, t('inspector.parts.forgotten', { name: p.name })).then(() => loadDetail()).catch(() => {})
const partMenu = ref(null)
const partItems = ref([])
function openPartMenu(p, e) {
  partItems.value = [
    { label: t('library.menu.items.openExternal'), icon: 'external-link', visible: S.can.outside, command: () => openItem(p.id, 'open') },
    { label: t('inspector.reveal'), icon: 'folder-open', visible: S.can.reveal, command: () => openItem(p.id, 'reveal') },
    { separator: true },
    { label: t('inspector.parts.setMain'), icon: 'arrow-bar-to-up', visible: canBeMain(p), command: () => makeMain(p) },
    { label: t('inspector.parts.detach'), icon: 'unlink', command: () => detachPart(p) },
    { label: t('inspector.parts.forget'), icon: 'trash-x', visible: p.status !== 'Ok' && S.can.manage, command: () => forgetPart(p) },
  ]
  partMenu.value.show(e)
}
// the picture a dragged row lifts, made as the pointer comes over it so it has loaded by then
const underPointer = ref(null)
const carriedPart = computed(() => {
  void S.itemsVer
  const item = S.items.get(underPointer.value)
  return item && { id: item.id, src: thumbOf(item), icon: KIND_ICON[item.kind] || 'file', ext: item.ext.toUpperCase(), explicit: item.explicit, aspect: Math.min(4, Math.max(0.25, item.aspect || 1)) }
})
function partEntered(p, e) {
  // a drag starting across the next row still lifts the picture of its own
  if (e.buttons) return
  ensureItems([p.id])
  underPointer.value = p.id
}
// a row dragged out of the window gives that file, as a tile gives its item's; in the window a folder or a location takes a copy of it, as it stays in its group
function dragPart(p, e) {
  if (p.status !== 'Ok' || e.target.closest('button')) return
  beginDrag(e, { type: 'items', ids: [p.id], part: true }, p.name, {
    lift: e.currentTarget.querySelector('.carried > *'),
    accept: (target) => /^(folder|frame|root|dir):/.test(target) && acceptItemDrop(target, { sidebar: S.sidebar }),
    describe: (target) => itemDropText(target, 1, S.sidebar, { how: 'copy' }),
    onLeaveWindow: S.can.files && (() => call('start_drag', { ids: [p.id] }).catch((err) => (cancelDrag(), toast(errorText(err), 'error')))),
  })
}
// the preview is dragged as the cards are, which the viewer covers
function dragPreview(e) {
  const inside = e.currentTarget.querySelector.bind(e.currentTarget)
  dragItems(e, ids, { lift: inside('.stack-card:not(.back)') || inside('.image-box, img') || e.currentTarget })
}
const splitItem = () => run('item.split', { ids: [a.value.id] }, t('inspector.parts.splitDone'))

const pluginFields = computed(() => pluginFieldsOf(info.value?.plugin))
// the values of the field paired with this one, shown beside its own in order
const suffixesOf = (f) => {
  const s = S.sidebar.fields.find((g) => g.pair === f.key)
  return s ? (values.value[s.id] || []).map((v) => (v.num != null ? numberText(v.num, { digits: 3, grouping: false }) : v.text || '')) : null
}

const nothingToShow = computed(() => widgetEmpty(info.value, type.value))

// several selected: what they share (S.summary), and edits go to all of them
const many = computed(() => S.selected.length > 1)
const sum = computed(() => (many.value ? S.summary : null))
const shown = computed(() => (many.value ? sum.value : a.value))
const stackBad = ref(new Set())
watch(() => (type.value === 'w.preview' && many.value ? [S.selected.slice(-3), S.itemsVer] : null), (v) => v && ensureItems(v[0]), { immediate: true })
const stackCards = computed(() => {
  void S.itemsVer
  const slice = S.selected.slice(-3)
  const poses = slice.length === 2 ? ['translate(-11%, 4%) rotate(-5deg) scale(0.92)', 'translate(6%, 0) scale(1)'] : ['translate(-15%, 5%) rotate(-6deg) scale(0.9)', 'translate(15%, 5%) rotate(6deg) scale(0.9)', 'translate(0, 0) scale(1)']
  return slice.map((id, k) => {
    const item = S.items.get(id)
    const src = thumbOf(item)
    return { id, thumb: src && !stackBad.value.has(src) ? src : null, svg: isDirectSvg(item), icon: KIND_ICON[item?.kind] || 'file', ext: item?.ext?.toUpperCase() || '', explicit: !!item?.explicit, pose: poses[k], back: k < slice.length - 1 }
  })
})
const markStackBad = (src) => {
  if (!src || stackBad.value.has(src)) return
  stackBad.value = new Set([...stackBad.value, src])
}
// named as the sidebar has them now: a tag or folder renamed since the detail was read shows its new name
function named(list, rows) {
  const names = new Map(rows.map((r) => [r.id, r.name]))
  return list.map((x) => (names.has(x.id) && names.get(x.id) !== x.name ? { ...x, name: names.get(x.id) } : x))
}
const tagList = computed(() => named(many.value ? sum.value?.tags || [] : d.value?.tags || [], S.sidebar.tags))
const folderList = computed(() => named(many.value ? sum.value?.folders || [] : d.value?.folders || [], S.sidebar.folders))
const targets = () => (many.value ? ids() : [a.value.id])
// a rating shows when every item has the same one
const rating = computed(() => (many.value ? (sum.value && sum.value.ratingMin === sum.value.ratingMax ? sum.value.ratingMin : 0) : a.value?.rating || 0))
// the Rating answers null for the star already set: one item loses its stars, several keep that rating for all
const setRating = (n) => edit.rating(targets(), n ?? (many.value ? rating.value : 0))
const isFav = computed(() => (many.value ? !!(sum.value && sum.value.favoriteMin === 1) : !!a.value?.favorite))
const isExp = computed(() => (many.value ? !!(sum.value && sum.value.explicitMin === 1) : !!a.value?.explicit))
const toggleFav = () => edit.favorite(targets(), !isFav.value)
const toggleExp = () => edit.explicit(targets(), !isExp.value)
const kindsText = computed(() => (sum.value?.kinds || []).map((k) => t(`inspector.kindCounts.${k.kind}`, { count: k.count })).join(', '))

// editable copies
const name = ref('')
const note = ref('')
const url = ref('')
// the extension belongs to the file, so it isn't part of the name you edit
const canRename = computed(() => {
  const r = S.sidebar.roots.find((x) => x.id === a.value?.root_id)
  return !r || r.kind === 'Managed' || r.access === 'organize'
})
const extTail = computed(() => {
  const x = a.value
  const n = x ? x.name : ''
  return x?.ext && n.toLowerCase().endsWith('.' + x.ext.toLowerCase()) ? n.slice(n.length - x.ext.length - 1) : ''
})
const bareName = () => {
  const n = a.value ? a.value.name : ''
  return extTail.value ? n.slice(0, -extTail.value.length) : n
}
/** Fills a field with what is stored when other items or another value of its own show; any other change to the item leaves what is being typed. */
const fill = (field, stored) => watch([() => (many.value ? S.selected : a.value?.id), () => S.selected.length, stored], () => (field.value = stored()), { immediate: true })
if (type.value === 'w.name') fill(name, bareName)
else if (type.value === 'w.annotation') fill(note, () => (sum.value ? sum.value.annotation : a.value?.annotation) || '')
else if (type.value === 'w.url') fill(url, () => (sum.value ? sum.value.url : a.value?.source_url) || '')
function saveName() {
  if (!a.value || !canRename.value) return
  if (!name.value.trim()) name.value = bareName()
  else if (name.value !== bareName()) edit.text([a.value.id], 'name', name.value + extTail.value)
}
// several items with different notes or addresses keep them until something is typed
function saveNote() {
  if (sum.value) {
    if (note.value !== (sum.value.annotation ?? '') && (note.value || sum.value.annotation != null)) edit.text(ids(), 'annotation', note.value)
  } else if (a.value && note.value !== a.value.annotation) edit.text(ids(), 'annotation', note.value)
}
function saveUrl() {
  if (sum.value) {
    if (url.value !== (sum.value.url ?? '') && (url.value || sum.value.url != null)) edit.text(ids(), 'url', url.value)
  } else if (a.value && url.value !== a.value.source_url) edit.text(ids(), 'url', url.value)
}

// right-click on the Tags heading works on all the tags, on a tag chip on that one
const tagMenu = ref()
const tagMenuItems = ref([])
const renamingTag = ref(null)
watch(() => S.libVer, () => (renamingTag.value = null))
function tagsCtx(e) {
  tagMenuItems.value = [
    { label: t('inspector.tagMenu.copyAll'), icon: 'bookmarks', shortcut: shortcutLabel(S.ui.keys, 'tags.copy'), disabled: !tagList.value.length, command: () => edit.copyTagNames(tagList.value.map((t) => t.name)) },
    { label: t('inspector.tagMenu.paste'), icon: 'clipboard-plus', shortcut: shortcutLabel(S.ui.keys, 'tags.paste'), disabled: !S.copiedTags?.length, command: () => edit.pasteTags(targets()) },
    { separator: true },
    { label: t('inspector.tagMenu.removeAll'), icon: 'bookmark-off', disabled: !tagList.value.length, command: () => edit.clearTags(targets()) },
  ]
  tagMenu.value.show(e)
}
function tagCtx(e, tag) {
  tagMenuItems.value = [
    { label: t('inspector.tagMenu.rename'), icon: 'cursor-text', command: () => (renamingTag.value = { id: tag.id, name: tag.name }) },
    { label: t('inspector.tagMenu.copy'), icon: 'copy', command: () => edit.copyTagNames([tag.name]) },
    { label: t('inspector.tagMenu.paste'), icon: 'clipboard-plus', disabled: !S.copiedTags?.length, command: () => edit.pasteTags(targets()) },
    { separator: true },
    { label: t('inspector.tagMenu.remove'), icon: 'x', command: () => edit.removeTag(targets(), tag.id) },
  ]
  tagMenu.value.show(e)
}
// renames the tag itself, on every item that has it
async function finishTagRename() {
  const r = renamingTag.value
  renamingTag.value = null
  if (r && r.name.trim() && r.name.trim() !== tagList.value.find((t) => t.id === r.id)?.name) await edit.tag('rename', { id: r.id, name: r.name.trim() })
}

const exportMenu = ref()
const exportItems = () => [
  { label: t('inspector.export.files'), icon: 'file-export', command: () => exportFiles(ids()).catch(() => {}) },
  { label: t('inspector.export.json'), icon: 'braces', command: () => run('export', { kind: 'json', ids: ids() }) },
  { label: t('inspector.export.csv'), icon: 'table-export', command: () => run('export', { kind: 'csv', ids: ids() }) },
]

// the file type sits on the picture's corner, wherever the picture falls in its box
const BADGE_INSET = 6
const pvBox = ref(null)
const pvSize = ref({ w: 0, h: 0 })
let pvRo = null
watch(pvBox, (el) => {
  pvRo?.disconnect()
  pvRo = null
  if (!el) return
  pvRo = new ResizeObserver(() => (pvSize.value = { w: el.clientWidth, h: el.clientHeight }))
  pvRo.observe(el)
})
const noteEl = ref(null)
let noteRo = null
let noteResizeTimer = null
function commitNoteHeight(el) {
  clearTimeout(noteResizeTimer)
  noteResizeTimer = null
  if (!el?.style?.height) return
  const h = Math.round(parseFloat(el.style.height))
  if (!Number.isFinite(h) || h <= 0) return
  const clamped = Math.max(40, Math.min(1200, h))
  if (clamped !== state.value.height) {
    setWidgetState('height', clamped)
    saveUi()
  }
}
watch(noteEl, (comp) => {
  noteRo?.disconnect()
  noteRo = null
  clearTimeout(noteResizeTimer)
  noteResizeTimer = null
  const el = comp?.$el
  if (!el) return
  if (state.value.height) el.style.height = state.value.height + 'px'
  noteRo = new ResizeObserver(() => {
    if (!el.style.height) return
    const h = Math.round(parseFloat(el.style.height))
    if (!Number.isFinite(h) || h <= 0 || h === state.value.height) return
    clearTimeout(noteResizeTimer)
    noteResizeTimer = setTimeout(() => commitNoteHeight(el), 120)
  })
  noteRo.observe(el)
})
watch(() => (type.value === 'w.annotation' ? state.value.height : null), (h) => {
  const el = noteEl.value?.$el
  if (!el) return
  const cur = el.style.height ? Math.round(parseFloat(el.style.height)) : null
  if (h && cur !== h) el.style.height = h + 'px'
  else if (!h && el.style.height) el.style.height = ''
})
onBeforeUnmount(() => {
  pvRo?.disconnect()
  noteRo?.disconnect()
  if (noteResizeTimer) commitNoteHeight(noteEl.value?.$el)
  resizeOff?.()
})
const badgeStyle = computed(() => {
  const b = a.value?.width ? fitBox(a.value, pvSize.value.w, pvSize.value.h, null, 0) : null
  if (!b) return { left: BADGE_INSET + 'px', top: BADGE_INSET + 'px' }
  return { left: Math.round((pvSize.value.w - b.w) / 2) + BADGE_INSET + 'px', top: Math.round((pvSize.value.h - b.h) / 2) + BADGE_INSET + 'px' }
})
// colours under this share of the image would be slivers too narrow to see or click
const MIN_COLOR_PCT = 3
const palette = computed(() => {
  const all = a.value?.palette || []
  const list = all.filter((p, i) => i === 0 || (p.ratio || 0) >= MIN_COLOR_PCT)
  const total = list.reduce((t, p) => t + (p.ratio || 0), 0) || 1
  return list.map((p) => ({ ...p, share: (p.ratio || 0) / total }))
})
const hexOf = (c) => '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('')
const colorTip = (p) => `${hexOf(p.color)} · ${percentText(Number(p.ratio) / 100, 2)}`
function copyColor(c) {
  copyText(hexOf(c)).catch(() => {})
  toast(t('inspector.copied'), 'info', 750)
}
function pickColor(c) {
  S.filters.color = '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('')
  requestSearch()
}
let resizeOff = null
function resizePreview(e) {
  resizeOff?.()
  const y0 = e.clientY
  const h0 = state.value.height || 220
  const move = (ev) => setWidgetState('height', Math.max(80, Math.min(800, h0 + ev.clientY - y0)))
  const up = () => {
    resizeOff?.()
    saveUi()
  }
  resizeOff = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    resizeOff = null
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
// copied into the library, or linked where it is (and what Curio may do there)
const storage = computed(() => {
  const r = S.sidebar.roots.find((x) => x.id === a.value?.root_id)
  if (!r) return ''
  if (r.kind === 'Managed') return t('inspector.storage.managed')
  const may = r.access === 'read_only' ? t('inspector.storage.readOnly') : r.access === 'organize' ? t('inspector.storage.organize') : t('inspector.storage.edit')
  return t('inspector.storage.linked', { place: r.label || r.path, access: may })
})
const statusText = computed(() => (a.value?.status === 'Ok' ? t('inspector.status.ok') : a.value?.status === 'Offline' ? t('inspector.status.offline') : t('inspector.status.missing')))
// a name needs a tooltip only where it is cut off, or to say why its file can't be had
const cutName = ref(null)
const nameEntered = (e, id) => (cutName.value = e.currentTarget.scrollWidth > e.currentTarget.clientWidth ? id : null)
const partTip = (p) => (p.status === 'Offline' ? t('inspector.parts.offline', { name: p.name }) : p.status === 'Ok' ? (cutName.value === p.id ? p.name : undefined) : t('inspector.parts.missing', { name: p.name }))
</script>

<template>
  <div v-if="shown && !nothingToShow" class="item-widget" :class="['w-' + type.replace('.', '-'), { many }]">
    <AppWidgetHeading v-if="headed && !(popup && type === 'w.parts')" :title="heading" :collapsed="collapsed" :foldable="!popup" @toggle="toggleCollapsed" @contextmenu="type === 'w.tags' && ($event.preventDefault(), tagsCtx($event))">
      <button v-if="type === 'w.histogram' && !collapsed" id="item-histogram-mode" type="button" class="icon-btn mini" v-tooltip.bottom="histModeTip" :aria-label="histModeTip" @click="toggleHistMode"><AppIcon :name="histMode === 'luma' ? 'contrast' : 'color-filter'" :size="14" /></button>
      <button v-else-if="type === 'w.tags'" id="item-tag" class="icon-btn mini" v-tooltip.bottom="withKey($t('inspector.newTag'), 'tags.pick')" @click="openPicker('tags', $event)"><AppIcon name="plus" :size="14" /></button>
      <button v-else-if="type === 'w.folders'" id="item-folder" class="icon-btn mini" v-tooltip.bottom="$t('inspector.addToFolders')" @click="openPicker('folders', $event)"><AppIcon name="plus" :size="14" /></button>
      <button v-else-if="type === 'w.parts' && !collapsed" id="item-split" class="icon-btn mini" v-tooltip.bottom="$t('library.menu.items.split')" :aria-label="$t('library.menu.items.split')" @click="splitItem"><AppIcon name="arrows-split-2" :size="14" /></button>
    </AppWidgetHeading>
    <AppMenu v-if="type === 'w.parts'" ref="partMenu" :model="() => partItems" />
    <AppMenu v-if="type === 'w.tags'" ref="tagMenu" :model="() => tagMenuItems" />
    <div v-if="!headed || !collapsed" class="w-body" :class="{ list: !!info?.plugin, empty: (type === 'w.tags' && !tagList.length) || (type === 'w.folders' && !folderList.length) }">
      <template v-if="type === 'w.preview' && many">
        <div class="stack" @pointerdown="dragPreview">
          <div v-for="c in stackCards" :key="c.id" class="stack-card" :class="{ back: c.back, explicit: c.explicit }" :style="{ transform: c.pose }">
            <img v-if="c.thumb" :src="c.thumb" class="stack-pic" :class="{ svg: c.svg }" draggable="false" @error="markStackBad(c.thumb)" />
            <div v-else class="stack-ph"><AppIcon :name="c.icon" :size="26" class="faint" /><span v-if="c.ext" class="faint">{{ c.ext }}</span></div>
          </div>
        </div>
        <div class="count-head"><span class="accent-num">{{ S.selected.length.toLocaleString() }}</span> {{ $t('inspector.selected', S.selected.length) }}</div>
      </template>
      <template v-else-if="type === 'w.preview'">
        <div ref="pvBox" class="pv" :style="{ height: (state.height || 220) + 'px' }">
          <div class="pv-pic" @pointerdown="dragPreview"><ItemPreview :id="a.id" compact /></div>
          <span class="ext" :style="badgeStyle">{{ a.ext.toUpperCase() }}</span>
        </div>
        <div class="pv-resize" @pointerdown.prevent="resizePreview" />
      </template>

      <div v-else-if="type === 'w.palette'" class="palette">
        <span v-for="(p, k) in palette" :key="k" class="band" :style="{ background: `rgb(${p.color.join(',')})`, flexGrow: p.share }" v-tooltip.bottom="colorTip(p)" @click="pickColor(p.color)" @contextmenu.prevent="copyColor(p.color)" />
      </div>

      <ItemHistogram v-else-if="type === 'w.histogram'" :item="a" :mode="histMode" />

      <InputText v-else-if="type === 'w.name'" id="item-name" v-model="name" v-file-name class="field big" :readonly="!canRename" :aria-label="$t('inspector.fileName')" @blur="saveName" @keydown.enter="$event.target.blur()" v-tooltip.bottom="canRename ? undefined : { value: $t('inspector.nameReadOnly'), showDelay: 800 }" />
      <Textarea v-else-if="type === 'w.annotation'" ref="noteEl" v-model="note" class="field" rows="2" :placeholder="sum && sum.annotation == null ? $t('inspector.notesDiffer') : $t('inspector.notes')" @blur="saveNote" @pointerup="commitNoteHeight($event.target)" />

      <InputGroup v-else-if="type === 'w.url'">
        <InputText v-model="url" class="field" :placeholder="sum && sum.url == null ? $t('inspector.urlsDiffer') : 'http://'" @blur="saveUrl" @keydown.enter="$event.target.blur()" />
        <InputGroupAddon v-if="(sum ? sum.url : a.source_url)"><button class="addon-btn" v-tooltip.bottom="$t('inspector.openUrl')" :aria-label="$t('inspector.openUrl')" @click="openLink(sum ? sum.url : a.source_url)"><AppIcon name="external-link" :size="16" /></button></InputGroupAddon>
      </InputGroup>

      <template v-else-if="type === 'w.tags'">
        <div v-if="tagList.length" class="chips">
          <template v-for="t in tagList" :key="t.id">
          <InputText v-if="renamingTag?.id === t.id" v-model="renamingTag.name" v-focus class="chip-rename" size="small" @keydown.enter="$event.target.blur()" @keydown.esc="renamingTag = null" @blur="finishTagRename" />
          <AppChip v-else class="chip-link" removable corner @contextmenu.prevent="tagCtx($event, t)" :style="tagTint(t.name)" v-tooltip="many ? $t('inspector.onAll') : undefined" @remove="edit.removeTag(targets(), t.id)"><span @click="($event.ctrlKey || $event.metaKey) ? filterByTag(t.name, true) : setScope('tag', t.id)">{{ t.name }}</span></AppChip>
          </template>
        </div>
      </template>

      <template v-else-if="type === 'w.folders'">
        <div v-if="folderList.length" class="chips">
          <AppChip v-for="f in folderList" :key="f.id" class="chip-link" removable corner v-tooltip="many ? (f.parent_id != null ? { value: `${folderPath(f)} · ${$t('inspector.containsAll')}`, showDelay: 800 } : $t('inspector.containsAll')) : folderPathTip(f)" @remove="edit.folder('unadd', { id: f.id, ids: targets() })"><span @click="($event.ctrlKey || $event.metaKey) ? filterByFolder(f.uid || f.name, true) : setScope('folder', f.id)">{{ f.name }}</span></AppChip>
        </div>
      </template>

      <div v-else-if="type === 'w.properties' && many" class="props">
        <div class="kv"><span>{{ $t('inspector.props.size') }}</span><span class="mono">{{ fmtSize(sum.size) }}</span></div>
        <div v-if="sum.duration" class="kv"><span>{{ $t('inspector.props.duration') }}</span><span class="mono">{{ fmtTime(sum.duration, true) }}</span></div>
        <div v-if="kindsText" class="kv"><span>{{ $t('inspector.props.types') }}</span><span class="mono long">{{ kindsText }}</span></div>
      </div>

      <template v-else-if="type === 'w.properties'">
        <div class="props">
          <div v-if="hasDimensions(a)" class="kv"><span>{{ $t('inspector.props.dimensions') }}</span><span class="mono">{{ a.width }} × {{ a.height }}</span></div>
          <div v-if="a.duration" class="kv"><span>{{ $t('inspector.props.duration') }}</span><span class="mono">{{ fmtTime(a.duration, true) }}</span></div>
          <div class="kv"><span>{{ $t('inspector.props.size') }}</span><span class="mono">{{ fmtSize(a.size) }}</span></div>
          <div class="kv"><span>{{ $t('inspector.props.type') }}</span><span class="mono">{{ a.ext.toUpperCase() }}</span></div>
          <div class="kv"><span>{{ $t('inspector.props.added') }}</span><span class="mono">{{ fmtDate(a.added_at) }}</span></div>
          <div class="kv"><span>{{ $t('inspector.props.created') }}</span><span class="mono">{{ fmtDate(a.ctime) }}</span></div>
          <div class="kv"><span>{{ $t('inspector.props.modified') }}</span><span class="mono">{{ fmtDate(a.mtime) }}</span></div>
        </div>
      </template>

      <template v-else-if="type === 'w.fields'">
        <div v-if="userFields.some((f) => f.read_only)" class="props">
          <FieldEditor v-for="f in userFields.filter((x) => x.read_only)" :key="f.id" :field="f" :values="values[f.id] || []" :ids="[a.id]" readonly />
        </div>
        <FieldEditor v-for="f in userFields.filter((x) => !x.read_only)" :key="f.id" :field="f" :values="values[f.id] || []" :ids="[a.id]" />
      </template>

      <div v-else-if="type === 'w.rating'" class="rating-row">
        <AppRating class="rate" :modelValue="rating" @update:modelValue="setRating" />
        <span class="grow" />
        <button class="icon-btn flag-btn" :class="{ fav: isFav }" v-tooltip="withKey($t('inspector.favorite'), 'rating.favorite')" :aria-label="$t('inspector.favorite')" :aria-pressed="isFav" @click="toggleFav"><AppIcon :name="isFav ? 'heart-filled' : 'heart'" :size="17" /></button>
        <button class="icon-btn flag-btn" :class="{ exp: isExp }" v-tooltip="withKey($t('inspector.explicit'), 'rating.explicit')" :aria-label="$t('inspector.explicit')" :aria-pressed="isExp" @click="toggleExp"><AppIcon name="shield-exclamation" :size="17" /></button>
      </div>
      <div v-else-if="type === 'w.dimensions' && hasDimensions(a)" class="kv"><span>{{ $t('inspector.props.dimensions') }}</span><span class="mono">{{ a.width }} × {{ a.height }}</span></div>
      <div v-else-if="type === 'w.duration' && a.duration" class="kv"><span>{{ $t('inspector.props.duration') }}</span><span class="mono">{{ fmtTime(a.duration, true) }}</span></div>
      <div v-else-if="type === 'w.pages' && pageCount" class="kv"><span>{{ $t('inspector.props.pages') }}</span><span class="mono">{{ pageCount }}</span></div>
      <div v-else-if="type === 'w.size'" class="kv"><span>{{ $t('inspector.props.size') }}</span><span class="mono">{{ fmtSize(shown.size) }}</span></div>
      <div v-else-if="type === 'w.type'" class="kv"><span>{{ $t('inspector.props.type') }}</span><span class="mono">{{ a.ext.toUpperCase() }}</span></div>
      <div v-else-if="type === 'w.added'" class="kv"><span>{{ $t('inspector.props.added') }}</span><span class="mono">{{ fmtDate(a.added_at) }}</span></div>
      <div v-else-if="type === 'w.created'" class="kv"><span>{{ $t('inspector.props.created') }}</span><span class="mono">{{ fmtDate(a.ctime) }}</span></div>
      <div v-else-if="type === 'w.modified'" class="kv"><span>{{ $t('inspector.props.modified') }}</span><span class="mono">{{ fmtDate(a.mtime) }}</span></div>
      <template v-else-if="type === 'w.export'">
        <button class="add-btn wide export" @click="exportMenu.toggle($event)"><AppIcon name="upload" :size="15" /> {{ $t('inspector.export.button') }}</button>
        <AppMenu ref="exportMenu" :model="exportItems" />
      </template>

      <div v-else-if="type === 'w.file'" class="props">
        <div class="kv"><span>{{ $t('inspector.status.label') }}</span><span :class="{ ok: a.status === 'Ok', warn: a.status !== 'Ok' }">{{ statusText }}</span></div>
        <div class="kv"><span>{{ $t('inspector.storage.label') }}</span><span>{{ storage }}</span></div>
        <div class="path mono">{{ a.abs_path }}</div>
        <div class="row wrap">
          <button v-if="S.can.reveal" class="add-btn" @click="openItem(a.id, 'reveal')"><AppIcon name="folder-open" /> {{ $t('inspector.reveal') }}</button>
          <button class="add-btn" @click="copyText(a.abs_path); toast($t('inspector.pathCopied'))"><AppIcon name="clipboard" /> {{ $t('inspector.copyPath') }}</button>
          <button v-if="a.status !== 'Ok' && S.can.files" class="add-btn" @click="run('relink', { id: a.id })"><AppIcon name="link" /> {{ $t('inspector.relink') }}</button>
        </div>
        <div v-if="a.content_hash" class="kv"><span>BLAKE3</span><span class="mono">{{ a.content_hash.slice(0, 16) }}</span></div>
      </div>

      <div v-else-if="type === 'w.parts'" class="props parts">
        <div class="part" :class="{ step: inViewer, current: shownFile(a) }" @click="clickPart(a, $event)" @dblclick="openPart(a, $event)">
          <span class="pname" v-tooltip.bottom="cutName === a.id ? a.name : undefined" @pointerenter="nameEntered($event, a.id)">{{ a.name }}</span><span class="meta faint">{{ $t('inspector.parts.item', { size: fmtSize(a.size) }) }}</span>
        </div>
        <div v-for="p in parts" :key="p.id" class="part" :class="{ warn: p.status !== 'Ok', step: inViewer && steppable(p), current: shownFile(p) }" @pointerenter="partEntered(p, $event)" @pointerdown="dragPart(p, $event)" @click="clickPart(p, $event)" @dblclick="openPart(p, $event)">
          <span v-if="carriedPart?.id === p.id" class="carried" aria-hidden="true">
            <span class="carried-pic" :class="{ explicit: carriedPart.explicit, bare: !carriedPart.src }" :style="{ '--aspect': carriedPart.aspect }"><img v-if="carriedPart.src" :src="carriedPart.src" draggable="false" /><template v-else><AppIcon :name="carriedPart.icon" :size="26" /><span>{{ carriedPart.ext }}</span></template></span>
          </span>
          <span class="pname" v-tooltip.bottom="partTip(p)" @pointerenter="nameEntered($event, p.id)">{{ p.name }}</span>
          <span class="meta faint">{{ fmtSize(p.size) }}</span>
          <button class="icon-btn mini more" v-tooltip.bottom="$t('shared.menu.more')" :aria-label="$t('shared.menu.more')" @click="openPartMenu(p, $event)"><AppIcon name="dots" :size="16" /></button>
        </div>
        <div v-if="popup" class="pfoot">
          <button type="button" class="psplit" @click="splitItem"><AppIcon name="arrows-split-2" :size="16" />{{ $t('library.menu.items.split') }}</button>
        </div>
      </div>

      <FieldEditor v-else-if="info?.field" :field="info.field" :values="values[info.field.id] || []" :ids="[a.id]" :readonly="!!info.field.read_only" no-label />
      <ReaderReadingWidget v-else-if="type === 'curio.reader.reading'" />
      <ReaderSeriesWidget v-else-if="type === 'curio.reader.series' || type === 'audio.album'" :type="type" />
      <template v-else-if="info?.plugin">
        <FieldEditor v-for="f in pluginFields" :key="f.id" :field="f" :values="values[f.id] || []" :ids="[a.id]" :suffixes="suffixesOf(f)" readonly :no-label="pluginFields.length === 1 && f.widget === 'chips'" />
      </template>
    </div>
  </div>
</template>

<style scoped>
.item-widget { font-size: 1rem; }
.icon-btn.mini { min-width: round(1.54rem, 1px); height: round(1.54rem, 1px); opacity: 0.8; }
.w-body.empty { display: none; }
/* read-only values sit close together, like the rows of Properties */
.w-body.list { gap: 0; }
.w-body { padding-bottom: calc(0.84rem * var(--g)); display: flex; flex-direction: column; gap: calc(0.7rem * var(--g)); }
.w-w-preview .w-body { padding-bottom: calc(0.84rem * var(--g)); padding-top: calc(0.7rem * var(--g)); }
.w-w-palette .w-body { padding-bottom: calc(0.98rem * var(--g)); }
.w-w-name .w-body, .w-w-annotation .w-body { padding-bottom: calc(0.56rem * var(--g)); }
.pv { position: relative; display: flex; flex-direction: column; border-radius: calc(8px * var(--r)); }
.ext { position: absolute; z-index: 1; font-size: 0.72rem; font-weight: 600; line-height: round(1.26rem, 1px); padding: 0 calc(0.42rem * var(--g)); border-radius: calc(4px * var(--r)); background: rgba(0, 0, 0, .55); color: #fff; }
.pv-pic { position: relative; flex: 1; min-height: 0; }
.pv-resize { height: 0.42rem; cursor: row-resize; margin-top: calc(-0.56rem * var(--g)); }
.palette { display: flex; width: 100%; height: round(1.12rem, 1px); border-radius: calc(4px * var(--r)); overflow: hidden; outline: 1px solid color-mix(in srgb, var(--text) 10%, transparent); outline-offset: -1px; }
.band { flex: 1 1 0; min-width: 0.21rem; cursor: pointer; }
.parts .part { display: grid; grid-template-columns: minmax(0, 1fr) auto; grid-template-areas: 'name more' 'meta more'; align-items: center; column-gap: calc(0.42rem * var(--g)); padding: calc(0.28rem * var(--g)) calc(0.42rem * var(--g)); margin-inline: calc(-0.42rem * var(--g)); border-radius: calc(6px * var(--r)); }
.parts .part.step { cursor: pointer; }
.parts .part.step:hover { background: var(--hover); }
.parts .part.current { background: var(--active); }
.parts .pname { grid-area: name; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.parts .meta { grid-area: meta; font-size: 0.85rem; }
.parts .more { grid-area: more; }
.carried { position: fixed; top: 0; left: 0; opacity: 0; pointer-events: none; }
.carried-pic { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 0.28rem; width: min(11.4rem, 8.6rem * var(--aspect)); aspect-ratio: var(--aspect); border-radius: calc(5px * var(--r)); overflow: hidden; background: var(--grid-item); color: var(--text-faint); font-size: 0.85rem; }
.carried-pic.bare { width: 7rem; aspect-ratio: 1; }
.carried-pic img { width: 100%; height: 100%; object-fit: cover; }
.carried-pic.explicit img { filter: blur(10px); transform: scale(1.06); }
/* in a popup the list scrolls behind it */
.pfoot { position: sticky; bottom: 0; margin: calc(0.28rem * var(--g)) calc(-0.7rem * var(--g)) 0; padding: calc(0.28rem * var(--g)) calc(0.28rem * var(--g)) 0; border-top: 1px solid var(--border); background: var(--surface); }
.psplit { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); width: 100%; height: round(2.1rem, 1px); padding: 0 calc(0.42rem * var(--g)); border: 0; border-radius: calc(6px * var(--r)); background: transparent; color: var(--text); font: inherit; cursor: pointer; }
.psplit:hover { background: var(--hover); }
.parts .part.warn .pname { color: var(--warning); }
.field { min-height: round(2.38rem, 1px); }
.field[readonly] { color: var(--text-muted); }
.field.big { font-size: 1rem; }
textarea.field { line-height: 1.5; }
.chips { display: flex; flex-wrap: wrap; gap: calc(0.56rem * var(--g)); align-items: center; }
.chip-rename { width: 12em; }
.chip:hover :deep(.chip-clear) { display: flex; }
.chip span { cursor: pointer; }
.add-btn { display: inline-flex; align-items: center; justify-content: center; gap: calc(0.42rem * var(--g)); height: var(--control-h); padding: 0 calc(0.7rem * var(--g)); border-radius: calc(6px * var(--r)); border: 0; background: var(--button); color: var(--text); font: inherit; font-size: 0.92rem; cursor: pointer; transition: background-color var(--anim); }
.add-btn:hover { background: var(--button-hover); }
.add-btn.wide { width: 100%; }
.add-btn.export { margin-top: calc(0.56rem * var(--g)); }
.stack { position: relative; width: 100%; max-width: round(21rem, 1px); aspect-ratio: 16 / 9; margin: calc(0.42rem * var(--g)) auto 0; }
.stack-card { position: absolute; left: 14%; top: 10%; width: 72%; height: 80%; border-radius: calc(8px * var(--r)); overflow: hidden; background: var(--grid-item); border: 1px solid var(--float-border); display: flex; align-items: center; justify-content: center; transition: transform var(--anim) ease; }
.stack-pic { width: 100%; height: 100%; object-fit: cover; display: block; user-select: none; }
.stack-pic.svg { object-fit: contain; padding: 10%; box-sizing: border-box; }
.stack-card.back .stack-pic, .stack-card.back .stack-ph { opacity: 0.72; }
.stack-card.explicit .stack-pic { filter: blur(10px); transform: scale(1.06); }
.stack-ph { display: flex; flex-direction: column; align-items: center; gap: calc(0.28rem * var(--g)); font-size: 0.85rem; font-weight: 600; letter-spacing: 0.04em; }
.count-head { text-align: center; font-size: 1rem; margin-top: calc(0.28rem * var(--g)); }
.accent-num { color: var(--accent); font-weight: 600; }
.props { display: flex; flex-direction: column; gap: 0; }
.rating-row { display: flex; align-items: center; gap: calc(0.28rem * var(--g)); min-height: round(2.1rem * var(--row), 1px); }
.flag-btn { color: var(--text-muted); }
.flag-btn.fav { color: #e5686b; }
.flag-btn.exp { color: var(--warning); }
/* rows as tall and as large as the Library's folders, so the two sidebars' lists read alike */
.kv { display: flex; justify-content: space-between; align-items: center; gap: calc(0.84rem * var(--g)); min-height: round(2.1rem * var(--row), 1px); line-height: 1.3; font-size: 1rem; }
.kv > span:first-child { flex: none; color: var(--text); white-space: nowrap; }
.kv > span:last-child { flex: 0 1 auto; min-width: 0; text-align: right; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.kv .mono { color: var(--text-muted); font-size: 0.92rem; }
.path { font-size: 0.92rem; color: var(--text-muted); word-break: break-all; user-select: text; margin: calc(0.42rem * var(--g)) 0; }
.wrap { flex-wrap: wrap; }
.ok { color: var(--success); }
.warn { color: var(--warning); }
.small { font-size: 0.85rem; }
</style>
