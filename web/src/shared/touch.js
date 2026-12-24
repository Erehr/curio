// A finger held still opens what a right click does. Android's browsers say so themselves, Windows only as the finger lifts and iOS never: there Curio says it.
const HOLD_MS = 520
/** A finger that went no further than this stands still. */
export const STILL_PX = 10
// a click may still follow the finger that was held
const AFTER_MS = 400

/** Two taps this near each other, from one lift to the next, are a double tap. */
export const DOUBLE_TAP_MS = 350

const SWIPE_PX = 70
// a short quick flick counts as a swipe too, in px per ms
const FLICK = 0.45
/** Whether a finger that went `d` px in `ms` swiped. */
export const swiped = (d, ms) => Math.abs(d) > SWIPE_PX || (Math.abs(d) > STILL_PX && Math.abs(d) / ms > FLICK)

// one fading out has closed already
const OPEN = ':not(.p-anchored-overlay-leave-active)'
/** What floats over the page and goes away with Escape or a press beside it: menus, popups and lists. */
export const FLOATING = ['.p-popover', '.p-contextmenu', '.p-select-overlay', '.p-multiselect-overlay'].map((c) => c + OPEN).join()
const PICKER = `.picker${OPEN}`

let last = 'mouse'
/** Whether the last press was a finger's: a click, and the hover that comes with one, don't say so themselves everywhere. */
export const byTouch = () => last === 'touch'

export function installTouch() {
  // the press that puts a menu away does nothing to what is under it, which a finger meets far more easily than a pointer
  let beside = false
  let under = null
  let held = null
  let timer = null
  let told = 0
  const drop = () => {
    clearTimeout(timer)
    held = null
  }
  const own = (e) => e.target.closest?.('input, textarea, [contenteditable], a[href], .text-view')
  window.addEventListener('pointerdown', (e) => {
    last = e.pointerType
    drop()
    told = 0
    const open = e.pointerType === 'touch' ? [...document.querySelectorAll(`${FLOATING}, ${PICKER}`)] : []
    // what a menu was opened from is beside it too, and stays
    const menus = open.filter((el) => el.matches('.p-contextmenu'))
    under = menus.length ? open.find((el) => !menus.includes(el)) : null
    beside = open.length > 0 && !(menus.length ? menus : open).some((el) => el.contains(e.target))
    if (beside || e.pointerType !== 'touch' || !e.isPrimary || own(e)) return
    held = { x: e.clientX, y: e.clientY, target: e.target }
    timer = setTimeout(() => {
      const { x, y, target } = held
      held = null
      // nothing there has a menu: the press stays an ordinary, slow one
      if (!target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, composed: true, view: window, button: 2, clientX: x, clientY: y }))) told = Infinity
    }, HOLD_MS)
  }, true)
  window.addEventListener('pointermove', (e) => held && Math.hypot(e.clientX - held.x, e.clientY - held.y) > STILL_PX && drop(), true)
  const lifted = () => {
    drop()
    if (told) told = performance.now() + AFTER_MS
  }
  window.addEventListener('pointerup', lifted, true)
  window.addEventListener('pointercancel', lifted, true)
  // two fingers pinch rather than hold
  window.addEventListener('touchstart', (e) => e.touches.length > 1 && drop(), { capture: true, passive: true })
  // the browser's own word for a finger already told of, and the click after it
  const swallow = (e) => {
    if (!e.isTrusted || told < performance.now()) return
    e.preventDefault()
    e.stopPropagation()
  }
  window.addEventListener('click', (e) => {
    if (!beside || !e.isTrusted) return swallow(e)
    beside = false
    e.preventDefault()
    e.stopPropagation()
    // as a press in a plugin's page does, and not an Escape, which would close the dialog under a list as well
    if (document.querySelector(FLOATING)) window.dispatchEvent(new CustomEvent('curio-frame-down', { detail: under }))
  }, true)
  window.addEventListener('contextmenu', (e) => {
    if (e.isTrusted && !told) {
      // told by the browser before Curio did
      if (held) told = Infinity
      drop()
    } else swallow(e)
  }, true)
}
