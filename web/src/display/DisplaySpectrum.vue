<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { shownL } from '../layout/arrangement.js'
import { S } from '../app/state.js'
import { ensureItems, viewRequest } from '../library/results.js'
import { selectOnly, toggleSelect, selectRange, clearSelection, loadDetail } from '../library/selection.js'
import { openViewer } from '../viewer/session.js'
import { openItem } from '../library/lifecycle.js'
import { unreadable } from '../library/navigation.js'
import { saveUi } from '../app/preferences.js'
import { isDirectSvg, thumbOf } from '../formats/index.js'
import { originalUrl } from '../platform/fileUrls.js'
import { call, errorText } from '../platform/ipc.js'
import { toast } from '../app/notify.js'
import { beginDrag, cancelDrag } from '../app/dragDrop.js'
import { acceptItemDrop, groupTarget, itemDropText } from '../app/drops.js'
import ItemMenu from '../library/ItemMenu.vue'
import AppMenu from '../shared/AppMenu.vue'
import AppIcon from '../shared/AppIcon.vue'
import AppFolderPreview from '../shared/AppFolderPreview.vue'
import HoverPlayer from '../formats/HoverPlayer.vue'
import { cardRoom, clampSize } from './cardSize.js'
import { buildSpectrum, foldersIn, pointAt, pointsIn, stepSpectrum, unpackLayout } from './spectrumLayout.js'
import { spectrumView as V, showSpectrum, spectrumCenter, resetSpectrum } from './spectrumView.js'
import { coverPic, coverColor, ensureSubCovers, retryEmptyCovers, subCoversVer, renameSubfolder, useSubfolders } from './groupLabels.js'
import { useHoverPlay } from './useHoverPlay.js'
import { useTouch } from './useTouch.js'

// The Spectrum view: pictures on a disc by hue and lightness (spectrumLayout.js). The middle button moves about, and the wheel zooms about the pointer.
// Moving about moves one layer under the pictures; which pictures are there is worked out again only every STEP units, so a pan redraws nothing in between.
const lay = computed(() => shownL())
const host = ref()
const menu = ref()
const subMenu = ref()
const band = ref(null)
const width = ref(800)
const height = ref(600)
const loaded = ref(false)
// what each result is in the layout, -1 for none
let pointOf = new Int32Array(0)
let indexOf = new Int32Array(0)
const ZOOM_STEP = 0.0012
const STEP = 2

watch(width, (w) => Object.assign(cardRoom, { width: w, gap: 0 }), { immediate: true })
const unit = computed(() => clampSize(lay.value.size, 'spectrum'))
watch([width, height, unit], () => {
  V.w = width.value / unit.value
  V.h = height.value / unit.value
}, { immediate: true })

// ---------------------------------------------------------------- hover playback & subfolders at the center of the disc
const { playing, hoverPlayable, hoverMounted, enter, leave, stop: stopHover, hoverItem } = useHoverPlay()
const { subs, hasSubs, isPicked, clearPickedSubs, clickSub, goSub, openSub, openSubMenu, removeSub, subMenuItems, subCount } = useSubfolders(lay, subMenu, { scopeSource: () => S.scope, onScopeChange: stopHover })
const folderPreview = computed(() => S.ui.folderPreview || 'cover')
watch(subs, (list) => { if (list.length) ensureSubCovers(list) }, { immediate: true })
function hexSpectrum(hex) {
  if (!hex || typeof hex !== 'string' || !/^#[0-9a-f]{6}$/i.test(hex)) return null
  const r = parseInt(hex.slice(1, 3), 16) / 255
  const g = parseInt(hex.slice(3, 5), 16) / 255
  const b = parseInt(hex.slice(5, 7), 16) / 255
  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const d = max - min
  const h = d === 0 ? 0 : (((max === r ? (g - b) / d : max === g ? 2 + (b - r) / d : 4 + (r - g) / d) * 60) + 360) % 360
  return [h, d * 100, ((max + min) / 2) * 100]
}
const subColor = (sub) => coverColor(sub) || hexSpectrum(sub.color)

// ---------------------------------------------------------------- the layout of what the view finds
// The layout is worked out in a worker, with the last one shown meanwhile: one at a time, then the newest asked for since.
let seq = 0
let points = null
let lastKey = ''
let worker = null
let workerless = false
let working = null
let next = null
function place() {
  if (points && current()) return build({ points, key: lastKey })
  // what is being laid out was asked for with the options as they were
  const asked = next || working
  if (asked?.results === S.results) build(asked)
}
function build({ buf, points, key }) {
  const list = subs.value
  const options = { dark: !!lay.value.spectrumDark, folders: list.length, folderColors: list.map(subColor) }
  next = { buf, points, key, results: S.results, resultsVer: S.resultsVer, options }
  if (!working) work()
}
function work() {
  working = next
  next = null
  const { buf, points, options, results } = working
  const job = { buf, points, options, ids: results.ids, aspects: results.aspects }
  // a web view that can't start the worker lays it out here
  const here = () => {
    workerless = true
    worker?.terminate()
    worker = null
    // an error after the answer has nothing left to lay out
    if (!working) return
    try {
      built(buildSpectrum(job))
    } catch (e) {
      failed(e)
    }
  }
  if (workerless) return here()
  try {
    worker ||= new Worker(new URL('./spectrumWorker.js', import.meta.url), { type: 'module' })
    worker.onmessage = ({ data }) => (data.error ? failed(data.error) : built(data.built))
    worker.onerror = here
    worker.postMessage(job)
  } catch {
    here()
  }
}
function failed(why) {
  working = null
  toast(errorText(why), 'error')
  if (next) work()
}
function built({ points: p, pointOf: at, layout, sequence }) {
  const { results, resultsVer, key } = working
  working = null
  // superseded: another search is on its way, or already asked for
  if (next) return work()
  if (results !== S.results) return
  points = p
  pointOf = at
  indexOf = p.index
  lastKey = key
  V.missing = results.ids.length - p.n
  showSpectrum(unpackLayout(layout), p.rgb, key, { points, pointOf, indexOf, sequence, resultsVer, results })
  loaded.value = true
  if (S.resultsVer !== resultsVer) placeSoon()
}
// cells stand for results as they were when laid out; a new search shows them a moment longer
const current = () => V.source === S.results
const idAt = (i) => V.source?.ids[i]
const liveIndex = (i, id) => (current() ? i : S.results.ids.indexOf(id))
async function load() {
  const mine = ++seq
  const req = viewRequest()
  try {
    const buf = await call('spectrum_colors', { req })
    if (mine !== seq) return
    build({ buf, key: JSON.stringify(req) })
  } catch (e) {
    if (mine === seq) toast(errorText(e), 'error')
  }
}
let placeTimer = null
watch(() => S.results, () => {
  clearTimeout(placeTimer)
  placeTimer = null
  load()
})
watch(() => S.resultsVer, () => {
  if (points && current()) placeSoon()
})
function placeSoon() {
  if (!placeTimer) placeTimer = setTimeout(() => { placeTimer = null; if (current()) place() }, 250)
}
watch(() => lay.value.spectrumDark, place)
watch(() => [subs.value.map((s) => `${s.key}:${s.color || ''}:${s.coverVer || 0}`).join(','), subCoversVer.value], place)
// the middle of the screen stays over the disc, so it can't be lost off the edge
watch(() => [V.x, V.y, V.layout], () => {
  const A = V.layout
  if (!A?.n && !A?.folders?.count) return
  const [cx, cy] = spectrumCenter(A)
  const R = Math.max(2, A.max[0] - cx, cx - A.min[0], A.max[1] - cy, cy - A.min[1])
  const dx = V.x - cx
  const dy = V.y - cy
  const d = Math.hypot(dx, dy)
  if (d <= R) return
  V.x = cx + (dx * R) / d
  V.y = cy + (dy * R) / d
})
// palettes come with thumbnails: those made since the last load are placed once the queue has run out
watch(() => S.status.thumbs, (n, was) => {
  if (n === 0 && was > 0) {
    retryEmptyCovers()
    load()
  }
})

// ---------------------------------------------------------------- what is on screen
const toUnits = (px, py) => [V.x + (px - width.value / 2) / unit.value, V.y + (py - height.value / 2) / unit.value]
// the screen's place by steps: what is shown changes only when it moves into another
const win = computed(() => `${Math.floor(V.x / STEP)},${Math.floor(V.y / STEP)}`)
function around(margin) {
  const [qx, qy] = win.value.split(',').map(Number)
  return [qx * STEP - V.w / 2 - margin, qy * STEP - V.h / 2 - margin, (qx + 1) * STEP + V.w / 2 + margin, (qy + 1) * STEP + V.h / 2 + margin]
}
const visible = computed(() => {
  void S.itemsVer
  const A = V.layout
  if (!A) return []
  const out = pointsIn(A, ...around(1)).map((j) => ({ j, i: indexOf[j], id: idAt(indexOf[j]), item: null }))
  for (const v of out) v.item = S.items.get(v.id)
  return out
})
const visibleSubs = computed(() => {
  const A = V.layout
  if (!A?.folders?.count) return []
  const list = foldersIn(A, ...around(1)).map((i) => ({ i, sub: subs.value[i] })).filter((x) => x.sub)
  if (list.length) ensureSubCovers(list.map((x) => x.sub))
  return list
})
// rows are read half a screen ahead every way, so a picture's address is known before it comes into view
watch(() => [win.value, V.layout, V.w, V.h], () => {
  const A = V.layout
  if (!A) return
  const js = pointsIn(A, ...around(Math.max(V.w, V.h) / 2))
  ensureItems(js.map((j) => idAt(indexOf[j])), js.map((j) => indexOf[j]))
}, { immediate: true })
const plane = computed(() => ({ transform: `translate3d(${Math.round(width.value / 2 - V.x * unit.value)}px, ${Math.round(height.value / 2 - V.y * unit.value)}px, 0)` }))
function cellStyle(v) {
  const A = V.layout
  const u = unit.value
  const k = v.j * 3
  return {
    left: A.x[v.j] * u + 'px',
    top: (A.row[v.j] - 0.5 + A.gap / 2) * u + 'px',
    width: A.w[v.j] * u + 'px',
    height: (1 - A.gap) * u + 'px',
    background: `rgb(${V.rgb[k]},${V.rgb[k + 1]},${V.rgb[k + 2]})`,
  }
}
const subTileH = computed(() => Math.round((1 - (V.layout?.gap ?? 0.06)) * unit.value))
const subStackPad = computed(() => (subTileH.value >= 56 ? Math.round(Math.min(8, Math.max(4, subTileH.value * 0.05))) : 0))
const subIconSize = computed(() => Math.min(48, Math.max(18, Math.round(subTileH.value / 3))))
const subCompact = computed(() => subTileH.value < 88)
function subStyle(i) {
  const A = V.layout
  const F = A.folders
  const u = unit.value
  return {
    left: F.x[i] * u + 'px',
    top: (F.row[i] - 0.5 + A.gap / 2) * u + 'px',
    width: F.w * u + 'px',
    height: (1 - A.gap) * u + 'px',
  }
}
const selSet = computed(() => new Set(S.selected))
const focusedId = computed(() => (S.focus != null ? S.results.ids[S.focus] : null))

const cellSrc = (it) => (it ? (playing(it) ? originalUrl(it.id, it.thumb_ver ?? 0) : thumbOf(it)) : null)

// ---------------------------------------------------------------- pointer: as in the grid, with the middle button moving about
function pointIndex(e) {
  const r = host.value.getBoundingClientRect()
  const [x, y] = toUnits(e.clientX - r.left, e.clientY - r.top)
  const j = V.layout ? pointAt(V.layout, x, y) : null
  return j == null ? null : indexOf[j]
}
/** Spatial 2D bounding-box selection between two result indices on the spectrum disc. */
function spectrumRange(from, to) {
  const A = V.layout
  const ja = pointOf[from]
  const jb = pointOf[to]
  if (!A || ja == null || ja < 0 || jb == null || jb < 0) return [idAt(to)]
  const x0 = Math.min(A.x[ja], A.x[jb]) + 1e-4
  const x1 = Math.max(A.x[ja] + A.w[ja], A.x[jb] + A.w[jb]) - 1e-4
  const y0 = Math.min(A.row[ja], A.row[jb])
  const y1 = Math.max(A.row[ja], A.row[jb])
  const ids = []
  for (let y = y0; y <= y1; y++) {
    const r = A.rows.get(y)
    if (!r) continue
    for (let k = 0; k < r.members.length; k++) {
      const j = r.members[k]
      if (A.x[j] <= x1 && A.x[j] + A.w[j] >= x0) ids.push(idAt(indexOf[j]))
    }
  }
  return ids
}
let firstClickId = null
watch(() => S.scope, () => { firstClickId = null })
function click(e, i, id) {
  if (e.detail === 1) firstClickId = id
  S.sideFocus = false
  i = liveIndex(i, id)
  if (i < 0) return
  if (touch.byTouch()) touch.tap(i, id)
  else if (e.ctrlKey || e.metaKey) toggleSelect(id, i)
  // while a new search is laid out, the places between belong to the one before
  else if (e.shiftKey && current()) selectRange(i, { range: spectrumRange })
  else selectOnly(id, i)
}
function dbl(e, i, id) {
  if (touch.byTouch()) return
  if (e.detail >= 2 && firstClickId !== id) return
  firstClickId = null
  i = liveIndex(i, id)
  if (i < 0) return
  selectOnly(id, i)
  if (S.ui.doubleClick === 'app' && S.can.outside) openItem(id, 'open')
  else openViewer(i, id)
}
function dragItems(e, i, id) {
  if (e.button !== 0) return
  // Shift+drag starts rubber-band selection over items; a Shift+click without moving still runs selectRange in `click`.
  if (e.shiftKey) {
    e.stopPropagation()
    rubberBand(e, true)
    return
  }
  const from = S.scope.kind === 'folder' ? S.scope.id : null
  const root = S.scope.kind === 'root' || S.scope.kind === 'rootdir' ? S.scope.id : null
  const trashed = S.scope.kind === 'trash'
  const uncategorized = S.scope.kind === 'uncategorized'
  const ids = () => (selSet.value.has(id) ? [...S.selected] : [id])
  beginDrag(e, { type: 'items', ids: ids(), from, root, trashed }, () => `${ids().length} item(s)`, {
    count: () => ids().length,
    onStart: () => {
      if (!selSet.value.has(id)) selectOnly(id, liveIndex(i, id))
      stopHover()
      S.drag = true
    },
    onEnd: () => (S.drag = null),
    accept: (t) => acceptItemDrop(t, { ids: ids(), from, root, trashed, uncategorized, sidebar: S.sidebar }),
    describe: (target, mods) => itemDropText(target, ids().length, S.sidebar, { how: mods?.how, from, root, trashed }),
    onLeaveWindow: S.can.files && (() => call('start_drag', { ids: ids() }).catch((err) => (cancelDrag(), toast(errorText(err), 'error')))),
  })
}
function context(e, i, id) {
  if (touch.byTouch()) {
    dragOff?.()
    return touch.hold(liveIndex(i, id), id)
  }
  if (!selSet.value.has(id)) selectOnly(id, liveIndex(i, id))
  menu.value.show(e)
}

function down(e) {
  caught = stopCoasting()
  if (e.button === 1 || e.pointerType === 'touch') return pan(e)
  const onTile = !!e.target.closest('[data-item], [data-sub]')
  if (e.button === 0 && (e.shiftKey || !onTile)) {
    firstClickId = null
    if (!e.ctrlKey && !e.metaKey && !e.shiftKey) clearPickedSubs()
    rubberBand(e, onTile)
  }
}
// a finger lifted while it moves leaves the disc going, slower and slower, as a list goes on scrolling
const COAST_MS = 325
const COAST_SAMPLE_MS = 100
const COAST_LEAST = 0.05
let coasting = 0
/** `vx`, `vy`: px per ms. */
function coast(vx, vy) {
  let last = performance.now()
  const on = (now) => {
    const ms = Math.min(50, Math.max(0, now - last))
    last = now
    V.x -= (vx * ms) / unit.value
    V.y -= (vy * ms) / unit.value
    const slower = Math.exp(-ms / COAST_MS)
    vx *= slower
    vy *= slower
    coasting = Math.hypot(vx, vy) > COAST_LEAST ? requestAnimationFrame(on) : 0
  }
  coasting = requestAnimationFrame(on)
}
/** True when it was still going. */
function stopCoasting() {
  if (!coasting) return false
  cancelAnimationFrame(coasting)
  coasting = 0
  return true
}
onBeforeUnmount(stopCoasting)

// the middle button held or a finger moves the disc; let go where it went down, it is a middle click on what is there
let dragOff = null
// a flick the browser took for scrolling would cost the next tap its click
const claim = (e) => e.cancelable && e.preventDefault()
// the tap that stops the moving disc opens nothing
let caught = false
function swallow(e) {
  if (caught) e.stopPropagation()
  caught = false
}
function pan(e) {
  const finger = e.pointerType === 'touch'
  if (!finger) e.preventDefault()
  dragOff?.()
  const x0 = e.clientX
  const y0 = e.clientY
  const from = [V.x, V.y]
  let moved = false
  let trail = []
  const move = (ev) => {
    if (ev.pointerId !== e.pointerId || (!moved && Math.abs(ev.clientX - x0) + Math.abs(ev.clientY - y0) < 5)) return
    if (!moved) stopHover()
    moved = true
    V.x = from[0] - (ev.clientX - x0) / unit.value
    V.y = from[1] - (ev.clientY - y0) / unit.value
    trail = [...trail.filter((p) => ev.timeStamp - p.t < COAST_SAMPLE_MS), { t: ev.timeStamp, x: ev.clientX, y: ev.clientY }]
  }
  const up = (ev) => {
    dragOff?.()
    const [first, last] = [trail[0], trail.at(-1)]
    // a finger that rested before it was lifted leaves the disc where it is
    if (finger && last?.t > first?.t && ev.type === 'pointerup' && ev.timeStamp - last.t < COAST_SAMPLE_MS) coast((last.x - first.x) / (last.t - first.t), (last.y - first.y) / (last.t - first.t))
    if (moved || finger || ev.type !== 'pointerup') return
    const i = pointIndex(ev)
    if (i == null) return
    const id = idAt(i)
    if (S.ui.middleClick === 'window') unreadable(id) || call('open_item_window', { ids: [id] }).catch((err) => toast(errorText(err), 'error'))
    else if (S.ui.middleClick === 'app' && S.can.outside) openItem(id, 'open')
  }
  dragOff = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    dragOff = null
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
function rubberBand(e, onItem = false) {
  if (onItem) e.preventDefault()
  dragOff?.()
  const r = host.value.getBoundingClientRect()
  const x0 = e.clientX - r.left
  const y0 = e.clientY - r.top
  const additive = e.ctrlKey || e.metaKey || e.shiftKey
  const base = additive ? [...S.selected] : []
  let moved = false
  const move = (ev) => {
    const x1 = ev.clientX - r.left
    const y1 = ev.clientY - r.top
    if (!moved && Math.abs(x1 - x0) + Math.abs(y1 - y0) < 5) return
    moved = true
    band.value = { x: Math.min(x0, x1), y: Math.min(y0, y1), w: Math.abs(x1 - x0), h: Math.abs(y1 - y0) }
    const [ax, ay] = toUnits(band.value.x, band.value.y)
    const [bx, by] = toUnits(band.value.x + band.value.w, band.value.y + band.value.h)
    const set = new Set(base)
    if (V.layout) for (const j of pointsIn(V.layout, ax, ay, bx, by)) set.add(idAt(indexOf[j]))
    S.selected = [...set]
  }
  const up = () => {
    dragOff?.()
    band.value = null
    if (moved && onItem) {
      const swallow = (ev) => ev.stopPropagation()
      window.addEventListener('click', swallow, { capture: true, once: true })
      setTimeout(() => window.removeEventListener('click', swallow, { capture: true }), 0)
    }
    if (!moved && !additive && !onItem) clearSelection()
    else if (moved) loadDetail()
  }
  dragOff = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    dragOff = null
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
// the wheel zooms about the pointer, along with the thumbnail size
function wheel(e) {
  stopCoasting()
  e.preventDefault()
  if (e.deltaY) resize(unit.value * (1 - e.deltaY * ZOOM_STEP), e.clientX, e.clientY)
}
function resize(size, x, y) {
  const r = host.value.getBoundingClientRect()
  const [px, py] = toUnits(x - r.left, y - r.top)
  const before = unit.value
  const next = clampSize(size, 'spectrum')
  if (next === before) return
  lay.value.size = next
  const k = before / next
  V.x = px - (px - V.x) * k
  V.y = py - (py - V.y) * k
  saveUi()
}
const touch = useTouch({ scroller: ref(null), layout: () => (current() ? { range: spectrumRange } : null), size: () => unit.value, resize: (px, x, y) => (dragOff?.(), resize(px, x, y)) })

// ---------------------------------------------------------------- what the keyboard asks of a view
function reveal(i, center = false) {
  const j = pointOf[i]
  const A = V.layout
  if (j == null || j < 0 || !A || !current()) return
  const x0 = A.x[j]
  const x1 = x0 + A.w[j]
  const y0 = A.row[j] - 0.5 + A.gap / 2
  const y1 = A.row[j] + 0.5 - A.gap / 2
  const pad = 8 / unit.value
  const left = V.x - V.w / 2
  const right = V.x + V.w / 2
  const top = V.y - V.h / 2
  const bottom = V.y + V.h / 2
  if (center) {
    if (x0 - pad < left || x1 + pad > right || y0 - pad < top || y1 + pad > bottom) {
      V.x = (x0 + x1) / 2
      V.y = A.row[j]
    }
    return
  }
  if (x1 - x0 + pad * 2 >= V.w) V.x = (x0 + x1) / 2
  else if (x0 - pad < left) V.x = x0 - pad + V.w / 2
  else if (x1 + pad > right) V.x = x1 + pad - V.w / 2
  if (y1 - y0 + pad * 2 >= V.h) V.y = A.row[j]
  else if (y0 - pad < top) V.y = y0 - pad + V.h / 2
  else if (y1 + pad > bottom) V.y = y1 + pad - V.h / 2
}
function step(from, dx, dy) {
  const A = V.layout
  if (!A?.n || !current()) return null
  // nothing chosen: the picture nearest the middle of the screen
  if (from == null || pointOf[from] < 0) {
    let cand = pointsIn(A, V.x - V.w / 2, V.y - V.h / 2, V.x + V.w / 2, V.y + V.h / 2)
    if (!cand.length) cand = pointsIn(A, V.x - V.w - 4, V.y - V.h - 4, V.x + V.w + 4, V.y + V.h + 4)
    let best = 0
    let bestD = Infinity
    if (cand.length) {
      for (const j of cand) {
        const d = (A.x[j] + A.w[j] / 2 - V.x) ** 2 + (A.row[j] - V.y) ** 2
        if (d < bestD) ((bestD = d), (best = j))
      }
    } else {
      for (let j = 0; j < A.n; j++) {
        const d = (A.x[j] + A.w[j] / 2 - V.x) ** 2 + (A.row[j] - V.y) ** 2
        if (d < bestD) ((bestD = d), (best = j))
      }
    }
    return indexOf[best]
  }
  const j = stepSpectrum(A, pointOf[from], dx, dy)
  return j == null ? null : indexOf[j]
}
defineExpose({
  layout: () => ({ mode: 'spectrum', n: S.results.ids.length, step, range: spectrumRange }),
  reveal,
  pageDown: (d) => (V.y += d * V.h * 0.9),
})
// what the grid is asked for: Home and End go to the middle, an item shown in its folder is brought into view
watch(() => S.scrollTo, (v) => {
  if (v == null) return
  S.scrollTo = null
  const [cx, cy] = spectrumCenter(V.layout)
  V.x = cx
  V.y = cy
}, { immediate: true })
watch(() => [S.revealAt, V.layout], ([i, A]) => {
  if (i == null || !A || !current()) return
  S.revealAt = null
  reveal(i, true)
}, { immediate: true })

watch(() => S.viewer, (v, was) => {
  if (!v && was && S.focus != null) reveal(S.focus, true)
})

let ro
onMounted(() => {
  ro = new ResizeObserver(() => {
    width.value = host.value.clientWidth
    height.value = host.value.clientHeight
  })
  ro.observe(host.value)
  width.value = host.value.clientWidth
  height.value = host.value.clientHeight
  if (V.layout && V.points && V.source === S.results) {
    points = V.points
    pointOf = V.pointOf
    indexOf = V.indexOf
    lastKey = V.key
    if (V.resultsVer !== S.resultsVer) place()
    loaded.value = true
  } else load()
})
onBeforeUnmount(() => {
  dragOff?.()
  clearTimeout(placeTimer)
  worker?.terminate()
  working = next = null
  seq++
  ro?.disconnect()
  if (!S.viewer) resetSpectrum()
})
</script>

<template>
  <div ref="host" class="spectrum" :class="{ gray: lay.grayscale, pixelated: S.ui.pixelated }" @touchstart="touch.start" @touchmove="claim" @pointerdown="down" @click.capture="swallow" @wheel="wheel">
    <div class="plane" :style="plane">
      <div
        v-for="v in visibleSubs"
        :key="v.sub.key"
        :data-sub="v.sub.key"
        :data-drop="v.sub.drop || undefined"
        class="sub-cell"
        :class="{ sel: isPicked(v.sub), compact: subCompact }"
        :style="subStyle(v.i)"
        tabindex="0"
        v-tooltip.bottom="`${v.sub.name} · ${$t('grid.subfolders.items', { count: subCount(v.sub).toLocaleString() }, subCount(v.sub))}`"
        @click="clickSub($event, v.sub)"
        @dblclick="openSub($event, v.sub)"
        @contextmenu.prevent.stop="openSubMenu($event, v.sub)"
        @keydown.enter.stop.prevent="goSub(v.sub)"
        @keydown.f2.stop.prevent="renameSubfolder(v.sub)"
        @keydown.delete.stop.prevent="removeSub(v.sub)"
      >
        <div class="sub-stack" :style="{ paddingTop: folderPreview === 'cover' ? subStackPad + 'px' : '0' }">
          <template v-if="folderPreview === 'cover' && subStackPad">
            <span class="sub-edge far" />
            <span class="sub-edge near" />
          </template>
          <div class="sub-face" :class="{ graphic: folderPreview !== 'cover' }">
            <template v-if="folderPreview === 'cover'">
              <img v-if="coverPic(v.sub)" :src="coverPic(v.sub)" draggable="false" decoding="async" />
              <AppIcon v-else :name="v.sub.icon || 'folder'" :size="subIconSize" class="faint" :style="{ color: v.sub.color || undefined }" />
            </template>
            <AppFolderPreview v-else :src="folderPreview === 'folder' && !subCompact ? (coverPic(v.sub) || '') : ''" :icon="v.sub.icon || ''" :color="v.sub.color || ''" :iconSize="subIconSize" :compact="subCompact" />
            <div class="sub-bar">
              <AppIcon :name="v.sub.icon || 'folder'" :size="13" class="sub-bar-ico" :style="{ color: v.sub.color || undefined }" />
              <span class="sub-bar-name ellipsis">{{ v.sub.name }}</span>
              <span v-if="!subCompact" class="sub-bar-count">{{ subCount(v.sub).toLocaleString() }}</span>
            </div>
          </div>
        </div>
      </div>

      <div v-for="v in visible" :key="v.id" :data-item="v.id" :data-at="v.i" :data-drop="groupTarget(v.item)" class="cell" :class="{ sel: selSet.has(v.id), focus: focusedId === v.id && selSet.size > 1, explicit: v.item?.explicit }" :style="cellStyle(v)"
           @click="click($event, v.i, v.id)" @dblclick="dbl($event, v.i, v.id)" @pointerdown="dragItems($event, v.i, v.id)" @contextmenu.prevent="context($event, v.i, v.id)" @mouseenter="touch.byTouch() || enter($event, v.item)" @mouseleave="leave(v.item)">
        <img v-if="v.item && cellSrc(v.item)" :src="cellSrc(v.item)" :class="{ svg: isDirectSvg(v.item) }" draggable="false" decoding="async" />
        <HoverPlayer v-if="hoverMounted(v.item)" :key="v.id" :item="hoverItem(v.item)" :reveal="hoverPlayable(v.item)" />
      </div>
    </div>
    <div v-if="band" class="band" :style="{ left: band.x + 'px', top: band.y + 'px', width: band.w + 'px', height: band.h + 'px' }" />
    <div v-if="loaded && !S.searchingAnew && !V.layout?.n && !hasSubs" class="empty muted">{{ $t('grid.spectrum.empty') }}</div>
    <ItemMenu ref="menu" />
    <AppMenu ref="subMenu" :model="subMenuItems" />
  </div>
</template>

<style scoped>
.spectrum { position: absolute; inset: 0; overflow: hidden; touch-action: none; user-select: none; }
.plane { position: absolute; left: 0; top: 0; will-change: transform; }
.sub-cell { position: absolute; cursor: pointer; outline: none; contain: layout style; }
.sub-stack { position: relative; width: 100%; height: 100%; }
.sub-edge { position: absolute; height: round(0.7rem, 1px); border-radius: calc(5px * var(--r)) calc(5px * var(--r)) 0 0; background: var(--surface-2); }
.sub-edge.far { left: 10%; right: 10%; top: 0; opacity: 0.45; }
.sub-edge.near { left: 5%; right: 5%; top: 0.18rem; opacity: 0.75; }
.sub-face { position: relative; width: 100%; height: 100%; border-radius: calc(5px * var(--r)); overflow: hidden; background: var(--surface-2); display: flex; align-items: center; justify-content: center; }
.sub-face.graphic { background: transparent; overflow: visible; }
.sub-face.graphic .sub-bar { left: 2%; right: 2%; bottom: 4.5%; border-radius: 0 0 calc(6px * var(--r)) calc(6px * var(--r)); }
.sub-face img { width: 100%; height: 100%; object-fit: cover; display: block; }
.sub-cell.sel .sub-face, .sub-cell.drop-hover .sub-face { outline: 2px solid var(--selection-border); outline-offset: 2px; }
.sub-cell:hover:not(.sel) .sub-face { outline: 1px solid var(--input-border); outline-offset: 2px; }
.sub-cell:focus-visible .sub-face { outline: 2px solid var(--accent); outline-offset: 2px; }
.sub-bar { position: absolute; left: 0; right: 0; bottom: 0; display: flex; align-items: center; gap: calc(0.28rem * var(--g)); padding: calc(0.35rem * var(--g)) calc(0.49rem * var(--g)); background: linear-gradient(transparent, rgba(0, 0, 0, 0.78) 45%); color: #fff; font-size: 0.85rem; }
.sub-cell.compact .sub-bar { padding: calc(0.21rem * var(--g)) calc(0.35rem * var(--g)); }
.sub-bar-ico { flex: none; opacity: 0.9; }
.sub-bar-name { flex: 1; min-width: 0; font-weight: 500; }
.sub-bar-count { flex: none; font-size: 0.78rem; opacity: 0.8; }
.cell { position: absolute; border-radius: calc(4px * var(--r)); overflow: hidden; contain: layout style; }
.cell img { width: 100%; height: 100%; object-fit: cover; display: block; }
.cell img.svg { object-fit: contain; padding: 12%; box-sizing: border-box; }
.cell.explicit { overflow: hidden; }
.cell.explicit > img, .cell.explicit :deep(video) { filter: blur(10px); transform: scale(1.06); }
.cell :deep(.hover-player) { border-radius: inherit; }
.cell.sel, .cell.drop-hover { outline: 2px solid var(--selection-border); outline-offset: 2px; overflow: visible; }
.cell.explicit:is(.sel, .drop-hover) { overflow: hidden; }
.cell:is(.sel, .drop-hover) img { border-radius: inherit; }
.cell.focus { outline-width: 3px; }
.cell:hover:not(.sel) { outline: 1px solid var(--input-border); outline-offset: 2px; }
.gray img { filter: grayscale(1); }
.pixelated img { image-rendering: pixelated; }
.band { position: absolute; border: 1px solid var(--accent); background: color-mix(in srgb, var(--accent) 15%, transparent); pointer-events: none; }
.empty { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; }
</style>
