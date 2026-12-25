// Fingers on the grid: a tap opens an item, or selects it and a double tap opens it, as Settings › Controls say, one held down starts picking items, sliding on from there picks those passed over, and two fingers change the size of the cards.
import { onBeforeUnmount } from 'vue'
import { S } from '../app/state.js'
import { byTouch, DOUBLE_TAP_MS } from '../shared/touch.js'
import { loadDetail, pickOne, selectOnly, selectRange, startPicking, stopPicking, toggleSelect } from '../library/selection.js'
import { openViewer } from '../viewer/session.js'

// this near the top or bottom the list scrolls under a sliding finger, faster the nearer it is
const EDGE_PX = 70
const EDGE_SPEED = 0.2

/** `scroller`: the ref of what scrolls; `layout()`: the cards' layout as selectRange takes it; `size()` and `resize(px, x, y)`: the cards' size, changed about that point of the screen. */
export function useTouch({ scroller, layout, size, resize }) {
  let sliding = null
  let pinch = null
  let frame = 0
  let tapped = null

  function tap(i, id) {
    if (S.picking === 'many') return toggleSelect(id, i)
    if (S.ui.tapAction === 'select') {
      const now = performance.now()
      const twice = tapped?.id === id && now - tapped.at < DOUBLE_TAP_MS
      tapped = twice ? null : { id, at: now }
      const picked = S.picking && S.selected.includes(id)
      if (!twice) return picked ? stopPicking() : pickOne(id, i)
      // the first of the two taps deselected one that was selected before
      if (!picked) pickOne(id, i)
    } else {
      S.picking = false
      selectOnly(id, i)
    }
    openViewer(i, id)
  }

  function hold(i, id) {
    startPicking(id, i)
    navigator.vibrate?.(10)
    sliding = { from: i, at: i, had: [...S.selected], x: 0, y: null }
    cancelAnimationFrame(frame)
    frame = requestAnimationFrame(scrollOn)
  }
  function pickTo(x, y) {
    const r = scroller.value?.getBoundingClientRect()
    const cell = document.elementFromPoint(x, r ? Math.max(r.top + 1, Math.min(r.bottom - 1, y)) : y)?.closest('[data-at]')
    const i = cell ? Number(cell.dataset.at) : sliding.at
    if (i === sliding.at) return
    sliding.at = i
    S.anchor = sliding.from
    selectRange(i, layout())
    S.selected = [...new Set([...sliding.had, ...S.selected])]
    loadDetail()
  }
  function scrollOn() {
    if (!sliding) return
    frame = requestAnimationFrame(scrollOn)
    if (sliding.y == null || !scroller.value) return
    const r = scroller.value.getBoundingClientRect()
    const over = Math.min(0, sliding.y - r.top - EDGE_PX) + Math.max(0, sliding.y - r.bottom + EDGE_PX)
    if (!over) return
    scroller.value.scrollTop += over * EDGE_SPEED
    pickTo(sliding.x, sliding.y)
  }

  const apart = (e) => Math.hypot(e.touches[0].clientX - e.touches[1].clientX, e.touches[0].clientY - e.touches[1].clientY)
  // heard at the card pressed itself, which gets the finger's every move even once scrolling has taken it off the page
  const pressed = new Set()
  function start(e) {
    pressed.add(e.target)
    e.target.addEventListener('touchmove', move, { passive: false })
    e.target.addEventListener('touchend', end)
    e.target.addEventListener('touchcancel', end)
    if (e.touches.length !== 2) return
    sliding = null
    pinch = { apart: apart(e), size: size() }
    if (e.cancelable) e.preventDefault()
  }
  function move(e) {
    if (pinch && e.touches.length === 2) {
      if (e.cancelable) e.preventDefault()
      const [a, b] = e.touches
      resize(pinch.size * (apart(e) / pinch.apart), (a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2)
    } else if (sliding) {
      // the list would scroll with the finger
      if (e.cancelable) e.preventDefault()
      sliding.x = e.touches[0].clientX
      sliding.y = e.touches[0].clientY
      pickTo(sliding.x, sliding.y)
    }
  }
  function end(e) {
    sliding = pinch = null
    cancelAnimationFrame(frame)
    if (e?.touches.length) return
    for (const el of pressed) {
      el.removeEventListener('touchmove', move)
      el.removeEventListener('touchend', end)
      el.removeEventListener('touchcancel', end)
    }
    pressed.clear()
  }
  onBeforeUnmount(end)
  return { byTouch, tap, hold, start }
}
