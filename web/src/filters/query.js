// The query the filters, the search field and the scope make, in the query language (docs/api/query/syntax.md).
import { language, t } from '../shared/i18n.js'
import { S, COLOR_ACCURACY } from '../app/state.js'
import { fieldName, quote, wordClause, pairedField, withRange } from './smartRules.js'
import { narrowing } from './settled.js'

// ------------------------------------------------------------------ queries

const RATIOS = { '4:3': 4 / 3, '16:9': 16 / 9 }
const ratioCond = (r, t = S.startup.ratioTolerance) => `(aspect >= ${(r - t).toFixed(4)} AND aspect <= ${(r + t).toFixed(4)})`
const anyOf = (list) => (list.length > 1 ? `(${list.join(' OR ')})` : list[0])

const quoted = (list) => list.map(quote).join(', ')

// An extension row can mean the whole extension ("webp") or only its still ("webp:s") or moving ("webp:a") files.
function extCond(v) {
  const [e, part] = String(v).split(':')
  const x = `ext = ${quote(e)}`
  return part === 'a' ? `(${x} AND animated = 1)` : part === 's' ? `(${x} AND animated = 0)` : x
}

/** A date filter's conditions: within some days, or from one day to another, the last day counting whole. */
function dated(p, f, k) {
  if (f[k + 'Within']) p.push(`${k} WITHIN ${f[k + 'Within']}d`)
  if (f[k + 'From']) p.push(`${k} >= ${f[k + 'From']}`)
  if (f[k + 'To']) {
    const d = new Date(`${f[k + 'To']}T00:00:00`)
    d.setDate(d.getDate() + 1)
    p.push(`${k} < ${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`)
  }
}

/** The filters as a query. `except` leaves one out, for the counts in that filter's own menu. */
export function filterQuery(except = null) {
  const f = narrowing.value
  const p = []
  if (except !== 'types') {
    const ptypeExts = (k) => (S.contrib.formatTypes || []).find((x) => x.label === k.slice(6))?.exts || []
    const plainIn = f.kinds.filter((k) => !k.startsWith('ptype:'))
    const ptypeIn = f.kinds.filter((k) => k.startsWith('ptype:')).map((k) => ptypeExts(k)).filter((es) => es.length).map((es) => `ext IN (${quoted(es)})`)
    if (plainIn.length || ptypeIn.length) {
      const parts = [...(plainIn.length ? [`kind IN (${plainIn.join(', ')})`] : []), ...ptypeIn]
      p.push(anyOf(parts))
    }
    const plainOut = f.kindsNot.filter((k) => !k.startsWith('ptype:'))
    if (plainOut.length) p.push(`kind NOT IN (${plainOut.join(', ')})`)
    for (const k of f.kindsNot.filter((x) => x.startsWith('ptype:'))) {
      const es = ptypeExts(k)
      if (es.length) p.push(`ext NOT IN (${quoted(es)})`)
    }
    if (f.animated != null) p.push(`animated = ${f.animated ? 1 : 0}`)
  }
  if (except !== 'ext') {
    if (f.exts.length) p.push(anyOf(f.exts.map(extCond)))
    for (const v of f.extsNot) p.push(`NOT ${extCond(v)}`)
  }
  if (except !== 'rating') {
    if (f.ratings.length) p.push(anyOf(f.ratings.map((r) => `rating = ${r}`)))
    for (const r of f.ratingsNot) p.push(`rating != ${r}`)
    if (f.favorite != null) p.push(`favorite = ${f.favorite ? 1 : 0}`)
    if (f.explicit != null) p.push(`explicit = ${f.explicit ? 1 : 0}`)
  }
  const shapeCond = (s) => {
    if (s === 'custom') return f.ratioW > 0 && f.ratioH > 0 ? ratioCond(f.ratioW / f.ratioH) : null
    return RATIOS[s] ? ratioCond(RATIOS[s]) : `shape = ${s}`
  }
  if (except !== 'shape') {
    const list = f.shapes.map(shapeCond).filter(Boolean)
    if (list.length) p.push(anyOf(list))
    for (const c of f.shapesNot.map(shapeCond).filter(Boolean)) p.push(`NOT ${c}`)
  }
  if (f.color) p.push(f.color === 'grayscale' ? 'color = grayscale' : `color ~ ${f.color}${f.colorAccuracy === COLOR_ACCURACY ? '' : '/' + f.colorAccuracy}`)
  if (f.gray != null) p.push(f.gray ? 'color = grayscale' : 'NOT color = grayscale')
  dated(p, f, 'added')
  const sizeU = f.sizeUnit.toLowerCase()
  if (f.sizeMin > 0) p.push(`size >= ${f.sizeMin}${sizeU}`)
  if (f.sizeMax > 0) p.push(`size <= ${f.sizeMax}${sizeU}`)
  const durU = { sec: 's', min: 'm', hour: 'h' }[f.durUnit]
  if (f.durMin > 0) p.push(`duration >= ${f.durMin}${durU}`)
  if (f.durMax > 0) p.push(`duration <= ${f.durMax}${durU}`)
  // any of them, all of them, or exactly them
  const tagConds = []
  if (f.tags.length) {
    if (f.tagRule === 'AND') tagConds.push(`tags HAS ALL (${quoted(f.tags)})`)
    else if (f.tagRule === 'EQUAL') tagConds.push(`(tags HAS ALL (${quoted(f.tags)}) AND tag_count = ${f.tags.length})`)
    else tagConds.push(`tag IN (${quoted(f.tags)})`)
  }
  // Untagged: chosen finds items without tags, left out those with some
  if (f.untagged === true) tagConds.push('tag_count = 0')
  if (except !== 'tags') {
    if (tagConds.length) p.push(anyOf(tagConds))
    if (f.untagged === false) p.push('tag_count > 0')
    if (f.tagsNot.length) p.push(`tags HAS NONE (${quoted(f.tagsNot)})`)
  }
  if (except !== 'folder') {
    if (f.folders.length) p.push(`folder IN (${quoted(f.folders)})`)
    if (f.foldersNot.length) p.push(`folder NOT IN (${quoted(f.foldersNot)})`)
  }
  if (except !== 'folderColor') {
    if (f.folderColors.length) p.push(`folder_color IN (${quoted(f.folderColors)})`)
    if (f.folderColorsNot.length) p.push(`folder_color NOT IN (${quoted(f.folderColorsNot)})`)
  }
  dated(p, f, 'modified')
  dated(p, f, 'created')
  if (f.noteHas != null) p.push(`annotation ${f.noteHas ? 'IS NOT EMPTY' : 'IS EMPTY'}`)
  if (keywords(f.note).length) p.push(containsAny('annotation', f.note))
  if (f.urlHas != null) p.push(`url ${f.urlHas ? 'IS NOT EMPTY' : 'IS EMPTY'}`)
  if (keywords(f.url).length) p.push(containsAny('url', f.url))
  if (f.minW > 0) p.push(`width >= ${f.minW}`)
  if (f.maxW > 0) p.push(`width <= ${f.maxW}`)
  if (f.minH > 0) p.push(`height >= ${f.minH}`)
  if (f.maxH > 0) p.push(`height <= ${f.maxH}`)
  for (const c of f.fieldConds || []) {
    if (!c.key) continue
    const name = fieldName(c.key)
    if (c.op === 'empty') p.push(`${name} IS EMPTY`)
    else if (c.op === 'notempty') p.push(`${name} IS NOT EMPTY`)
    else if (c.value !== '' && c.value != null) {
      const v = /^-?\d+(\.\d+)?$/.test(String(c.value)) ? c.value : quote(c.value)
      p.push(`${name} ${c.op} ${v}`)
    }
  }
  for (const [key, c] of Object.entries(f.fieldPick || {})) {
    if (!c || except === 'field:' + key) continue
    // each value with the range given beside it for its paired field, as a LoRA with its strength
    const paired = pairedField(key, S.sidebar.fields)?.key
    const name = fieldName(key)
    if (c.values?.length) p.push(anyOf(c.values.map((v) => `${name} = ${fieldLit(v)}` + withRange(paired, c.ranges?.[v]?.min, c.ranges?.[v]?.max))))
    for (const v of c.not || []) p.push(`NOT ${name} = ${fieldLit(v)}`)
    if (keywords(c.contains).length) p.push(containsAny(name, c.contains))
    if (c.min != null && c.min !== '') p.push(`${name} >= ${Number(c.min)}`)
    if (c.max != null && c.max !== '') p.push(`${name} <= ${Number(c.max)}`)
    if (c.has != null) p.push(`${name} ${c.has ? 'IS NOT EMPTY' : 'IS EMPTY'}`)
  }
  if (f.preset) p.push(`(${f.preset.query})`)
  return p.join(' AND ')
}
// commas separate keywords except inside quotes
const keywords = (s) => (String(s || '').match(/"[^"]*"|[^,]+/g) || []).map((t) => t.replace(/"/g, '').trim()).filter(Boolean)
// "red, blue" finds either word
const containsAny = (key, s) => anyOf(keywords(s).map((k) => `${key} CONTAINS ${quote(k)}`))
const fieldLit = (v) => (typeof v === 'number' ? String(v) : quote(v))

/** How a field's own filter asks, unless Settings says otherwise: numbers by range, words from a list, long text by what it contains. */
export function filterKindOf(field) {
  if (field.filter_kind) return field.filter_kind
  const t = field.type
  if (t === 'integer' || t === 'float') return 'range'
  if (t === 'date' || t === 'datetime' || t === 'json' || t === 'file_ref') return 'has'
  if (field.widget === 'block' || field.widget === 'code') return 'text'
  return 'list'
}

/** A field filter chip is in use. */
export const fieldPickActive = (c) => !!c && (c.values?.length > 0 || c.not?.length > 0 || !!c.contains || (c.min != null && c.min !== '') || (c.max != null && c.max !== '') || c.has != null)

// ------------------------------------------------------------------ what plain words search

// the places words are looked for, and their icons; their names are `filters.scopes.<id>` in the catalogs
export const SEARCH_SCOPES = [['name', 'square-letter-t'], ['folder', 'folder'], ['ext', 'file-code'], ['tag', 'bookmark'], ['url', 'link'], ['annotation', 'notes']]

/** Display text for a field's raw stored value: explicit `values[raw].label` first, then `format` (`language`, `number`, `year-date`). */
export function formatFieldText(field, raw) {
  if (raw == null || raw === '') return ''
  const s = String(raw)
  const meta = field?.values && Object.prototype.hasOwnProperty.call(field.values, s) ? field.values[s] : null
  if (meta?.label) return meta.label
  if (field?.format === 'language') {
    try { return new Intl.DisplayNames(language(), { type: 'language' }).of(s) || s } catch { return s }
  }
  if (field?.format === 'number' && typeof raw === 'number' && Number.isFinite(raw)) return Math.round(raw).toLocaleString()
  if (field?.format === 'year-date') {
    if (/-01-01$/.test(s)) return s.slice(0, 4)
    const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(s)
    if (m) return `${m[1]}/${m[2]}/${m[3]}`
  }
  return s
}

/** Choices one per line, each `value` or `value : label`; only a colon followed by a space splits, so `16:9` and addresses stay whole. */
export function parseOptionPairs(raw) {
  const options = []
  const values = {}
  for (const line of String(raw || '').split('\n')) {
    const m = /^(.*?):\s+(.*)$/.exec(line.trim())
    const val = (m ? m[1] : line).trim()
    const lab = m ? m[2].trim() : ''
    if (!val) continue
    if (!options.includes(val)) options.push(val)
    if (lab && lab !== val) values[val] = { label: lab }
  }
  return { options, values }
}

/** Choices back to one `value` or `value : label` per line. */
export const formatOptionPairs = (options = [], values = {}) => options.map((v) => (values?.[v]?.label ? `${v} : ${values[v].label}` : v)).join('\n')

// what a field's owner is called and its icon where fields are grouped by it
const OWNERS = { user: 'user', 'builtin.format.image': 'image', 'builtin.format.video': 'video', 'builtin.format.audio': 'audio', 'builtin.format.document': 'document', 'builtin.format.book': 'book', 'builtin.format.model': 'model', 'builtin.format.archive': 'archive', 'builtin.format': 'format' }
const OWNER_ICONS = { user: 'forms', 'builtin.format.image': 'photo', 'builtin.format.video': 'video', 'builtin.format.audio': 'music', 'builtin.format.font': 'typography', 'builtin.format.document': 'file-text', 'builtin.format.book': 'book', 'builtin.format.model': 'cube', 'builtin.format.archive': 'file-zip', 'builtin.format': 'puzzle' }
export const ownerName = (o) => (OWNERS[o] ? t(`filters.owners.${OWNERS[o]}`) : null) || S.contrib.names?.[o] || (o || '').split('.').pop().replace(/[-_]/g, ' ').replace(/^./, (c) => c.toUpperCase())
export const ownerIcon = (o) => S.contrib.icons?.[o] || OWNER_ICONS[o] || 'puzzle'
export const FIELD_ICONS = { integer: 'numbers', float: 'numbers', boolean: 'toggle-left', date: 'calendar', datetime: 'calendar', multi_select: 'tags', single_select: 'list', url: 'link', json: 'braces' }
export const fieldIcon = (f) => FIELD_ICONS[f?.type] || 'forms'
/** Every source that declares a field: its owner followed by any plugin sharing it. */
export const fieldOwners = (f) => [...new Set([f?.owner, ...(f?.shared_with || [])].filter(Boolean))]
/** Group fields by owner (including plugins sharing a field) for AppGroupedList / AppGroupedSelect. */
export function groupFields(list, idPrefix = '') {
  const m = new Map()
  for (const f of list) {
    const id = idPrefix + f.key
    for (const owner of fieldOwners(f)) {
      if (!m.has(owner)) m.set(owner, { id: owner, label: ownerName(owner), icon: ownerIcon(owner), items: [] })
      const items = m.get(owner).items
      if (!items.some((x) => x.id === id)) items.push({ id, label: f.label, icon: fieldIcon(f), field: f })
    }
  }
  return [...m.values()]
}

/** Fields that take part in filters, sorts, columns and search: every field but those switched off in Settings › Fields. */
export const indexedFields = () => S.sidebar.fields.filter((f) => f.indexed !== false)
/** Items can be sorted by it. */
const SORTABLE_TYPES = new Set(['text', 'integer', 'float', 'boolean', 'date', 'datetime', 'single_select', 'url', 'file_ref'])
export const sortsBy = (f) => f.indexed !== false && !f.pair && SORTABLE_TYPES.has(f.type)
/** Whether a field applies to an asset's kind/extension. Empty kinds and exts means all items; when either is set, a match on either applies. */
export function fieldFitsAsset(f, item) {
  if (!f || !item) return true
  const kinds = f.kinds || []
  const exts = f.exts || []
  if (!kinds.length && !exts.length) return true
  const ext = String(item.ext || '').toLowerCase()
  return kinds.includes(item.kind) || exts.includes(ext)
}
/** A field fits a view when its readers or scope apply to the files in it. `exts`/`kinds`: the view's extensions and kinds, null while not known. */
export function fitsView(f, exts, kinds = null) {
  const fk = f.kinds || []
  const fe = f.exts || []
  if (!fk.length && !fe.length) return true
  if (fk.length && kinds && [...kinds].some((k) => fk.includes(k))) return true
  if (fe.length && exts && [...exts].some((e) => fe.includes(e))) return true
  return (!fk.length || !kinds) && (!fe.length || !exts)
}
/** The fields offered in the search scope: the indexed ones the full-text index holds. */
export const searchableFields = () => indexedFields().filter((f) => ['text', 'single_select', 'multi_select', 'url'].includes(f.type))

/** Non-empty search box text kept as recent searches. */
export const plainWords = (text) => !!text.trim()

/** Search box text is always treated as plain words and "quoted phrases" across the ticked search scopes, and a `-` before one leaves out what has it. */
export function scopedSearch(text) {
  // a quote still open is a phrase being typed, and a `-` alone a word to come
  const typed = String(text || '').match(/-?"[^"]*"|-"[^"]*$|\S+/g) || []
  const terms = typed.map((raw) => ({ not: /^-(?!-)/.test(raw), word: raw.replace(/^-(?!-)/, '').replace(/^"|"$/g, '') })).filter((x) => x.word.trim())
  if (!terms.length) return ''
  const on = (k) => S.ui.searchScope?.[k] !== false
  const chosen = SEARCH_SCOPES.filter(([k]) => on(k)).map(([k]) => k)
  const fields = searchableFields().filter((f) => on('field:' + f.key)).map((f) => fieldName(f.key))
  const all = (!chosen.length && !fields.length) || (chosen.length === SEARCH_SCOPES.length && fields.length === searchableFields().length)
  const groups = terms.map(({ not, word }) => {
    const w = quote(word)
    // everything ticked: the fast full-text index, plus what it doesn't hold
    const clause = all ? wordClause(word) : `(${[...chosen, ...fields].map((k) => `${k} CONTAINS ${w}`).join(' OR ')})`
    return not ? `NOT ${clause}` : clause
  })
  return groups.join(' AND ')
}

/** A View plugin's declaration by its key, `view:<plugin>/<view>`. */
export const viewOf = (key) => S.contrib.views?.find((v) => `view:${v.plugin}/${v.id}` === key)

/** Whether a View plugin's page is on show that the Filter bar is for: one that lists items, whose filters are for the list to come, or one that shows the library's in a way of its own. */
export const filtersPage = () => {
  const v = S.view.startsWith('view:') && viewOf(S.view)
  return !!v && (v.order != null || v.query != null)
}

export function fullQuery(except = null) {
  const v = viewOf(S.view.startsWith('view:') ? S.view : S.scope.kind === 'listed' ? S.scope.path : null)
  const u = v?.search != null ? '' : scopedSearch(S.search.trim())
  const own = S.scope.view ? viewOf(S.scope.view)?.query : ''
  const parts = [own, u].filter(Boolean).map((q) => `(${q})`)
  const f = filterQuery(except)
  if (parts.length === 1 && !f) return parts[0].slice(1, -1)
  return [...parts, f].filter(Boolean).join(' AND ')
}
