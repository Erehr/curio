// A finger's way sideways over a book. A browser takes one for its own Back and closes the book, so where nothing scrolls sideways the book has it.
import { swiped } from '../shared/touch.js'

const STILL_PX = 5

/** Listens on `el`, an element or a frame's document. `free(dx)` tells whether nothing there scrolls that way now, `move(dx)` hears how far the finger is, and `end(dx)` where it was lifted: 0 when it was too little for a swipe or taken away. */
export function sideways(el, { free = () => true, move, end } = {}) {
  let from = null
  const lift = (e) => {
    const f = from
    from = null
    if (f?.on) end?.(e.type === 'touchend' && swiped(f.dx, e.timeStamp - f.at) ? f.dx : 0)
  }
  el.addEventListener('touchstart', (e) => {
    lift(e)
    // the screen's own measure, as a frame may go along with the finger
    const { screenX: x, screenY: y } = e.touches[0]
    if (e.touches.length === 1) from = { x, y, at: e.timeStamp, dx: 0, on: null }
  }, { passive: true })
  el.addEventListener('touchmove', (e) => {
    if (!from) return
    const dx = e.touches[0].screenX - from.x
    const dy = e.touches[0].screenY - from.y
    if (from.on == null && Math.hypot(dx, dy) > STILL_PX) from.on = Math.abs(dx) > Math.abs(dy) && free(dx)
    if (!from.on) return
    if (e.cancelable) e.preventDefault()
    from.dx = dx
    move?.(dx)
  }, { passive: false })
  el.addEventListener('touchend', lift)
  el.addEventListener('touchcancel', lift)
}
