// Tooltips of plugin pages: what an element's `title` says is shown as Curio's own tooltips are, at once and below it, in place of the web view's.
const GAP = 4

let tip = null
/** The element under the pointer whose title was taken: `{ el, text, named, watch }`. */
let on = null

const hide = () => tip?.remove()

/** Shows the text of `on`, or answers false where the page is too small for it, such as a low widget. */
function show() {
  tip ??= Object.assign(document.createElement('div'), { className: 'curio-tip', popover: 'manual' })
  tip.textContent = on.text
  document.documentElement.append(tip)
  // above dialogs and lists of the page, where the web view knows how
  tip.showPopover?.()
  const { clientWidth: w, clientHeight: h } = document.documentElement
  const [of, own] = [on.el.getBoundingClientRect(), tip.getBoundingClientRect()]
  const top = of.bottom + GAP + own.height <= h ? of.bottom + GAP : of.top - GAP - own.height
  if (top < 0 || own.width > w) {
    hide()
    return false
  }
  tip.style.top = `${top}px`
  tip.style.left = `${Math.max(0, Math.min(w - own.width, of.left + (of.width - own.width) / 2))}px`
  return true
}

/** Takes the title away, as the web view would show it too. A button named by nothing else keeps it as its name. */
function take(el) {
  const text = el.getAttribute('title')
  el.removeAttribute('title')
  if (on.named || !(el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby') || el.textContent.trim())) {
    el.setAttribute('aria-label', text)
    on.named = true
  }
  return text
}

function leave() {
  if (!on) return
  const { el, text, named, watch } = on
  watch.disconnect()
  if (named) el.removeAttribute('aria-label')
  if (!el.hasAttribute('title')) el.setAttribute('title', text)
  on = null
  hide()
}

function enter(el) {
  on = { el, text: el.getAttribute('title'), named: false }
  // a click can change what a button says
  on.watch = new MutationObserver(() => {
    if (!el.hasAttribute('title')) return
    const { isConnected: shown } = tip
    on.text = take(el)
    on.watch.takeRecords()
    if (shown) on.text ? show() : hide()
  })
  if (!show()) return (on = null)
  take(el)
  on.watch.observe(el, { attributeFilter: ['title'] })
}

export function installTooltips() {
  window.addEventListener('pointerover', (e) => {
    if (e.pointerType === 'touch') return
    const el = e.target.closest?.('[title]')
    if (on?.el.contains(e.target) && !(el && on.el.contains(el))) return
    leave()
    if (el?.getAttribute('title').trim()) enter(el)
  }, { passive: true })
  document.documentElement.addEventListener('pointerleave', leave)
  for (const k of ['pointerdown', 'keydown', 'scroll', 'blur']) window.addEventListener(k, hide, { capture: true, passive: true })
}
