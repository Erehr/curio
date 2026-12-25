// Fingers on an opened picture, video or song: two zoom a picture and one moves it while it is larger than the stage; otherwise a swipe goes to the next or previous item once the finger lifts, with nothing going along with it and not from a video in full screen, and on a phone one pulls the Inspector up.
import { computed, onBeforeUnmount, ref } from 'vue'
import { S } from '../app/state.js'
import { letGoInspector, pullInspector } from '../layout/arrangement.js'
import { DOUBLE_TAP_MS, STILL_PX, swiped } from '../shared/touch.js'
import { forSides, sideOf } from './sides.js'
import { V, atFit, fit, isPicture, isPlayer, isVideo, overflows, panTo, step, zoomAround, zoomFromPercent } from './viewerControls.js'

const TAP_MS = 300
const DOUBLE_ZOOM = 2.5
// a click has the time its finger lifted, however late it comes
const CLICK_MS = 100

/** `fromMiddle({ clientX, clientY })`: a point of the screen measured from the middle of the stage. */
export function useFingers({ fromMiddle }) {
  const points = new Map()
  let start = null
  let mode = null
  let last = null
  let tapped = null
  let free = false
  let stepped = -Infinity
  // the picture goes to where a double tap put it rather than being there at once
  const gliding = ref(false)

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
    gliding.value = false
    if (e.pointerType !== 'touch') return false
    if (!usable.value || points.size > 1) return true
    points.set(e.pointerId, { x: e.clientX, y: e.clientY })
    if (points.size === 1) {
      begin({ x: e.clientX, y: e.clientY })
      free = forSides(e)
      window.addEventListener('pointermove', move)
      window.addEventListener('pointerup', up)
      window.addEventListener('pointercancel', up)
    } else {
      if (mode === 'up') letGoInspector(false)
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
      mode = isPicture.value && overflows() ? 'pan' : S.itemWindow || (S.fullscreen && isVideo.value) ? 'none' : Math.abs(dx) > Math.abs(dy) ? 'x' : S.phone && dy < 0 ? 'up' : 'none'
    }
    if (mode === 'pan') panTo({ x: start.pan.x + dx, y: start.pan.y + dy })
    else if (mode === 'up') pullInspector(Math.max(0, -dy))
  }
  function up(e) {
    const p = points.get(e.pointerId)
    if (!p || !points.delete(e.pointerId)) return
    // the finger left after a pinch goes on moving the picture
    if (points.size) return begin([...points.values()][0], 'pan')
    release()
    const lifted = e.type === 'pointerup'
    const [dx, dy, ms] = [p.x - start.x, p.y - start.y, performance.now() - start.at]
    if (mode === 'up') letGoInspector(lifted && dy < 0 && swiped(dy, ms))
    else if (mode === 'x' && lifted && swiped(dx, ms)) step(dx < 0 ? 1 : -1)
    else if (!mode && lifted && ms < TAP_MS) tap(e)
  }
  // a second one soon after zooms there, or fits the picture again; with Settings › Controls › sides on, one on a side of a picture shown whole goes to the item there
  function tap(e) {
    if (!isPicture.value) return
    const side = S.ui.sideClicks && free && !S.itemWindow && !overflows() && sideOf(fromMiddle(e)[0] + V.stageW / 2, V.stageW)
    if (side) {
      tapped = null
      stepped = e.timeStamp
      return step(side)
    }
    const twice = tapped && e.timeStamp - tapped.at < DOUBLE_TAP_MS && Math.hypot(e.clientX - tapped.x, e.clientY - tapped.y) < 40
    tapped = twice ? null : { x: e.clientX, y: e.clientY, at: e.timeStamp }
    if (!twice) return
    gliding.value = true
    if (!atFit.value && overflows()) fit()
    else zoomAround(Math.max(V.zoom * DOUBLE_ZOOM, zoomFromPercent(100)), ...fromMiddle(e))
  }
  // a flick the browser took for scrolling would cost the next tap its click
  const claim = (e) => usable.value && e.cancelable && e.preventDefault()
  // the click after a tap that went to another item would play or pause that one
  const clicked = (e) => e.timeStamp - stepped < CLICK_MS && e.stopPropagation()
  function release() {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
  }
  /** Lets go of everything, as when a finger held down opens the menu. */
  function drop() {
    if (mode === 'up' && points.size) letGoInspector(false)
    points.clear()
    release()
  }
  onBeforeUnmount(drop)
  return { usable, gliding, down, claim, clicked, drop }
}
