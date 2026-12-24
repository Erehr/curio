// Fingers on a book: a way sideways, which a browser takes for its own Back and closes the book, so where nothing scrolls sideways the book has it, one up that brings the Inspector, and two that pinch.
import { S } from '../app/state.js'
import { letGoInspector, pullInspector } from '../layout/arrangement.js'
import { swiped } from '../shared/touch.js'

const STILL_PX = 5
// a finger that rested this long before it moved asks for a menu or selects text
const RESTED_MS = 500

/** Where a touch is in the window, also one on a page in a frame, which may be scaled. */
function inWindow(touch) {
  const frame = touch.target.ownerDocument?.defaultView?.frameElement
  if (!frame) return [touch.clientX, touch.clientY]
  const r = frame.getBoundingClientRect()
  const k = frame.offsetWidth ? r.width / frame.offsetWidth : 1
  return [r.left + touch.clientX * k, r.top + touch.clientY * k]
}
function spread(e) {
  const [a, b] = [inWindow(e.touches[0]), inWindow(e.touches[1])]
  return { apart: Math.hypot(a[0] - b[0], a[1] - b[1]) || 1, x: (a[0] + b[0]) / 2, y: (a[1] + b[1]) / 2 }
}

/** Listens on `el`, an element or a frame's document. `free(dx)` tells whether nothing there scrolls that way now, `turn(dx)` hears a swipe, `still()` tells whether nothing there scrolls up or down, so that on a phone a way up pulls the Inspector, and `pinch(k, x, y, dx, dy)` two fingers that went `k` times as far apart about a point of the window, itself moved by `dx` and `dy`. */
export function bookFingers(el, { free = () => true, turn, still, pinch } = {}) {
  let one = null
  let two = null
  // heard at what was pressed, which gets every move even once a sharper page has taken its place
  const pressed = new Set()
  function start(e) {
    if (!pressed.has(e.target)) {
      pressed.add(e.target)
      e.target.addEventListener('touchmove', move, { passive: false })
      e.target.addEventListener('touchend', end)
      e.target.addEventListener('touchcancel', end)
    }
    if (one?.on === 'up') letGoInspector(false)
    // the screen's own measure, as a frame may go along with the finger
    const { screenX: x, screenY: y } = e.touches[0]
    one = e.touches.length === 1 ? { x, y, at: e.timeStamp, dx: 0, dy: 0, on: null } : null
    two = e.touches.length === 2 && pinch ? spread(e) : null
  }
  function move(e) {
    if (two && e.touches.length === 2) {
      if (e.cancelable) e.preventDefault()
      const now = spread(e)
      pinch(now.apart / two.apart, now.x, now.y, now.x - two.x, now.y - two.y)
      two = now
      return
    }
    if (!one) return
    const dx = e.touches[0].screenX - one.x
    const dy = e.touches[0].screenY - one.y
    if (one.on == null && Math.hypot(dx, dy) > STILL_PX) {
      one.rested = e.timeStamp - one.at > RESTED_MS
      if (Math.abs(dx) > Math.abs(dy)) one.on = free(dx) && 'side'
      else one.on = dy < 0 && S.phone && !S.itemWindow && !one.rested && !!still?.() && 'up'
    }
    if (!one.on) return
    if (e.cancelable) e.preventDefault()
    Object.assign(one, { dx, dy })
    if (one.on === 'side') return
    // a book's own view would turn the page by how far it went sideways
    e.stopPropagation()
    pullInspector(Math.max(0, -dy))
  }
  function end(e) {
    const was = one
    one = two = null
    if (!e.touches.length) {
      for (const at of pressed) {
        at.removeEventListener('touchmove', move)
        at.removeEventListener('touchend', end)
        at.removeEventListener('touchcancel', end)
      }
      pressed.clear()
    }
    const lifted = e.type === 'touchend'
    if (was?.on === 'up') letGoInspector(lifted && was.dy < 0 && swiped(was.dy, e.timeStamp - was.at))
    else if (was?.on && !was.rested && lifted && swiped(was.dx, e.timeStamp - was.at)) turn?.(was.dx)
  }
  el.addEventListener('touchstart', start, { passive: true })
}
