<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, provide, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import { setFullscreen } from '../platform/windowFrame.js'
import { S } from '../app/state.js'
import { L, activeZones } from '../layout/arrangement.js'
import { isPlaced } from '../layout/widgets.js'
import { ensureItems } from '../library/results.js'
import { itemFiles, loadViewerFiles, viewerFile, viewerIdAt, viewerPosition, viewerResults } from './session.js'
import { V, closeViewer, effectiveRawMode, fitShare, flip, gesturePercent, isPicture, isPlayer, isText, isVideo, liveClip, oneToOne, overflows, panTo, setTextZoom, setViewerMounted, shownId, step, stripSide, textPercentFrom, textView, viewerItem, wheelFactor, zoomAround, zoomFromPercent, zoomHere } from './viewerControls.js'
import { playUrl } from '../platform/fileUrls.js'
import { call } from '../platform/ipc.js'
import ItemPreview from '../formats/ItemPreview.vue'
import { releaseMedia } from '../formats/index.js'
import ItemViewerStrip from './ItemViewerStrip.vue'
import ViewerSearch from './ViewerSearch.vue'
import { registerFallbackSearch } from './viewerSearch.js'
import { autoscroll, stopAutoscroll } from './autoscroll.js'
import { forSides, sideOf } from './sides.js'
import { byTouch } from '../shared/touch.js'
import { useFingers } from './useFingers.js'
import ItemMenu from '../library/ItemMenu.vue'
import { shortcutLabel } from '../app/shortcuts.js'
import { preloadAround } from '../formats/imagePool.js'
import { copyFrame, loadSubtitles, saveFrame, setFrameAsThumbnail } from '../formats/playerState.js'
import { t } from '../shared/i18n.js'

// Mouse controls:
//   wheel            → previous / next item, or over a picture what Settings say; over a player's timeline and volume, those (PlayerBar.vue)
//   Ctrl + wheel     → zoom at the pointer
//   right-drag up or down → zoom at where the button went down
//   left-drag → pan;  click on a side of a picture shown whole → next or previous, if Settings say so;  middle-click → scroll over text
//   double-click → original size there or fit, over a video full screen (VideoPlayer.vue), or what Settings say
// Over text the wheel scrolls, Ctrl + wheel and the right-button gesture change its size, and left-drag and double-click select.
// opening the viewer starts as new; stepping to another item keeps the zoom when Settings ask for it
const startView = (opening) => {
  stopAutoscroll()
  V.rotation = 0
  V.live = false
  V.alt = false
  V.flip = false
  V.rawMode = null
  V.rawActual = ''
  if (S.ui.rememberZoom && !opening) return
  V.zoom = 1
  V.pan = { x: 0, y: 0 }
  // on opening, the stage is measured first, in onMounted; when stepping, stageW is already known so compute 1:1 synchronously to avoid a wasted fit-size fetch
  if (!opening) {
    if (V.stageW > 0) startOriginal()
    else nextTick(startOriginal)
  }
}
// a text's size is a setting of its own, kept from file to file
const startOriginal = () => S.ui.defaultImageSize === 'original' && !isText.value && oneToOne()
startView(true)
watch([() => S.viewer?.id, () => S.viewer?.file ?? null], () => startView(false))
// an item on show counts as opened, for Recently used
watch(() => S.viewer?.id, (id) => id != null && call('mark_used', { id }).catch(() => {}), { immediate: true })
// the files grouped into the item, again whenever its row changes (a file grouped in or split off)
watch(
  [() => S.viewer?.id, () => viewerItem.value],
  ([id, row]) => {
    if (id != null && row) loadViewerFiles(id, row.parts)
  },
  { immediate: true },
)
// once this item is decoded (or after a short fallback for non-images), preload its neighbours without competing for PREVIEW_SLOTS
const PRELOAD_FALLBACK_MS = 180
let preloadTimer = null
let preloadWaitingRows = false
function runPreload() {
  clearTimeout(preloadTimer)
  preloadTimer = null
  const el = stage.value
  if (!S.viewer || !el) return
  const ok1 = preloadAround(viewerPosition().pos, el.clientWidth, el.clientHeight, viewerResults().ids)
  const files = itemFiles()
  const ok2 = !files.length || preloadAround(files.indexOf(viewerFile()), el.clientWidth, el.clientHeight, files)
  preloadWaitingRows = !(ok1 && ok2)
}
function schedulePreload() {
  clearTimeout(preloadTimer)
  preloadWaitingRows = false
  if (!S.viewer) return
  const { pos } = viewerPosition()
  ensureItems([-1, 1, 2].map((d) => viewerIdAt(pos + d)).filter((x) => x != null))
  preloadTimer = setTimeout(runPreload, PRELOAD_FALLBACK_MS)
}
function onPreviewLoaded(id) {
  if (id === shownId()) runPreload()
}
watch(() => S.itemsVer, () => {
  if (preloadWaitingRows && S.viewer) runPreload()
})
watch([() => S.viewer?.index, viewerFile, () => itemFiles().length], schedulePreload, { immediate: true })
onBeforeUnmount(() => clearTimeout(preloadTimer))
// a plugin's viewer may have no button for it, and what no button closes stays away on a phone
const stripShown = computed(() => S.ui.viewerStrip && !S.fullscreen && !S.itemWindow && (!S.phone || isPlaced(activeZones(), 'v.strip')))
const stage = ref()
const liveEl = ref()
watch(liveEl, (m, old) => old && releaseMedia(old))
onBeforeUnmount(() => releaseMedia(liveEl.value))
const menu = ref()
const fallbackAnchor = ref()
const fallbackPop = ref()
const fallbackOpen = ref(false)
function closeFallback() {
  if (!fallbackOpen.value) return false
  fallbackPop.value?.hide()
  return true
}
provide('closeCollapsed', closeFallback)
let unregFallback = null

let ro
const measure = () => {
  if (!stage.value) return
  V.stageW = stage.value.clientWidth
  V.stageH = stage.value.clientHeight
}
onMounted(() => {
  ro = new ResizeObserver(measure)
  ro.observe(stage.value)
  measure()
  setViewerMounted(true)
  unregFallback = registerFallbackSearch({
    open() {
      const a = fallbackAnchor.value
      if (!a) return false
      if (fallbackOpen.value) {
        const inp = fallbackPop.value?.container?.querySelector?.('input')
        inp?.focus?.()
        inp?.select?.()
        return true
      }
      fallbackPop.value?.show({ currentTarget: a }, a)
      return true
    },
    close: closeFallback,
  })
  startOriginal()
})
onBeforeUnmount(() => {
  unregFallback?.()
  ro?.disconnect()
  setViewerMounted(false)
})
// on a video the menu starts with what can be done with the frame on show
const mediaItems = () =>
  isVideo.value && S.can.files
    ? [
        { label: t('viewer.menu.frameThumbnail'), icon: 'photo-star', command: setFrameAsThumbnail },
        { label: t('viewer.menu.copyFrame'), icon: 'copy', shortcut: shortcutLabel(S.ui.keys, 'player.copyFrame'), command: copyFrame },
        { label: t('viewer.menu.saveFrame'), icon: 'device-floppy', shortcut: shortcutLabel(S.ui.keys, 'player.saveFrame'), visible: !S.items.get(viewerFile())?.read_only, command: saveFrame },
        { label: t('viewer.menu.loadSubtitles'), icon: 'badge-cc', command: loadSubtitles },
        { separator: true },
      ]
    : []
// Full screen is the viewer over the whole screen with its bar hidden; the picture fits again on the way in and out.
watch(() => S.fullscreen, (on) => {
  setFullscreen(!!on || S.wholeScreen).catch(() => {})
  V.zoom = 1
  V.pan = { x: 0, y: 0 }
})
onBeforeUnmount(() => {
  if (!S.fullscreen) return
  S.fullscreen = false
  // the watch above ends with the viewer, before it would hear of this
  setFullscreen(S.wholeScreen).catch(() => {})
})
const WHEEL_PAGING_MS = 70
let pagingTimer = null
onBeforeUnmount(() => clearTimeout(pagingTimer))
/** A point on screen, measured from the middle of the stage. */
function fromMiddle(e) {
  const r = stage.value.getBoundingClientRect()
  return [e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2]
}
const fingers = useFingers({ fromMiddle })
function wheel(e) {
  if (isText.value) {
    if (e.ctrlKey) {
      e.preventDefault()
      setTextZoom(textView.value.zoom * wheelFactor(e.deltaY))
    }
    return
  }
  e.preventDefault()
  const zoomKey = e.ctrlKey && isPicture.value
  const mode = S.ui.viewerWheel || 'navigate'
  if (e.ctrlKey && !isPicture.value) return
  if (zoomKey || (mode === 'zoom' && isPicture.value)) {
    const [px, py] = fromMiddle(e)
    zoomAround(V.zoom * wheelFactor(e.deltaY), px, py)
    return
  }
  if (mode === 'scroll' && isPicture.value) {
    panTo({ x: V.pan.x - e.deltaX, y: V.pan.y - e.deltaY })
    return
  }
  // the last notch of a burst decides
  clearTimeout(pagingTimer)
  const dir = e.deltaY > 0 || (e.deltaY === 0 && e.deltaX > 0) ? 1 : -1
  pagingTimer = setTimeout(() => step(dir), WHEEL_PAGING_MS)
}

// the right-button gesture: up or down zooms, no movement opens the menu
const GESTURE_STILL_PX = 3
const CLICK_STILL_PX = 5
let rightDragged = false
// a gesture whose button came up outside the window never saw its pointerup, and ends when the next one starts
let endGesture = null
// the picture goes with the mouse
const panning = ref(false)
onBeforeUnmount(() => endGesture?.())
function context(e) {
  fingers.drop()
  if (rightDragged) return
  if (S.viewer) menu.value.show(e)
}
function rightGesture(e) {
  const sx = e.clientX
  const sy = e.clientY
  const [px, py] = fromMiddle(e)
  const text = isText.value
  const percent0 = text ? textView.value.zoom * 100 : V.zoom * fitShare.value * 100
  let zooming = false
  const move = (ev) => {
    const dx = ev.clientX - sx
    const dy = sy - ev.clientY
    if (Math.max(Math.abs(dx), Math.abs(dy)) >= GESTURE_STILL_PX) rightDragged = true
    if (!zooming && Math.abs(dy) <= Math.abs(dx)) return
    zooming = true
    if (text) return setTextZoom(textPercentFrom(gesturePercent(percent0, dy)) / 100)
    // from where the last move left the picture: one anchored at the start would pull back towards it once an edge stops holding it
    zoomAround(zoomFromPercent(gesturePercent(percent0, dy)), px, py)
  }
  const up = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    endGesture = null
  }
  endGesture?.()
  endGesture = up
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
// quick clicks that began with a step stay steps: the next one isn't a double click on whatever came up
let stepped = false
function firstPress(e) {
  if (e.detail < 2) stepped = false
}
function clicked(e) {
  fingers.clicked(e)
  if (stepped && e.detail > 1 && !isPicture.value) e.stopPropagation()
}
// a finger's double tap is for useFingers.js, and some viewers have a double click of their own
function doubleClick(e) {
  if (byTouch() || stepped || e.target.closest?.('button, input, a[href]')) return
  if (S.ui.viewerDoubleClick === 'close') {
    if (isPicture.value || isPlayer.value) closeViewer()
  } else if (isPicture.value) {
    fingers.gliding.value = true
    zoomHere(...fromMiddle(e))
  }
}
function down(e) {
  if (fingers.down(e)) return
  if (e.button === 1) {
    if (isText.value && !e.target.closest?.('a[href]')) autoscroll(e, e.target.closest?.('.pane'))
    return
  }
  if (!isPicture.value && !isText.value) return
  rightDragged = false
  if (e.button === 2) {
    if (S.ui.rightDragZoom !== false) rightGesture(e)
    return
  }
  if (!isPicture.value) return
  const sx = e.clientX
  const sy = e.clientY
  const pan0 = { ...V.pan }
  panning.value = overflows()
  // zoomed in, a click is the end of a drag as often as not
  let still = S.ui.sideClicks && !overflows() && !S.itemWindow && forSides(e)
  const move = (ev) => {
    if (Math.hypot(ev.clientX - sx, ev.clientY - sy) > CLICK_STILL_PX) still = false
    panTo({ x: pan0.x + ev.clientX - sx, y: pan0.y + ev.clientY - sy })
  }
  const up = (ev) => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    endGesture = null
    panning.value = false
    const side = still && ev?.type === 'pointerup' && sideOf(fromMiddle(ev)[0] + V.stageW / 2, V.stageW)
    if (!side) return
    stepped = true
    step(side)
  }
  endGesture?.()
  endGesture = up
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}
</script>

<template>
  <div class="viewer" :class="['strip-' + stripSide(), { show: S.fullscreen, pixelated: S.ui.pixelated, gray: L().grayscale, checker: S.ui.transparency }]">
    <div ref="stage" class="stage" :class="{ player: isPlayer, fingers: fingers.usable.value, pans: isPicture && overflows(), panning, glides: fingers.gliding.value }" @wheel="wheel" @touchmove="fingers.claim" @pointerdown="down" @dblclick="doubleClick" @mousedown.capture="firstPress" @click.capture="clicked" @transitionend="fingers.gliding.value = false" @contextmenu.prevent="context">
      <ItemPreview :id="shownId()" :zoom="V.zoom" :pan="V.pan" :rotation="V.rotation" :flip="V.flip" :raw-mode="effectiveRawMode" @loaded="onPreviewLoaded" @raw-source="(src) => (V.rawActual = src)" />
      <video v-if="V.live && liveClip" ref="liveEl" class="live-clip" :src="playUrl(liveClip)" autoplay :muted="S.ui.hoverMuted !== false" @ended="V.live = false" @pointerdown.stop @dblclick.stop="V.live = false" />
      <span ref="fallbackAnchor" class="search-fallback" aria-hidden="true" />
      <Popover ref="fallbackPop" class="list-pop" @show="fallbackOpen = true" @hide="fallbackOpen = false">
        <div class="search-fallback-body"><ViewerSearch v-if="fallbackOpen" popup /></div>
      </Popover>
    </div>
    <ItemMenu ref="menu" :top="mediaItems" />
    <ItemViewerStrip v-if="stripShown" :side="stripSide()" />
  </div>
</template>

<style scoped>
.viewer { position: absolute; inset: 0; display: flex; flex-direction: column; }
/* every kind of item fills the stage to the window's edges */
.stage { flex: 1; min-height: 0; min-width: 0; position: relative; }
.stage.pans { cursor: grab; }
.stage.panning { cursor: grabbing; }
.viewer.strip-left, .viewer.strip-right { flex-direction: row; }
.viewer.strip-left > :deep(.viewer-strip) { order: -1; }
.viewer .stage.player { cursor: default; }
.live-clip { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: contain; z-index: 1; background: transparent; }
.viewer .stage:has(.viewer-page), .viewer .stage:has(.fills-stage) { cursor: default; }
.viewer.show { position: fixed; z-index: 1000; background: #000; }
.stage.fingers { touch-action: none; }
.stage.glides :deep(.image-box) { transition: transform calc(var(--anim) * 1.5) ease-out; }
.viewer.pixelated :deep(img) { image-rendering: pixelated; }
.viewer.gray :deep(img), .viewer.gray :deep(video) { filter: grayscale(1); }
/* only behind a picture that has loaded, where its transparent parts show it; never as a stand-in */
.viewer.checker :deep(.holder:not(:empty)) { background: conic-gradient(#3a3b3e 25%, #2c2d30 0 50%, #3a3b3e 0 75%, #2c2d30 0) 0 0 / 24px 24px; }
.search-fallback { position: absolute; top: 0; right: calc(0.7rem * var(--g)); width: 1px; height: 1px; pointer-events: none; }
.search-fallback-body { width: round(26.57rem, 1px); display: flex; flex-direction: column; }
</style>
