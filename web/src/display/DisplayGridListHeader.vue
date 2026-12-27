<script setup>
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import AppGroupedList from '../shared/AppGroupedList.vue'
import AppMenu from '../shared/AppMenu.vue'
import { S } from '../app/state.js'
import { shownL } from '../layout/arrangement.js'
import { saveUi } from '../app/preferences.js'
import { allColumns, listRowHeight, nextSort, sortedBy } from './listColumns.js'
import { fieldOwners, ownerIcon, ownerName } from '../filters/query.js'
import { spacingScale } from '../app/appearance.js'
import { beginDrag, finalIndex } from '../app/dragDrop.js'
import AppIcon from '../shared/AppIcon.vue'
import { rem } from '../shared/rem.js'
import { t } from '../shared/i18n.js'

// The list view's header: click a column to sort by it (again to turn it around), drag the edge on its right to resize it, drag the name to move it, right-click for fitting and hiding. The + opens the list of every column there is.
const props = defineProps({ pad: Number, cellPad: Number, scrollbar: Number, contentWidth: Number, room: Number, offset: Number })
const lay = computed(() => shownL())
const every = computed(() => allColumns(S.sidebar.fields, S.contrib.columns))
const cols = computed(() => lay.value.listCols.map((c) => {
  const def = every.value.find((x) => x.id === c.id)
  return def ? { ...def, defW: def.w, w: c.w } : null
}).filter(Boolean))
const pop = ref()
const colList = ref()
const popAt = ref()
const popX = ref(0)
const menu = ref()
const head = ref()
// rem, but for MAX_FIT
const MIN_COL = 3.5
const MAX_TAG_MIN = 12
const MAX_FIT = 600
const CHIP_SINGLE = 16
const MAX_CHIP_FIT = 22
const TAG_LINE = 1.75
const SORT_ICON = 1.19
// a phone's columns scroll sideways whatever their widths: each gets what it needs, and text this much, as names have two lines
const PHONE_TEXT = 14
const CHIP_GAP = 0.28
const TAG_PAD = 1.26
// room after the last column for the + button, as the rows keep (DisplayGrid.vue)
const ROW_END = 2.38
const FLEX_IDS = new Set(['tags', 'folders', 'note', 'url', 'path'])
const FLEX_FIELDS = new Set(['text', 'url', 'multi_select', 'single_select'])
const isChips = (c) => c.render === 'tags' || c.render === 'chips'
function flexWeight(c) {
  if (c.id === 'name') return 1.5
  if (isChips(c)) return 0.25
  if (FLEX_IDS.has(c.id)) return 1
  if (c.field && FLEX_FIELDS.has(c.field.type)) return 1
  if (c.id.startsWith('plugin:')) return 1
  return 0
}

// a View plugin's list keeps its own order
const sortedNow = (c) => S.scope.kind !== 'listed' && sortedBy(lay.value.sort, c)
// a resize that ends over its own column is followed by a click on it, which isn't a sort
let resized = false
function clickColumn(c) {
  if (resized) {
    resized = false
    return
  }
  if (!c.sort || S.scope.kind === 'listed') return
  lay.value.sort = nextSort(lay.value.sort, c)
  saveUi()
}
const isOn = (id) => lay.value.listCols.some((c) => c.id === id)
function toggle(c) {
  const list = lay.value.listCols.map((x) => ({ ...x }))
  const i = list.findIndex((x) => x.id === c.id)
  if (i >= 0) {
    if (cols.value.length <= 1) return
    list.splice(i, 1)
  } else list.push({ id: c.id, w: c.w })
  lay.value.listCols = list
  saveUi()
}
const entryOf = (c) => lay.value.listCols.find((x) => x.id === c.id)
const cellsOf = (c) => document.querySelectorAll(`.lrow > [data-col="${CSS.escape(c.id)}"]`)
const visibleRows = () => document.querySelectorAll('.lrow[data-item]')
const previewWidth = () => Math.round(Math.max(0, listRowHeight(lay.value.size) - 10) * 1.25)
// text width on one line, independent of the element's current box width
let measurer = null
function textWidth(el) {
  measurer ||= document.createElement('canvas').getContext('2d')
  measurer.font = getComputedStyle(el).font
  return measurer.measureText(el.textContent).width
}
function tagChipWidth(name) {
  measurer ||= document.createElement('canvas').getContext('2d')
  const root = parseFloat(getComputedStyle(document.documentElement).fontSize)
  measurer.font = `${root * 0.85}px ${getComputedStyle(document.body).fontFamily}`
  return Math.ceil(measurer.measureText(name).width + rem(TAG_PAD))
}
const padX = () => (props.cellPad || 0) * 2
// a tag or chip is never cut in half up to MAX_TAG_MIN: the column is at least as wide as the widest pill in view
function minWidth(c) {
  let w = rem(MIN_COL)
  if (c.render === 'tags' || c.render === 'chips') {
    const cap = rem(MAX_TAG_MIN)
    for (const row of visibleRows()) {
      const cell = S.cells.get(Number(row.dataset.item))
      const names = c.render === 'tags' ? (cell?.tags || []).map((t) => t.name) : c.chips?.(cell) || []
      for (const name of names) w = Math.max(w, Math.min(cap, tagChipWidth(name)))
    }
  }
  return Math.ceil(w) + padX()
}
function packedChipWidth(widths, lines, gap) {
  let lo = 0
  let hi = -gap
  for (const w of widths) {
    if (w > lo) lo = w
    hi += w + gap
  }
  if (lines <= 1 || widths.length <= 1 || hi <= lo) return hi
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    let row = 1
    let x = 0
    for (const w of widths) {
      if (x && x + w > mid) {
        row++
        x = 0
      }
      x += w + gap
    }
    if (row <= lines) hi = mid
    else lo = mid + 1
  }
  return lo
}
// what the column needs for its heading and the rows in view, measured from content so it never depends on current column width
function fitWidth(c) {
  const label = head.value?.querySelector(`.lh[data-col="${CSS.escape(c.id)}"] .ellipsis`)
  let w = (label ? textWidth(label) : 0) + (c.sort ? rem(SORT_ICON) * Math.max(1, spacingScale()) : 0)
  if (c.render === 'thumb') {
    w = Math.max(w, previewWidth())
    return Math.min(MAX_FIT, Math.max(minWidth(c), Math.ceil(w) + padX() + 2))
  }
  if (isChips(c)) {
    const gap = rem(CHIP_GAP) * spacingScale()
    const lines = Math.max(1, Math.min(2, Math.floor((listRowHeight(lay.value.size) - rem(0.56)) / rem(TAG_LINE))))
    const singleCap = rem(CHIP_SINGLE)
    for (const row of visibleRows()) {
      const cell = S.cells.get(Number(row.dataset.item))
      const names = c.render === 'tags' ? (cell?.tags || []).map((t) => t.name) : c.chips?.(cell) || []
      if (!names.length) continue
      const ws = names.map(tagChipWidth)
      const one = ws.reduce((n, x) => n + x, 0) + gap * (ws.length - 1)
      const need = lines > 1 && one > singleCap ? Math.max(singleCap, packedChipWidth(ws, lines, gap)) : one
      w = Math.max(w, need)
    }
    return Math.max(minWidth(c), Math.min(Math.round(rem(MAX_CHIP_FIT)), Math.ceil(w) + padX() + 2))
  }
  if (c.render === 'rating') w = Math.max(w, Math.ceil(5 * ((14 * rem(1)) / 14.3) + 4))
  for (const cell of cellsOf(c)) {
    if (c.id === 'name') {
      const text = cell.querySelector('.lname')
      if (text) w = Math.max(w, textWidth(text) + (cell.querySelector('.warn')?.offsetWidth || 0) + (cell.querySelector('.sub-lcount') ? rem(0.56) * spacingScale() : 0))
      continue
    }
    const inner = cell.firstElementChild
    if (!inner) continue
    if (inner.classList.contains('ltext') || inner.classList.contains('fsample')) w = Math.max(w, textWidth(inner))
    else w = Math.max(w, inner.scrollWidth)
  }
  return Math.min(MAX_FIT, Math.max(minWidth(c), Math.ceil(w) + padX() + 2))
}
function fit(list) {
  const single = list.length === 1
  if (single && lay.value.listAutoFit) lay.value.listAutoFit = false
  const next = lay.value.listCols.map((x) => ({ ...x }))
  for (const c of list) {
    const e = next.find((x) => x.id === c.id)
    if (!e) continue
    const w = fitWidth(c)
    e.w = w
    if (lay.value.listAutoFit) wanted[c.id] = w
  }
  lay.value.listCols = next
  if (lay.value.listAutoFit && !single) share()
  saveUi()
}
// auto fit: what each column's content needs, by id; columns get it while the list is wide enough (with leftover room shared across flexible columns) and scale proportionally when narrow
const wanted = {}
function share() {
  if (!props.room || props.room <= 0) return
  const baseMin = Math.ceil(rem(MIN_COL)) + padX()
  const parts = cols.value.map((c) => ({ c, e: entryOf(c), want: wanted[c.id] ?? entryOf(c)?.w ?? c.defW, min: minWidth(c), floor: baseMin, flex: flexWeight(c), chip: isChips(c) })).filter((p) => p.e)
  if (!parts.length) return
  for (const p of parts) {
    if (S.phone && p.flex) p.want = Math.min(p.want, Math.round(rem(PHONE_TEXT)))
    p.min = Math.min(p.min, p.want)
    p.floor = Math.min(p.floor, p.min)
  }
  const room = Math.floor(props.room)
  const widths = parts.map((p) => p.want)
  let over = widths.reduce((n, w) => n + w, 0) - room
  if (over > 0) {
    // chip columns wrap across lines, so shrink them to their pill floor before truncating text; only squeeze past that if the list is still too narrow
    for (const stage of S.phone ? [] : ['chips', 'all']) {
      if (over <= 0) break
      const give = parts.map((p, i) => (stage === 'chips' ? (p.chip ? Math.max(0, widths[i] - p.min) : 0) : Math.max(0, widths[i] - p.floor)))
      const total = give.reduce((n, g) => n + g, 0)
      if (!total) continue
      const f = Math.min(1, over / total)
      for (let i = 0; i < parts.length; i++) {
        if (!give[i]) continue
        const take = Math.min(give[i], Math.ceil(give[i] * f))
        widths[i] -= take
        over -= take
      }
    }
  }
  let spare = room - widths.reduce((n, w) => n + w, 0)
  if (spare > 0) {
    // bring empty or narrow text columns toward their default widths before chip columns and extra-room sharing
    for (const onlyChips of [false, true]) {
      if (spare <= 0) break
      const deficits = parts.map((p, i) => (p.flex > 0 && p.chip === onlyChips ? Math.max(0, p.c.defW - widths[i]) : 0))
      const need = deficits.reduce((n, d) => n + d, 0)
      if (!need) continue
      const f = Math.min(1, spare / need)
      for (let i = 0; i < parts.length; i++) {
        if (!deficits[i]) continue
        const add = Math.floor(deficits[i] * f)
        widths[i] += add
        spare -= add
      }
    }
  }
  if (spare > 0) {
    const spareAt = () => {
      const nameAt = parts.findIndex((p) => p.c.id === 'name')
      if (nameAt >= 0) return nameAt
      const textAt = parts.findIndex((p) => p.flex > 0 && !p.chip)
      if (textAt >= 0) return textAt
      const flexAt = parts.findIndex((p) => p.flex > 0)
      return flexAt >= 0 ? flexAt : 0
    }
    const totalFlex = parts.reduce((n, p) => n + p.flex, 0)
    if (totalFlex > 0) {
      let remSpare = spare
      for (let i = 0; i < parts.length; i++) {
        if (!parts[i].flex) continue
        const add = Math.floor((spare * parts[i].flex) / totalFlex)
        widths[i] += add
        remSpare -= add
      }
      if (remSpare > 0) widths[spareAt()] += remSpare
    } else {
      widths[spareAt()] += spare
    }
  }
  // kept with the next setting saved: they are worked out again for every list
  for (let i = 0; i < parts.length; i++) parts[i].e.w = widths[i]
}
// fit once per result set or newly shown column once initial cells arrive, never while scrolling
let pending = null
let fitTimer = null
function clearPending() {
  pending = null
  clearTimeout(fitTimer)
  fitTimer = null
}
function rowsReady() {
  if (!props.room || props.room <= 0 || S.searchingAnew) return false
  if (!S.results.ids.length) return true
  const rows = visibleRows()
  if (!rows.length) return !!document.querySelector('.sub-lrow')
  const needCells = cols.value.some((c) => c.cell || c.render === 'tags' || c.render === 'colors')
  for (const row of rows) {
    const id = Number(row.dataset.item)
    if (!S.items.has(id) || !row.querySelector('[data-col]')) return false
    if (needCells && !S.cells.has(id)) return false
  }
  return true
}
function runPendingFit() {
  const target = pending
  clearPending()
  if (!target || !lay.value.listAutoFit || !props.room || props.room <= 0) return
  for (const c of cols.value) {
    if (target === 'all' || target.has(c.id)) wanted[c.id] = fitWidth(c)
  }
  share()
}
function tryPendingFit() {
  if (pending && rowsReady()) runPendingFit()
}
function requestFit(target) {
  if (!lay.value.listAutoFit) return
  if (pending === 'all' || target === 'all') pending = 'all'
  else {
    pending ||= new Set()
    for (const id of target) pending.add(id)
  }
  clearTimeout(fitTimer)
  fitTimer = setTimeout(runPendingFit, 300)
  nextTick(tryPendingFit)
}
let roomFrame = 0
watch(() => props.room, () => {
  if (!lay.value.listAutoFit || !props.room || props.room <= 0) return
  if (pending) {
    nextTick(tryPendingFit)
    return
  }
  if (roomFrame) return
  roomFrame = requestAnimationFrame(() => {
    roomFrame = 0
    share()
  })
})
watch(() => S.resultsVer, () => requestFit('all'))
watch(() => [S.itemsVer, S.cellsVer, S.searchingAnew], () => {
  if (pending) nextTick(tryPendingFit)
})
watch(() => lay.value.listAutoFit, (on) => {
  if (on) requestFit('all')
  else clearPending()
}, { immediate: true })
watch(
  () => lay.value.listCols.map((c) => c.id).join('\0'),
  (nextStr, prevStr = '') => {
    const next = nextStr ? nextStr.split('\0') : []
    const prev = prevStr ? prevStr.split('\0') : []
    const live = new Set(next)
    const old = new Set(prev)
    let removed = false
    for (const id of Object.keys(wanted)) {
      if (!live.has(id)) {
        delete wanted[id]
        removed = true
      }
    }
    if (!lay.value.listAutoFit) return
    const added = next.filter((id) => !old.has(id))
    if (added.length) requestFit(added)
    else if (removed) share()
  },
)
watch(() => lay.value.size, () => {
  if (!lay.value.listAutoFit || pending) return
  let changed = false
  for (const c of cols.value) {
    if (c.render === 'thumb' || isChips(c)) {
      wanted[c.id] = fitWidth(c)
      changed = true
    }
  }
  if (changed) share()
})

let resizeOff = null
function resize(e, c) {
  e.stopPropagation()
  resizeOff?.()
  const x0 = e.clientX
  let entry = entryOf(c)
  const w0 = entry.w
  const min = minWidth(c)
  let detached = false
  const move = (ev) => {
    if (!detached && ev.clientX !== x0) {
      // clone before mutating so resizing a column in a folder/smart folder/location creates its own override instead of mutating All
      lay.value.listCols = lay.value.listCols.map((x) => ({ ...x }))
      entry = entryOf(c)
      detached = true
    }
    if (detached) entry.w = Math.max(min, Math.round(w0 + ev.clientX - x0))
  }
  const up = (ev) => {
    resizeOff?.()
    if (ev.clientX !== x0) {
      resized = true
      // the click comes in the same task when it comes at all
      setTimeout(() => (resized = false))
      // manual resizing takes over from auto-fit so widths stay where placed
      if (lay.value.listAutoFit) lay.value.listAutoFit = false
    }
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
onBeforeUnmount(() => {
  resizeOff?.()
  clearPending()
  cancelAnimationFrame(roomFrame)
})
function dragColumn(e, i) {
  const dragged = cols.value[i]
  if (!dragged) return
  beginDrag(e, {
    drop: (t, zone) => {
      const visible = cols.value.map((c) => ({ id: c.id, w: c.w }))
      const [x] = visible.splice(i, 1)
      visible.splice(finalIndex(i, t, zone), 0, x)
      const visibleIds = new Set(visible.map((c) => c.id))
      const hidden = lay.value.listCols.filter((c) => !visibleIds.has(c.id)).map((c) => ({ ...c }))
      lay.value.listCols = [...visible, ...hidden]
      saveUi()
    },
  }, dragged.label, { sort: true, accept: (t) => t.startsWith('lcol:') })
}
const colMainItems = computed(() => every.value.filter((c) => !c.field))
const colGroups = computed(() => {
  const m = new Map()
  for (const c of every.value) {
    if (!c.field) continue
    for (const owner of fieldOwners(c.field)) {
      if (!m.has(owner)) m.set(owner, { id: owner, label: ownerName(owner), icon: ownerIcon(owner), items: [] })
      m.get(owner).items.push(c)
    }
  }
  return [...m.values()]
})
const activeColIds = computed(() => lay.value.listCols.map((c) => c.id))
const menuFor = ref(null)
function headMenu(e, c = null) {
  menuFor.value = c
  const rect = head.value?.getBoundingClientRect()
  if (rect) popX.value = Math.max(0, Math.min(rect.width, Math.round(e.clientX - rect.left)))
  menu.value.show(e)
}
const menuItems = () => {
  const c = menuFor.value
  return [
    { label: c ? t('grid.header.hideColumn', { name: c.label }) : t('grid.header.hide'), icon: 'eye-off', visible: !!c && cols.value.length > 1, command: () => toggle(c) },
    { label: t('grid.header.fit'), icon: 'arrows-horizontal', visible: !!c, command: () => fit([c]) },
    { label: t('grid.header.fitAll'), icon: 'columns-3', command: () => fit(cols.value) },
    { label: t('grid.header.autoFit'), icon: 'wand', checked: !!lay.value.listAutoFit, command: () => { lay.value.listAutoFit = !lay.value.listAutoFit; saveUi() } },
    { separator: true },
    { label: t('grid.header.columns'), icon: 'plus', command: (ev) => pop.value.show(ev, popAt.value) },
  ]
}
</script>

<template>
  <div ref="head" class="list-head" @contextmenu.prevent="headMenu($event)">
    <div class="lh-clip" :style="{ marginRight: scrollbar + Math.round(rem(ROW_END)) + 'px' }">
    <div class="lh-inner" :style="{ width: contentWidth + 'px', transform: `translateX(${-offset}px)`, paddingLeft: pad + 'px', paddingRight: pad + Math.round(rem(ROW_END)) + 'px', '--cell-pad': (cellPad || 0) + 'px' }">
    <div v-for="(c, i) in cols" :key="c.id" class="lh" :class="{ on: sortedNow(c), fixed: !c.sort }" :style="{ width: c.w + 'px' }" :data-col="c.id" :data-drop="'lcol:' + i" @pointerdown="dragColumn($event, i)" @click="clickColumn(c)" @contextmenu.prevent.stop="headMenu($event, c)">
      <span class="ellipsis">{{ c.label }}</span>
      <AppIcon v-if="sortedNow(c)" :name="lay.sort.desc ? 'arrow-down' : 'arrow-up'" :size="13" />
      <span class="edge after" data-drag-skip @pointerdown="resize($event, c)" @click.stop @dblclick.stop="fit([c])" />
    </div>
    </div>
    </div>
    <span ref="popAt" class="lh-anchor" :style="{ left: popX + 'px' }" />
    <button class="icon-btn lh-add" :style="{ right: scrollbar + 2 + 'px' }" v-tooltip.bottom="$t('grid.header.columns')" @click="pop.toggle($event)"><AppIcon name="plus" :size="18" /></button>
    <Popover ref="pop" class="list-pop" @show="colList?.reset()">
      <AppGroupedList ref="colList" class="col-menu" mode="multi" :items="colMainItems" :groups="colGroups" :modelValue="activeColIds" @toggle="toggle" />
    </Popover>
    <AppMenu ref="menu" :model="menuItems" />
  </div>
</template>

<style scoped>
.list-head { position: relative; flex: none; height: round(2.52rem, 1px); overflow: hidden; border-top: 1px solid var(--border); border-bottom: 1px solid var(--border); font-size: 0.92rem; font-weight: 500; color: var(--text-muted); }
.lh-clip { height: 100%; overflow: hidden; }
.lh-inner { display: flex; align-items: center; height: 100%; }
.lh { position: relative; display: flex; align-items: center; gap: calc(0.28rem * var(--g)); flex: none; height: 100%; min-width: 0; box-sizing: border-box; padding: 0 var(--cell-pad); border: 0; background: transparent; color: inherit; font: inherit; cursor: pointer; text-align: left; }
.lh.fixed { cursor: default; }
.lh.on { color: var(--text); font-weight: 500; }
.lh:hover:not(.fixed) { color: var(--text); }
.lh.drop-hover { color: var(--accent); }
/* the handle sits on the column's right edge and resizes that column */
.edge { position: absolute; top: 0.42rem; bottom: 0.42rem; width: round(0.56rem, 1px); cursor: col-resize; }
.edge.after { right: 0; border-right: 1px solid transparent; }
.lh:hover .edge.after { border-right-color: var(--border); }
.lh-anchor { position: absolute; top: 0; bottom: 0; width: 0; pointer-events: none; }
.lh-add { position: absolute; top: 0.28rem; height: round(1.96rem, 1px); min-width: round(1.96rem, 1px); }
.col-menu { width: round(17.5rem, 1px); }
</style>
