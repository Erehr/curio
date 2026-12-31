// What a reader keeps of an item, with what is needed to join it with what was read on another device meanwhile (src/core/library/reading.rs): when its place was reached, and the bookmarks taken away.
const PLACE = ['page', 'pages', 'cfi', 'fraction', 'chapter']
const REMOVED_MAX = 500
const on = (mark) => mark.cfi ?? mark.page

/** Now, and later than what is changed: the clock may have been turned back, or be behind that of the device it is from. */
const later = (than) => Math.max(Date.now(), (Number(than) || 0) + 1)

/** A record without its place, as taken off now. */
export const withoutPlace = (kept) => ({ ...Object.fromEntries(Object.entries(kept).filter(([k]) => !PLACE.includes(k))), at: later(kept.at) })

export const hasPlace = (kept) => PLACE.some((k) => k in kept)

export class ReadingRecord {
  constructor(kept = {}) {
    this.at = Number(kept.at) || 0
    this.removed = Array.isArray(kept.removed) ? kept.removed.filter((r) => r && on(r) != null) : []
    this.place = JSON.stringify(PLACE.map((k) => kept[k]))
    this.stored = Object.keys(kept).length > 0
  }

  /** The bookmarks after a change, with what is gone noted; one set or named again counts from now. */
  marks(before, after) {
    const had = new Map(before.map((b) => [on(b), b]))
    const taken = new Map(this.removed.map((r) => [on(r), r]))
    const stay = new Set(after.map(on))
    const gone = before.filter((b) => !stay.has(on(b))).map((b) => ({ [b.cfi == null ? 'page' : 'cfi']: on(b), at: later(b.at) }))
    this.removed = [...gone, ...this.removed.filter((r) => !stay.has(on(r)) && !gone.some((g) => on(g) === on(r)))].slice(0, REMOVED_MAX)
    return after.map((b) => (had.has(on(b)) && had.get(on(b)).label === b.label ? b : { ...b, at: later((had.get(on(b)) ?? taken.get(on(b)))?.at) }))
  }

  /** What to save, or nothing when there is nothing to keep and nothing was kept. `read`: the person went on reading, rather than only opening the item. */
  value({ place, read, view = {}, bookmarks }) {
    const now = JSON.stringify(PLACE.map((k) => place?.[k]))
    if (now !== this.place) {
      this.place = now
      if (read || !place) this.at = later(this.at)
    }
    const value = { ...place, ...(Object.keys(view).length ? { view } : {}), ...(bookmarks.length ? { bookmarks } : {}), ...(this.removed.length ? { removed: this.removed } : {}) }
    const filled = Object.keys(value).length > 0
    if (!filled && !this.stored) return null
    this.stored = filled
    return { ...value, at: this.at }
  }
}
