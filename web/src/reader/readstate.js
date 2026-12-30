// Reading status, progress and completion dates: status becomes 'reading' only when the user picks it.
// Progress and position are tracked only while status is 'reading'; reaching the end while 'reading' marks the book finished and records today's date.
// Progress is written in steps, so reading doesn't keep every window busy, and at once on leaving.

const PROGRESS_STEP = 5
const ISO_DAY = /^(\d{4}-\d{2}-\d{2})/

/** Whether a save failed only because the library's computer can't be reached. */
export const isAway = (e) => ['unreachable', 'local_network'].includes(e?.code)

/** Local calendar day as YYYY-MM-DD. */
export function today() {
  const d = new Date()
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}

/** Stored read_date value(s) normalized into unique YYYY-MM-DD strings, newest first so idx 0 sorts and groups by the latest read. */
export function parseDates(raw) {
  const list = Array.isArray(raw) ? raw : raw != null && raw !== '' ? [raw] : []
  const out = []
  for (const v of list) {
    const m = ISO_DAY.exec(String(v || '').trim())
    if (m && !out.includes(m[1])) out.push(m[1])
  }
  return out.sort((a, b) => b.localeCompare(a))
}

/** Adds an ISO date to the list, deduplicated and newest first. */
export function addDate(dates, iso) {
  return parseDates([iso, ...(dates || [])])
}

/** Value shape for item.update: null clears, one date writes a string, several write a list. */
export function dateFieldValue(dates) {
  const clean = parseDates(dates)
  return !clean.length ? null : clean.length === 1 ? clean[0] : clean
}

export class ReadState {
  /** `enabled()` answers whether the user wants the fields written. */
  constructor(curio, enabled) {
    this.curio = curio
    this.enabled = enabled
    this.r = null
  }

  /** A new item, with the fields it has now. */
  start(id, fields = {}) {
    const state = fields.read_state || ''
    const progress = fields.read_progress ?? null
    const dates = parseDates(fields.read_date)
    this.r = { id, moved: false, state, progress, dates, written: { state, progress, dates }, writing: 0 }
  }

  /** Syncs external status changes (e.g. from the Reading widget) while the item is open; the item told again as it was last written here is none. */
  sync(id, state, progress, dates) {
    const r = this.r
    if (!r || r.id !== id) return false
    const nextState = state || ''
    const nextDates = parseDates(dates)
    // an answer from before a write still on its way is older than what is read here
    if (r.writing) return false
    const w = r.written
    if (nextState === r.state && nextState === w.state && (progress ?? null) === w.progress && nextDates.join(',') === w.dates.join(',')) return false
    const changed = nextState !== r.state
    r.state = nextState
    r.progress = progress ?? null
    r.dates = nextDates
    r.written = { state: nextState, progress: r.progress, dates: nextDates }
    r.moved = false
    return changed
  }

  isReading() {
    return this.r?.state === 'reading'
  }

  stop() {
    this.r = null
  }

  /** Tracks progress and completion while status is 'reading'; never auto-enters 'reading'. */
  note(id, { moved, atStart = false, progress, finished }) {
    const r = this.r
    if (!r || r.id !== id || r.state !== 'reading') return
    if (moved) r.moved = true
    if (!r.moved) return
    if (finished) {
      r.state = 'finished'
      r.progress = 100
      r.dates = addDate(r.dates, today())
      this.write(true)
      return
    }
    r.progress = atStart ? 0 : Math.max(1, Math.min(99, Math.round(progress)))
    this.write(false)
  }

  write(leaving) {
    const r = this.r
    if (!r?.moved || !this.enabled()) return
    const fields = {}
    if (r.state !== r.written.state) fields.read_state = r.state || null
    if (r.state === 'finished') {
      if (r.written.progress !== 100) fields.read_progress = 100
      if (r.dates.join(',') !== r.written.dates.join(',')) fields.read_date = dateFieldValue(r.dates)
    } else if (r.state === 'reading' && r.progress !== r.written.progress && (leaving || Math.abs((r.progress ?? 0) - (r.written.progress ?? 0)) >= PROGRESS_STEP)) {
      fields.read_progress = r.progress
    }
    if (!Object.keys(fields).length) return
    const before = { ...r.written }
    Object.assign(r.written, {
      state: 'read_state' in fields ? r.state : r.written.state,
      progress: 'read_progress' in fields ? r.progress : r.written.progress,
      dates: 'read_date' in fields ? r.dates : r.written.dates,
    })
    r.writing++
    return this.curio.item.update({ ids: [r.id], fields }).catch((e) => {
      // a lost connection has a notice of its own, and what wasn't written goes with the next write
      if (isAway(e)) r.written = before
      else this.curio.ui.notify({ text: String(e), severity: 'error' })
    }).finally(() => r.writing--)
  }
}
