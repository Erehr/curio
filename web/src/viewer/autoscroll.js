// Middle-button scrolling over text, as browsers do it: held, the text scrolls while the button is down; clicked, until the next click or Esc. The speed grows with the pointer's distance from where it started.
// The web views on Linux and macOS have none of their own, so it is the same everywhere.

const STILL_PX = 8
const HOLD_MS = 300
// pixels a second for each pixel past the still zone
const SPEED = 6

let stop = null
export const stopAutoscroll = () => stop?.()

/** Starts scrolling `pane` from this middle-button press; false when there is nothing to scroll. */
export function autoscroll(e, pane) {
  stop?.()
  if (!pane || (pane.scrollHeight <= pane.clientHeight && pane.scrollWidth <= pane.clientWidth)) return false
  e.preventDefault()
  const x0 = e.clientX
  const y0 = e.clientY
  let x = x0
  let y = y0
  let moved = false
  const pressed = performance.now()
  let last = pressed
  let frame = 0
  const step = (now) => {
    if (!pane.isConnected) return end()
    const dt = Math.min(0.05, (now - last) / 1000)
    last = now
    const along = (d) => Math.sign(d) * Math.max(0, Math.abs(d) - STILL_PX) * SPEED * dt
    pane.scrollLeft += along(x - x0)
    pane.scrollTop += along(y - y0)
    frame = requestAnimationFrame(step)
  }
  frame = requestAnimationFrame(step)
  const root = document.documentElement
  const cursor = root.style.cursor
  root.style.cursor = 'all-scroll'
  const move = (ev) => {
    x = ev.clientX
    y = ev.clientY
    if (Math.hypot(x - x0, y - y0) > STILL_PX) moved = true
  }
  // a press held or dragged ends when let go; a click goes on until the next press
  const up = (ev) => {
    if (ev.button === 1 && (moved || performance.now() - pressed > HOLD_MS)) end()
  }
  const down = (ev) => {
    ev.preventDefault()
    ev.stopPropagation()
    end()
  }
  const key = (ev) => ev.key === 'Escape' && (ev.stopPropagation(), end())
  const end = () => {
    cancelAnimationFrame(frame)
    root.style.cursor = cursor
    window.removeEventListener('pointermove', move, true)
    window.removeEventListener('pointerup', up, true)
    window.removeEventListener('pointerdown', down, true)
    window.removeEventListener('keydown', key, true)
    window.removeEventListener('blur', end)
    stop = null
  }
  window.addEventListener('pointermove', move, true)
  window.addEventListener('pointerup', up, true)
  window.addEventListener('pointerdown', down, true)
  window.addEventListener('keydown', key, true)
  window.addEventListener('blur', end)
  stop = end
  return true
}
