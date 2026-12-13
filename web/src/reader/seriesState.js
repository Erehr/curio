// Shared reactive cache for the selected item's series siblings so both ReaderSeriesWidget and compact-rail hiding share one query.
import { reactive, ref } from 'vue'
import { call } from '../platform/ipc.js'
import { thumbUrl } from '../platform/fileUrls.js'

const LIMIT = 500
const quote = (s) => `"${String(s).replace(/["\\]/g, '\\$&')}"`

export const seriesState = reactive({ name: '', ver: -1, rows: [] })
const seriesTick = ref(0)
let seq = 0
let inFlightKey = ''

/** Marks the cached series siblings stale after library metadata or library changes. */
export function invalidateSeries() {
  seriesTick.value++
}

async function fetchSeries(name, ver) {
  const key = `${name}\0${ver}`
  if (inFlightKey === key) return
  inFlightKey = key
  const run = ++seq
  try {
    const found = await call('item.query', { query: `series = ${quote(name)}`, sort: 'field:series_index', descending: false, limit: LIMIT })
    if (run !== seq) return
    if ((found?.items?.length || 0) < 2) {
      seriesState.name = name
      seriesState.ver = ver
      seriesState.rows = []
      return
    }
    const uids = found.items.map((x) => x.id)
    const [items, summaries] = await Promise.all([
      call('item.getMany', { ids: uids }),
      call('item_summaries_by_uid', { uids }).catch(() => []),
    ])
    if (run !== seq) return
    const byUid = new Map((summaries || []).map((r) => [r.uid, r]))
    const list = (items || []).filter(Boolean).map((it) => {
      const f = it.fields || {}
      const cached = byUid.get(it.id)
      const thumb = cached ? (cached.thumb_state === 1 && cached.thumb_ver >= 0 ? thumbUrl(it.id, cached.thumb_ver) : null) : thumbUrl(it.id, 0)
      return {
        uid: it.id,
        thumb,
        num: f.series_index != null ? String(f.series_index) : '',
        title: f.title || it.name || '',
        readState: f.read_state || '',
        progress: Number(f.read_progress) || 0,
      }
    })
    seriesState.name = name
    seriesState.ver = ver
    seriesState.rows = list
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

/** Returns cached rows for `name` (empty while loading or when the series has fewer than 2 books) and triggers a load when stale. */
export function seriesRowsFor(name) {
  const ver = seriesTick.value
  if (!name) return []
  if (seriesState.name === name && seriesState.ver === ver) return seriesState.rows
  fetchSeries(name, ver)
  return seriesState.name === name ? seriesState.rows : []
}
