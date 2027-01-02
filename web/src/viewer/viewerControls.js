// What is on show in an opened item, shared by the viewer and the toolbar widgets that drive it.
import { computed, reactive, ref } from 'vue'
import { getCurrentWindow } from '../platform/windowFrame.js'
import { S } from '../app/state.js'
import { openItem } from '../library/lifecycle.js'
import { saveUi } from '../app/preferences.js'
import { stepViewer, viewerFile } from './session.js'
import { toast } from '../app/notify.js'
import { fitBox, isRaw, isSvg, kindOf, renderedAs, textModesFor } from '../formats/index.js'
import { rotateItem } from '../actions/actions.js'
import { errorText } from '../platform/ipc.js'

// `live`: a Live Photo's clip plays over its still; `alt`: the other file of a RAW and JPEG pair is shown; `rawMode`: per-item RAW policy override (`null` follows S.ui.rawPreview)
export const V = reactive({ zoom: 1, pan: { x: 0, y: 0 }, rotation: 0, flip: false, stageW: 0, stageH: 0, live: false, alt: false, rawMode: null, rawActual: '' })

export const viewerItem = computed(() => {
  void S.itemsVer
  return S.viewer ? S.items.get(S.viewer.id) : null
})
// the file on show, which may be one grouped into the item or the other of a RAW / JPEG pair: its kind picks the viewer and the toolbar
const shownItem = computed(() => {
  void S.itemsVer
  return S.viewer ? S.items.get(shownId()) || S.items.get(viewerFile()) : null
})
// a Live Photo's clip and a RAW / JPEG pair's other file go with the item's own file
export const liveClip = computed(() => (S.viewer?.file == null ? viewerItem.value?.motion : null))
export const pairFile = computed(() => (S.viewer?.file == null ? viewerItem.value?.pair : null))
export const viewerKind = computed(() => kindOf(shownItem.value))
export const isPicture = computed(() => viewerKind.value === 'image')
export const isRawItem = computed(() => isPicture.value && isRaw(shownItem.value))
export const effectiveRawMode = computed(() => (isRawItem.value ? V.rawMode || S.ui.rawPreview || 'embedded' : null))
export function setRawMode(mode) {
  V.rawMode = mode
}
export function setDefaultRawMode(mode) {
  S.ui.rawPreview = mode
  V.rawMode = null
  saveUi()
}
export const isVideo = computed(() => viewerKind.value === 'video')
export const isPlayer = computed(() => ['video', 'audio'].includes(viewerKind.value))
export const isText = computed(() => viewerKind.value === 'text')
/** What the text on show renders as (`markdown`, `web`, `json`), null when it is only shown as written. */
export const textRendered = computed(() => (isText.value ? renderedAs(shownItem.value?.ext) : null))
export const textModes = computed(() => textModesFor(textRendered.value))

// Optional zoom/fit controller registered by a built-in viewer (Fonts, Reader, 3D models) so v.zoom, v.fit and Ctrl+/-/0 drive it too.
const customZoom = ref(null)
export function setViewerZoom(provider) {
  customZoom.value = provider || null
}
export function clearViewerZoom(owner = null) {
  if (!owner || customZoom.value?.owner === owner) customZoom.value = null
}
export const hasZoom = computed(() => !!customZoom.value?.zoom || isPicture.value || isText.value)
export const hasFit = computed(() => !!customZoom.value?.fit || isPicture.value || isText.value)
export const customZoomProvider = customZoom

const dpr = () => window.devicePixelRatio || 1
const fitted = computed(() => fitBox(shownItem.value, V.stageW, V.stageH, null, shownItem.value?.rotation || 0, true))
/** One step of zoom = this share of the file's pixels; SVG vectors have no fixed pixel grid, so fit is 100%. */
export const fitShare = computed(() => (fitted.value && shownItem.value?.width && !isSvg(shownItem.value) ? (fitted.value.w * dpr()) / shownItem.value.width : 1))
export const percent = computed(() => Math.round(isText.value ? textView.value.zoom * 100 : V.zoom * fitShare.value * 100))
export const zoomRaw = () => (customZoom.value?.zoom ? customZoom.value.zoom.value() : isText.value ? textView.value.zoom * 100 : V.zoom * fitShare.value * 100)
export const zoomValue = computed(() => Math.round(zoomRaw()))
export const zoomUnit = computed(() => customZoom.value?.zoom?.unit || '%')
export const zoomLabel = computed(() => `${zoomValue.value}${zoomUnit.value}`)

// Zoom is felt in ratios: every pixel of the gesture and every bit of wheel multiplies the size by the same amount.
const PERCENT_MIN = 10
const PERCENT_MAX = 1000
// the stops the zoom buttons, keys and menu step through
const PICTURE_STEPS = [10, 25, 50, 75, 100, 125, 150, 200, 300, 400, 600, 800, 1000]
/** A picture already larger or smaller than the limits at fit size may stay at fit size. */
export const clampZoom = (z) => {
  const share = fitShare.value || 1
  return Math.min(Math.max(PERCENT_MAX / 100 / share, 1), Math.max(Math.min(PERCENT_MIN / 100 / share, 1), z))
}
export const zoomFromPercent = (d) => clampZoom(d / 100 / (fitShare.value || 1))
/** The width and height a fitted picture takes on screen, where a quarter turn swaps them. */
const shownSize = (f) => ((shownItem.value?.rotation || 0) % 180 !== 0 ? [f.h, f.w] : [f.w, f.h])
// a small picture opens at its own size, and Fit enlarges it to fill the stage
const fillZoom = computed(() => {
  const f = fitted.value
  if (!f || !V.stageW || !V.stageH) return 1
  const [w, h] = shownSize(f)
  return clampZoom(Math.min(V.stageW / w, V.stageH / h))
})
export const atFit = computed(() => isPicture.value && Math.abs(V.zoom / fillZoom.value - 1) < 0.01)

// the right-button gesture: this many pixels up doubles the size
const GESTURE_DOUBLING_PX = 160
export function gesturePercent(startPercent, up) {
  const wanted = startPercent * 2 ** (up / GESTURE_DOUBLING_PX)
  return Math.min(Math.max(PERCENT_MAX, startPercent), Math.max(Math.min(PERCENT_MIN, startPercent), wanted))
}
export function zoomDragValue(start, by) {
  const z = customZoom.value?.zoom
  const [lo, hi] = z ? [z.min, z.max] : isText.value ? [TEXT_MIN, TEXT_MAX] : [PERCENT_MIN, PERCENT_MAX]
  const wanted = start * 2 ** (by / GESTURE_DOUBLING_PX)
  return Math.min(Math.max(hi, start), Math.max(Math.min(lo, start), wanted))
}

// the wheel: this much of its movement doubles the size, however finely a touchpad reports it
const WHEEL_DOUBLING = 500
export const wheelFactor = (deltaY) => 2 ** (-deltaY / WHEEL_DOUBLING)

/** How far a picture of this zoom may sit from the middle: none while it fits on that side. */
function roomAt(f, z) {
  const [w, h] = shownSize(f)
  return [Math.max(0, (w * z - V.stageW) / 2), Math.max(0, (h * z - V.stageH) / 2)]
}
/** Whether the picture is larger than the stage, so there is more of it to move to. */
export const overflows = () => !!fitted.value && roomAt(fitted.value, V.zoom).some((room) => room > 1)
function clampPan(pan, z) {
  const f = fitted.value
  if (!f) return pan
  const [roomX, roomY] = roomAt(f, z)
  return { x: Math.max(-roomX, Math.min(roomX, pan.x)), y: Math.max(-roomY, Math.min(roomY, pan.y)) }
}
/** Moves the picture, as far as its edges allow: every zoom and drag keeps to the same bounds, so the next one starts where this one left it. */
export function panTo(pan) {
  V.pan = clampPan(pan, V.zoom)
}

/** Zoom keeping the point of the picture under the pointer there, as far as its edges allow; (px, py) is measured from the middle of the stage. */
export function zoomAround(z, px, py) {
  const next = clampZoom(z)
  const k = next / V.zoom
  V.pan = clampPan({ x: px - (px - V.pan.x) * k, y: py - (py - V.pan.y) * k }, next)
  V.zoom = next
}
function setZoomCentered(z) {
  V.pan = clampPan({ x: V.pan.x * (z / V.zoom), y: V.pan.y * (z / V.zoom) }, z)
  V.zoom = z
}

export function oneToOne() {
  if (isText.value) return setTextZoom(1)
  V.zoom = zoomFromPercent(100)
  V.pan = { x: 0, y: 0 }
}
export function fit() {
  if (customZoom.value?.zoom?.reset) return customZoom.value.zoom.reset()
  if (customZoom.value?.fit) return customZoom.value.fit.run()
  if (isText.value) return setTextZoom(1)
  V.zoom = fillZoom.value
  V.pan = { x: 0, y: 0 }
}
export function toggleFit() {
  if (customZoom.value?.fit) return customZoom.value.fit.run()
  if (isPicture.value && !atFit.value) fit()
  else oneToOne()
}
export const DOUBLE_ZOOM = 2.5
/** What a double click does to a picture, `px`, `py` from the middle of the stage: its original size with that point staying where it is, or fitted again. Where both are the same size it zooms in. */
export function zoomHere(px, py) {
  const full = zoomFromPercent(100)
  if (!atFit.value) fit()
  else if (full > V.zoom * 1.01) zoomAround(full, px, py)
  else if (full < V.zoom * 0.99) oneToOne()
  else zoomAround(V.zoom * DOUBLE_ZOOM, px, py)
}
// text steps through the sizes a browser steps through
const TEXT_STEPS = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400]
export const zoomSteps = computed(() => customZoom.value?.zoom?.steps || (isText.value ? TEXT_STEPS : PICTURE_STEPS))
export function zoomTo(d) {
  if (customZoom.value?.zoom) customZoom.value.zoom.set(d)
  else if (isText.value) setTextZoom(d / 100)
  else if (isPicture.value) setZoomCentered(zoomFromPercent(d))
}
export function zoomStep(dir) {
  if (!hasZoom.value) return
  const now = zoomRaw()
  const next = dir > 0 ? zoomSteps.value.find((p) => p > now + 0.5) : zoomSteps.value.findLast((p) => p < now - 0.5)
  if (next != null) zoomTo(next)
}

// Text: one size, wrapping, line numbers and colours for every file, and a view for each kind that renders, kept with the settings.
const TEXT_MIN = 50
const TEXT_MAX = 400
export const textView = computed(() => S.ui.textView)
export function setTextView(key, value) {
  S.ui.textView = { ...S.ui.textView, [key]: value }
  saveUi()
}
export const setTextZoom = (z) => setTextView('zoom', Math.min(TEXT_MAX / 100, Math.max(TEXT_MIN / 100, z)))
export const textPercentFrom = (d) => Math.min(TEXT_MAX, Math.max(TEXT_MIN, d))
// Markdown, web pages and JSON each keep their own view
const modeKey = (rendered) => (rendered === 'web' ? 'modeWeb' : rendered === 'json' ? 'modeJson' : 'mode')
/** The view of a text file of this kind (`renderedAs`), one it has even when the one kept is another kind's. */
export function textModeFor(rendered) {
  const modes = textModesFor(rendered)
  const kept = textView.value[modeKey(rendered)]
  return modes.includes(kept) ? kept : modes[0] || 'source'
}
export const textMode = computed(() => textModeFor(textRendered.value))
export const setTextMode = (mode) => setTextView(modeKey(textRendered.value), mode)
export function nextTextMode() {
  const modes = textModes.value
  if (modes.length) setTextMode(modes[(modes.indexOf(textMode.value) + 1) % modes.length])
}
/** Whether the text on show is drawn as written, where wrapping, line numbers and colours apply. */
export const textAsWritten = computed(() => isText.value && textMode.value !== 'rendered')
export function toggleText(key) {
  if (textAsWritten.value) setTextView(key, !textView.value[key])
}
// the text's scrolling pane, for the keys that scroll it
let textPane = null
export const setTextPane = (el) => (textPane = el)
/** Scrolls the text on show: `top`, `bottom`, or a page up (-1) or down (1). False when no text is open. */
export function scrollText(how) {
  if (!isText.value || !textPane?.isConnected) return false
  const page = textPane.clientHeight * 0.9
  textPane.scrollTo({ top: how === 'top' ? 0 : how === 'bottom' ? textPane.scrollHeight : textPane.scrollTop + how * page, behavior: typeof how === 'number' ? 'smooth' : 'instant' })
  return true
}
// ItemViewer.vue is on screen, so R and H turn and mirror what it shows
let mounted = false
export const setViewerMounted = (on) => (mounted = on)
export const viewerMounted = () => mounted
export function rotate() {
  if (isVideo.value) V.rotation = (V.rotation + 90) % 360
  else if (isPicture.value) rotateItem(shownId()).catch((e) => toast(errorText(e), 'error'))
}
export function flip() {
  V.flip = !V.flip
}
export function toggleStrip() {
  S.ui.viewerStrip = !S.ui.viewerStrip
  saveUi()
}
/** Beside an item on a phone there is no room for it. */
export const stripSide = () => (S.phone ? 'bottom' : S.ui.viewerStripSide || 'bottom')
export const step = (d) => stepViewer(d)
export function closeViewer() {
  if (S.fullscreen) S.fullscreen = false
  else if (S.itemWindow) getCurrentWindow().close().catch(() => {})
  else S.viewer = null
}
// the file shown: with RAW / JPEG switched, the item's pair
export const shownId = () => (V.alt && pairFile.value) || viewerFile()
export const revealItem = () => S.viewer && openItem(shownId(), 'reveal')
export const openExternally = () => S.viewer && openItem(shownId(), 'open')
