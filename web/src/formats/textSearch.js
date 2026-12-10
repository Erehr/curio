// In-document search and CSS Custom Highlight marking for the text viewer.
export const TEXT_FIND_MAX = 1000
export const TEXT_FIND_MARK = 'curio-text-find'
export const TEXT_FIND_AT = 'curio-text-find-at'

const BLOCK_TAGS = new Set(['ADDRESS', 'ARTICLE', 'ASIDE', 'BLOCKQUOTE', 'BR', 'DD', 'DETAILS', 'DIALOG', 'DIV', 'DL', 'DT', 'FIELDSET', 'FIGCAPTION', 'FIGURE', 'FOOTER', 'FORM', 'H1', 'H2', 'H3', 'H4', 'H5', 'H6', 'HEADER', 'HGROUP', 'HR', 'LI', 'MAIN', 'NAV', 'OL', 'P', 'PRE', 'SECTION', 'SUMMARY', 'TABLE', 'TBODY', 'TD', 'TFOOT', 'TH', 'THEAD', 'TR', 'UL'])
const CONTEXT_BEFORE = 36
const CONTEXT_AFTER = 60

function collectText(root) {
  const segs = []
  const parts = []
  let len = 0
  let needBreak = false
  const walk = (node) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const v = node.nodeValue
      if (!v) return
      if (needBreak && len > 0) {
        parts.push('\n')
        len += 1
      }
      needBreak = false
      segs.push({ node, start: len, end: len + v.length })
      parts.push(v)
      len += v.length
      return
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return
    if (node.classList?.contains('json-count') || node.classList?.contains('json-more')) return
    const block = BLOCK_TAGS.has(node.tagName)
    if (block && len > 0) needBreak = true
    if (node.tagName === 'BR') return
    for (let c = node.firstChild; c; c = c.nextSibling) walk(c)
    if (block && len > 0) needBreak = true
  }
  walk(root)
  return { text: parts.join(''), segs }
}

function segmentAt(segs, pos, preferNext) {
  let lo = 0
  let hi = segs.length - 1
  while (lo <= hi) {
    const mid = (lo + hi) >> 1
    const s = segs[mid]
    if (pos < s.start) hi = mid - 1
    else if (pos >= s.end) lo = mid + 1
    else return s
  }
  return preferNext ? segs[lo] || null : segs[hi] || null
}

function rangeFor(segs, from, to) {
  const s = segmentAt(segs, from, true)
  const e = segmentAt(segs, to - 1, false)
  if (!s || !e || s.start >= to || e.end <= from) return null
  try {
    const r = document.createRange()
    r.setStart(s.node, Math.max(0, from - s.start))
    r.setEnd(e.node, Math.min(e.node.nodeValue.length, to - e.start))
    return r
  } catch {
    return null
  }
}

function excerptAround(text, from, to) {
  let start = Math.max(0, from - CONTEXT_BEFORE)
  let end = Math.min(text.length, to + CONTEXT_AFTER)
  // keep the snippet within its paragraph/line when a newline is nearby
  const prevNl = text.lastIndexOf('\n', from - 1)
  if (prevNl >= start) start = prevNl + 1
  const nextNl = text.indexOf('\n', to)
  if (nextNl !== -1 && nextNl < end) end = nextNl
  let pre = text.slice(start, from).replace(/\s+/g, ' ')
  const match = text.slice(from, to).replace(/\s+/g, ' ')
  let post = text.slice(to, end).replace(/\s+/g, ' ')
  if (start > 0 && text[start - 1] !== '\n') {
    const sp = pre.indexOf(' ')
    if (sp > 0 && sp < pre.length - 4) pre = pre.slice(sp + 1)
    pre = '…' + pre.trimStart()
  } else {
    pre = pre.trimStart()
  }
  if (end < text.length && text[end] !== '\n') {
    const sp = post.lastIndexOf(' ')
    if (sp > 4) post = post.slice(0, sp)
    post = post.trimEnd() + '…'
  } else {
    post = post.trimEnd()
  }
  return { pre, match, post }
}

/** Finds case-insensitive matches inside `root`, returning `{ hits, more }` where each hit carries `{ idx, range, pre, match, post }`. */
export function findTextMatches(root, query, limit = TEXT_FIND_MAX) {
  const q = (query || '').trim()
  if (!root || !q) return { hits: [], more: false }
  const { text, segs } = collectText(root)
  if (!text || !segs.length) return { hits: [], more: false }
  const re = new RegExp(q.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi')
  const hits = []
  let more = false
  let m
  while ((m = re.exec(text))) {
    if (!m[0].length) {
      re.lastIndex++
      continue
    }
    const range = rangeFor(segs, m.index, m.index + m[0].length)
    if (!range) continue
    if (hits.length >= limit) {
      more = true
      break
    }
    const ex = excerptAround(text, m.index, m.index + m[0].length)
    hits.push({ idx: hits.length, range, ...ex })
  }
  return { hits, more }
}

/** Applies CSS Custom Highlights for all matched ranges and the active match range. */
export function markTextMatches(allRanges, activeRange) {
  const hl = globalThis.CSS?.highlights
  if (!hl) return
  if (allRanges.length) hl.set(TEXT_FIND_MARK, new Highlight(...allRanges))
  else hl.delete(TEXT_FIND_MARK)
  if (activeRange) hl.set(TEXT_FIND_AT, new Highlight(activeRange))
  else hl.delete(TEXT_FIND_AT)
}

export function clearTextMarks() {
  const hl = globalThis.CSS?.highlights
  if (!hl) return
  hl.delete(TEXT_FIND_MARK)
  hl.delete(TEXT_FIND_AT)
}

/** Scrolls `pane` so `range` sits comfortably in view. */
export function scrollToMatch(pane, range) {
  if (!pane || !range) return
  const rr = range.getBoundingClientRect()
  if (!rr.width && !rr.height) {
    range.startContainer?.parentElement?.scrollIntoView?.({ block: 'center', behavior: 'smooth' })
    return
  }
  const pr = pane.getBoundingClientRect()
  const top = Math.max(0, pane.scrollTop + (rr.top - pr.top) - pr.height * 0.35)
  const outX = rr.left < pr.left + 24 || rr.right > pr.right - 24
  const left = outX ? Math.max(0, pane.scrollLeft + (rr.left - pr.left) - pr.width * 0.25) : pane.scrollLeft
  pane.scrollTo({ top, left, behavior: 'smooth' })
}
