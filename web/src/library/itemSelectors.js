// What the widgets about the selected item share.
import { computed } from 'vue'
import { S } from '../app/state.js'
import { sizeText } from '../shared/numbers.js'
import { fieldFitsAsset } from '../filters/query.js'
import { activeZones } from '../layout/arrangement.js'
import { baseOf } from '../layout/widgets.js'
import { READER } from '../formats/index.js'
import { seriesRowsFor } from '../reader/seriesState.js'

export const detail = computed(() => S.detail)
export const asset = computed(() => S.detail?.asset)
export const selectedIds = () => [...S.selected]

// a field switched off shows what its file says now (`S.detail.read`), not the values kept from before
export const fieldValues = computed(() => {
  const off = new Set(S.sidebar.fields.filter((f) => f.indexed === false).map((f) => f.id))
  const m = {}
  for (const v of S.detail?.values || []) if (!off.has(v.field_id)) (m[v.field_id] ||= []).push(v)
  for (const v of S.detail?.read || []) (m[v.field_id] ||= []).push(v)
  return m
})

export const fmtSize = (b) => sizeText(b, 2)
const two = (n) => String(n).padStart(2, '0')
export const fmtDate = (ms) => {
  if (!ms) return '-'
  const d = new Date(ms)
  return `${d.getFullYear()}/${two(d.getMonth() + 1)}/${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`
}

/** The page or entry count, which is stored as a field. */
export const pageCount = computed(() => {
  const f = S.sidebar.fields.find((x) => x.key === 'pages')
  const v = f && fieldValues.value[f.id]?.[0]
  return v ? v.num ?? v.text : null
})

/** Fields the person made themselves for this item, shown in the Custom fields widget (skipping any placed as their own widget, and read-only ones that are empty). */
export const userFields = computed(() => {
  const placed = new Set(Object.values(activeZones() || {}).flat().map(baseOf).filter((id) => id.startsWith('field:')).map((id) => id.slice(6)))
  return S.sidebar.fields.filter((f) => f.visible && f.indexed !== false && f.owner === 'user' && !placed.has(f.key) && fieldFitsAsset(f, asset.value) && (!f.read_only || (fieldValues.value[f.id] || []).length > 0))
})

/** What the Series or the Album widget (`type`) lists the rest of, null for an item in none. */
export function seriesOf(type) {
  const text = (key) => fieldValues.value[S.sidebar.fields.find((f) => f.key === key)?.id]?.[0]?.text || ''
  const field = type === 'audio.album' ? 'album' : 'series'
  const name = asset.value && text(field)
  return name ? { field, name, artist: field === 'album' ? text('album_artist') : '' } : null
}

/** A widget's fields for this item: those with a value, and in a plugin's widget its own filled by hand (which can be filled in); a field paired with another listed one (each LoRA's strength with its LoRA) goes on that one's rows. */
export function pluginFieldsOf(w) {
  if (!w) return []
  const ownToo = w.plugin && !w.plugin.startsWith('builtin.')
  const list = w.fields.map((k) => S.sidebar.fields.find((f) => f.key === k)).filter((f) => f && (fieldValues.value[f.id] || (ownToo && !f.owner.startsWith('builtin.') && !f.readers?.length)))
  return list.filter((f) => !f.pair || !list.some((g) => g.key === f.pair))
}

/** Pixel dimensions belong to image and video files, never to thumbnails of books, comics, PDFs or links. */
export const hasDimensions = (it) => !!(it?.width > 0 && it?.height > 0 && (it.kind === 'image' || it.kind === 'video'))

/** A widget about the selected item that has nothing to show for it stays out of the way, in a sidebar and as an icon alike. */
export function widgetEmpty(info, type) {
  const a = asset.value
  const w = info?.plugin
  if (type === 'curio.reader.reading') return !a || !READER.includes(String(a.ext).toLowerCase())
  if (type === 'curio.reader.series' || type === 'audio.album') return seriesRowsFor(seriesOf(type)).length < 2
  if (w) return (!!w.kinds?.length && !w.kinds.includes(a?.kind)) || (!!w.exts?.length && !w.exts.includes(String(a?.ext).toLowerCase())) || !pluginFieldsOf(w).length
  if (info?.field) {
    const f = info.field
    return f.indexed === false || !fieldFitsAsset(f, a) || (f.read_only && !(fieldValues.value[f.id] || []).length)
  }
  return (type === 'w.fields' && !userFields.value.length) || (type === 'w.parts' && !a?.parts) || (type === 'w.palette' && !a?.palette?.length) || (type === 'w.histogram' && a?.kind !== 'image') || (type === 'w.dimensions' && !hasDimensions(a)) || (type === 'w.duration' && !a?.duration) || (type === 'w.pages' && !pageCount.value)
}
