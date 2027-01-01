// Shared reactive cache for the rest of the selected item's series or album so both ReaderSeriesWidget and compact-rail hiding share one query.
import { reactive, ref } from 'vue'
import { call } from '../platform/ipc.js'
import { thumbUrl } from '../platform/fileUrls.js'

const LIMIT = 500
const quote = (s) => `"${String(s).replace(/["\\]/g, '\\$&')}"`

// what a row without a number or date has in their place, so it comes after those with one
const NO_NUMBER = Infinity
const NO_DATE = '\uffff'
/** By number in the series, then date, then name. Two rows without a number subtract to NaN, which goes on to the date as 0 does. */
const inOrder = (a, b) => a.index - b.index || (a.date < b.date ? -1 : a.date > b.date ? 1 : 0) || a.title.localeCompare(b.title, undefined, { numeric: true })

export const seriesState = reactive({ name: '', ver: -1, rows: [] })
const seriesTick = ref(0)
let seq = 0
let inFlightKey = ''

/** Marks the cached series siblings stale after library metadata or library changes. */
export function invalidateSeries() {
  seriesTick.value++
}

// a file grouped into an item holds no values of its own, so what it says is read from it when its group is listed
const READ_AT_ONCE = 4
const MAX_READ = 200
const readBefore = new Map()
/** The files grouped into these items that say they belong to the same series or album, each number once: a second one is another version of it. */
async function groupedRows(items, of, album) {
  const keys = album ? ['album', 'album_artist', 'track', 'disc', 'title'] : ['series', 'series_index', 'published', 'released', 'title']
  const files = items.flatMap((it) => (Array.isArray(it.parts) ? it.parts : []).filter((p) => p.status === 'Available').map((p) => ({ ...p, of: it.id }))).slice(0, MAX_READ)
  if (readBefore.size > MAX_READ * 10) readBefore.clear()
  let next = 0
  const read = async () => {
    while (next < files.length) {
      const p = files[next++]
      const key = `${of.field}:${p.id}:${p.size}`
      if (!readBefore.has(key)) await call('item.readFields', { id: p.id, keys }).then((r) => readBefore.set(key, r.fields), () => {})
      p.fields = readBefore.get(key) || {}
    }
  }
  await Promise.all(Array.from({ length: READ_AT_ONCE }, read))
  const place = (f) => (album ? (f.track != null ? `${f.disc || 1}-${f.track}` : null) : f.series_index) ?? f.title
  const same = (a, b) => String(a || '').toLowerCase() === String(b || '').toLowerCase()
  const taken = new Set(items.map((it) => `${it.id}:${place(it.fields || {})}`))
  return files.filter((p) => {
    const at = `${p.of}:${place(p.fields)}`
    if (!same(p.fields[of.field], of.name) || (of.artist && !same(p.fields.album_artist, of.artist)) || taken.has(at)) return false
    taken.add(at)
    return true
  })
}

/** A track's place in its album, whose discs each count from 1. */
const trackIndex = (f) => (f.track != null ? (Number(f.disc) || 1) * 1000 + Number(f.track) : NO_NUMBER)
function trackNumbers(rows) {
  const discs = rows.some((r) => r.disc > 1)
  for (const r of rows) if (discs && r.num) r.num = `${r.disc}-${r.num}`
  return rows
}

async function fetchSeries(of, name, ver) {
  const key = `${name}\0${ver}`
  const album = of.field === 'album'
  if (inFlightKey === key) return
  inFlightKey = key
  const run = ++seq
  try {
    const found = await call('item.query', { query: `${of.field} = ${quote(of.name)}${album ? ' AND kind = audio' : ''}${of.artist ? ` AND album_artist = ${quote(of.artist)}` : ''}`, sort: album ? 'field:track' : 'field:series_index', descending: false, limit: LIMIT })
    if (run !== seq) return
    if ((found?.items?.length || 0) < 2 && !found?.items?.[0]?.parts) {
      seriesState.name = name
      seriesState.ver = ver
      seriesState.rows = []
      return
    }
    const uids = found.items.map((x) => x.id)
    const own = ((await call('item.getMany', { ids: uids })) || []).filter(Boolean)
    const items = [...own, ...(await groupedRows(own, of, album))]
    const summaries = await call('item_summaries_by_uid', { uids: items.map((x) => x.id) }).catch(() => [])
    if (run !== seq) return
    const byUid = new Map((summaries || []).map((r) => [r.uid, r]))
    const list = items.map((it) => {
      const f = it.fields || {}
      const cached = byUid.get(it.id)
      const thumb = cached ? (cached.thumb_state === 1 && cached.thumb_ver >= 0 ? thumbUrl(it.id, cached.thumb_ver) : null) : thumbUrl(it.id, 0)
      return {
        uid: it.id,
        id: cached?.id,
        // the item it is grouped into
        of: it.of || null,
        thumb,
        num: String((album ? f.track : f.series_index) ?? ''),
        index: album ? trackIndex(f) : f.series_index != null ? Number(f.series_index) : NO_NUMBER,
        disc: Number(f.disc) || 1,
        // a video's date comes from a plugin
        date: f.published || f.released || NO_DATE,
        title: f.title || it.name || '',
        readState: f.read_state || '',
        progress: Number(f.read_progress) || 0,
      }
    }).sort(inOrder)
    seriesState.name = name
    seriesState.ver = ver
    seriesState.rows = album ? trackNumbers(list) : list
  } catch {
    if (run === seq) {
      seriesState.name = name
      seriesState.ver = ver
      seriesState.rows = []
    }
  } finally {
    if (inFlightKey === key) inFlightKey = ''
  }
}

/** Returns cached rows for a series or album (`of`: its field, name and album artist; empty while loading or with fewer than 2 in it) and triggers a load when stale. */
export function seriesRowsFor(of) {
  const ver = seriesTick.value
  if (!of) return []
  const name = `${of.field}\0${of.name}\0${of.artist}`
  if (seriesState.name === name && seriesState.ver === ver) return seriesState.rows
  fetchSeries(of, name, ver)
  return seriesState.name === name ? seriesState.rows : []
}
