<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { call, errorText, on } from '../platform/ipc.js'
import { remote } from '../platform/webBridge.js'
import { toast } from '../app/notify.js'
import { thumbOf } from './index.js'
import { pageOp } from './linkPage.js'
import { closeViewer } from '../viewer/viewerControls.js'
import AppIcon from '../shared/AppIcon.vue'

// Saved links: YouTube plays in place, other pages load in the viewer, in a web view of their own laid over the stage.
const props = defineProps({ item: Object, compact: Boolean })
const knownUrl = (id) => (id != null && S.detail?.asset?.id === id && S.detail.asset.source_url ? S.detail.asset.source_url : null)
const link = ref(knownUrl(props.item?.id))
const pending = ref(!link.value)
const covered = ref(false)
// a 1:1 JPEG snapshot painted underneath the live child web view while the pointer is in Curio's chrome or an overlay is open, so hiding the child web view reveals an already-composited frame with zero paint delay
const snap = ref(null)
let snapKey = ''
let snapAt = 0
let snapGen = 0
let snapDirty = true
let snapTask = null
let uncoverTimer = null
// true from the moment we start un-hiding the child web view until its compositor has settled, so CapturePreview never snapshots a hidden or mid-show surface
let restoring = false
let restoreTimer = null
const WARM_TTL_MS = 1500
const UNCOVER_MS = 120
const RESTORE_SETTLE_MS = 150
function clearSnap() {
  if (!snap.value) return
  URL.revokeObjectURL(snap.value)
  snap.value = null
  snapKey = ''
}
function decodeImage(src) {
  return new Promise((resolve) => {
    const img = new Image()
    img.src = src
    if (img.decode) img.decode().then(resolve, resolve)
    else img.onload = img.onerror = resolve
  })
}
const twoFrames = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
async function fetchSnapshot() {
  let blobUrl = null
  try {
    const buf = await call('viewer_page_snapshot')
    const bytes = buf instanceof ArrayBuffer ? buf : buf?.buffer
    if (!bytes?.byteLength) return null
    blobUrl = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }))
    await decodeImage(blobUrl)
    return blobUrl
  } catch {
    if (blobUrl) URL.revokeObjectURL(blobUrl)
    return null
  }
}
/** Captures the live child web view and paints it into `.page-slot` underneath the child web view while it is still visible. */
function refreshUnderlay(force = false) {
  if (!shown || covered.value || uncoverTimer || restoring || snapTask) return
  const r = rect()
  if (!r) return
  const key = JSON.stringify(r)
  if (!force && !snapDirty && snap.value && snapKey === key && Date.now() - snapAt < WARM_TTL_MS) return
  snapDirty = false
  const myUrl = shown
  const task = (async () => {
    const blobUrl = await fetchSnapshot()
    if (!blobUrl) return
    if (gone || shown !== myUrl || restoring || (snapKey && snapKey !== key && covered.value)) {
      URL.revokeObjectURL(blobUrl)
      return
    }
    if (!covered.value && JSON.stringify(rect()) !== key) {
      URL.revokeObjectURL(blobUrl)
      return
    }
    const old = snap.value
    snap.value = blobUrl
    snapKey = key
    snapAt = Date.now()
    if (old) URL.revokeObjectURL(old)
  })().finally(() => {
    if (snapTask === task) snapTask = null
  })
  snapTask = task
}
/** Hides the child web view immediately when an up-to-date underlay is already composited beneath it; otherwise captures, waits for two paint frames, then hides. */
async function hideWithSnapshot(gen, prevKey) {
  if (snap.value && snapKey === prevKey && !snapDirty && !snapTask) {
    pageOp({ op: 'place', rect: null }).catch(() => {})
    return
  }
  if (snapTask) {
    await snapTask
    if (gen !== snapGen) return
    if (snap.value && snapKey === prevKey && !snapDirty) {
      await nextTick()
      await twoFrames()
      if (gen !== snapGen) return
      pageOp({ op: 'place', rect: null }).catch(() => {})
      return
    }
  }
  const blobUrl = await fetchSnapshot()
  if (gen !== snapGen) {
    if (blobUrl) URL.revokeObjectURL(blobUrl)
    return
  }
  if (blobUrl) {
    const old = snap.value
    snap.value = blobUrl
    snapKey = prevKey
    snapAt = Date.now()
    snapDirty = false
    if (old) URL.revokeObjectURL(old)
    await nextTick()
    await twoFrames()
    if (gen !== snapGen) return
  }
  pageOp({ op: 'place', rect: null }).catch(() => {})
}
const thumb = computed(() => thumbOf(props.item))
const ytId = computed(() => {
  const m = (link.value || '').match(/(?:youtube\.com\/(?:watch\?(?:.*&)?v=|shorts\/|embed\/|live\/|v\/)|youtu\.be\/|youtube-nocookie\.com\/embed\/)([A-Za-z0-9_-]{11})/)
  return m ? m[1] : null
})
watch(() => props.item?.id, async (id) => {
  const cached = knownUrl(id)
  if (cached) {
    link.value = cached
    pending.value = false
    return
  }
  pending.value = true
  try {
    const url = (await call('asset_detail', { id })).asset.source_url
    if (props.item?.id === id) link.value = url
  } catch {
    if (props.item?.id === id) link.value = null
  } finally {
    if (props.item?.id === id) pending.value = false
  }
}, { immediate: true })
// a click in YouTube's player takes the keys into its frame, where Escape and the viewer's other keys never reach this window; the mouse keeps working there without them
const yt = ref(null)
function keysBack() {
  setTimeout(() => {
    if (yt.value && document.activeElement === yt.value) {
      yt.value.blur()
      window.focus()
    }
  })
}
const openOutside = () => call('open_url', { url: link.value }).catch((e) => toast(errorText(e), 'error'))

// a mail or program's address is shown but not opened: only web pages are
const onWeb = computed(() => /^https?:/i.test(link.value || ''))
// the page's web view is the program's own, for windows on this computer's libraries
const page = computed(() => !remote && !props.compact && onWeb.value && !ytId.value)
const slot = ref(null)
// the address the viewer should show, the one its web view has, and where that lies
let want = null
let shown = null
let waiting = null
const WAIT_MS = 400
let last = ''

// the page's web view lies above everything this window draws, so it steps aside while a menu, picker, popover or dialog is over its place
const OVERLAYS = '.p-dialog-mask, .p-popover, .p-contextmenu, .p-contextmenu-submenu, .p-tieredmenu, .p-menu-overlay, .p-select-overlay, .p-multiselect-overlay, .p-autocomplete-overlay, .p-datepicker-panel, .p-colorpicker-panel, .p-drawer-mask, .p-drawer, .picker, .edit-window, .page-pop, .reveal, .file-drop, .drag-lift, .drag-ghost'
const TIP_GAP = 4
const meets = (a, b) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
/** Keeps tooltips in the surrounding bar or panel so hovering toolbar buttons does not hide the live page; any tooltip that still overlaps falls back to stepping the page aside. */
function keepTooltipsClear(r) {
  for (const tip of document.querySelectorAll('.p-tooltip')) {
    const tr = tip.getBoundingClientRect()
    if (tr.width < 1 || tr.height < 1 || !meets(tr, r)) continue
    const anchor = [...document.querySelectorAll(':hover')].reverse().find((n) => n.$_ptooltipId === tip.id) || (document.activeElement?.$_ptooltipId === tip.id ? document.activeElement : null)
    const a = anchor?.getBoundingClientRect()
    if (!a) continue
    const move = (left, top) => {
      const curLeft = parseFloat(tip.style.left) || tr.left
      const curTop = parseFloat(tip.style.top) || tr.top
      tip.style.left = `${Math.round(curLeft + (left - tr.left))}px`
      tip.style.top = `${Math.round(curTop + (top - tr.top))}px`
    }
    const beside = (top) => {
      const right = a.right + TIP_GAP
      const left = a.left - TIP_GAP - tr.width
      if (right + tr.width <= innerWidth - TIP_GAP) return move(right, top), true
      if (left >= TIP_GAP) return move(left, top), true
      return false
    }
    if (a.bottom <= r.top + 2 && r.top >= tr.height + 2 * TIP_GAP) {
      const top = Math.max(TIP_GAP, Math.min(r.top - tr.height - TIP_GAP, a.top + (a.height - tr.height) / 2))
      beside(top)
    } else if (a.top >= r.bottom - 2 && innerHeight - r.bottom >= tr.height + 2 * TIP_GAP) {
      const top = Math.min(innerHeight - tr.height - TIP_GAP, Math.max(r.bottom + TIP_GAP, a.top + (a.height - tr.height) / 2))
      beside(top)
    } else if (a.left >= r.right - 2 && innerWidth - r.right >= tr.width + 2 * TIP_GAP) {
      move(Math.min(innerWidth - tr.width - TIP_GAP, Math.max(r.right + TIP_GAP, tr.left)), tr.top)
    } else if (a.right <= r.left + 2 && r.left >= tr.width + 2 * TIP_GAP) {
      move(Math.max(TIP_GAP, Math.min(r.left - tr.width - TIP_GAP, tr.left)), tr.top)
    }
  }
}
/** Where the page goes, in the window's physical pixels; null while it is covered or has no room. */
function rect() {
  const el = slot.value
  if (!el) return null
  const r = el.getBoundingClientRect()
  if (r.width < 2 || r.height < 2) return null
  for (const o of document.querySelectorAll(OVERLAYS)) if (meets(o.getBoundingClientRect(), r)) return null
  keepTooltipsClear(r)
  for (const tip of document.querySelectorAll('.p-tooltip')) if (meets(tip.getBoundingClientRect(), r)) return null
  const k = window.devicePixelRatio || 1
  return [Math.round(r.left * k), Math.round(r.top * k), Math.round(r.width * k), Math.round(r.height * k)]
}
function restoreWebview() {
  clearTimeout(uncoverTimer)
  uncoverTimer = null
  const cur = rect()
  if (!cur || !want || shown !== want) return
  last = JSON.stringify(cur)
  covered.value = false
  restoring = true
  clearTimeout(restoreTimer)
  const gen = ++snapGen
  pageOp({ op: 'place', rect: cur }).catch(() => {}).finally(() => {
    // keep the painted underlay underneath while WebView2 finishes re-presenting its surface; dispose it once settled if the pointer already returned to the webpage
    restoreTimer = setTimeout(() => {
      if (gen !== snapGen) return
      restoring = false
      if (snapDirty && !covered.value) clearSnap()
    }, RESTORE_SETTLE_MS)
  })
}
/** Returning the pointer or wheel to the stage cancels the menu-switch grace window and restores the child web view immediately. */
function restoreNow() {
  if (uncoverTimer) restoreWebview()
}
function sync() {
  if (!want) {
    clearTimeout(uncoverTimer)
    uncoverTimer = null
    clearTimeout(restoreTimer)
    restoreTimer = null
    restoring = false
    snapGen++
    clearSnap()
    covered.value = false
    if (shown) pageOp({ op: 'close' }).catch(() => {})
    shown = null
    last = ''
    return
  }
  const r = rect()
  const key = JSON.stringify(r)
  if (shown !== want) {
    clearTimeout(uncoverTimer)
    uncoverTimer = null
    clearTimeout(restoreTimer)
    restoreTimer = null
    restoring = false
    snapGen++
    clearSnap()
    snapDirty = true
    covered.value = !r
    // a page opens once it has a place to show in
    if (!r) return
    shown = want
    last = key
    const url = want
    pageOp({ op: 'open', url, rect: r }).catch(() => shown === url && (shown = null))
  } else if (!r) {
    // an overlay opened (or replaced another within the uncover grace window)
    if (uncoverTimer) {
      clearTimeout(uncoverTimer)
      uncoverTimer = null
    }
    clearTimeout(restoreTimer)
    restoreTimer = null
    restoring = false
    covered.value = true
    if (key !== last) {
      const prevKey = last
      last = key
      hideWithSnapshot(++snapGen, prevKey)
    }
  } else if (last === 'null') {
    // brief grace period before bringing the child web view back so switching between menus, submenus or dialogs does not flicker
    if (!uncoverTimer) uncoverTimer = setTimeout(restoreWebview, UNCOVER_MS)
  } else if (key !== last) {
    last = key
    clearSnap()
    snapDirty = true
    covered.value = false
    pageOp({ op: 'place', rect: r }).catch(() => {})
  }
}
watch([page, link, pending], ([show, url, wait]) => {
  clearTimeout(waiting)
  // keep the child web view alive across link-to-link steps while asset_detail resolves; a slow answer doesn't leave the last page under the new item
  if (wait) {
    waiting = setTimeout(() => {
      want = null
      sync()
    }, WAIT_MS)
    return
  }
  want = show ? url : null
  sync()
}, { flush: 'post', immediate: true })
watch(slot, (el, prev) => {
  if (prev) ro?.unobserve(prev)
  if (el) ro?.observe(el)
  sync()
})

// the stage moves with panels, the strip and the window without changing size, so its place is checked often
const PLACE_EVERY_MS = 150
let timer = null
let ro = null
let mo = null
let menuMo = null
let raf = 0
let unlisten = null
let gone = false
function syncSoon() {
  sync()
  if (raf) return
  raf = requestAnimationFrame(() => {
    raf = 0
    sync()
  })
}
// watch open context menus for fixed-position submenus added inside them (which extend past the parent menu's box)
function watchMenus() {
  menuMo?.disconnect()
  const menus = document.querySelectorAll('.p-contextmenu, .p-tieredmenu')
  if (!menus.length) return
  menuMo = new MutationObserver(syncSoon)
  for (const m of menus) menuMo.observe(m, { childList: true, subtree: true })
}
function onBodyMutate() {
  watchMenus()
  syncSoon()
}
function onChromeMove(e) {
  if (slot.value?.contains(e.target)) return
  refreshUnderlay()
}
function onChromeLeave() {
  // entering the child web view fires mouseleave on the parent document: dispose the underlay once uncovered and refresh on the next return to the chrome
  snapDirty = true
  if (!covered.value && !uncoverTimer && !restoring) clearSnap()
}
function onWindowBlur() {
  keysBack()
  snapDirty = true
  if (!covered.value && !uncoverTimer && !restoring) clearSnap()
}
onMounted(async () => {
  window.addEventListener('blur', onWindowBlur)
  window.addEventListener('pointermove', onChromeMove, { passive: true })
  document.documentElement.addEventListener('mouseleave', onChromeLeave)
  timer = setInterval(sync, PLACE_EVERY_MS)
  ro = new ResizeObserver(sync)
  if (slot.value) ro.observe(slot.value)
  mo = new MutationObserver(onBodyMutate)
  mo.observe(document.body, { childList: true })
  const shell = document.querySelector('.shell')
  if (shell) mo.observe(shell, { childList: true })
  const content = document.querySelector('.content')
  if (content) mo.observe(content, { childList: true })
  watchMenus()
  const off = await on('viewer-page-key', (key) => key === 'Escape' && shown && closeViewer())
  if (gone) off()
  else unlisten = off
})
onBeforeUnmount(() => {
  gone = true
  clearTimeout(waiting)
  clearTimeout(uncoverTimer)
  clearTimeout(restoreTimer)
  cancelAnimationFrame(raf)
  window.removeEventListener('blur', onWindowBlur)
  window.removeEventListener('pointermove', onChromeMove)
  document.documentElement.removeEventListener('mouseleave', onChromeLeave)
  clearInterval(timer)
  ro?.disconnect()
  mo?.disconnect()
  menuMo?.disconnect()
  unlisten?.()
  want = null
  sync()
})
</script>

<template>
  <iframe v-if="ytId && !pending && !compact" ref="yt" class="frame fills-stage" :src="`https://www.youtube-nocookie.com/embed/${ytId}?autoplay=1&vq=hq1080`" referrerpolicy="strict-origin-when-cross-origin" allow="autoplay; encrypted-media; picture-in-picture; fullscreen" allowfullscreen />
  <div v-else-if="!compact && (page || pending)" ref="slot" class="page-slot fills-stage" @pointermove="restoreNow" @wheel.stop.prevent="restoreNow">
    <img v-if="snap" :src="snap" class="snap" draggable="false" />
    <img v-else-if="covered && thumb" :src="thumb" class="pic fit" draggable="false" />
  </div>
  <div v-else class="link-area">
    <img v-if="thumb" :src="thumb" class="pic" :class="{ compact }" draggable="false" />
    <AppIcon v-else :name="ytId ? 'brand-youtube' : 'world'" :size="compact ? 40 : 72" class="faint" />
    <span v-if="ytId" class="play" :class="{ compact }"><AppIcon name="player-play-filled" :size="compact ? 18 : 28" /></span>
    <div v-if="!compact && link" class="link-bar">
      <span class="ellipsis mono">{{ link }}</span>
      <button v-if="onWeb" class="lb" @click="openOutside"><AppIcon name="external-link" /> {{ $t('formats.link.browser') }}</button>
    </div>
  </div>
</template>

<style scoped>
.frame { position: absolute; inset: 0; width: 100%; height: 100%; border: 0; background: #000; }
.link-area { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; }
/* the backdrop matches the viewer's own background while loading, and shows a 1:1 snapshot (or fitted thumbnail fallback) only while an overlay hides the page */
.page-slot { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; overflow: hidden; background: var(--bg); }
.snap { width: 100%; height: 100%; object-fit: cover; object-position: top left; display: block; }
.pic { max-width: 100%; max-height: 100%; object-fit: contain; }
.pic.fit { width: 100%; height: 100%; }
.pic.compact { border-radius: calc(6px * var(--r)); }
.play { position: absolute; display: flex; align-items: center; justify-content: center; width: round(3.36rem, 1px); height: round(3.36rem, 1px); border-radius: var(--round); background: rgba(0,0,0,.55); color: #fff; pointer-events: none; }
.play.compact { width: round(2.38rem, 1px); height: round(2.38rem, 1px); }
.link-bar { position: absolute; left: 50%; bottom: 1.12rem; transform: translateX(-50%); display: flex; align-items: center; gap: calc(0.56rem * var(--g)); max-width: 90%; padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)) calc(0.42rem * var(--g)) calc(0.84rem * var(--g)); border-radius: calc(10px * var(--r)); background: var(--surface-2); border: 1px solid var(--border); }
.link-bar .mono { font-size: 0.85rem; color: var(--text-muted); max-width: 29.37rem; user-select: text; }
.lb { display: inline-flex; align-items: center; gap: calc(0.42rem * var(--g)); height: round(2.1rem, 1px); padding: 0 calc(0.7rem * var(--g)); border-radius: calc(6px * var(--r)); border: 0; background: var(--button); color: var(--text); font: inherit; cursor: pointer; white-space: nowrap; }
.lb:hover { background: var(--button-hover); }
</style>
