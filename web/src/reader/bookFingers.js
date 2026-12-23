// Fingers on a book: a way sideways, which a browser takes for its own Back and closes the book, so where nothing scrolls sideways the book has it, and two that pinch.
import { swiped } from '../shared/touch.js'

const STILL_PX = 5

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

/** Listens on `el`, an element or a frame's document. `free(dx)` tells whether nothing there scrolls that way now, `turn(dx)` hears a swipe, and `pinch(k, x, y, dx, dy)` two fingers that went `k` times as far apart about a point of the window, itself moved by `dx` and `dy`. */
export function bookFingers(el, { free = () => true, turn, pinch } = {}) {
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
    // the screen's own measure, as a frame may go along with the finger
    const { screenX: x, screenY: y } = e.touches[0]
    one = e.touches.length === 1 ? { x, y, at: e.timeStamp, dx: 0, on: null } : null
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
    if (one.on == null && Math.hypot(dx, dy) > STILL_PX) one.on = Math.abs(dx) > Math.abs(dy) && free(dx)
    if (!one.on) return
    if (e.cancelable) e.preventDefault()
    one.dx = dx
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
    if (was?.on && e.type === 'touchend' && swiped(was.dx, e.timeStamp - was.at)) turn?.(was.dx)
  }
  el.addEventListener('touchstart', start, { passive: true })
}
