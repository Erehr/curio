// The list view's columns: the name, shown by default but sized, moved and hidden like the rest, and the person's choice of
// the others, including every custom field. `sort` is the sort key clicking the header asks for; a column without
// one can't be sorted.
import { rem } from '../shared/rem.js'
import { t } from '../shared/i18n.js'
import { formatFieldText } from '../filters/query.js'
import { sizeText } from '../shared/numbers.js'
import { S } from '../app/state.js'

const two = (n) => String(n).padStart(2, '0')
export const fmtSize = (b) => sizeText(b, 1)
export const fmtDate = (ms) => {
  if (!ms) return ''
  const d = new Date(ms)
  return `${d.getFullYear()}/${two(d.getMonth() + 1)}/${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`
}
export const fmtDay = (ms) => {
  if (!ms) return ''
  const d = new Date(ms)
  return `${d.getFullYear()}/${two(d.getMonth() + 1)}/${two(d.getDate())}`
}
const fmtDur = (t) => (t ? (t >= 3600 ? `${two(Math.floor(t / 3600))}:` : '') + `${two(Math.floor((t % 3600) / 60))}:${two(Math.floor(t % 60))}` : '')

// a built-in column is named in the language shown when its name is read
const KINDS = new Set(['image', 'video', 'audio', 'document', 'code', 'link', 'archive', 'font', 'model', 'other'])
const kindOfItem = (it) => {
  const ext = String(it.ext || '').toLowerCase()
  const pt = ext && (S.contrib.formatTypes || []).find((x) => x.exts.includes(ext))
  if (pt) return pt.label
  return KINDS.has(it.kind) ? t(`filters.kinds.${it.kind}`) : it.kind
}
const col = (id, rest) => ({ id, get label() { return t(`grid.columns.${id}`) }, ...rest })
export const NAME_COLUMN = { id: 'name', get label() { return t('grid.header.name') }, icon: 'file-text', w: 300, sort: 'name', render: 'name' }
export const BUILTIN_COLUMNS = [
  col('preview', { icon: 'photo', w: 90, render: 'thumb' }),
  col('tags', { icon: 'bookmark', w: 150, render: 'tags' }),
  col('dimensions', { icon: 'dimensions', w: 96, sort: 'resolution', mono: true, value: (it) => (it.width && it.height && (it.kind === 'image' || it.kind === 'video') ? `${it.width} × ${it.height}` : '') }),
  col('rating', { icon: 'star', w: 78, sort: 'rating', render: 'rating' }),
  col('ext', { icon: 'file-code', w: 66, sort: 'ext', mono: true, value: (it) => it.ext.toUpperCase() }),
  col('size', { icon: 'file', w: 72, sort: 'size', mono: true, value: (it) => fmtSize(it.size) }),
  col('added', { icon: 'calendar-plus', w: 96, sort: 'imported', mono: true, cell: (c) => fmtDay(c?.asset?.added_at) }),
  col('modified', { icon: 'calendar-cog', w: 150, sort: 'modified', mono: true, value: (it) => fmtDate(it.mtime) }),
  col('created', { icon: 'calendar', w: 150, sort: 'created', mono: true, cell: (c) => fmtDate(c?.asset?.ctime) }),
  col('duration', { icon: 'clock', w: 90, sort: 'duration', mono: true, cell: (c) => fmtDur(c?.asset?.duration) }),
  col('colors', { icon: 'palette', w: 120, render: 'colors' }),
  col('folders', { icon: 'folder', w: 160, cell: (c) => (c?.folders || []).map((f) => f.name).join(', ') }),
  col('note', { icon: 'notes', w: 200, cell: (c) => c?.asset?.annotation || '' }),
  col('url', { icon: 'link', w: 200, cell: (c) => c?.asset?.source_url || '' }),
  col('kind', { icon: 'category', w: 90, value: kindOfItem }),
  col('path', { icon: 'folder-open', w: 260, mono: true, cell: (c) => c?.asset?.abs_path || '' }),
]
const FIELD_ICONS = { integer: 'numbers', float: 'numbers', boolean: 'toggle-left', date: 'calendar', datetime: 'calendar', multi_select: 'tags', single_select: 'list', url: 'link', json: 'braces' }
const MONO_TYPES = new Set(['integer', 'float', 'date', 'datetime', 'url', 'file_ref'])
// numeric field labels like "Progress (%)" or "Bit rate (kb/s)" carry their unit in trailing parentheses
const UNIT_RE = /^(.*?)\s*\(([^()]+)\)$/
function parseUnit(label) {
  const m = String(label || '').match(UNIT_RE)
  return m && m[1] ? { base: m[1], unit: m[2] } : { base: String(label || ''), unit: '' }
}
const withUnit = (text, unit) => (!unit || text === '' ? text : unit === '%' ? `${text}%` : `${text} ${unit}`)
function fieldValue(f, v, unit = '') {
  if (f.type === 'boolean') return v.num ? t('filters.value.yes') : t('filters.value.no')
  if (f.type === 'date' || f.type === 'datetime') {
    const raw = v.text || (v.num ? (f.type === 'date' ? fmtDay(v.num) : fmtDate(v.num)) : '')
    return formatFieldText(f, raw)
  }
  if (v.text != null && v.text !== '') return withUnit(formatFieldText(f, String(v.text)), unit)
  if (v.num != null && Number.isFinite(v.num)) {
    const text = f.type === 'integer' ? formatFieldText(f, Math.round(v.num)) : String(+v.num.toFixed(6))
    return withUnit(text, unit)
  }
  return ''
}

/** Everything that can be a column right now: Curio's own, every custom field (with paired fields folded into their parent), and plugins' columns drawn by one of the window's renderers. */
export function allColumns(fields, pluginColumns = []) {
  const shown = fields.filter((f) => f.visible !== false && f.indexed !== false && f.type !== 'json')
  const shownKeys = new Set(shown.map((f) => f.key))
  const pairedFor = (f) => shown.find((g) => g.pair === f.key && g.key !== f.key) || null
  const custom = shown.filter((f) => !f.pair || f.pair === f.key || !shownKeys.has(f.pair)).map((f) => {
    const numeric = f.type === 'integer' || f.type === 'float'
    const { base, unit } = numeric ? parseUnit(f.label) : { base: f.label, unit: '' }
    const paired = pairedFor(f)
    const pNumeric = paired && (paired.type === 'integer' || paired.type === 'float')
    const pUnit = pNumeric ? parseUnit(paired.label).unit : ''
    const isChips = f.type === 'multi_select'
    const itemsOf = (c) => {
      const vals = (c?.values || []).filter((v) => v.field_id === f.id)
      const pVals = paired ? (c?.values || []).filter((v) => v.field_id === paired.id) : null
      const pByIdx = pVals ? new Map(pVals.map((v, i) => [v.idx ?? i, fieldValue(paired, v, pUnit)])) : null
      const out = []
      for (let i = 0; i < vals.length; i++) {
        const text = fieldValue(f, vals[i], unit)
        if (!text) continue
        const pv = pByIdx?.get(vals[i].idx ?? i)
        if (pv) out.push(!isChips && pNumeric ? `${text} #${pv}` : `${text} (${pv})`)
        else out.push(text)
      }
      return out
    }
    const fmt = (c) => itemsOf(c).join(', ')
    const cardCell = numeric || f.type === 'boolean' ? (c) => {
      const s = fmt(c)
      return s ? `${base}: ${s}` : ''
    } : fmt
    return {
      id: 'field:' + f.key,
      label: f.label,
      icon: FIELD_ICONS[f.type] || 'forms',
      field: f,
      w: f.type === 'text' || isChips ? 180 : 100,
      sort: !isChips ? 'field:' + f.key : null,
      mono: MONO_TYPES.has(f.type),
      render: isChips ? 'chips' : undefined,
      chips: isChips ? itemsOf : undefined,
      fieldId: f.id,
      cell: fmt,
      cardCell,
    }
  })
  const plugins = pluginColumns.map((c) => ({ id: `plugin:${c.plugin}/${c.id}`, label: c.label, icon: c.render === 'font' ? 'typography' : 'puzzle', w: c.width || 300, render: c.render }))
  return [NAME_COLUMN, ...BUILTIN_COLUMNS, ...custom, ...plugins]
}

/** Fields that can appear below a card in tile views (Grid, Masonry, Justified). */
export function cardColumns(fields, pluginColumns = []) {
  return allColumns(fields, pluginColumns).filter((c) => c.id !== 'name' && c.render !== 'thumb' && c.render !== 'font')
}

/** Active card fields in display order. */
export function activeCardFields(lay, fields, pluginColumns = []) {
  const ids = lay.cardFields || []
  if (!ids.length) return []
  const byId = new Map(cardColumns(fields, pluginColumns).map((c) => [c.id, c]))
  const out = []
  const seen = new Set()
  for (const id of ids) {
    if (byId.has(id) && !seen.has(id)) {
      out.push(byId.get(id))
      seen.add(id)
    }
  }
  return out
}

/** Active card field ids requested from search() in tile views, sorted and deduplicated so pin reordering doesn't trigger a new search. */
export const cardFieldsFor = (lay) => (lay.layout === 'list' || lay.layout === 'spectrum' ? [] : [...new Set(lay.cardFields || [])].sort())

/** Column clicked: sort by it, or turn the sort around if it already is the sort. */
export function nextSort(sort, column) {
  const isField = column.sort.startsWith('field:')
  const key = isField ? 'field' : column.sort
  const field = isField ? column.sort.slice(6) : ''
  if (sort.key === key && (sort.field || '') === field) return { key, field, desc: !sort.desc }
  return { key, field, desc: false }
}

export const sortedBy = (sort, column) => {
  if (!column.sort) return false
  const isField = column.sort.startsWith('field:')
  return isField ? sort.key === 'field' && sort.field === column.sort.slice(6) : sort.key === column.sort
}

// The size control sets the rows' height, from room for two lines of text at its smallest (in rem) to a large thumbnail at its largest (in px).
const LIST_ROW_MIN = 3.36
const LIST_ROW_MAX = 260
const SIZE_MIN = 60
const SIZE_MAX = 640
export function listRowHeight(size) {
  const min = rem(LIST_ROW_MIN)
  return Math.round(min + ((Math.min(SIZE_MAX, Math.max(SIZE_MIN, size)) - SIZE_MIN) * (LIST_ROW_MAX - min)) / (SIZE_MAX - SIZE_MIN))
}
