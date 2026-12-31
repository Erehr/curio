// Pictures decoded ahead of time. A decoded element can go straight onto the screen in the same frame,
// which is what makes stepping to the next item instant: the items on both sides, most recent kept.
import { ensureItems } from '../library/results.js'
import { S } from '../app/state.js'
import { fitBox, imageUrlFor, isRaw, isSvg, kindOf, neededPixels, svgFgHex, thumbOf } from './index.js'

const KEEP = 16
const pool = new Map()

function urlMeta(url) {
  const p = /\/p\/(\d+)\/(\d+)(?:\?([^#]*))?$/.exec(url)
  if (p) {
    const q = new URLSearchParams(p[3] || '')
    return { id: Number(p[1]), px: Number(p[2]), ver: Number(q.get('v') ?? 0), raw: q.get('raw') || '', fg: '' }
  }
  const f = /\/f\/(\d+)(?:\?([^#]*))?$/.exec(url)
  if (f) {
    const q = new URLSearchParams(f[2] || '')
    return { id: Number(f[1]), px: Infinity, ver: Number(q.get('v') ?? 0), raw: q.get('raw') || '', fg: q.get('fg') || '' }
  }
  return null
}

function drop(entry) {
  if (pool.get(entry.url) === entry) pool.delete(entry.url)
  entry.dropped = true
  if (entry.blobUrl) URL.revokeObjectURL(entry.blobUrl)
}
/** Lets go of every picture: another library was opened, whose items have the same ids. */
export const forgetImages = () => [...pool.values()].forEach(drop)

/** Load and decode a picture; asking again returns the same one. */
export function loadImage(url) {
  const known = pool.get(url)
  if (known) {
    // most recently used last
    pool.delete(url)
    pool.set(url, known)
    return known.ready
  }
  const meta = urlMeta(url)
  const img = new Image()
  img.draggable = false
  img.decoding = 'async'
  const entry = { img, url, meta, done: false, rawSource: '', blobUrl: '', dropped: false, ready: null }
  entry.ready = (async () => {
    if (meta?.raw) {
      // RAW requests use fetch so X-Curio-Raw-Source tells the viewer whether Embedded JPEG or decoded RAW was actually served.
      const res = await fetch(url)
      if (!res.ok) throw new Error(`HTTP ${res.status}`)
      entry.rawSource = res.headers.get('x-curio-raw-source') || meta.raw
      const blob = await res.blob()
      const blobUrl = URL.createObjectURL(blob)
      entry.blobUrl = blobUrl
      img.src = blobUrl
      try {
        await img.decode()
      } finally {
        // let go of before its address was made
        if (entry.dropped) URL.revokeObjectURL(blobUrl)
      }
    } else {
      img.src = url
      await img.decode()
    }
    entry.done = true
    return img
  })()
  entry.ready.catch(() => drop(entry))
  pool.set(url, entry)
  while (pool.size > KEEP) drop(pool.values().next().value)
  return entry.ready
}

/** Which RAW source (`embedded`, `matched`, or `decoded`) actually produced this cached preview URL, if any. */
export function rawSourceOf(url) {
  return pool.get(url)?.rawSource || ''
}

/** Already decoded? Then it can be shown without waiting. */
export function readyImage(url) {
  const e = pool.get(url)
  return e?.done ? e.img : null
}

/** Already decoded copy for `item` that is at least `minPx` on its long edge (e.g. a previously zoomed original). */
export function readyImageAtLeast(item, minPx, rawMode = null, svgBg = 'auto') {
  if (!item) return null
  const ver = item.thumb_ver ?? 0
  const raw = isRaw(item) ? rawMode || 'embedded' : ''
  const fg = isSvg(item) ? svgFgHex(svgBg) : ''
  let best = null
  for (const e of pool.values()) {
    if (!e.done || !e.meta || e.meta.id !== item.id || e.meta.ver !== ver || e.meta.raw !== raw || e.meta.fg !== fg || e.meta.px < minPx) continue
    if (!best || e.meta.px > best.meta.px) best = e
  }
  return best ? { img: best.img, url: best.url } : null
}

// The next items matter most: people mostly go forward.
const AHEAD = [1, 2, -1]

/** Get the neighbours of an open item ready for an area of this size: in the results, or in another list, such as the files of an item. */
export function preloadAround(index, areaW, areaH, ids = S.results.ids) {
  const near = AHEAD.map((d) => ids[index + d]).filter((id) => id != null)
  ensureItems(near)
  let missing = false
  const rawPref = S.ui.rawPreview || 'embedded'
  for (const id of near) {
    const item = S.items.get(id)
    if (!item) {
      missing = true
      continue
    }
    // the player shows it until the video plays
    if (item.opening) loadImage(thumbOf(item)).catch(() => {})
    if (kindOf(item) !== 'image') continue
    const box = fitBox(item, areaW, areaH, null, item.rotation || 0, true)
    if (!box) continue
    const need = neededPixels(box)
    const rawMode = isRaw(item) ? rawPref : null
    if (readyImageAtLeast(item, need, rawMode)) continue
    loadImage(imageUrlFor(item, need, rawMode)).catch(() => {})
  }
  return !missing
}
