// Fingers on an opened picture, video or song: two zoom a picture and one moves it while it is larger than the stage; otherwise a swipe goes to the next or previous item, down closes and up shows the Inspector on a phone, all once the finger lifts and with nothing going along with it.
import { computed, onBeforeUnmount } from 'vue'
import { S } from '../app/state.js'
import { swiped } from '../shared/touch.js'
import { V, atFit, closeViewer, fit, isPicture, isPlayer, overflows, panTo, step, zoomAround, zoomFromPercent } from './viewerControls.js'

const STILL_PX = 10
const TAP_MS = 300
// from one lift to the next
const DOUBLE_MS = 350
const DOUBLE_ZOOM = 2.5

/** `fromMiddle({ clientX, clientY })`: a point of the screen measured from the middle of the stage. */
export function useFingers({ fromMiddle }) {
  const points = new Map()
  let start = null
  let mode = null
  let last = null
  let tapped = null

  const usable = computed(() => isPicture.value || isPlayer.value)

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
  }
  function up(e) {
    const p = points.get(e.pointerId)
    if (!p || !points.delete(e.pointerId)) return
    // the finger left after a pinch goes on moving the picture
    if (points.size) return begin([...points.values()][0], 'pan')
    release()
    if (e.type !== 'pointerup') return
    const d = mode === 'x' ? p.x - start.x : p.y - start.y
    const ms = performance.now() - start.at
    if (!mode && ms < TAP_MS) return tap(e)
    if ((mode !== 'x' && mode !== 'y') || !swiped(d, ms)) return
    if (mode === 'x') step(d < 0 ? 1 : -1)
    else if (d > 0) closeViewer()
    else if (S.phone) S.drawer = 'inspector'
  }
  // a second tap soon after zooms there, or fits the picture again
  function tap(e) {
    if (!isPicture.value) return
    const twice = tapped && e.timeStamp - tapped.at < DOUBLE_MS && Math.hypot(e.clientX - tapped.x, e.clientY - tapped.y) < 40
    tapped = twice ? null : { x: e.clientX, y: e.clientY, at: e.timeStamp }
    if (!twice) return
    if (!atFit.value && overflows()) fit()
    else zoomAround(Math.max(V.zoom * DOUBLE_ZOOM, zoomFromPercent(100)), ...fromMiddle(e))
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
  }
  onBeforeUnmount(drop)
  return { usable, down, claim, drop }
}
