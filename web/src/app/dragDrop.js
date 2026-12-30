// Pointer-based drag and drop inside the window: items onto folders, tags, the Trash and plugin pages, and the lists reordered by dragging (folders, libraries, filters, columns, widgets).
// Native HTML5 drag events are reserved by the web view for dropping files from the desktop, which Tauri hands to us with real paths.
import { call } from '../platform/ipc.js'
import { STILL_PX } from '../shared/touch.js'
import { dropAction } from './drops.js'
import { liftCopy, liftLabel, dropSlot, shift, trim, unshiftAll } from './dragLook.js'

// How long the pointer rests on a closed folder before it opens.
const OPEN_ON_HOVER_MS = 600
// The part of a row's height at each end that means "before" or "after" rather than "into", with slight hysteresis against boundary jitter.
const EDGE_ZONE = 0.25
const EDGE_HYST = 0.06
// one entry of a list ("folder:12", "lib:3"), as opposed to a whole area
const ROW_TARGET = /^[a-z]+:-?\d+$/
// how often a drag that may leave the window asks whether another window stands over it under the pointer
const COVER_MS = 80
// how far outside a list the pointer may stray and still be placing in it
const LIST_MARGIN = 24
// how long a list keeps the new order on show while the library answers, before it shows what it has
const SETTLE_MS = 1500
// the room made in a list for something from elsewhere: as big as it was, within these
const ROOM_MIN = 24
const ROOM_MAX = 160

// the keys that lead to another window; on a Mac they change what a drop does
const LEAVING_KEYS = new Set(navigator.userAgent.includes('Mac') ? [] : ['Alt', 'Meta'])

// puts a list just reordered back to rest, while it still shows the order it was dropped in
let settled = null
// ends the drag under way with nothing dropped
let dragging = null
export const cancelDrag = () => dragging?.()

const HOLD_MS = 300
/** Calls `go` with the press once its finger has stayed still long enough. */
function onHold({ pointerId, pointerType, clientX, clientY, currentTarget, target }, go) {
  const end = () => {
    clearTimeout(timer)
    window.removeEventListener('pointermove', moved)
    for (const k of ['pointerup', 'pointercancel', 'pointerdown']) window.removeEventListener(k, end, true)
  }
  const moved = (e) => Math.hypot(e.clientX - clientX, e.clientY - clientY) > STILL_PX && end()
  const timer = setTimeout(() => {
    end()
    go({ button: 0, pointerId, pointerType, clientX, clientY, currentTarget, target })
  }, HOLD_MS)
  window.addEventListener('pointermove', moved)
  for (const k of ['pointerup', 'pointercancel', 'pointerdown']) window.addEventListener(k, end, true)
}
/** Keeps the page from scrolling along with what a finger holds. On the element from the start, as a browser asks no listener added after the finger landed. */
export const keepHold = (e) => dragging && e.cancelable && e.preventDefault()
// a drag of this window's own that the operating system carries now: what it tells of the drag over this window goes on moving it here
let carried = null
export const carriedDrag = () => carried

let handler = () => {}
let hoverHandler = () => {}
export function onDrop(fn) {
  handler = fn
}
export function onDragHover(fn) {
  hoverHandler = fn
}

/** Where an entry of a list dragged from index `from` ends, from the target its drop names: before that entry, or after it for the list's last. */
export function finalIndex(from, target, zone) {
  const j = Number(target.split(':').at(-1))
  const s = zone === 'after' ? j + 1 : j
  return s > from ? s - 1 : s
}

// the element an entry moves as: itself, or the wrappers it is alone in (a menu's row in its list item)
function itemOf(el, box) {
  if (box.dataset.dropList === 'full') return el
  let it = el
  while (it.parentElement && it.parentElement !== box && it.parentElement.children.length === 1) it = it.parentElement
  return it
}
// an entry and the rows after it that go with it (`data-drag-with`: a location's open folders)
function blockOf(item) {
  const block = [item]
  for (let n = item.nextElementSibling; n?.hasAttribute('data-drag-with'); n = n.nextElementSibling) block.push(n)
  return block
}
// an element's box inside its padding
function contentOf(el) {
  const r = el.getBoundingClientRect()
  const cs = getComputedStyle(el)
  const left = r.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft)
  const top = r.top + parseFloat(cs.borderTopWidth) + parseFloat(cs.paddingTop)
  const right = r.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight)
  const bottom = r.bottom - parseFloat(cs.borderBottomWidth) - parseFloat(cs.paddingBottom)
  return { left, top, right, bottom, width: right - left, height: bottom - top }
}
function union(els) {
  let r = null
  for (const el of els) {
    const b = el.getBoundingClientRect()
    if (!b.width && !b.height) continue
    r = r ? { left: Math.min(r.left, b.left), top: Math.min(r.top, b.top), right: Math.max(r.right, b.right), bottom: Math.max(r.bottom, b.bottom) } : { left: b.left, top: b.top, right: b.right, bottom: b.bottom }
  }
  r ||= { left: 0, top: 0, right: 0, bottom: 0 }
  return { ...r, width: r.right - r.left, height: r.bottom - r.top }
}
// a column when each entry starts below the one before, a row when each starts to its right; entries may differ in size and inset
function axisOf(box, rects) {
  if (rects.length < 2) return getComputedStyle(box).flexDirection.startsWith('row') ? 'x' : 'y'
  const follows = (s, e) => rects.every((r, i) => !i || r[s] >= rects[i - 1][e] - 2)
  if (follows('top', 'bottom')) return 'y'
  if (follows('left', 'right')) return 'x'
  return 'wrap'
}
const START = { x: 'left', y: 'top' }
const END = { x: 'right', y: 'bottom' }
const SIZE = { x: 'width', y: 'height' }
const mid = (r, axis) => r[START[axis]] + r[SIZE[axis]] / 2
// how a list that wraps sets its entries: in lines from its first entry's place, each line as tall as its tallest entry, which the others are centred on
function flowOf(items, rects) {
  const box = items[0].parentElement
  const cs = getComputedStyle(box)
  const b = box.getBoundingClientRect()
  const first = rects.filter((r) => r.top < rects[0].bottom)
  return {
    x0: rects[0].left,
    y0: Math.min(...first.map((r) => r.top)),
    left: b.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft),
    right: b.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight),
    gapX: parseFloat(cs.columnGap) || 0,
    gapY: parseFloat(cs.rowGap) || 0,
  }
}
// where entries of these sizes stand when set in that order
function flowPlace(f, sizes) {
  const out = []
  let line = []
  let x = f.x0
  let y = f.y0
  const close = () => {
    const h = Math.max(...line.map((i) => sizes[i].height))
    for (const i of line) out[i].top = y + (h - sizes[i].height) / 2
    y += h + f.gapY
    line = []
  }
  sizes.forEach((s, i) => {
    if (line.length && x + s.width > f.right + 1) {
      close()
      x = f.left
    }
    out[i] = { left: x, top: 0, width: s.width, height: s.height }
    line.push(i)
    x += s.width + f.gapX
  })
  if (line.length) close()
  return out
}

/**
 * Begin tracking a potential drag from a pointerdown event. `payload` is any object; `label` names what is dragged (text, or a function giving it) where nothing is lifted.
 * Drop targets are elements with `data-drop="kind:id"`, taken where `opts.accept(target)` says.
 * The element pressed (`opts.lift` names another, or null for none) is lifted and follows the pointer, with `opts.count` on it when several go.
 * `opts.sort` (true, or a test of the target) makes the targets lists that are reordered: their entries make room where the drop would land, and the drop names the entry it lands before (`zone` 'before'), or the last with 'after'.
 * A list is the targets of one kind (the part before the first colon) under one `[data-drop-list]`, else one parent; one that wraps onto several lines is set again around the room, as it would stand with the entry there.
 * `opts.zones: true` makes them a tree, each row's depth in `data-depth`: near a row's top or bottom edge the drop lands before it or after it and what it holds, with room made there; over its middle, into it, the room left where it was and dimmed.
 * `opts.fill` draws the lifted element as big as one carried beside the pointer may be, also a smaller one.
 * `opts.onLeaveWindow` hands the drag to the operating system as the pointer or the focus leaves; `carriedDrag()` then takes what it tells of the drag, and its end.
 * `opts.hold` lets a finger held still take hold of it too, one that moves first still scrolling; the element pressed needs `@touchmove="keepHold"`.
 * `opts.room` says how wide the room made in a list across should be (given its box, in px), where what lands there takes another size than its entries.
 * `opts.radius` rounds the room shown for the drop (a CSS length) and `opts.wide` makes it span the whole list across, for something that wraps others.
 * Any other target takes the drop whole (`zone` 'inside'). `opts.describe(target, mods)` says under the lifted element what dropping on the target (or on nothing) will do; `mods.how` is what the keys held ask for (`dropAction`), and the drop handler gets the same, with the pointer's `x` and `y`. Escape puts it back.
 */
export function beginDrag(ev, payload, label, opts = {}) {
  // a finger on a list scrolls it, except on a grip made for dragging
  carried?.end()
  if (ev.button !== 0) return
  if (ev.pointerType === 'touch' && !opts.now && getComputedStyle(ev.currentTarget).touchAction !== 'none') {
    if (opts.hold) onHold(ev, (e) => beginDrag(e, payload, label, { ...opts, now: true }))
    return
  }
  const sx = ev.clientX
  const sy = ev.clientY
  const from = opts.lift !== undefined ? opts.lift : ev.currentTarget
  const accept = opts.accept || (() => true)
  const tree = opts.zones === true
  const inList = (t, el) => !el?.hasAttribute?.('data-drop-inside') && (typeof opts.sort === 'function' ? opts.sort(t) : (!!opts.sort || tree) && ROW_TARGET.test(t))
  const own = from?.dataset?.drop && inList(from.dataset.drop, from) ? from : null
  const count = () => (typeof opts.count === 'function' ? opts.count() : opts.count || 1)
  let started = false
  let ended = false
  const held = (e) => dropAction({ shift: e?.shiftKey, ctrl: e?.ctrlKey, alt: e?.altKey, meta: e?.metaKey })
  let how = held(ev)
  let px = sx
  let py = sy
  let look = null
  let slot = null
  let lists = []
  let at = null
  let lit = null
  let hoverTimer = null
  let asking = false
  let askedAt = 0
  let watch = null
  let again = 0
  let gone = []
  const mods = (e) => ({ how: held(e), x: e?.clientX, y: e?.clientY })

  const say = () => {
    if (opts.describe) look?.say(opts.describe(at?.el.dataset.drop || null, { how }))
  }
  // true when the keys held ask for something else now
  const track = (e) => {
    const was = how
    how = held(e)
    return how !== was
  }

  // ---------------------------------------------------------------- the lists on show
  function measure(box, els) {
    const items = els.map((el) => itemOf(el, box))
    const blocks = items.map(blockOf)
    const rects = blocks.map(union)
    const axis = axisOf(box, rects)
    const self = els.indexOf(own)
    const tailSec = axis !== 'wrap' ? box.querySelector('[data-drop-tail]') : null
    const split = tailSec && tailSec.closest('[data-drop-list]') === box ? els.findIndex((el) => tailSec.contains(el)) : -1
    const gapAt = (i) => Math.max(0, rects[i + 1][START[axis]] - rects[i][END[axis]])
    const gap = axis !== 'wrap' && rects.length > 1 ? (split < 0 ? gapAt(0) : split > 1 ? gapAt(0) : rects.length - split > 1 ? gapAt(split) : 0) : 0
    const tight = box.dataset.dropList === 'full' ? union([box]) : union(blocks.flat())
    const bounds = { left: tight.left - LIST_MARGIN, right: tight.right + LIST_MARGIN, top: tight.top - LIST_MARGIN, bottom: tight.bottom + LIST_MARGIN }
    const depth = els.map((el) => Number(el.dataset.depth || 0))
    const inset = els.map((el) => {
      const pill = getComputedStyle(el).getPropertyValue('--pill-left').trim()
      return pill ? parseFloat(pill) || 0 : parseFloat(getComputedStyle(el).paddingLeft) || 0
    })
    const leadEl = axis !== 'wrap' ? box.querySelector('[data-drop-lead]') : null
    const lead = leadEl && leadEl.closest('[data-drop-list]') === box ? leadEl.getBoundingClientRect()[SIZE[axis]] : 0
    const tailEl = split >= 0 ? box.querySelector('[data-drop-tail-empty]') : null
    const tail = tailEl && tailEl.closest('[data-drop-list]') === box ? tailEl.getBoundingClientRect()[SIZE[axis]] : 0
    // a list holding an elastic entry keeps its length: room made in it comes out of that entry first, as the layout itself would
    const elastic = axis !== 'wrap' ? items.findIndex((it, k) => k !== self && (split < 0 || k < split) && parseFloat(getComputedStyle(it).flexGrow) > 0) : -1
    const minDim = elastic >= 0 ? parseFloat(getComputedStyle(items[elastic])[axis === 'x' ? 'minWidth' : 'minHeight']) || 0 : 0
    const slack = elastic >= 0 ? Math.max(0, rects[elastic][SIZE[axis]] - minDim) : 0
    const l = { box, els, items, blocks, rects, axis, self, gap, lead, split, tail, elastic, slack, tight, bounds, depth, inset, ok: els.map((el) => el !== own && accept(el.dataset.drop)) }
    l.tree = tree && axis === 'y'
    // a tree's rows not in a column (a folder's subfolder cards) are each a drop into it
    l.into = tree && axis !== 'y'
    l.others = els.map((_, k) => k).filter((k) => k !== self)
    if (axis === 'wrap' && !l.into) l.flow = flowOf(items, rects)
    if (l.tree && self >= 0) {
      l.ownEnd = subtreeEnd(l, self)
      l.ownSize = (l.ownEnd + 1 < els.length ? rects[l.ownEnd + 1].top : rects[l.ownEnd].bottom + gap) - rects[self].top
    }
    return l
  }
  function subtreeEnd(l, k) {
    let j = k + 1
    while (j < l.els.length && l.depth[j] > l.depth[k]) j++
    return j - 1
  }
  function scan() {
    unshiftAll(false)
    // a list is the targets of one kind under one box: a zone holds folders, locations and libraries apart
    const groups = new Map()
    for (const el of document.querySelectorAll('[data-drop]')) {
      if (el !== own && !inList(el.dataset.drop, el)) continue
      if (!el.getClientRects().length) continue
      const box = el.closest('[data-drop-list]') || el.parentElement
      const kind = el.dataset.drop.split(':')[0]
      if (!groups.has(box)) groups.set(box, new Map())
      const kinds = groups.get(box)
      if (!kinds.has(kind)) kinds.set(kind, [])
      kinds.get(kind).push(el)
    }
    lists = [...groups].flatMap(([box, kinds]) => [...kinds.values()].map((els) => [box, els])).filter(([, els]) => els.some((el) => el === own || accept(el.dataset.drop))).map(([box, els]) => measure(box, els))
    // a dragged branch leaves its place with all it holds
    for (const el of gone) el.classList.remove('drag-source')
    gone = []
    const mine = lists.find((l) => l.self >= 0)
    if (mine?.tree) for (let k = mine.self; k <= mine.ownEnd; k++) gone.push(mine.items[k])
    for (const el of gone) el.classList.add('drag-source')
    watch?.disconnect()
    watch = new MutationObserver(scanSoon)
    for (const l of lists) watch.observe(l.box, { childList: true, subtree: true })
  }
  // keep a tree's open room anchored to the same row across a re-scan (folder auto-expand or scroll)
  function rebind(t) {
    if (!t?.l?.tree) return t
    const l = lists.find((x) => x.tree && x.box === t.l.box)
    if (!l) return null
    const k = l.els.indexOf(t.el)
    if (k < 0) return null
    if (t.zone === 'inside') return { ...t, l, k, rest: rebind(t.rest) }
    const ins = t.zone === 'after' ? subtreeEnd(l, k) + 1 : k
    return { ...t, l, k, ins }
  }
  // after a folder opened under the pointer or the list scrolled
  function scanSoon() {
    if (again || ended) return
    again = requestAnimationFrame(() => {
      again = 0
      if (ended) return
      scan()
      at = rebind(at)
      at = pick(px, py)
      render()
    })
  }

  // ---------------------------------------------------------------- where a drop lands
  const contains = (r, x, y) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
  // a list held inside another's entry (a row of widgets in a zone) takes the drop over its holder
  const innermost = (ls) => ls.find((a) => !ls.some((b) => b.box !== a.box && a.box.contains(b.box)))
  function pick(x, y) {
    const hit = document.elementFromPoint(x, y)?.closest('[data-drop]')
    if (hit && !inList(hit.dataset.drop, hit)) return accept(hit.dataset.drop) ? { el: hit, zone: 'inside' } : null
    const l = innermost(lists.filter((x2) => contains(x2.tight, x, y))) || innermost(lists.filter((x2) => contains(x2.bounds, x, y)))
    if (!l) return null
    if (l.into) {
      const k = l.rects.findIndex((r) => contains(r, x, y))
      return k >= 0 && l.ok[k] ? { el: l.els[k], zone: 'inside' } : null
    }
    if (l.tree) return pickTree(l, y)
    if (l.axis === 'wrap') return pickWrap(l, x, y)
    return pickLine(l, x, y)
  }
  function pickLine(l, x, y) {
    const p = l.axis === 'y' ? y : x
    const others = l.els.map((_, k) => k).filter((k) => k !== l.self)
    if (!others.length) return null
    let b = 0
    for (const k of others) if (p > mid(l.rects[k], l.axis)) b++
    const k = others[Math.min(b, others.length - 1)]
    if (!l.ok[k]) return null
    return { l, el: l.els[k], zone: b < others.length ? 'before' : 'after', b, others, noop: l.self >= 0 && b === l.self }
  }
  function pickWrap(l, x, y) {
    const others = l.others
    if (!others.length) return null
    // against the list as it stands without the dragged entry, so the room it makes doesn't move what is under the pointer
    l.base ||= flowPlace(l.flow, others.map((k) => l.rects[k]))
    let j = 0
    let dist = Infinity
    l.base.forEach((r, i) => {
      const d = Math.hypot(Math.max(r.left - x, 0, x - r.left - r.width), Math.max(r.top - y, 0, y - r.top - r.height))
      if (d < dist) [j, dist] = [i, d]
    })
    const b = j + (x > l.base[j].left + l.base[j].width / 2 ? 1 : 0)
    const k = others[Math.min(b, others.length - 1)]
    if (!l.ok[k]) return null
    return { l, el: l.els[k], zone: b < others.length ? 'before' : 'after', b, others, noop: l.self >= 0 && b === l.self }
  }
  // the rows of a tree as they stand while its dragged branch is away
  const inBranch = (l, k) => l.self >= 0 && k >= l.self && k <= l.ownEnd
  const shownTop = (l, k) => l.rects[k].top - (l.self >= 0 && k > l.ownEnd ? l.ownSize : 0)
  function pickTree(l, y) {
    // hit against the rows as they stand now, around the room as it is: the room moves only to where the pointer is, so it never moves away from under it
    const lay = layoutOf(at)
    const room = sizeOf(l)
    const gap = lay?.l === l ? slotFor(lay) : !lay && l.self >= 0 && (!at || at.l === l) ? slotFor(null) : null
    if (gap && y >= gap.top && y < gap.top + gap.height + l.gap) return lay?.l === l ? lay : null
    const rows = l.els.map((_, k) => k).filter((k) => !inBranch(l, k))
    if (!rows.length) return null
    const top = (j) => l.rects[j].top + moveOf(l, j, lay, room)
    let idx = rows.findLastIndex((j) => top(j) <= y)
    if (idx < 0) idx = 0
    let k = rows[idx]
    if (!l.ok[k]) return null
    const f = Math.max(0, Math.min(1, (y - top(k)) / l.rects[k].height))
    const edge = at?.l === l ? (at.zone === 'inside' ? EDGE_ZONE - EDGE_HYST : EDGE_ZONE + EDGE_HYST) : EDGE_ZONE
    let zone = f < edge ? 'before' : f > 1 - edge ? 'after' : 'inside'
    // into a row leaves the room where it was, dimmed, so nothing moves under the pointer
    if (zone === 'inside') {
      const parent = l.self >= 0 ? l.els.findLastIndex((_, j) => j < l.self && l.depth[j] < l.depth[l.self]) : -1
      return { l, el: l.els[k], zone, k, rest: lay?.l === l ? lay : null, noop: k === parent && count() <= 1 }
    }
    // the bottom edge of an expanded parent sits right above its first remaining child, never past its whole subtree
    if (zone === 'after') {
      const next = rows[idx + 1]
      if (next !== undefined && l.depth[next] > l.depth[k] && l.ok[next]) {
        k = next
        zone = 'before'
      }
    }
    const ins = zone === 'after' ? subtreeEnd(l, k) + 1 : k
    const same = l.self >= 0 && l.depth[k] === l.depth[l.self] && (zone === 'before' ? k === l.ownEnd + 1 : zone === 'after' && ins === l.self)
    return { l, el: l.els[k], zone, k, ins, noop: same }
  }
  // what the rows make room for: over a tree's row, the room it had before
  const layoutOf = (t) => (t?.zone === 'inside' && t.l?.tree ? t.rest : t)

  // ---------------------------------------------------------------- how it looks there
  // its own size in its own list; elsewhere the size the list's entries mostly have
  const sizeOf = (l) => {
    const dim = SIZE[l.axis === 'x' ? 'x' : 'y']
    if (l.self >= 0) return l.rects[l.self][dim] + l.gap
    const home = lists.find((x) => x.self >= 0)
    if (home && home.axis === l.axis) return Math.min(ROOM_MAX, Math.max(ROOM_MIN, home.rects[home.self][dim])) + l.gap
    const asked = l.axis === 'x' && opts.room?.(l.box)
    if (asked) return asked + l.gap
    const sizes = l.rects.map((r) => r[dim]).sort((a, b) => a - b)
    return Math.min(ROOM_MAX, Math.max(ROOM_MIN, sizes[sizes.length >> 1] || 30)) + l.gap
  }
  // the room in a list that wraps: its own size, or the size its entries mostly have
  function flowRoom(l) {
    if (l.self >= 0) return l.rects[l.self]
    const middle = (dim) => l.rects.map((r) => r[dim]).sort((a, b) => a - b)[l.rects.length >> 1]
    return { width: opts.room?.(l.box) || Math.min(ROOM_MAX, Math.max(ROOM_MIN, middle('width'))), height: middle('height') }
  }
  // where each entry of a list that wraps stands with `t` over it, the room at -1; nothing moves while the drag is over nothing
  function flowNow(l, t) {
    let order = null
    if (t?.l === l) order = [...l.others.slice(0, t.b), -1, ...l.others.slice(t.b)]
    else if (t && l.self >= 0) order = l.others
    if (!order) return null
    const room = flowRoom(l)
    const pos = flowPlace(l.flow, order.map((k) => (k < 0 ? room : l.rects[k])))
    return new Map(order.map((k, j) => [k, pos[j]]))
  }
  function moveOf(l, k, t, room) {
    if (l.flow || l.into) return 0
    if (l.tree) {
      if (inBranch(l, k)) return 0
      // over nothing it keeps its place; anywhere else the rows below it close up
      const close = t && l.self >= 0 && k > l.ownEnd ? -l.ownSize : 0
      return close + (t?.l === l && t.zone !== 'inside' && k >= t.ins ? room : 0)
    }
    // a bottom-pinned section is anchored to the list's end, so changes above it never move it and drops into it grow upwards
    if (l.split >= 0) {
      const selfInTop = l.self >= 0 && l.self < l.split
      const selfInBottom = l.self >= l.split
      const splitPos = selfInTop ? l.split - 1 : l.split
      const dropInTop = t?.l === l && t.b <= splitPos
      const dropInBottom = t?.l === l && t.b > splitPos
      if (k < l.split) {
        if (dropInTop) {
          const lead = t.b === 0 ? l.lead : 0
          if (!selfInTop) {
            if (l.elastic >= 0) {
              const shrink = Math.min(Math.max(0, room - lead), l.slack)
              const over = Math.max(0, room - lead) - shrink
              if (t.b > l.elastic) return k > l.elastic && k < t.b ? -shrink : k >= t.b ? over : 0
              return k >= t.b && k < l.elastic ? room - lead : k > l.elastic ? over : 0
            }
            return k >= t.b ? room - lead : 0
          }
          if (k === l.self) return 0
          const pos = k < l.self ? k : k - 1
          if (k > l.self && pos < t.b) return -room
          if (k < l.self && pos >= t.b) return room - lead
          return lead && k > l.self ? -lead : 0
        }
        return t && selfInTop && k > l.self ? -room : 0
      }
      if (dropInBottom) {
        if (k === l.self) return 0
        const pos = l.self < 0 || k < l.self ? k : k - 1
        if (!selfInBottom) return pos < t.b ? -(room - l.tail) : 0
        if (k > l.self && pos < t.b) return -room
        if (k < l.self && pos >= t.b) return room
      }
      return 0
    }
    if (t?.l === l) {
      if (l.self < 0 && l.elastic >= 0) {
        const shrink = Math.min(room, l.slack)
        const over = room - shrink
        if (t.b > l.elastic) return k > l.elastic && k < t.b ? -shrink : k >= t.b ? over : 0
        return k >= t.b && k < l.elastic ? room : k > l.elastic ? over : 0
      }
      // an empty leading placeholder already holds room before the first entry, so dropping there only shifts by the difference
      const lead = t.b === 0 ? l.lead : 0
      if (l.self < 0) return k >= t.b ? room - lead : 0
      if (k === l.self) return 0
      const pos = k < l.self ? k : k - 1
      if (k > l.self && pos < t.b) return -room
      if (k < l.self && pos >= t.b) return room - lead
      return lead && k > l.self ? -lead : 0
    }
    // dragged out to somewhere else: its own list closes up, up to an elastic entry that grows into the room instead
    if (t && l.self >= 0) {
      if (l.elastic >= 0) return l.self < l.elastic ? (k > l.self && k < l.elastic ? -room : 0) : (k > l.elastic && k < l.self ? room : 0)
      return k > l.self ? -room : 0
    }
    return 0
  }
  function trimOf(l, t, room) {
    if (l.elastic < 0 || t?.l !== l) return [0, 0]
    if (l.split >= 0) {
      const selfInTop = l.self >= 0 && l.self < l.split
      const selfInBottom = l.self >= l.split
      const splitPos = selfInTop ? l.split - 1 : l.split
      if (t.b <= splitPos && !selfInTop) {
        const shrink = Math.min(Math.max(0, room - (t.b === 0 ? l.lead : 0)), l.slack)
        return t.b <= l.elastic ? [shrink, 0] : [0, shrink]
      }
      if (t.b > splitPos && !selfInBottom) return [0, Math.min(Math.max(0, room - l.tail), l.slack)]
      return [0, 0]
    }
    if (l.self < 0) {
      const shrink = Math.min(room, l.slack)
      return t.b <= l.elastic ? [shrink, 0] : [0, shrink]
    }
    return [0, 0]
  }
  function render() {
    const t = layoutOf(at)
    for (const l of lists) {
      if (l.flow) {
        const spots = flowNow(l, t)
        l.blocks.forEach((block, k) => {
          const p = spots?.get(k)
          for (const el of block) shift(el, p ? p.left - l.rects[k].left : 0, p ? p.top - l.rects[k].top : 0)
        })
        continue
      }
      const room = sizeOf(l)
      l.blocks.forEach((block, k) => {
        const d = moveOf(l, k, t, room)
        for (const el of block) shift(el, l.axis === 'x' ? d : 0, l.axis === 'x' ? 0 : d)
      })
      if (l.elastic >= 0) {
        const [ts, te] = trimOf(l, t, room)
        trim(l.items[l.elastic], l.axis, ts, te)
      }
    }
    const s = slotFor(t)
    if (s) slot?.show(s, at?.zone === 'inside')
    else slot?.hide()
    const light = at && at.zone === 'inside' ? at.el : null
    if (light !== lit) {
      lit?.classList.remove('drop-hover')
      light?.classList.add('drop-hover')
      lit = light
    }
  }
  function guidesFor(l, depth, ins, inset) {
    if (!opts.guides || depth <= 0) return null
    let prev = -1
    for (let j = ins - 1; j >= 0; j--) if (!inBranch(l, j)) { prev = j; break }
    const isFirst = prev < 0 || l.depth[prev] < depth
    const tail = []
    for (let d = 1; d <= depth; d++) {
      let more = false
      for (let j = ins; j < l.els.length; j++) {
        if (inBranch(l, j)) continue
        if (l.depth[j] < d) break
        if (l.depth[j] === d) { more = true; break }
      }
      tail.push(!more)
    }
    return opts.guides(depth, tail, false, isFirst).map((g) => ({ cls: g.cls, left: parseFloat(g.left) - inset + 'px' }))
  }
  // the room the drop would take, or where it came from while it is over nothing
  function slotFor(t) {
    if (!t) {
      const l = lists.find((x) => x.self >= 0)
      if (!l) return null
      if (!l.tree) return l.rects[l.self]
      const u = union(l.items.slice(l.self, l.ownEnd + 1))
      const inset = l.inset[l.self]
      return { left: u.left + inset, top: u.top, width: u.width - inset, height: u.height, guides: l.self === l.ownEnd ? guidesFor(l, l.depth[l.self], l.self, inset) : null }
    }
    if (!t.l || t.zone === 'inside') return null
    const l = t.l
    if (l.flow) return flowNow(l, t).get(-1)
    const room = sizeOf(l)
    if (l.tree) {
      const n = l.els.length
      const last = l.els.map((_, k) => k).filter((k) => !inBranch(l, k)).at(-1)
      const top = t.ins < n ? shownTop(l, t.ins) : shownTop(l, last) + l.rects[last].height + l.gap
      const r = l.rects[t.k]
      const inset = l.inset[t.k]
      return { left: r.left + inset, top, width: r.width - inset, height: room - l.gap, guides: guidesFor(l, l.depth[t.k], t.ins, inset) }
    }
    const a = l.axis
    const c = a === 'x' ? 'y' : 'x'
    let start
    if (t.b === 0) start = l.rects[0][START[a]] - l.lead
    else {
      const prev = t.others[t.b - 1]
      start = l.rects[prev][END[a]] + moveOf(l, prev, t, room) + l.gap
      // a drop just above a bottom-pinned section stays above its divider when an elastic spacer fills the middle to it
      const splitPos = l.self >= 0 && l.self < l.split ? l.split - 1 : l.split
      if (l.split >= 0 && t.b === splitPos) start = Math.min(start, l.rects[l.split][START[a]] - (room - l.gap))
      else if (l.elastic >= 0 && prev === l.elastic && t.b > l.elastic && (l.self < 0 || (l.split >= 0 && l.self >= l.split))) start -= Math.min(room, l.slack)
    }
    // as wide as what it lands beside, kept within the content of the space holding it; `opts.wide` spans the whole list instead
    let across
    if (opts.wide) across = l.box.getBoundingClientRect()
    else {
      const r = l.self >= 0 ? l.rects[l.self] : l.rects[l.els.indexOf(t.el)]
      const p = contentOf(t.el.parentElement)
      const from = Math.max(r[START[c]], p[START[c]])
      const to = Math.min(r[END[c]], p[END[c]])
      across = to > from ? { [START[c]]: from, [SIZE[c]]: to - from } : r
    }
    const out = { [START[a]]: start, [SIZE[a]]: room - l.gap, [START[c]]: across[START[c]], [SIZE[c]]: across[SIZE[c]] }
    return { left: out.left, top: out.top, width: out.width, height: out.height }
  }

  // ---------------------------------------------------------------- start, move, end
  function start() {
    started = true
    // the drag before may still wait for its list, and would clear what this one marks
    settled?.()
    const text = opts.describe ? opts.describe(null, { how }) : ''
    const name = () => (typeof label === 'function' ? label() : label)
    // only a drag from outside a reorderable list carries its copy aside; an item lifted from a list stays glued to the pointer
    look = from?.isConnected ? liftCopy(from, sx, sy, { count: count(), text, near: !own, fill: !!opts.fill }) : liftLabel(text || name(), sx, sy)
    slot = dropSlot(opts.radius ?? look.radius)
    // keep receiving moves when the pointer leaves the window (drag-out hand-off)
    try { ev.target.setPointerCapture?.(ev.pointerId) } catch { /* not capturable */ }
    document.body.classList.add('dragging')
    scan()
    if (own && !tree) {
      const mine = lists.find((l) => l.self >= 0)
      for (const el of mine ? mine.blocks[mine.self] : [own]) el.classList.add('drag-source')
    }
    window.addEventListener('scroll', scanSoon, true)
    at = pick(px, py)
    render()
    opts.onStart?.()
  }
  const same = (a, b) => a === b || (!!a && !!b && a.el === b.el && a.zone === b.zone && a.b === b.b && a.ins === b.ins)
  const move = (e) => {
    px = e.clientX
    py = e.clientY
    if (!started) {
      if (Math.abs(px - sx) + Math.abs(py - sy) < 6) return
      start()
    }
    look.move(px, py)
    if (track(e)) say()
    // leaving the window hands the drag to the operating system (files to Explorer etc.)
    if (opts.onLeaveWindow && (px <= 1 || py <= 1 || px >= window.innerWidth - 1 || py >= window.innerHeight - 1)) return leave()
    // so does reaching another window that stands over this one, though the pointer is still within this one's bounds
    if (opts.onLeaveWindow && !asking && performance.now() - askedAt > COVER_MS) {
      asking = true
      askedAt = performance.now()
      call('pointer_over_other_window').then((other) => {
        asking = false
        if (other && !ended && opts.onLeaveWindow) leave()
      }).catch(() => (asking = false))
    }
    aim()
  }
  const aim = () => {
    const t = pick(px, py)
    if (same(t, at)) return
    at = t
    render()
    say()
    clearTimeout(hoverTimer)
    if (t?.zone === 'inside') hoverTimer = setTimeout(() => hoverHandler(t.el.dataset.drop), OPEN_ON_HOVER_MS)
  }
  const key = (e) => {
    if (e.type === 'keydown' && e.key === 'Escape' && started && !ended) {
      e.preventDefault()
      e.stopPropagation()
      return cancel()
    }
    if (started && track(e)) say()
    // Alt+Tab and the Windows key lead to another window, and the operating system takes a drag over only while this one is still in front
    if (e.type === 'keydown' && !e.repeat && LEAVING_KEYS.has(e.key) && started && opts.onLeaveWindow) leave(true)
  }
  const detach = () => {
    ended = true
    dragging = null
    carried = null
    clearTimeout(hoverTimer)
    cancelAnimationFrame(again)
    unlisten()
    window.removeEventListener('scroll', scanSoon, true)
    watch?.disconnect()
    document.body.classList.remove('dragging')
  }
  const unlisten = () => {
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', cancel)
    window.removeEventListener('blur', blur)
    window.removeEventListener('keydown', key, true)
    window.removeEventListener('keyup', key, true)
  }
  // everything back as it was before the drag
  const finish = () => {
    unshiftAll()
    for (const el of document.querySelectorAll('.drag-source')) el.classList.remove('drag-source')
    lit?.classList.remove('drop-hover')
    slot?.remove()
    look?.remove()
  }
  // the button may still be down: what it does next belongs to what is under the pointer
  const letGo = () => {
    try { ev.target.releasePointerCapture?.(ev.pointerId) } catch { /* not captured */ }
  }
  // back where it came from
  const cancel = () => {
    detach()
    letGo()
    finish()
    opts.onEnd?.()
  }
  // the operating system carries the drag on; `here` while the pointer is still over this window
  const leave = (here = false) => {
    const cb = opts.onLeaveWindow
    opts.onLeaveWindow = null
    unlisten()
    letGo()
    const event = (x, y, keys) => ({ clientX: x, clientY: y, shiftKey: keys?.shift, ctrlKey: keys?.ctrl, altKey: keys?.alt })
    const over = (...at) => {
      look.show(true)
      move(event(...at))
    }
    const out = () => {
      clearTimeout(hoverTimer)
      at = null
      render()
      say()
      look.show(false)
    }
    const drop = (...at) => {
      over(...at)
      up(event(...at))
    }
    carried = { over, out, drop, end: cancel }
    if (!here) out()
    cb()
  }
  // focus that only went into a frame of this page is still here
  const blur = () => (started && opts.onLeaveWindow && !document.hasFocus() ? leave() : cancel())
  // the new order stays on show until the list draws it, or a while if it never does
  const settle = (boxes) => {
    let done = false
    const end = () => {
      if (done) return
      done = true
      if (settled === end) settled = null
      obs.disconnect()
      clearTimeout(timer)
      finish()
    }
    const obs = new MutationObserver(end)
    for (const b of boxes) if (b?.isConnected) obs.observe(b, { childList: true, subtree: true, characterData: true })
    const timer = setTimeout(end, SETTLE_MS)
    settled = end
  }
  const up = (e) => {
    if (!started) {
      detach()
      return
    }
    detach()
    const t = at
    // swallow the click that follows a drag
    const swallow = (x) => x.stopPropagation()
    window.addEventListener('click', swallow, true)
    setTimeout(() => window.removeEventListener('click', swallow, true), 60)
    if (!t || t.noop) {
      finish()
      opts.onEnd?.()
      return
    }
    const room = slotFor(t)
    const home = lists.find((l) => l.self >= 0)
    const into = !t.l || t.zone === 'inside'
    // watched from before the drop, so a list that redraws at once is caught; until then it shows the new order, or its dragged entry gone
    if (!into || home) settle([t.l?.box, home?.box])
    handler(t.el.dataset.drop, payload, t.el, t.zone, mods(e))
    opts.onEnd?.()
    // the copy stands where the entry lands until the list draws it there
    if (!into && room) look.put(room)
    else look.remove()
    if (into && !home) finish()
  }
  dragging = cancel
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', cancel)
  window.addEventListener('blur', blur)
  window.addEventListener('keydown', key, true)
  window.addEventListener('keyup', key, true)
  if (opts.now) start()
}
