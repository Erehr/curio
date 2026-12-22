// Fingers on an opened picture, video or song: two zoom a picture and one moves it while it is larger than the stage; otherwise a swipe goes to the next or previous item, down closes and up shows the Inspector on a phone.
import { computed, onBeforeUnmount, reactive } from 'vue'
import { S } from '../app/state.js'
import { V, atFit, closeViewer, fit, isPicture, isPlayer, overflows, panTo, step, zoomAround, zoomFromPercent } from './viewerControls.js'

const STILL_PX = 10
const SWIPE_PX = 70
// a short quick flick counts as a swipe too, in px per ms
const FLICK = 0.45
const TAP_MS = 300
const DOUBLE_ZOOM = 2.5
const SLIDE_MS = 160

/** `fromMiddle({ clientX, clientY })`: a point of the screen measured from the middle of the stage. */
export function useFingers({ fromMiddle }) {
  const points = new Map()
  // how far the item has been carried by a swipe; `on` while the finger holds it
  const swipe = reactive({ x: 0, y: 0, on: false })
  let start = null
  let mode = null
  let last = null
  let tapped = null
  let tapTimer = null
  let slideTimer = null

  const usable = computed(() => isPicture.value || isPlayer.value)
  const style = computed(() => (swipe.on || swipe.x || swipe.y ? { transform: `translate(${swipe.x}px, ${swipe.y}px)`, transition: swipe.on ? 'none' : `transform ${SLIDE_MS}ms ease-out` } : undefined))
  const rest = () => Object.assign(swipe, { x: 0, y: 0, on: false })

  function spread() {
    const [a, b] = points.values()
    return { apart: Math.hypot(a.x - b.x, a.y - b.y), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
  }
  const begin = (p, as = null) => {
    start = { ...p, pan: { ...V.pan }, at: performance.now() }
    mode = as
  }

  /** True when the press is a finger's and handled here. */
  function down(e) {
    if (e.pointerType !== 'touch') return false
    if (!usable.value || points.size > 1) return true
    points.set(e.pointerId, { x: e.clientX, y: e.clientY })
    if (points.size === 1) {
      begin({ x: e.clientX, y: e.clientY })
      window.addEventListener('pointermove', move)
      window.addEventListener('pointerup', up)
      window.addEventListener('pointercancel', up)
    } else {
      rest()
      mode = 'pinch'
      last = spread()
    }
    return true
  }
  function move(e) {
    const p = points.get(e.pointerId)
    if (!p) return
    p.x = e.clientX
    p.y = e.clientY
    if (mode === 'pinch') {
      if (points.size !== 2 || !isPicture.value) return
      const now = spread()
      panTo({ x: V.pan.x + now.x - last.x, y: V.pan.y + now.y - last.y })
      zoomAround(V.zoom * (now.apart / last.apart), ...fromMiddle({ clientX: now.x, clientY: now.y }))
      last = now
      return
    }
    const dx = p.x - start.x
    const dy = p.y - start.y
    if (!mode) {
      if (Math.hypot(dx, dy) < STILL_PX) return
      mode = isPicture.value && overflows() ? 'pan' : S.itemWindow ? 'none' : Math.abs(dx) > Math.abs(dy) ? 'x' : 'y'
    }
    if (mode === 'pan') panTo({ x: start.pan.x + dx, y: start.pan.y + dy })
    else if (mode === 'x' || mode === 'y') Object.assign(swipe, { x: mode === 'x' ? dx : 0, y: mode === 'y' ? dy : 0, on: true })
  }
  function up(e) {
    const p = points.get(e.pointerId)
    if (!p || !points.delete(e.pointerId)) return
    // the finger left after a pinch goes on moving the picture
    if (points.size) return begin([...points.values()][0], 'pan')
    release()
    if (e.type !== 'pointerup') return rest()
    const d = mode === 'x' ? swipe.x : swipe.y
    const ms = performance.now() - start.at
    const far = Math.abs(d) > SWIPE_PX || (Math.abs(d) > STILL_PX && Math.abs(d) / ms > FLICK)
    if (mode === 'x' && far) return slideTo(d < 0 ? 1 : -1)
    if (mode === 'y' && far) {
      if (d > 0) return closeViewer()
      if (S.phone) S.drawer = 'inspector'
    }
    rest()
    if (!mode && ms < TAP_MS) tap(e)
  }
  // the item goes off to the side and the next one takes its place, or it comes back when there is none
  function slideTo(d) {
    const was = S.viewer
    Object.assign(swipe, { x: -d * V.stageW, on: false })
    clearTimeout(slideTimer)
    slideTimer = setTimeout(() => {
      if (S.viewer === was) step(d)
      if (S.viewer !== was) swipe.on = true
      swipe.x = 0
      requestAnimationFrame(rest)
    }, SLIDE_MS)
  }
  // a second tap soon after zooms there or fits the picture again; a single one leaves the picture alone on the screen, or brings the rest back
  function tap(e) {
    if (!isPicture.value) return
    const twice = tapped && Math.hypot(e.clientX - tapped.x, e.clientY - tapped.y) < 40
    clearTimeout(tapTimer)
    tapped = twice ? null : { x: e.clientX, y: e.clientY }
    if (twice) {
      if (!atFit.value && overflows()) fit()
      else zoomAround(Math.max(V.zoom * DOUBLE_ZOOM, zoomFromPercent(100)), ...fromMiddle(e))
      return
    }
    tapTimer = setTimeout(() => {
      tapped = null
      V.alone = !V.alone
    }, TAP_MS)
  }
  // a flick the browser took for scrolling would cost the next tap its click
  const claim = (e) => usable.value && e.cancelable && e.preventDefault()
  function release() {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
  }
  /** Lets go of everything, as when a finger held down opens the menu. */
  function drop() {
    points.clear()
    release()
    rest()
  }
  onBeforeUnmount(() => {
    drop()
    clearTimeout(tapTimer)
    clearTimeout(slideTimer)
    V.alone = false
  })
  return { usable, style, down, claim, drop }
}
