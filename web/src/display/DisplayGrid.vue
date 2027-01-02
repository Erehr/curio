<script>
// where the grid was when the viewer replaced it
let kept = null
</script>

<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, reactive } from 'vue'
import Checkbox from 'openvue/checkbox'
import { badgeShown, shownL } from '../layout/arrangement.js'
import { cardLine, titleOf } from './cardInfo.js'
import { filterQuery } from '../filters/query.js'
import { tagTint } from '../tags/tags.js'
import { S } from '../app/state.js'
import { ensureItems, ensureCells, indexOf } from '../library/results.js'
import { selectOnly, toggleSelect, selectRange, clearSelection, loadDetail, selectAll, selectSpan } from '../library/selection.js'
import { openViewer } from '../viewer/session.js'
import { unreadable } from '../library/navigation.js'
import { toast, run } from '../app/notify.js'
import { openItem, pasteClipboard } from '../library/lifecycle.js'
import { saveUi } from '../app/preferences.js'
import { spacingScale } from '../app/appearance.js'
import { startNewFolder, createLocationDir } from '../sidebar/sidebar.js'
import { edit } from '../library/edits.js'
import { GRID_GAP, computeFolderSection, visibleFolderIndices, layoutFor, visibleItems, visibleRange, visibleSections, sectionOfIndex } from '../shared/gridLayout.js'
import { call, errorText } from '../platform/ipc.js'
import { originalUrl, textUrl } from '../platform/fileUrls.js'
import { canReadClipboard } from '../platform/pageFiles.js'
import { KIND_ICON, isDirectSvg, kindOf, thumbOf } from '../formats/index.js'
import { groupTarget } from '../app/drops.js'
import { dragItems } from '../app/itemDrag.js'
import AppIcon from '../shared/AppIcon.vue'
import AppFolderPreview from '../shared/AppFolderPreview.vue'
import { rem, remPx } from '../shared/rem.js'
import ItemMenu from '../library/ItemMenu.vue'
import AppMenu from '../shared/AppMenu.vue'
import { shortcutLabel } from '../app/shortcuts.js'
import DisplayGridListHeader from './DisplayGridListHeader.vue'
import DisplayGridSectionHeader from './DisplayGridSectionHeader.vue'
import HoverPlayer from '../formats/HoverPlayer.vue'
import FontSample from '../formats/FontSample.vue'
import { cardRoom, clampSize, SIZE_MAX, SIZE_MIN } from './cardSize.js'
import { allColumns, activeCardFields, fmtDay, fmtDate, listRowHeight, sortedBy } from './listColumns.js'
import { sectionTitle, coverPic, ensureSubCovers, retryEmptyCovers, renameSubfolder, useSubfolders } from './groupLabels.js'
import { coverShaped, useHoverPlay } from './useHoverPlay.js'
import { useTouch } from './useTouch.js'
import { t } from '../shared/i18n.js'

const lay = computed(() => shownL())
const scroller = ref()
const width = ref(800)
const height = ref(600)
const scrollTop = ref(0)
const menu = ref()
const secMenu = ref()
const subMenu = ref()
const band = ref(null)

const isList = computed(() => lay.value.layout === 'list')
// the extension has a toggle of its own: it ends the name, or stands alone in the line below without one
const shownTitle = (it) => titleOf(it, lay.value)
const cardLines = computed(() => (isList.value || lay.value.layout === 'spectrum' ? [] : activeCardFields(lay.value, S.sidebar.fields, S.contrib.columns)))
const extLine = computed(() => lay.value.showExt && !lay.value.showName && !cardLines.value.some((f) => f.id === 'ext'))
// card fields only reserve space on cards that have a value for them; in Grid and Justified rows every card keeps its row's tallest caption
const CAP_PAD = 0.28
const NAME_H = 1.33
const INFO_H = 1.12
const TAGS_H = 1.68
const capPadPx = computed(() => Math.round(rem(CAP_PAD) * spacingScale()))
const caption = computed(() => {
  const l = lay.value
  if (l.layout === 'list' || l.layout === 'spectrum') return 0
  const h = (l.showName ? Math.round(rem(NAME_H)) : 0) + (extLine.value ? Math.round(rem(INFO_H)) : 0)
  return h ? capPadPx.value + h : 0
})
const cardInfoH = computed(() => (cardLines.value.length ? Math.round(rem(INFO_H)) : 0))
const cardTagsH = computed(() => (cardLines.value.length ? Math.round(rem(TAGS_H)) : 0))

const columns = computed(() => {
  const every = allColumns(S.sidebar.fields, S.contrib.columns)
  return lay.value.listCols.map((c) => ({ ...every.find((x) => x.id === c.id), w: c.w })).filter((c) => c.id)
})
const rowH = computed(() => listRowHeight(lay.value.size))
const hasNameCol = computed(() => columns.value.some((c) => c.id === 'name'))
const subTitleColId = computed(() => (hasNameCol.value ? 'name' : (columns.value.find((c) => c.render !== 'thumb') || columns.value[0])?.id))
const brightCol = (c) => c.id === 'field:title' || sortedBy(lay.value.sort, c)
// columns that don't fit scroll sideways rather than squeezing them; outer listPad and cellPad match the filter bar and its chips
const CELL_PAD = 0.49
const ROW_END = 2.38
const cellPad = computed(() => Math.round(rem(CELL_PAD) * spacingScale()))
const rowEndPx = computed(() => Math.ceil(rem(ROW_END)))
const listPad = computed(() => Math.round(rem(1) * spacingScale()))
const gridPad = computed(() => (isList.value ? 0 : listPad.value))
const listContentW = computed(() => {
  const cols = columns.value.reduce((n, c) => n + c.w, 0)
  return Math.max(width.value, listPad.value * 2 + cols + rowEndPx.value)
})
// the width the columns have before the list scrolls sideways, which auto fit shares out
const columnRoom = computed(() => width.value - listPad.value * 2 - rowEndPx.value)
const scrollLeft = ref(0)
const contentW = computed(() => Math.max(80, isList.value ? listContentW.value : width.value - listPad.value * 2))
const gapPx = computed(() => Math.round(GRID_GAP * spacingScale()))
const headH = computed(() => Math.round(rem(2.38)))
const secGap = computed(() => Math.round(rem(1.12) * spacingScale()))
const collapsedGap = computed(() => Math.round(rem(0.28) * spacingScale()))

// ---------------------------------------------------------------- subfolders (Curio folders and Location directories)
const { subs, hasSubs, isPicked, clearPickedSubs, clickSub, goSub, openSub, openSubMenu, removeSub, subMenuItems, subCount } = useSubfolders(lay, subMenu)
const subCapH = computed(() => Math.round(rem(0.28) * spacingScale()) + Math.round(rem(1.33)) + Math.round(rem(1.12)) + Math.round(rem(0.21)))
const subLayout = computed(() => computeFolderSection(lay.value.layout, subs.value.length, contentW.value, lay.value.size, gapPx.value, rowH.value, subCapH.value, headH.value, !!lay.value.subfoldersClosed, secGap.value))
const folderPreview = computed(() => S.ui.folderPreview || 'cover')
const subStackPad = computed(() => (folderPreview.value === 'cover' && subLayout.value.faceH >= 56 ? Math.round(Math.min(8, Math.max(4, subLayout.value.faceH * 0.05))) : 0))
const subIconSize = computed(() => Math.min(48, Math.max(20, Math.round((subLayout.value.w[0] || lay.value.size) / 4))))
const subListIcon = computed(() => Math.min(28, Math.max(18, Math.round(rowH.value * 0.55))))
const itemsTop = computed(() => gridPad.value + (hasSubs.value ? subLayout.value.height : 0))
watch(() => S.status.thumbs, (n, was) => n === 0 && was > 0 && retryEmptyCovers())
function toggleSubsOpen() {
  lay.value.subfoldersClosed = !lay.value.subfoldersClosed
  saveUi()
}
function subStyle(i) {
  const F = subLayout.value
  return { left: F.x[i] + gridPad.value + 'px', top: F.y[i] + gridPad.value + 'px', width: F.w[i] + 'px', height: F.h[i] + 'px' }
}
function subCellText(c, sub) {
  if (c.id === 'kind') return sub.kind === 'tagGroup' ? t('grid.subgroups.kind') : t('grid.subfolders.kind')
  if (c.id === 'added' && sub.createdAt) return fmtDay(sub.createdAt)
  if (c.id === 'created' && sub.createdAt) return fmtDate(sub.createdAt)
  return ''
}

// ---------------------------------------------------------------- item sections (Group by + Contents below Subfolders)
const collapsedGroups = reactive(new Set())
// as text, so they open again only in another view: each reading makes an array of its own
watch(
  () => JSON.stringify([S.resultsScope?.kind, S.resultsScope?.id, S.resultsScope?.path, S.resultsScope?.ids?.join(), lay.value.layout, lay.value.group?.key, lay.value.group?.field, lay.value.group?.desc]),
  () => collapsedGroups.clear(),
)
const itemGroups = computed(() => {
  void S.resultsVer
  if (S.results.groups) {
    if (S.results.groups.length) return S.results.groups
    return hasSubs.value ? [{ key: '__contents__', kind: 'contents', val: '', start: 0, count: 0 }] : null
  }
  return hasSubs.value ? [{ key: '__contents__', kind: 'contents', val: '', start: 0, count: S.results.ids.length }] : null
})
function toggleGroup(key) {
  if (collapsedGroups.has(key)) collapsedGroups.delete(key)
  else collapsedGroups.add(key)
}
function collapseAllGroups() {
  for (const s of layoutRef.value?.sections || []) collapsedGroups.add(s.key)
}
function expandAllGroups() {
  collapsedGroups.clear()
}
const secMenuTarget = ref(null)
function openSecMenu(e, sec) {
  secMenuTarget.value = sec
  secMenu.value.show(e)
}
function secMenuItems() {
  const sec = secMenuTarget.value
  if (!sec) return []
  const multi = (layoutRef.value?.sections?.length || 0) > 1
  return [
    { label: t('grid.groups.selectGroup'), icon: 'select-all', disabled: !sec.count, command: () => selectSpan(sec.start, sec.count) },
    { label: sec.collapsed ? t('grid.groups.expand') : t('grid.groups.collapse'), icon: sec.collapsed ? 'chevron-down' : 'chevron-right', command: () => toggleGroup(sec.key) },
    { separator: true, visible: multi },
    { label: t('grid.groups.collapseAll'), icon: 'chevrons-up', visible: multi, command: collapseAllGroups },
    { label: t('grid.groups.expandAll'), icon: 'chevrons-down', visible: multi && collapsedGroups.size > 0, command: expandAllGroups },
  ]
}

// computed, not set by a watcher: whatever reads it after the results change gets the layout of those results, never the one before
const layoutRef = computed(() => {
  void S.resultsVer
  void collapsedGroups.size
  const l = lay.value
  const size = l.layout === 'list' ? listRowHeight(l.size) / 0.22 : l.layout === 'justified' ? l.size * 0.9 : l.size
  const secOpts = itemGroups.value ? { groups: itemGroups.value, collapsed: collapsedGroups, headerH: headH.value, sectionGap: secGap.value, collapsedGap: collapsedGap.value } : null
  return layoutFor(S.results, l.layout, contentW.value, size, gapPx.value, caption.value, cardInfoH.value, cardTagsH.value, capPadPx.value, secOpts)
})

// Every picture is a request of its own that costs about half a millisecond whatever its size, one at a time.
// A list dragged past faster than pictures arrive asks for none, or thousands would queue ahead of those for where it stops.
// fast: a screenful passes in less than this, so a picture asked for now would arrive for a cell already gone
const SCREEN_MS = 60
// speed is taken over the ticks of this long, at least SPEED_MIN_MS apart: frames come unevenly, and one alone says little
const SPEED_MS = 100
const SPEED_MIN_MS = 24
// a tick with none before it is a jump when it leaves this much of the view behind
const JUMP = 0.6
// a tick that moves less than this much of the view is the list coming to rest, however fast it was
const REST = 0.05
// cells kept ready outside the view: this much behind, and the way the list is going what it covers in LEAD_MS, between one screenful and LEAD_MAX
const READY = 400
const LEAD_MS = 250
const LEAD_MAX = 1.5
// in screenfuls, by halves, so the band doesn't change with every frame
const lead = ref(1)
const FLIGHT_GAP_MS = 100
const LAND_MS = 50
const SPARE_MS = 120
const flying = ref(false)
// pictures of the cells kept ready outside the view: held back after a leap until those in view have had their turn
const spare = ref(true)
let trail = []
let goingDown = true
let lastLeap = 0
let landTimer = 0
function moved(y, dy) {
  const now = performance.now()
  while (trail.length && now - trail[0][0] > SPEED_MS) trail.shift()
  const from = trail[0]
  trail.push([now, y])
  if (y !== scrollTop.value) goingDown = y > scrollTop.value
  // no height while the window is minimized or another pane takes all the room: a lead of NaN screens would show every item
  if (!height.value) return
  const speed = from && now > from[0] ? Math.abs(y - from[1]) / (now - from[0]) : 0
  const leap = from && now - from[0] >= SPEED_MIN_MS ? dy > height.value * REST && Math.abs(y - from[1]) / (now - from[0]) > height.value / SCREEN_MS : dy > height.value * JUMP
  lead.value = leap ? 1 : Math.min(LEAD_MAX, Math.max(1, Math.round((speed * LEAD_MS * 2) / height.value) / 2))
  // one leap is a jump, shown at once; a second right after it is a drag
  flying.value = leap && now - lastLeap < FLIGHT_GAP_MS
  if (!leap) return
  lastLeap = now
  spare.value = false
  clearTimeout(landTimer)
  landTimer = setTimeout(() => {
    flying.value = false
    landTimer = setTimeout(() => (spare.value = true), SPARE_MS)
  }, LAND_MS)
}

const visibleSubs = computed(() => {
  const F = subLayout.value
  if (!F.count || F.collapsed) return []
  const y0 = scrollTop.value - gridPad.value
  const y1 = y0 + height.value
  const idxs = visibleFolderIndices(F, y0 - READY, y1 + READY)
  const out = idxs.map((i) => ({ i, sub: subs.value[i] })).filter((x) => x.sub)
  if (!flying.value && out.length && folderPreview.value !== 'icon') ensureSubCovers(out.map((x) => x.sub))
  return out
})

const visibleSecHeaders = computed(() => {
  const L0 = layoutRef.value
  if (!L0?.sections?.length) return []
  const y0 = scrollTop.value - itemsTop.value
  return visibleSections(L0, y0 - READY, y0 + height.value + READY)
})

// cells whose pictures were asked for keep them while they stay on show
let pictured = new Set()
const visible = computed(() => {
  void S.itemsVer
  const L0 = layoutRef.value
  const y0 = scrollTop.value - itemsTop.value
  const y1 = y0 + height.value
  const ahead = Math.max(READY, height.value * lead.value)
  const cells = visibleItems(L0, y0 - (goingDown ? READY : ahead), y1 + (goingDown ? ahead : READY))
  const fly = flying.value
  const all = spare.value
  if (!fly) ensureItems(cells.map((c) => c.id), cells.map((c) => c.i))
  const next = new Set()
  const sectioned = !!L0.sections
  for (const c of cells) {
    c.item = S.items.get(c.id)
    c.pic = pictured.has(c.id) || (!fly && (all || (L0.y[c.i] < y1 && L0.y[c.i] + L0.h[c.i] > y0)))
    c.odd = sectioned ? ((c.i - (sectionOfIndex(L0, c.i)?.start || 0)) & 1) === 1 : (c.i & 1) === 1
    if (c.pic) next.add(c.id)
  }
  pictured = next
  return cells
})

// ---------------------------------------------------------------- list view columns and card fields
const needCells = computed(() => {
  const list = isList.value ? columns.value : cardLines.value
  return list.some((c) => (isList.value || c.id !== 'note') && (c.cell || c.render === 'tags' || c.render === 'colors'))
})
const rowCells = (id) => {
  void S.cellsVer
  return S.cells.get(id)
}
watch(visible, (v) => {
  if (needCells.value && !flying.value) ensureCells(v.map((x) => x.id))
})
watch(needCells, (on) => {
  if (on) ensureCells(visible.value.map((x) => x.id))
})
const cellText = (c, v) => (c.value ? c.value(v.item) : c.cell ? c.cell(rowCells(v.id)) : '')
const cardText = (c, v) => cardLine(c, v.item, rowCells(v.id))
// a row's tags: as many lines as the row has room for, the ones left over counted in a last chip that names them on hover
const TAG_LINE = 1.75
const TAG_PAD = 1.26
const MORE_W = 2.8
const tagWidths = new Map()
let tagCtx = null
let tagRem = 0
function tagWidth(name) {
  if (tagRem !== remPx.value) {
    tagRem = remPx.value
    tagWidths.clear()
    tagCtx = null
  }
  let w = tagWidths.get(name)
  if (w == null) {
    if (!tagCtx) {
      tagCtx = document.createElement('canvas').getContext('2d')
      const cs = getComputedStyle(document.body)
      tagCtx.font = `${parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.85}px ${cs.fontFamily}`
    }
    w = Math.ceil(tagCtx.measureText(name).width + rem(TAG_PAD))
    tagWidths.set(name, w)
  }
  return w
}
function fitPills(items, labelOf, width, lines = Math.max(1, Math.floor((rowH.value - rem(0.56)) / rem(TAG_LINE)))) {
  const gap = rem(0.28) * spacingScale()
  const shown = []
  let line = 1
  let x = 0
  for (const item of items) {
    const w = Math.min(tagWidth(labelOf(item)), width)
    if (x && x + w > width) {
      if (line === lines) break
      line++
      x = 0
    }
    shown.push(item)
    x += w + gap
  }
  if (shown.length === items.length) return { shown, rest: [] }
  // room on the last line for the count
  while (shown.length && x + rem(MORE_W) > width) x -= tagWidth(labelOf(shown.pop())) + gap
  return { shown, rest: items.slice(shown.length) }
}
const rowTags = (id, width, lines) => fitPills(rowCells(id)?.tags || [], (t) => t.name, width, lines)
const rowChips = (c, id, width, lines) => fitPills(c.chips?.(rowCells(id)) || [], (s) => s, width, lines)
const scrollbarW = computed(() => (scroller.value ? scroller.value.offsetWidth - width.value : 0))

// ---------------------------------------------------------------- Ctrl + wheel changes the thumbnail size
const ZOOM_STEP = 0.0012
watch([contentW, gapPx], ([width, gap]) => Object.assign(cardRoom, { width, gap }), { immediate: true })
const cardSize = () => clampSize(lay.value.size, lay.value.layout)
function resize(px) {
  lay.value.size = clampSize(px, lay.value.layout)
  saveUi()
}
function wheel(e) {
  if (!e.ctrlKey) return
  e.preventDefault()
  resize(cardSize() * (1 - e.deltaY * ZOOM_STEP))
}
const touch = useTouch({ scroller, layout: () => layoutRef.value, size: cardSize, resize })

const selSet = computed(() => new Set(S.selected))

let raf = 0
function onScroll() {
  if (raf) return
  raf = requestAnimationFrame(() => {
    raf = 0
    const y = scroller.value?.scrollTop || 0
    moved(y, Math.abs(y - scrollTop.value))
    scrollTop.value = y
    scrollLeft.value = scroller.value?.scrollLeft || 0
  })
}
// a new thumbnail size keeps the view where it was: the focused item when it is in sight, else the one nearest the middle, stays at the same height on screen
function anchorOf(L0, top0, sc) {
  const view = sc.clientHeight
  if (!view) return null
  const shownAt = (i) => (L0.y[i] != null && L0.h[i] > 0 ? L0.y[i] + top0 + L0.h[i] / 2 - sc.scrollTop : null)
  // the focus outlives a cleared selection, and then it is no longer what the person is looking at
  const f = S.focus != null && selSet.value.has(S.results.ids[S.focus]) ? S.focus : null
  const fy = f != null ? shownAt(f) : null
  if (fy != null && fy >= 0 && fy <= view) return { i: f, at: fy / view, focused: true }
  const lo = sc.scrollTop - top0
  let best = null
  let dist = Infinity
  for (const i of visibleRange(L0, lo, lo + view)) {
    const y = shownAt(i)
    if (y == null) continue
    const d = Math.abs(y - view / 2)
    if (d < dist) [best, dist] = [i, d]
  }
  if (best == null) {
    for (let i = 0; i < L0.y.length; i++) {
      const y = shownAt(i)
      if (y == null) continue
      const d = Math.abs(y - view / 2)
      if (d < dist) [best, dist] = [i, d]
    }
  }
  return best == null ? null : { i: best, at: shownAt(best) / view }
}
// one anchor for a run of steps (the wheel turned, the slider dragged), which otherwise drifts from one item to the next
const ANCHOR_HOLD_MS = 600
let held = null
watch(
  () => [layoutRef.value, itemsTop.value, lay.value.size, lay.value.layout],
  async ([L1, top1, size1, layout1], [L0, top0, size0, layout0]) => {
    const sc = scroller.value
    if (!sc || size1 === size0 || layout1 !== layout0 || !L0?.y || !L1?.y) return
    const now = performance.now()
    const a = held && now < held.until ? held : anchorOf(L0, top0, sc)
    held = a && { ...a, until: now + ANCHOR_HOLD_MS }
    // at the top of the list it stays at the top, unless the focused item would leave the view
    if (!a || L1.y[a.i] == null || (sc.scrollTop <= 0 && !a.focused)) return
    await nextTick()
    sc.scrollTop = L1.y[a.i] + top1 + L1.h[a.i] / 2 - a.at * sc.clientHeight
  },
)
async function ensureExpanded(i) {
  const sec = sectionOfIndex(layoutRef.value, i)
  if (sec?.collapsed) {
    collapsedGroups.delete(sec.key)
    await nextTick()
  }
}
let ro
function measure() {
  if (!scroller.value) return
  width.value = scroller.value.clientWidth
  height.value = scroller.value.clientHeight
}
onMounted(async () => {
  // under an item opened on a phone, which takes the room of the Library's icons too, the cards stay as they were
  ro = new ResizeObserver(() => (S.phone && S.viewer) || measure())
  const sc = scroller.value
  if (sc) ro.observe(sc)
  // back from the viewer: the same place in the same list, or the last item viewed in the middle when it has scrolled out of sight
  const back = kept
  kept = null
  const fresh = S.scrollTo
  S.scrollTo = null
  if (fresh?.id) return land(fresh)
  if (!sc || fresh != null || !back || back.scope !== S.scope) return
  width.value = sc.clientWidth
  height.value = sc.clientHeight
  await nextTick()
  sc.scrollTop = back.top
  sc.scrollLeft = back.left
  const i = S.focus
  if (i == null || !back.viewer) return
  await ensureExpanded(i)
  const L0 = layoutRef.value
  if (!L0 || L0.y[i] == null || L0.h[i] <= 0) return
  const y0 = L0.y[i] + itemsTop.value
  if (y0 < sc.scrollTop || y0 + L0.h[i] > sc.scrollTop + sc.clientHeight) sc.scrollTop = y0 + L0.h[i] / 2 - sc.clientHeight / 2
})
onBeforeUnmount(() => {
  bandOff?.()
  cancelAnimationFrame(raf)
  ro?.disconnect()
  clearTimeout(landTimer)
  kept = scroller.value ? { scope: S.scope, viewer: !!S.viewer, top: scroller.value.scrollTop, left: scroller.value.scrollLeft } : null
})
// an item shown in its folder: in the middle, once the cards are laid out
watch(() => [S.revealAt, layoutRef.value], async ([i]) => {
  if (i == null) return
  S.revealAt = null
  await ensureExpanded(i)
  await nextTick()
  const L0 = layoutRef.value
  const sc = scroller.value
  if (sc && L0 && L0.y[i] != null && L0.h[i] > 0) sc.scrollTop = L0.y[i] + itemsTop.value + L0.h[i] / 2 - sc.clientHeight / 2
})
watch(() => S.viewer, async (v, was) => {
  if (!v && was && S.focus != null) {
    const i = S.focus
    if (S.phone) {
      await nextTick()
      measure()
    }
    await ensureExpanded(i)
    const L0 = layoutRef.value
    const sc = scroller.value
    if (!sc || !L0 || L0.y[i] == null || L0.h[i] <= 0) return
    const y0 = L0.y[i] + itemsTop.value
    if (y0 < sc.scrollTop || y0 + L0.h[i] > sc.scrollTop + sc.clientHeight) sc.scrollTop = y0 + L0.h[i] / 2 - sc.clientHeight / 2
  }
})
/** Back where a view was left: its item at the same height, or as far down if it is gone. */
async function land({ id, i, y, top = 0 }) {
  await nextTick()
  const sc = scroller.value
  if (!sc) return
  if (width.value !== sc.clientWidth) {
    measure()
    await nextTick()
  }
  const at = S.results.ids[i] === id ? i : indexOf(id)
  const L0 = layoutRef.value
  if (at != null && y == null) S.revealAt = at
  else sc.scrollTop = at != null && L0?.h[at] > 0 ? L0.y[at] + itemsTop.value - y : top
  scrollTop.value = sc.scrollTop
}
watch(
  () => S.scrollTo,
  (v) => {
    if (v == null) return
    if (v.id) land(v)
    else if (scroller.value) {
      scroller.value.scrollTop = v
      scrollTop.value = scroller.value.scrollTop
    }
    S.scrollTo = null
  },
)
// the scroller comes and goes with the empty state
watch(scroller, (a, oa) => {
  if (!ro) return
  if (oa && oa !== a) ro.unobserve(oa)
  if (a) {
    ro.observe(a)
    width.value = a.clientWidth
    height.value = a.clientHeight
  }
}, { flush: 'post' })

async function reveal(i) {
  if (i == null) return
  await ensureExpanded(i)
  const L0 = layoutRef.value
  if (!L0 || L0.y[i] == null || L0.h[i] <= 0) return
  const y0 = L0.y[i] + itemsTop.value
  const bottom = y0 + L0.h[i]
  const sc = scroller.value
  if (!sc) return
  if (y0 < sc.scrollTop) sc.scrollTop = y0 - 8
  else if (bottom > sc.scrollTop + sc.clientHeight) sc.scrollTop = bottom - sc.clientHeight + 8
}
defineExpose({
  layout: () => layoutRef.value,
  reveal,
  pageDown: (d) => {
    if (scroller.value) scroller.value.scrollTop += d * scroller.value.clientHeight * 0.9
  },
})

function cellStyle(i) {
  const L0 = layoutRef.value
  return { left: L0.x[i] + gridPad.value + 'px', top: L0.y[i] + itemsTop.value + 'px', width: L0.w[i] + 'px', height: L0.h[i] + 'px' }
}

// a double-click must begin on the same item, so a click carried over from a replaced view (such as opening a folder) only selects
let firstClickId = null
watch(() => S.scope, () => { firstClickId = null })
function click(e, i, id) {
  if (e.detail === 1) firstClickId = id
  S.sideFocus = false
  if (touch.byTouch()) touch.tap(i, id)
  else if (e.ctrlKey || e.metaKey) toggleSelect(id, i)
  else if (e.shiftKey) selectRange(i, layoutRef.value)
  else selectOnly(id, i)
}
function dbl(e, i, id) {
  if (touch.byTouch()) return
  if (e.detail >= 2 && firstClickId !== id) return
  firstClickId = null
  selectOnly(id, i)
  if (S.ui.doubleClick === 'app' && S.can.outside) openItem(id, 'open')
  else openViewer(i, id)
}
function down(e, i, id) {
  if (e.button !== 0) return
  // Shift+drag starts rubber-band selection over items (needed in full-width list view and convenient in all views); a Shift+click without moving still runs selectRange in `click`.
  if (e.shiftKey) {
    e.stopPropagation()
    startBand(e, true)
    return
  }
  const pressed = e.currentTarget.querySelector.bind(e.currentTarget)
  dragItems(e, () => (selSet.value.has(id) ? [...S.selected] : [id]), {
    // the picture in every view; a list without its preview column has only the name
    lift: (isList.value ? pressed('.lpic > img') || pressed('.lpic') || pressed('.lmain') : pressed('.img')) || undefined,
    fill: isList.value && !!pressed('.lpic'),
    onStart: () => {
      if (!selSet.value.has(id)) selectOnly(id, i)
      stopHover()
    },
  })
}
function ctx(e, i, id) {
  if (touch.byTouch()) return touch.hold(i, id)
  if (!selSet.value.has(id)) selectOnly(id, i)
  menu.value.show(e)
}
// the empty space between items: what the folder or view in front of you can do
const bgMenu = ref()
function bgItems() {
  const sc = (id) => shortcutLabel(S.ui.keys, id)
  const folder = S.scope.kind === 'folder' ? S.sidebar.folders.find((f) => f.id === S.scope.id) : null
  const fullLoc = (S.scope.kind === 'root' || S.scope.kind === 'rootdir') && S.sidebar.roots.find((r) => r.id === S.scope.id)?.access === 'organize'
  const folderSubs = folder ? S.sidebar.folders.filter((f) => f.parent_id === folder.id).length : 0
  const anySubs = subs.value.length > 0
  const multiGroups = (layoutRef.value?.sections?.length || 0) > 1
  const l = lay.value
  if (S.scope.kind === 'trash') {
    return [
      { label: t('grid.menu.selectAll'), icon: 'select-all', shortcut: sc('item.selectAll'), visible: S.results.ids.length > 0, command: selectAll },
      { separator: true },
      { label: t('grid.menu.emptyTrash'), icon: 'trash-x', danger: true, visible: S.results.ids.length > 0, command: edit.emptyTrash },
    ]
  }
  return [
    { label: folder ? t('grid.menu.pasteInto') : t('grid.menu.paste'), icon: 'clipboard', shortcut: sc('item.paste'), visible: S.can.files || canReadClipboard, command: pasteClipboard },
    { label: t('grid.menu.selectAll'), icon: 'select-all', shortcut: sc('item.selectAll'), visible: S.results.ids.length > 0, command: selectAll },
    { separator: true },
    { label: t('grid.menu.newSubfolder'), icon: 'folder-down', visible: !!folder, command: () => startNewFolder(folder.id) },
    { label: t('grid.menu.newFolder'), icon: 'folder-plus', visible: !folder, command: () => (fullLoc ? createLocationDir(S.scope.id, S.scope.kind === 'rootdir' ? S.scope.path || '' : '') : startNewFolder()) },
    { label: S.scope.kind === 'tagGroup' ? t('grid.subgroups.include') : t('grid.menu.subfolders'), icon: 'folders', visible: anySubs, checked: !!l.subfolders, command: () => { l.subfolders = !l.subfolders; saveUi() } },
    {
      label: t('grid.menu.sortSubfolders'), icon: 'arrows-sort', visible: folderSubs > 0,
      items: [
        { label: t('grid.menu.titleAz'), icon: 'sort-ascending-letters', command: () => edit.folder('sort', { parent: folder.id, value: 'asc' }) },
        { label: t('grid.menu.titleZa'), icon: 'sort-descending-letters', command: () => edit.folder('sort', { parent: folder.id, value: 'desc' }) },
      ],
    },
    { separator: true, visible: multiGroups },
    { label: t('grid.groups.collapseAll'), icon: 'chevrons-up', visible: multiGroups, command: collapseAllGroups },
    { label: t('grid.groups.expandAll'), icon: 'chevrons-down', visible: multiGroups && collapsedGroups.size > 0, command: expandAllGroups },
  ]
}
function bgContext(e) {
  if (e.target.closest('[data-item], [data-sub], .sec-head')) return
  e.preventDefault()
  bgMenu.value.show(e)
}

// the middle button held scrolls as a browser's does, faster the further the pointer goes from where it went down; let go without moving, it is a middle click on the item there
const SCROLL_DEAD = 8
const SCROLL_SPEED = 0.01
function middleScroll(e) {
  const el = scroller.value
  const hit = e.target.closest('[data-item]')
  const rawId = hit ? Number(hit.dataset.item) : NaN
  const id = Number.isInteger(rawId) ? rawId : null
  const x0 = e.clientX
  const y0 = e.clientY
  let dx = 0
  let dy = 0
  let moved = false
  let frame = 0
  let last = 0
  const speed = (d, dt) => Math.sign(d) * Math.max(0, Math.abs(d) - SCROLL_DEAD) * SCROLL_SPEED * dt
  const step = (now) => {
    // the view was left while scrolling: a removed element hears no end of it
    if (!el.isConnected) return
    const dt = Math.min(now - last, 50)
    last = now
    el.scrollLeft += speed(dx, dt)
    el.scrollTop += speed(dy, dt)
    frame = requestAnimationFrame(step)
  }
  const move = (ev) => {
    dx = ev.clientX - x0
    dy = ev.clientY - y0
    if (moved || Math.abs(dx) + Math.abs(dy) < 5) return
    moved = true
    stopHover()
    el.style.cursor = 'all-scroll'
    last = performance.now()
    frame = requestAnimationFrame(step)
  }
  const end = (ev) => {
    if (ev.type === 'pointerup' && ev.button !== 1) return
    el.removeEventListener('pointermove', move)
    el.removeEventListener('pointerup', end)
    el.removeEventListener('lostpointercapture', end)
    cancelAnimationFrame(frame)
    el.style.cursor = ''
    if (moved || ev.type !== 'pointerup' || id == null) return
    if (S.ui.middleClick === 'window') unreadable(id) || call('open_item_window', { ids: [id] }).catch((err) => toast(errorText(err), 'error'))
    else if (S.ui.middleClick === 'app' && S.can.outside) openItem(id, 'open')
  }
  el.setPointerCapture(e.pointerId)
  el.addEventListener('pointermove', move)
  el.addEventListener('pointerup', end)
  el.addEventListener('lostpointercapture', end)
}

// Animated GIF, WebP and PNG play while the pointer is on them (Alt holds them still), or all the
// time with Settings → Controls; the thumbnail stays the first frame so scrolling stays light.
// Videos and songs get a small player while the pointer is on them.
const { hoverId, playing, hoverPlayable, hoverMounted, started, enter: hoverIn, leave, stop: stopHover, hoverItem } = useHoverPlay({ text: true })
const enter = (e, it) => touch.byTouch() || hoverIn(e, it)
// files grouped into an item: what kind of group, or how many
const partBadge = (it) => (it.part_role === 'motion' ? 'LIVE' : it.part_role === 'raw' || it.part_role === 'jpeg' ? 'RAW+JPG' : `+${it.parts}`)
// a picture that fails to load is asked for again a few times, then gives way to the file type's icon
const RELOAD_MS = [400, 2000, 8000]
const unloadable = reactive(new Set())
const failures = new Map()
function loadFailed(src) {
  const n = failures.get(src) || 0
  failures.set(src, n + 1)
  unloadable.add(src)
  if (n < RELOAD_MS.length) setTimeout(() => unloadable.delete(src), RELOAD_MS[n])
}
const shown = (src) => (src && !unloadable.has(src) ? src : null)
// Grid's tiles have one shape for all, which everything fills
const playsWhole = (it) => lay.value.layout !== 'grid' && coverShaped(it)
const cellSrc = (it) => shown(playing(it) ? originalUrl(it.id, it.thumb_ver ?? 0) : thumb(it))
// a list row's picture plays only from the middle of the Size slider up, where it is big enough to show anything
const listPlays = computed(() => lay.value.size >= (SIZE_MIN + SIZE_MAX) / 2)
const listSrc = (it) => (listPlays.value ? cellSrc(it) : shown(thumb(it)))
function listEnter(e, it) {
  if (listPlays.value) enter(e, it)
}
const bgClass = computed(() => 'bg-' + (lay.value.thumbBg || 'auto'))

// rubber-band selection on the empty background, or over items while holding Shift
let bandOff = null
/** Whether a press on the list landed on a scrollbar of the system's, which takes room of its own at its edges. */
function onScrollbar(e) {
  const el = scroller.value
  if (e.currentTarget !== el) return false
  const r = el.getBoundingClientRect()
  return e.clientX >= r.left + el.clientLeft + el.clientWidth || e.clientY >= r.top + el.clientTop + el.clientHeight
}
function bgDown(e) {
  if (e.button === 1 && e.currentTarget === scroller.value) return middleScroll(e)
  if (e.button !== 0 || e.pointerType === 'touch' || e.target !== e.currentTarget || onScrollbar(e)) return
  startBand(e, false)
}
function startBand(e, onItem) {
  if (onItem) e.preventDefault()
  bandOff?.()
  firstClickId = null
  if (!e.ctrlKey && !e.metaKey && !e.shiftKey) clearPickedSubs()
  const rect = scroller.value.getBoundingClientRect()
  const x0 = e.clientX - rect.left + scroller.value.scrollLeft
  const y0 = e.clientY - rect.top + scroller.value.scrollTop
  const additive = e.ctrlKey || e.metaKey || e.shiftKey
  const base = additive ? [...S.selected] : []
  let moved = false
  const move = (ev) => {
    const x1 = ev.clientX - rect.left + scroller.value.scrollLeft
    const y1 = ev.clientY - rect.top + scroller.value.scrollTop
    if (!moved && Math.abs(x1 - x0) + Math.abs(y1 - y0) < 5) return
    if (!moved) stopHover()
    moved = true
    const b = { x: Math.min(x0, x1), y: Math.min(y0, y1), w: Math.abs(x1 - x0), h: Math.abs(y1 - y0) }
    band.value = b
    const L0 = layoutRef.value
    const hits = visibleRange(L0, b.y - itemsTop.value, b.y + b.h - itemsTop.value).filter((i) => {
      const x = L0.x[i] + gridPad.value
      const y = L0.y[i] + itemsTop.value
      return x < b.x + b.w && x + L0.w[i] > b.x && y < b.y + b.h && y + L0.h[i] > b.y
    })
    const set = new Set(base)
    for (const i of hits) set.add(L0.ids[i])
    S.selected = [...set]
  }
  const up = () => {
    bandOff?.()
    band.value = null
    if (moved && onItem) {
      const swallow = (ev) => ev.stopPropagation()
      window.addEventListener('click', swallow, { capture: true, once: true })
      setTimeout(() => window.removeEventListener('click', swallow, { capture: true }), 0)
    }
    if (!moved && !additive && !onItem) clearSelection()
    else if (moved) loadDetail()
  }
  bandOff = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    bandOff = null
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}

// a text card shows the start of the file while the pointer is on it; a saved page's start is its message headers
const snippets = new Map()
const snippetVer = ref(0)
function snippet(it) {
  if (kindOf(it) !== 'text' || it.ext === 'mhtml' || it.ext === 'mht') return null
  void snippetVer.value
  const url = textUrl(it.id, it.thumb_ver ?? 0, true)
  if (!snippets.has(url)) {
    snippets.set(url, '')
    fetch(url)
      .then((r) => (r.ok ? r.text() : Promise.reject(r)))
      .then((t) => {
        snippets.set(url, t.slice(0, 1500))
        if (snippets.size > 3000) snippets.delete(snippets.keys().next().value)
        snippetVer.value++
      })
      .catch(() => snippets.delete(url))
  }
  return snippets.get(url)
}
const thumb = (it) => thumbOf(it, lay.value.thumbBg)
</script>

<template>
  <div class="grid-wrap" :class="[bgClass, { gray: lay.grayscale, pixelated: S.ui.pixelated }]">
    <AppMenu ref="bgMenu" :model="bgItems" />
    <AppMenu ref="secMenu" :model="secMenuItems" />
    <AppMenu ref="subMenu" :model="subMenuItems" searchable />
    <!-- asked again after a change in the library (thumbnails being made), the empty view stays rather than blinking -->
    <div v-if="!S.results.ids.length && !S.searchingAnew && !hasSubs" class="empty" @contextmenu="bgContext">
      <AppIcon :name="S.scope.kind === 'trash' ? 'trash' : S.search ? 'search-off' : 'photo-off'" :size="64" class="faint" />
      <div class="muted">{{ S.scope.kind === 'trash' ? $t('grid.empty.trash') : S.search || S.queryError || filterQuery() ? $t('grid.empty.noMatches') : $t('grid.empty.nothing') }}</div>
      <div v-if="S.queryError" class="danger small">{{ S.queryError }}</div>
    </div>

    <template v-else>
      <DisplayGridListHeader v-if="isList" :pad="listPad" :cell-pad="cellPad" :scrollbar="scrollbarW" :content-width="listContentW" :room="columnRoom" :offset="scrollLeft" />
      <div ref="scroller" class="scroller" :class="{ sideways: isList }" @scroll="onScroll" @touchstart="touch.start" @pointerdown="bgDown" @mousedown.middle.prevent @wheel="wheel" @contextmenu="bgContext">
        <div class="inner" :style="{ height: (layoutRef?.height || 0) + itemsTop + gridPad + 'px', width: isList ? listContentW + 'px' : undefined, '--list-pad': listPad + 'px', '--cell-pad': cellPad + 'px' }" @pointerdown="bgDown">
          <template v-if="hasSubs">
            <DisplayGridSectionHeader
              :title="S.resultsScope?.kind === 'missing' ? $t('grid.columns.folders') : S.resultsScope?.kind === 'tagGroup' ? $t('grid.subgroups.title') : $t('grid.subfolders.title')"
              :count="subs.length"
              :collapsed="!!lay.subfoldersClosed"
              :style="{ left: gridPad + 'px', top: gridPad + subLayout.headerY + 'px', width: contentW + 'px', paddingInline: isList ? listPad + 'px' : undefined }"
              @toggle="toggleSubsOpen"
            >
              <template v-if="S.resultsScope?.kind !== 'missing'" #right>
                <label class="show-all" @click.stop><Checkbox v-model="lay.subfolders" binary @change="saveUi" /> {{ S.resultsScope?.kind === 'tagGroup' ? $t('grid.subgroups.include') : $t('grid.subfolders.include') }}</label>
              </template>
            </DisplayGridSectionHeader>
            <template v-if="isList">
              <div
                v-for="v in visibleSubs"
                :key="v.sub.key"
                :data-sub="v.sub.key"
                :data-drop="v.sub.drop || undefined"
                class="lrow sub-lrow"
                :class="{ sel: isPicked(v.sub), odd: v.i % 2 }"
                :style="subStyle(v.i)"
                tabindex="0"
                @click="clickSub($event, v.sub)"
                @dblclick="openSub($event, v.sub)"
                @contextmenu.prevent.stop="openSubMenu($event, v.sub)"
                @keydown.enter.stop.prevent="goSub(v.sub)"
                @keydown.f2.stop.prevent="renameSubfolder(v.sub)"
                @keydown.delete.stop.prevent="removeSub(v.sub)"
              >
                <template v-for="c in columns" :key="c.id">
                  <div v-if="c.id === 'name'" class="lmain" :style="{ width: c.w + 'px' }" data-col="name">
                    <span class="lname sub-lname">
                      <span class="ellipsis">{{ v.sub.name }}</span>
                      <span class="sub-lcount">{{ $t('grid.subfolders.items', { count: subCount(v.sub).toLocaleString() }, subCount(v.sub)) }}</span>
                      <AppIcon v-if="v.sub.missing" name="alert-triangle" class="warn" v-tooltip="$t('grid.badges.folderMissing')" />
                    </span>
                  </div>
                  <div v-else class="lcell" :class="{ mono: c.mono, primary: c.id === subTitleColId || brightCol(c) }" :style="{ width: c.w + 'px' }" :data-col="c.id">
                    <div v-if="c.render === 'thumb'" class="lpic" :style="{ height: rowH - 10 + 'px' }">
                      <template v-if="folderPreview === 'cover'">
                        <img v-if="coverPic(v.sub)" :src="coverPic(v.sub)" class="sub-lpic" draggable="false" />
                        <AppIcon v-else :name="v.sub.icon || 'folder'" :size="subListIcon" class="faint" :style="{ color: v.sub.color || undefined }" />
                      </template>
                      <AppFolderPreview v-else class="sub-lfolder" :src="folderPreview === 'folder' && rowH >= 56 ? (coverPic(v.sub) || '') : ''" :icon="v.sub.icon || ''" :color="v.sub.color || ''" :iconSize="subListIcon" :compact="rowH < 56" />
                    </div>
                    <span v-else-if="c.id === subTitleColId" class="lname sub-lname">
                      <span class="ellipsis">{{ v.sub.name }}</span>
                      <span class="sub-lcount">{{ $t('grid.subfolders.items', { count: subCount(v.sub).toLocaleString() }, subCount(v.sub)) }}</span>
                      <AppIcon v-if="v.sub.missing" name="alert-triangle" class="warn" v-tooltip="$t('grid.badges.folderMissing')" />
                    </span>
                    <span v-else class="ltext">{{ subCellText(c, v.sub) }}</span>
                  </div>
                </template>
              </div>
            </template>
            <template v-else>
              <div
                v-for="v in visibleSubs"
                :key="v.sub.key"
                :data-sub="v.sub.key"
                :data-drop="v.sub.drop || undefined"
                class="sub-card"
                :class="{ sel: isPicked(v.sub) }"
                :style="subStyle(v.i)"
                tabindex="0"
                @click="clickSub($event, v.sub)"
                @dblclick="openSub($event, v.sub)"
                @contextmenu.prevent.stop="openSubMenu($event, v.sub)"
                @keydown.enter.stop.prevent="goSub(v.sub)"
                @keydown.f2.stop.prevent="renameSubfolder(v.sub)"
                @keydown.delete.stop.prevent="removeSub(v.sub)"
              >
                <div class="sub-stack" :style="{ height: subLayout.faceH + 'px', paddingTop: subStackPad + 'px' }">
                  <template v-if="subStackPad">
                    <span class="sub-edge far" />
                    <span class="sub-edge near" />
                  </template>
                  <div class="sub-face" :class="{ graphic: folderPreview !== 'cover' }">
                    <template v-if="folderPreview === 'cover'">
                      <img v-if="coverPic(v.sub)" :src="coverPic(v.sub)" draggable="false" />
                      <AppIcon v-else :name="v.sub.icon || 'folder'" :size="subIconSize" class="faint" :style="{ color: v.sub.color || undefined }" />
                    </template>
                    <AppFolderPreview v-else :src="folderPreview === 'folder' ? (coverPic(v.sub) || '') : ''" :icon="v.sub.icon || ''" :color="v.sub.color || ''" :iconSize="subIconSize" />
                    <span v-if="v.sub.missing" class="status miss" v-tooltip="$t('grid.badges.folderMissing')"><AppIcon name="alert-triangle" :size="13" /></span>
                  </div>
                </div>
                <div class="sub-name ellipsis">{{ v.sub.name }}</div>
                <div class="sub-count ellipsis">{{ $t('grid.subfolders.items', { count: subCount(v.sub).toLocaleString() }, subCount(v.sub)) }}</div>
              </div>
            </template>
          </template>

          <DisplayGridSectionHeader
            v-for="sec in visibleSecHeaders"
            :key="sec.key"
            :title="sectionTitle(sec)"
            :count="sec.count"
            :collapsed="sec.collapsed"
            :style="{ left: gridPad + 'px', top: sec.headerY + itemsTop + 'px', width: contentW + 'px', paddingInline: isList ? listPad + 'px' : undefined }"
            @toggle="toggleGroup(sec.key)"
            @contextmenu="openSecMenu($event, sec)"
          />

          <template v-if="isList">
            <div v-for="v in visible" :key="S.results.groups ? `${v.i}:${v.id}` : v.id" :data-item="v.id" :data-at="v.i" :data-drop="groupTarget(v.item)" class="lrow" :class="{ sel: selSet.has(v.id), odd: v.odd }" :style="cellStyle(v.i)"
                 @click="click($event, v.i, v.id)" @dblclick="dbl($event, v.i, v.id)" @pointerdown="down($event, v.i, v.id)" @contextmenu.prevent="ctx($event, v.i, v.id)">
              <template v-if="v.item">
                <template v-for="c in columns" :key="c.id">
                  <div v-if="c.id === 'name'" class="lmain" :style="{ width: c.w + 'px' }" data-col="name">
                    <span class="lname">{{ shownTitle(v.item) }}</span>
                    <AppIcon v-if="v.item.status !== 'Ok'" name="alert-triangle" class="warn" />
                  </div>
                  <div v-else class="lcell" :class="{ mono: c.mono, primary: brightCol(c) }" :style="{ width: c.w + 'px' }" :data-col="c.id">
                    <div v-if="c.render === 'thumb'" class="lpic" :class="{ explicit: v.item.explicit }" :style="{ height: rowH - 10 + 'px' }" @mouseenter="listEnter($event, v.item)" @mouseleave="leave(v.item)">
                      <img v-if="v.pic && listSrc(v.item)" :src="listSrc(v.item)" :class="{ svg: isDirectSvg(v.item) }" draggable="false" @error="loadFailed(listSrc(v.item))" />
                      <AppIcon v-else-if="!listSrc(v.item)" :name="KIND_ICON[v.item.kind] || 'file'" :size="24" class="faint" />
                      <HoverPlayer v-if="hoverMounted(v.item)" :key="v.id" :item="hoverItem(v.item)" :reveal="hoverPlayable(v.item)" compact @started="started" />
                      <span v-if="v.item.uid in S.kept" class="kept" :class="{ coming: !S.kept[v.item.uid] }" v-tooltip="S.kept[v.item.uid] ? $t('grid.badges.kept') : $t('grid.badges.keeping')"><AppIcon :name="S.kept[v.item.uid] ? 'cloud-check' : 'cloud-down'" :size="11" /></span>
                    </div>
                    <div v-else-if="c.render === 'tags'" class="ltags"><template v-for="r in [rowTags(v.id, Math.max(0, c.w - cellPad * 2))]" :key="v.id"><span v-for="t in r.shown" :key="t.id" class="ltag" :style="tagTint(t.name)">{{ t.name }}</span><span v-if="r.rest.length" class="ltag more" v-tooltip.bottom="r.rest.map((t) => t.name).join(', ')">+{{ r.rest.length }}</span></template></div>
                    <div v-else-if="c.render === 'chips'" class="ltags"><template v-for="r in [rowChips(c, v.id, Math.max(0, c.w - cellPad * 2))]" :key="v.id"><span v-for="(s, k) in r.shown" :key="k" class="ltag">{{ s }}</span><span v-if="r.rest.length" class="ltag more" v-tooltip.bottom="r.rest.join(', ')">+{{ r.rest.length }}</span></template></div>
                    <span v-else-if="c.render === 'rating'" class="lstars"><AppIcon v-for="n in v.item.rating" :key="n" name="star-filled" :size="14" /></span>
                    <FontSample v-else-if="c.render === 'font'" :item="v.item" :height="rowH - 10" />
                    <span v-else-if="c.render === 'colors'" class="ldots"><i v-for="(p, k) in (rowCells(v.id)?.asset?.palette || []).slice(0, 6)" :key="k" :style="{ background: `rgb(${p.color.join(',')})` }" /></span>
                    <span v-else class="ltext">{{ cellText(c, v) }}</span>
                  </div>
                </template>
              </template>
            </div>
          </template>
          <template v-else>
            <div v-for="v in visible" :key="S.results.groups ? `${v.i}:${v.id}` : v.id" :data-item="v.id" :data-at="v.i" :data-drop="groupTarget(v.item)" class="cell" :class="{ sel: selSet.has(v.id), focus: S.focus === v.i && selSet.size > 1 }" :style="cellStyle(v.i)"
                 @click="click($event, v.i, v.id)" @dblclick="dbl($event, v.i, v.id)" @pointerdown="down($event, v.i, v.id)" @contextmenu.prevent="ctx($event, v.i, v.id)" @mouseenter="enter($event, v.item)" @mouseleave="leave(v.item)">
              <div class="img" :class="{ explicit: v.item?.explicit }" :style="{ height: `calc(100% - ${layoutRef.below?.[v.i] ?? caption}px)` }">
                <template v-if="v.item">
                  <img v-if="v.pic && cellSrc(v.item)" :src="cellSrc(v.item)" :class="{ svg: isDirectSvg(v.item), whole: playing(v.item) && playsWhole(v.item) }" draggable="false" loading="eager" @error="loadFailed(cellSrc(v.item))" />
                  <pre v-else-if="hoverId === v.id && snippet(v.item)" class="snip">{{ snippet(v.item) }}</pre>
                  <div v-else-if="!cellSrc(v.item)" class="ph"><AppIcon :name="KIND_ICON[v.item.kind] || 'file'" :size="Math.min(48, Math.max(20, lay.size / 5))" /><span>{{ v.item.ext.toUpperCase() }}</span></div>
                  <HoverPlayer v-if="hoverMounted(v.item)" :key="v.id" :item="hoverItem(v.item)" :reveal="hoverPlayable(v.item)" :whole="playsWhole(v.item)" @started="started" />
                  <span v-if="v.item.parts && !hoverPlayable(v.item)" class="badge pbadge" v-tooltip="$t('grid.badges.parts', { count: v.item.parts })">{{ partBadge(v.item) }}</span>
                  <span v-if="badgeShown(lay) && !playing(v.item) && !hoverPlayable(v.item)" class="badge">{{ v.item.ext.toUpperCase() }}</span>
                  <span v-if="v.item.status !== 'Ok'" class="status" :class="v.item.status === 'Offline' ? 'off' : 'miss'" v-tooltip="v.item.status === 'Offline' ? $t('grid.badges.offline') : $t('grid.badges.missing')"><AppIcon name="alert-triangle" :size="13" /></span>
                  <span v-if="v.item.uid in S.kept" class="kept" :class="{ coming: !S.kept[v.item.uid] }" v-tooltip="S.kept[v.item.uid] ? $t('grid.badges.kept') : $t('grid.badges.keeping')"><AppIcon :name="S.kept[v.item.uid] ? 'cloud-check' : 'cloud-down'" :size="13" /></span>
                </template>
              </div>
              <div v-if="(caption || (cardLines.length && S.results.cardMeta?.[v.i])) && v.item" class="cap">
                <div v-if="lay.showName" class="cap-name ellipsis">{{ shownTitle(v.item) }}</div>
                <div v-if="extLine" class="cap-info ellipsis">{{ v.item.ext.toUpperCase() }}</div>
                <template v-for="f in cardLines" :key="f.id">
                  <template v-if="f.id === 'note'"><div v-if="v.item.note" class="cap-info cap-note ellipsis">{{ v.item.note }}</div></template>
                  <template v-else-if="f.render === 'tags'"><template v-for="r in [rowTags(v.id, layoutRef.w[v.i], 1)]" :key="v.id"><div v-if="r.shown.length || r.rest.length" class="cap-tags"><span v-for="t in r.shown" :key="t.id" class="ltag" :style="tagTint(t.name)">{{ t.name }}</span><span v-if="r.rest.length" class="ltag more" v-tooltip.bottom="r.rest.map((t) => t.name).join(', ')">+{{ r.rest.length }}</span></div></template></template>
                  <template v-else-if="f.render === 'chips'"><template v-for="r in [rowChips(f, v.id, layoutRef.w[v.i], 1)]" :key="v.id"><div v-if="r.shown.length || r.rest.length" class="cap-tags"><span v-for="(s, k) in r.shown" :key="k" class="ltag">{{ s }}</span><span v-if="r.rest.length" class="ltag more" v-tooltip.bottom="r.rest.join(', ')">+{{ r.rest.length }}</span></div></template></template>
                  <template v-else-if="f.render === 'rating'"><div v-if="v.item.rating > 0" class="cap-stars"><AppIcon v-for="n in v.item.rating" :key="n" name="star-filled" :size="12" /></div></template>
                  <template v-else-if="f.render === 'colors'"><div v-if="rowCells(v.id)?.asset?.palette?.length" class="cap-dots"><i v-for="(p, k) in rowCells(v.id).asset.palette.slice(0, 6)" :key="k" :style="{ background: `rgb(${p.color.join(',')})` }" /></div></template>
                  <template v-else><div v-for="tx in [cardText(f, v)]" :key="v.id" v-show="tx" class="cap-info ellipsis">{{ tx }}</div></template>
                </template>
              </div>
            </div>
          </template>
          <div v-if="band" class="band" :style="{ left: band.x + 'px', top: band.y + 'px', width: band.w + 'px', height: band.h + 'px' }" />
        </div>
      </div>
    </template>
    <ItemMenu ref="menu" />
  </div>
</template>

<style scoped>
.grid-wrap { position: absolute; inset: 0; display: flex; flex-direction: column; }
/* always reserves its scrollbar: one that came and went could narrow the layout enough to lose it again, shaking forever */
.scroller { flex: 1; overflow-y: scroll; overflow-x: hidden; position: relative; }
.scroller.sideways { overflow-x: auto; }
.inner { position: relative; width: 100%; }
.show-all { display: inline-flex; align-items: center; gap: calc(0.42rem * var(--g)); font-size: 0.92rem; color: var(--text-muted); cursor: pointer; }
.sub-card { position: absolute; text-align: center; cursor: pointer; border-radius: calc(8px * var(--r)); outline: none; contain: layout style; }
.sub-card.sel .sub-face, .sub-card.drop-hover .sub-face { outline: 2px solid var(--selection-border); outline-offset: 2px; }
.sub-card:hover:not(.sel) .sub-face { outline: 1px solid var(--input-border); outline-offset: 2px; }
.sub-card:focus-visible .sub-face { outline: 2px solid var(--accent); outline-offset: 2px; }
.sub-card.sel .sub-name { color: var(--accent); }
.sub-stack { position: relative; width: 100%; }
.sub-edge { position: absolute; height: round(0.7rem, 1px); border-radius: calc(6px * var(--r)) calc(6px * var(--r)) 0 0; background: var(--surface-2); }
.sub-edge.far { left: 10%; right: 10%; top: 0; opacity: 0.45; }
.sub-edge.near { left: 5%; right: 5%; top: 0.18rem; opacity: 0.75; }
.sub-face { position: relative; width: 100%; height: 100%; border-radius: calc(6px * var(--r)); overflow: hidden; background: var(--surface-2); display: flex; align-items: center; justify-content: center; }
.sub-face.graphic { background: transparent; overflow: visible; }
.sub-face img { width: 100%; height: 100%; object-fit: cover; display: block; }
.sub-name { margin-top: calc(0.28rem * var(--g)); line-height: round(1.33rem, 1px); font-size: 0.92rem; color: var(--grid-caption); }
.sub-count { line-height: round(1.12rem, 1px); font-size: 0.85rem; color: var(--text-faint); }
.sub-lrow { cursor: pointer; outline: none; }
.sub-lrow:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
.lname.sub-lname { display: flex; align-items: baseline; gap: calc(0.56rem * var(--g)); -webkit-line-clamp: unset; }
.sub-lcount { flex: none; font-size: 0.85rem; color: var(--text-faint); }
.cell { position: absolute; border-radius: calc(6px * var(--r)); contain: layout style; }
.cell .img { position: relative; width: 100%; border-radius: calc(5px * var(--r)); overflow: hidden; background: var(--grid-item); display: flex; align-items: center; justify-content: center; }
.cell img { width: 100%; height: 100%; object-fit: cover; display: block; }
.cell img.whole { object-fit: contain; }
.cell img.svg { object-fit: contain; padding: 12%; box-sizing: border-box; }
.img.explicit > img, .img.explicit :deep(video), .lpic.explicit > img, .lpic.explicit :deep(video) { filter: blur(10px); transform: scale(1.06); }
.gray img { filter: grayscale(1); }
.gray .img.explicit > img, .gray .lpic.explicit > img { filter: grayscale(1) blur(10px); }
.pixelated img { image-rendering: pixelated; }
.bg-dark .cell .img { background: #111214; }
.bg-light .cell .img { background: #e8e9eb; }
.cell.sel .img, .cell.drop-hover .img { outline: 2px solid var(--selection-border); outline-offset: 2px; }
.cell.focus .img { outline-width: 3px; }
.cell:hover:not(.sel) .img { outline: 1px solid var(--input-border); outline-offset: 2px; }
.snip { position: absolute; inset: 0; margin: 0; padding: calc(1.82rem * var(--g)) calc(0.7rem * var(--g)) calc(0.56rem * var(--g)); overflow: hidden; font-family: var(--mono-font); font-size: 0.68rem; line-height: 1.45; color: var(--text-muted); white-space: pre-wrap; word-break: break-word; background: var(--surface); text-align: left; }
.ph { display: flex; flex-direction: column; align-items: center; gap: calc(0.42rem * var(--g)); color: var(--text-faint); font-size: 0.85rem; }
.badge { position: absolute; left: 0.42rem; top: 0.42rem; font-size: 0.72rem; font-weight: 600; padding: 1px calc(0.35rem * var(--g)); border-radius: calc(4px * var(--r)); background: rgba(0,0,0,.55); color: #fff; border: 1px solid rgba(255,255,255,.25); }
.pbadge { top: auto; bottom: 0.42rem; }
.status { position: absolute; right: 0.42rem; top: 0.42rem; width: round(1.4rem, 1px); height: round(1.4rem, 1px); border-radius: var(--round); display: flex; align-items: center; justify-content: center; color: #111; }
/* kept on this device, from a library on another computer */
.kept { position: absolute; right: 0.42rem; bottom: 0.42rem; width: round(1.4rem, 1px); height: round(1.4rem, 1px); border-radius: var(--round); display: flex; align-items: center; justify-content: center; background: rgba(0,0,0,.55); color: #fff; }
.kept.coming { opacity: 0.6; }
.lpic .kept { right: 0.14rem; bottom: 0.14rem; width: round(1.19rem, 1px); height: round(1.19rem, 1px); }
.status.off { background: var(--warning); }
.status.miss { background: var(--danger); }
.cap { text-align: center; padding-top: calc(0.28rem * var(--g)); }
.cap-name { line-height: round(1.33rem, 1px); height: round(1.33rem, 1px); font-size: 0.92rem; color: var(--grid-caption); }
.cell.sel .cap-name { color: var(--accent); }
.cap-info { line-height: round(1.12rem, 1px); height: round(1.12rem, 1px); font-size: 0.85rem; color: var(--text-faint); }
.cap-tags { display: flex; align-items: center; justify-content: center; gap: calc(0.28rem * var(--g)); height: round(1.68rem, 1px); overflow: hidden; flex-wrap: nowrap; }
.cap-stars { display: flex; align-items: center; justify-content: center; gap: 1px; height: round(1.12rem, 1px); color: var(--star); }
.cap-dots { display: flex; align-items: center; justify-content: center; gap: calc(0.21rem * var(--g)); height: round(1.12rem, 1px); }
.cap-dots i { width: round(0.77rem, 1px); height: round(0.77rem, 1px); border-radius: var(--round); display: block; }
.band { position: absolute; border: 1px solid var(--accent); background: color-mix(in srgb, var(--accent) 15%, transparent); pointer-events: none; }
.lrow { position: absolute; display: flex; align-items: center; padding-left: var(--list-pad); padding-right: calc(var(--list-pad) + 2.38rem); box-sizing: border-box; border-radius: 0; font-size: 0.92rem; }
.lrow.odd { background: color-mix(in srgb, var(--hover) 45%, transparent); }
.lrow:hover { background: var(--hover); }
.lrow.sel { background: var(--selection); }
.lmain { flex: none; min-width: 0; height: 100%; box-sizing: border-box; padding-inline: var(--cell-pad); display: flex; align-items: center; gap: calc(0.42rem * var(--g)); }
/* the thumbnail keeps its own shape, centered inside the preview column */
.lpic { position: relative; height: calc(100% - 10px); flex: none; display: flex; align-items: center; justify-content: center; }
.lpic img { max-width: 100%; max-height: 100%; object-fit: contain; border-radius: calc(3px * var(--r)); display: block; }
.lpic img.svg { height: 100%; padding: 6%; box-sizing: border-box; }
.lpic img.sub-lpic { width: 100%; height: 100%; object-fit: cover; border-radius: calc(4px * var(--r)); }
.lpic .sub-lfolder { height: 100%; width: auto; aspect-ratio: 4 / 3; }
.lname { flex: 1; min-width: 0; line-height: 1.3; overflow: hidden; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; word-break: break-word; }
.lcell { flex: none; min-width: 0; box-sizing: border-box; padding-inline: var(--cell-pad); font-size: 0.92rem; color: var(--text-muted); overflow: hidden; }
.lcell.primary { color: var(--text); }
.lcell.mono { font-size: 0.85rem; }
.ltext { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.ltags { display: flex; flex-wrap: wrap; gap: calc(0.28rem * var(--g)); overflow: hidden; }
.ltag { max-width: 100%; overflow: hidden; text-overflow: ellipsis; padding: 0 calc(0.49rem * var(--g)); line-height: round(1.47rem, 1px); border-radius: calc(5px * var(--r)); border: 0; background: color-mix(in srgb, var(--text) 9%, transparent); color: var(--text); font-size: 0.85rem; white-space: nowrap; }
.ltag[style*='--tint'] { background: color-mix(in srgb, var(--tint) 18%, transparent); }
.ltag.more { flex: none; color: var(--text-muted); cursor: default; }
.lstars { display: inline-flex; gap: 1px; color: var(--star); }
.ldots { display: inline-flex; gap: calc(0.21rem * var(--g)); }
.ldots i { width: round(0.91rem, 1px); height: round(0.91rem, 1px); border-radius: var(--round); display: block; }
.warn { color: var(--warning); }
.empty { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: calc(0.84rem * var(--g)); }
.small { font-size: 0.85rem; max-width: 60%; text-align: center; }
</style>
