// Scrollbars that take no room: the system's own are hidden (html.overlay-scroll) and each active scroller gets its own floating thumbs, fading out after a moment. Dragging a thumb scrolls.
const IDLE_MS = 900
const LEAVE_MS = 0
const FADE_MS = 150
const MIN_THUMB = 24
const TRACK_PAD = 2
const EDGE_PROXIMITY = 24
const BASE_Z = 60

const entries = new Map()
let hovered = new Set()
let drag = null

const enabled = () => document.documentElement.classList.contains('overlay-scroll')
const scrollsY = (el) => el.scrollHeight > el.clientHeight + 1 && /(auto|scroll)/.test(getComputedStyle(el).overflowY)
const scrollsX = (el) => el.scrollWidth > el.clientWidth + 1 && /(auto|scroll)/.test(getComputedStyle(el).overflowX)

function scrollersOf(el) {
  if (!el) return []
  if (el._scroller) el = el._scroller
  const out = []
  for (let e = el; e && e !== document.body && e !== document.documentElement; e = e.parentElement) {
    if (e.closest?.('[data-no-scrollbar]')) continue
    if (scrollsY(e) || scrollsX(e)) out.push(e)
  }
  return out
}

// just above what is scrolled and its own sticky parts, so popups and menus over it stay over its thumbs too
function layerOf(el) {
  let z = BASE_Z
  for (let e = el; e && e !== document.body; e = e.parentElement) {
    const s = getComputedStyle(e)
    if (s.position !== 'static' && s.zIndex !== 'auto') z = Math.max(z, Number(s.zIndex) || 0)
  }
  return z + 1
}

function clipBox(el) {
  let top = 0
  let left = 0
  let bottom = window.innerHeight
  let right = window.innerWidth
  for (let a = el.parentElement; a && a !== document.body && a !== document.documentElement; a = a.parentElement) {
    const s = getComputedStyle(a)
    const clipY = /(hidden|clip|auto|scroll)/.test(s.overflowY)
    const clipX = /(hidden|clip|auto|scroll)/.test(s.overflowX)
    if (!clipY && !clipX) continue
    const r = a.getBoundingClientRect()
    if (clipY) {
      top = Math.max(top, r.top + a.clientTop)
      bottom = Math.min(bottom, r.top + a.clientTop + a.clientHeight)
    }
    if (clipX) {
      left = Math.max(left, r.left + a.clientLeft)
      right = Math.min(right, r.left + a.clientLeft + a.clientWidth)
    }
  }
  return { top, left, bottom, right }
}

function makeThumb(entry, axis) {
  const t = document.createElement('div')
  t.className = `ov-thumb ov-${axis}`
  t._scroller = entry.el
  t.addEventListener('pointerdown', (e) => {
    const el = entry.el
    if (e.button !== 0 || !el.isConnected) return
    e.preventDefault()
    e.stopPropagation()
    t.setPointerCapture(e.pointerId)
    const span = axis === 'y' ? el.clientHeight : el.clientWidth
    const full = axis === 'y' ? el.scrollHeight : el.scrollWidth
    const track = Math.max(1, span - TRACK_PAD * 2)
    const thumb = Math.min(track, Math.max(MIN_THUMB, (track * span) / full))
    const ratio = (full - span) / Math.max(1, track - thumb)
    drag = { axis, entry, start: axis === 'y' ? e.clientY : e.clientX, from: axis === 'y' ? el.scrollTop : el.scrollLeft, ratio }
    t.classList.add('drag')
  })
  t.addEventListener('pointermove', (e) => {
    if (!drag || drag.entry !== entry || drag.axis !== axis) return
    const el = entry.el
    const next = drag.from + ((axis === 'y' ? e.clientY : e.clientX) - drag.start) * drag.ratio
    if (axis === 'y') el.scrollTop = next
    else el.scrollLeft = next
  })
  const end = () => {
    if (drag?.entry === entry) drag = null
    t.classList.remove('drag')
    scheduleHide(entry, hovered.has(entry.el) ? IDLE_MS : LEAVE_MS)
  }
  t.addEventListener('pointerup', end)
  t.addEventListener('lostpointercapture', end)
  t.addEventListener('pointerenter', () => {
    entry.hover = true
    clearTimeout(entry.hideTimer)
    clearTimeout(entry.dropTimer)
  })
  t.addEventListener('pointerleave', () => {
    entry.hover = false
    scheduleHide(entry, hovered.has(entry.el) ? IDLE_MS : LEAVE_MS)
  })
  document.body.appendChild(t)
  return t
}

function createEntry(el) {
  const entry = { el, y: null, x: null, layer: layerOf(el), ro: null, hideTimer: 0, dropTimer: 0, hover: false, shown: false }
  entry.y = makeThumb(entry, 'y')
  entry.x = makeThumb(entry, 'x')
  entry.ro = new ResizeObserver(() => entries.has(el) && position(entry))
  // Observe the scroller, its first child (virtual grid/list content height) and ancestors so sidebar or pane resizes move the thumb in lockstep.
  if (el.firstElementChild) entry.ro.observe(el.firstElementChild)
  for (let e = el; e && e !== document.body && e !== document.documentElement; e = e.parentElement) entry.ro.observe(e)
  entries.set(el, entry)
  return entry
}

function position(entry) {
  const el = entry.el
  if (!el.isConnected || !enabled()) return vanish(el)
  const r = el.getBoundingClientRect()
  if (r.width < 1 || r.height < 1) return vanish(el)
  const boxLeft = r.left + el.clientLeft
  const boxTop = r.top + el.clientTop
  const boxW = el.clientWidth
  const boxH = el.clientHeight
  const clip = clipBox(el)
  const ty = entry.y.style
  const tx = entry.x.style
  ty.zIndex = tx.zIndex = entry.layer

  if (scrollsY(el)) {
    const trackTop = boxTop + TRACK_PAD
    const trackH = Math.max(0, boxH - TRACK_PAD * 2)
    const h = Math.min(trackH, Math.max(MIN_THUMB, (trackH * boxH) / el.scrollHeight))
    const top = trackTop + (el.scrollTop / (el.scrollHeight - boxH || 1)) * (trackH - h)
    const cTop = Math.max(top, clip.top)
    const cBot = Math.min(top + h, clip.bottom)
    if (cBot - cTop >= 4 && boxLeft + boxW > clip.left && boxLeft < clip.right) {
      ty.display = 'block'
      const hit = entry.y.offsetWidth || 8
      const left = Math.min(boxLeft + boxW, clip.right) - hit
      Object.assign(ty, { left: left + 'px', top: cTop + 'px', height: cBot - cTop + 'px' })
    } else ty.display = 'none'
  } else ty.display = 'none'

  if (scrollsX(el)) {
    const trackLeft = boxLeft + TRACK_PAD
    const trackW = Math.max(0, boxW - TRACK_PAD * 2)
    const w = Math.min(trackW, Math.max(MIN_THUMB, (trackW * boxW) / el.scrollWidth))
    const left = trackLeft + (el.scrollLeft / (el.scrollWidth - boxW || 1)) * (trackW - w)
    const cLeft = Math.max(left, clip.left)
    const cRight = Math.min(left + w, clip.right)
    if (cRight - cLeft >= 4 && boxTop + boxH > clip.top && boxTop < clip.bottom) {
      tx.display = 'block'
      const hit = entry.x.offsetHeight || 8
      const top = Math.min(boxTop + boxH, clip.bottom) - hit
      Object.assign(tx, { top: top + 'px', left: cLeft + 'px', width: cRight - cLeft + 'px' })
    } else tx.display = 'none'
  } else tx.display = 'none'
}

function hide(entry) {
  if (entry.hover || drag?.entry === entry) return
  entry.shown = false
  entry.y.classList.remove('show')
  entry.x.classList.remove('show')
  clearTimeout(entry.dropTimer)
  entry.dropTimer = setTimeout(() => {
    if (!entry.shown && !entry.hover && drag?.entry !== entry) vanish(entry.el)
  }, FADE_MS + 40)
}

function scheduleHide(entry, delay) {
  clearTimeout(entry.hideTimer)
  if (entry.hover || drag?.entry === entry) return
  if (delay <= 0) return hide(entry)
  entry.hideTimer = setTimeout(() => hide(entry), delay)
}

function vanish(el) {
  const entry = entries.get(el)
  if (!entry) return
  if (drag?.entry === entry) drag = null
  clearTimeout(entry.hideTimer)
  clearTimeout(entry.dropTimer)
  entry.ro?.disconnect()
  entry.y.remove()
  entry.x.remove()
  entries.delete(el)
  hovered.delete(el)
}

function vanishAll() {
  for (const el of [...entries.keys()]) vanish(el)
  hovered.clear()
}

function show(el, delay = IDLE_MS) {
  if (!el || !enabled()) return
  const entry = entries.get(el) || createEntry(el)
  entry.layer = layerOf(el)
  clearTimeout(entry.dropTimer)
  position(entry)
  if (!entries.has(el)) return
  if (!entry.shown) {
    entry.shown = true
    entry.y.classList.add('show')
    entry.x.classList.add('show')
  }
  scheduleHide(entry, delay)
}

function nearEdge(el, x, y) {
  const r = el.getBoundingClientRect()
  const rightEdge = r.left + el.clientLeft + el.clientWidth
  const bottomEdge = r.top + el.clientTop + el.clientHeight
  return (scrollsY(el) && rightEdge - x <= EDGE_PROXIMITY && rightEdge - x >= -4) || (scrollsX(el) && bottomEdge - y <= EDGE_PROXIMITY && bottomEdge - y >= -4)
}

let raf = 0
export function installOverlayScroll() {
  document.addEventListener('scroll', (e) => {
    if (!enabled()) return
    const el = e.target === document ? null : e.target
    if (!el || el.closest?.('[data-no-scrollbar]')) return
    show(el)
    // keep thumbs of nested scrollers (such as a textarea inside a sidebar) aligned while their container scrolls
    for (const [other, entry] of entries) {
      if (other !== el && el.contains(other)) position(entry)
    }
  }, true)

  document.addEventListener('pointermove', (e) => {
    if (drag || raf || !enabled()) return
    const pt = e.target
    const px = e.clientX
    const py = e.clientY
    raf = requestAnimationFrame(() => {
      raf = 0
      const list = scrollersOf(pt)
      const next = new Set(list)
      for (const el of hovered) {
        if (!next.has(el)) {
          const entry = entries.get(el)
          if (entry) scheduleHide(entry, LEAVE_MS)
        }
      }
      for (const el of list) {
        const entry = entries.get(el)
        if (!hovered.has(el)) show(el)
        else if (entry?.shown) scheduleHide(entry, IDLE_MS)
        else if (nearEdge(el, px, py)) show(el)
      }
      hovered = next
    })
  }, { passive: true })

  document.documentElement.addEventListener('pointerleave', () => {
    for (const el of hovered) {
      const entry = entries.get(el)
      if (entry) scheduleHide(entry, LEAVE_MS)
    }
    hovered.clear()
  })

  window.addEventListener('resize', () => {
    for (const entry of entries.values()) position(entry)
  })

  new MutationObserver(() => {
    if (!enabled()) return vanishAll()
    for (const el of [...entries.keys()]) {
      if (!el.isConnected) vanish(el)
    }
  }).observe(document.body, { childList: true, subtree: true })

  new MutationObserver(() => {
    if (!enabled()) vanishAll()
  }).observe(document.documentElement, { attributes: true, attributeFilter: ['class'] })
}
