<script setup>
import { t } from '../shared/i18n.js'
import { numberText } from '../shared/numbers.js'
import { computed, nextTick, reactive, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import InputText from 'openvue/inputtext'
import Select from 'openvue/select'
import Slider from 'openvue/slider'
import InputNumber from 'openvue/inputnumber'
import Textarea from 'openvue/textarea'
import RadioButton from 'openvue/radiobutton'
import AppListboxTristate from '../shared/AppListboxTristate.vue'
import AppCheckboxTristate from '../shared/AppCheckboxTristate.vue'
import DatePicker from 'openvue/datepicker'
import { S, emptyFilters, DEFAULT_UI } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import { requestSearch, viewRequest } from '../library/results.js'
import { filterQuery, fullQuery, fieldPickActive, filterKindOf, formatFieldText, indexedFields, ownerName, ownerIcon, fieldIcon, groupFields } from './query.js'
import { lineage, narrowing, settled, settledFlag, settledValues } from './settled.js'
import { openPicker, folderByRef, folderLabel, folderPath } from '../tags/tags.js'
import { resetFilters } from '../library/navigation.js'
import { keepEntry, removeEntry } from '../library/libraryLists.js'
import { withKey } from '../app/shortcuts.js'
import { LOOK_COLORS, colorName } from '../sidebar/sidebar.js'
import { KINDS, SIZE_UNITS, DURATION_UNITS, fieldGroups, pairedField } from './smartRules.js'
import { call } from '../platform/ipc.js'
import { beginDrag, finalIndex } from '../app/dragDrop.js'
import AppIcon from '../shared/AppIcon.vue'
import AppMenu from '../shared/AppMenu.vue'
import AppListSearch from '../shared/AppListSearch.vue'
import AppGroupedList from '../shared/AppGroupedList.vue'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import { fuzzy } from '../shared/text.js'
import { hasKeyboard } from '../shared/keys.js'
import ColorPicker from 'openvue/colorpicker'

// All built-in filters the bar can show; pinned ones appear as chips.
const ALL = computed(() => [['color', 'palette'], ['tags', 'bookmark'], ['folder', 'folder'], ['folderColor', 'color-swatch'], ['shape', 'layout-board-split'], ['rating', 'star'], ['types', 'category'], ['ext', 'file-code'], ['dimensions', 'dimensions'], ['duration', 'clock'], ['size', 'file'], ['note', 'notes'], ['url', 'link'], ['added', 'calendar-plus'], ['modified', 'calendar-cog'], ['created', 'calendar'], ['fields', 'forms'], ['presets', 'bookmarks']].map(([id, icon]) => ({ id, icon, label: t(`filters.bar.${id}`) })))
defineProps({ mode: { type: String, default: 'bar' } })
const pop = ref()
const pinPop = ref()
const pinList = ref()
const bar = ref()
const current = ref(null)
const f = S.filters
const asFilter = (x) => ({ id: 'field:' + x.key, label: x.indexed === false ? t('layout.sorts.notIndexed', { name: x.label }) : x.label, icon: fieldIcon(x), field: x })
// a field without a filter of its own still gets a chip once pinned, or while a value clicked on an item filters by it
// a field paired with a multi-value field (a LoRA's strength) only makes sense beside that field's values; single-value pairs (number in series) can still filter on their own
const pairedTo = (x) => !!x.pair && S.sidebar.fields.some((g) => g.key === x.pair && g.key !== x.key && g.type === 'multi_select')
// numbers a plugin filters together (a 3D model's width, depth and height): one filter named by their filter_group, with a range for each
const fieldSets = computed(() => {
  const m = new Map()
  for (const x of S.sidebar.fields) {
    if (!x.filter_group || x.indexed === false || filterKindOf(x) !== 'range') continue
    const k = x.owner + '\n' + x.filter_group
    if (!m.has(k)) m.set(k, [])
    m.get(k).push(x)
  }
  return [...m.values()].filter((xs) => xs.length > 1).map((xs) => ({ id: 'fset:' + xs[0].key, label: xs[0].filter_group, icon: 'dimensions', set: xs }))
})
const setOf = (id) => fieldSets.value.find((s) => s.id === id) || null
const setFor = (x) => fieldSets.value.find((s) => s.set.some((y) => y.key === x.key)) || null
// a set stands where its first field would
function fieldItems(fields) {
  const out = []
  for (const x of fields) {
    if (pairedTo(x) || filterKindOf(x) === 'none') continue
    const s = setFor(x)
    if (!s) out.push(asFilter(x))
    else if (!out.includes(s)) out.push(s)
  }
  return out
}
const fieldFilters = computed(() => S.sidebar.fields.filter((x) => !pairedTo(x) && !setFor(x)).filter((x) => S.ui.pinnedFilters.includes('field:' + x.key) || fieldPickActive(f.fieldPick[x.key]) || current.value === 'field:' + x.key).map(asFilter))
// every indexed field, in groups by where it comes from, folded until opened
const otherFields = computed(() => fieldGroups(S.sidebar.fields, ownerName, { all: true }).map((g) => ({ id: g.owner, label: g.label, icon: ownerIcon(g.owner), items: fieldItems(g.items) })).filter((g) => g.items.length))
const mainFilters = computed(() => ALL.value)
// a pinned field switched off stays where it was pinned, saying so
const allFilters = computed(() => {
  const seen = new Set()
  const list = []
  for (const a of [...mainFilters.value, ...otherFields.value.flatMap((g) => g.items), ...fieldFilters.value]) {
    if (seen.has(a.id)) continue
    seen.add(a.id)
    list.push(a)
  }
  return list
})
const activeFilterIds = computed(() => allFilters.value.filter((a) => active(a.id)).map((a) => a.id))
const conditionGroups = computed(() => groupFields(indexedFields()))
const pinned = computed(() => {
  const list = S.ui.pinnedFilters.map((id) => allFilters.value.find((a) => a.id === id)).filter(Boolean)
  // a filter set from elsewhere (an item's field, a sidebar panel's preset) shows even when its chip isn't pinned
  for (const a of [...ALL.value, ...fieldFilters.value, ...fieldSets.value]) if (!list.some((b) => b.id === a.id) && active(a.id)) list.push({ ...a, extra: true })
  const once = trying.value && !list.some((b) => b.id === trying.value) && allFilters.value.find((a) => a.id === trying.value)
  if (once) list.push({ ...once, extra: true })
  return list
})
const fieldKey = (id) => (id?.startsWith('field:') ? id.slice(6) : null)
const curField = computed(() => fieldFilters.value.find((a) => a.id === current.value)?.field || null)
const curSet = computed(() => setOf(current.value))
// a set's rows are named by a letter, as Dimensions' are, when the letters tell them apart
function setNames(s) {
  const names = s.set.map((x) => x.label.replace(/\s*\(.*\)$/, ''))
  const letters = names.map((n) => n[0].toUpperCase())
  const short = new Set(letters).size === letters.length ? letters : names
  return Object.fromEntries(s.set.map((x, i) => [x.key, short[i]]))
}
const curNames = computed(() => (curSet.value ? setNames(curSet.value) : {}))
const lettered = computed(() => Object.values(curNames.value).every((n) => n.length === 1))
const curKind = computed(() => (curField.value ? filterKindOf(curField.value) : null))
const pickOf = (key) => (f.fieldPick[key] ||= { values: [], not: [], contains: '', min: null, max: null, has: null, ranges: {} })
const curPick = computed(() => (curField.value ? f.fieldPick[curField.value.key] || null : null))
const curPaired = computed(() => (curField.value && curKind.value === 'list' ? pairedField(curField.value.key, S.sidebar.fields) : null))
const rangeOf = (v) => curPick.value?.ranges?.[v] || {}
// a range typed beside a value picks it
function setRange(v, end, n) {
  const p = curPick.value
  p.ranges ||= {}
  p.ranges[v] = { ...p.ranges[v], [end]: n }
  if (n != null && !p.values.includes(v)) pick(p.values, p.not, v)
}
const fieldFacets = reactive({ values: [], set: 0, total: 0 })
const fmtValue = (field, v) => (field?.type === 'boolean' ? (Number(v) ? t('filters.value.yes') : t('filters.value.no')) : typeof v === 'number' ? (field?.format === 'number' ? formatFieldText(field, v) : numberText(v, { digits: 6, grouping: false })) : formatFieldText(field, v))
const fieldRows = computed(() => {
  const field = curField.value
  const p = curPick.value
  if (!field || !p) return []
  const rows = fieldFacets.values.map(([v, n]) => ({ v, n, label: fmtValue(field, v) }))
  for (const v of [...p.values, ...p.not]) if (!rows.some((r) => r.v === v)) rows.push({ v, n: 0, label: fmtValue(field, v) })
  return rows
})
// what the numbers among the results run from and to
const fieldSpan = computed(() => {
  const nums = fieldFacets.values.map(([v]) => v).filter((v) => typeof v === 'number')
  return nums.length ? [Math.min(...nums), Math.max(...nums)] : null
})

const PALETTE = ['#101418', '#F5F7F8', '#97A1A8', '#A9825A', '#F08FB4', '#E8483F', '#F39A45', '#F2CF3D', '#4DBE8C', '#38BDC9', '#3A7BD5', '#7A5BE0']
const pickerHex = computed(() => (f.color && f.color !== 'grayscale' ? f.color : '#38BDC9'))
function setHex(v) {
  const t = v.trim()
  if (!t) f.color = null
  else if (/^#?[0-9a-f]{6}$/i.test(t)) f.color = (t.startsWith('#') ? t : '#' + t).toUpperCase()
}
const kindLabel = (k) => (k.startsWith('ptype:') ? k.slice(6) : t(`filters.kindNames.${k}`))
const SHAPES = ['landscape', 'portrait', 'square', 'wide', 'tall', '4:3', '16:9']
const shapeName = (v) => (v.includes(':') ? v : t(`filters.shapes.${v}`))
// The menus list only options that have items; a ticked one always stays.
const facets = reactive({ rating: {}, favorite: 0, explicit: 0, shape: {}, kinds: {}, exts: {}, animatedExts: {}, animated: 0, folderColors: {} })
const shapeRows = computed(() => SHAPES.filter((v) => facets.shape[v] > 0 || f.shapes.includes(v) || f.shapesNot.includes(v)))
const ratingRows = computed(() => [5, 4, 3, 2, 1].filter((r) => facets.rating[r] > 0 || f.ratings.includes(r) || f.ratingsNot.includes(r)))
const kindRows = computed(() => KINDS.filter((k) => facets.kinds[k] > 0 || f.kinds.includes(k) || f.kindsNot.includes(k)))
const pluginTypeRows = computed(() =>
  (S.contrib.formatTypes || [])
    .map((ft) => ({ value: 'ptype:' + ft.label, label: ft.label, count: ft.exts.reduce((s, e) => s + (facets.exts[e] || 0), 0) }))
    .filter((r) => r.count > 0 || f.kinds.includes(r.value) || f.kindsNot.includes(r.value)),
)
// A format that has both still and moving files gets a row for each.
const extRows = computed(() => {
  const out = []
  for (const [e, n] of Object.entries(facets.exts).sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))) {
    const moving = facets.animatedExts[e] || 0
    if (moving > 0 && moving < n) out.push({ v: `${e}:s`, label: e, n: n - moving }, { v: `${e}:a`, label: e, tag: 'animated', n: moving })
    else out.push({ v: e, label: e, tag: moving > 0 && e !== 'gif' ? 'animated' : null, n })
  }
  for (const v of [...f.exts, ...f.extsNot]) {
    if (!out.some((r) => r.v === v)) out.push({ v, label: v.split(':')[0], tag: v.endsWith(':a') ? 'animated' : null, n: 0 })
  }
  return out
})
// the lists as AppListboxTristate takes them
const shapeOpts = computed(() => [...shapeRows.value.map((v) => ({ value: v, label: shapeName(v), count: facets.shape[v] || 0, fixed: settled('shape', v) })), { value: 'custom', label: t('filters.bar.customShape'), only: true }])
const ratingOpts = computed(() => [...ratingRows.value, 0].map((r) => ({ value: r, label: r ? t('filters.bar.stars', { n: r }) : t('filters.value.none'), count: facets.rating[r] || 0, fixed: settled('rating', r) })))
const kindOpts = computed(() => {
  const base = kindRows.value.map((k) => ({ value: k, label: t(`filters.kindNames.${k}`), count: facets.kinds[k] || 0, fixed: settled('kind', k) }))
  const otherIdx = base.findIndex((o) => o.value === 'other')
  return otherIdx >= 0 ? [...base.slice(0, otherIdx), ...pluginTypeRows.value, ...base.slice(otherIdx)] : [...base, ...pluginTypeRows.value]
})
const extOpts = computed(() => extRows.value.map((r) => ({ value: r.v, label: r.label, tag: r.tag, count: r.n, fixed: settled('ext', r.v) })))
const fieldOpts = computed(() => fieldRows.value.map((r) => ({ value: r.v, label: String(r.label), count: r.n, fixed: settled(curField.value.key, r.v) })))
const listQ = ref('')
const showPaired = ref(false)
const filteredFieldOpts = computed(() => {
  const q = listQ.value.trim()
  return q ? fieldOpts.value.filter((o) => fuzzy(o.label, q) || fuzzy(String(o.value), q)) : fieldOpts.value
})
// the colours folders have, in the order the colour menus list them, and any other a plugin gave one
const folderColorName = (c) => {
  const id = LOOK_COLORS.find(([, v]) => v === c)?.[0]
  return id ? colorName(id) : c
}
const folderColorOpts = computed(() => {
  const used = new Set([...S.sidebar.folders.map((x) => x.color).filter((c) => c && facets.folderColors[c.toLowerCase()] > 0), ...f.folderColors, ...f.folderColorsNot])
  const known = LOOK_COLORS.map(([, c]) => c).filter((c) => c && used.has(c))
  return [...known, ...[...used].filter((c) => !known.includes(c))].map((c) => ({ value: c, label: folderColorName(c), count: facets.folderColors[c.toLowerCase()] || 0, fixed: settled('folder_color', c) }))
})
// left click picks, right click leaves out; doing it again clears it
function pick(list, not, v) {
  if (list.includes(v)) list.splice(list.indexOf(v), 1)
  else {
    if (not.includes(v)) not.splice(not.indexOf(v), 1)
    list.push(v)
  }
}
const facetReq = (id) => viewRequest(fullQuery(id))
let facetSeq = 0
async function loadFacets(id) {
  const seq = ++facetSeq
  try {
    const res = await call('filter_facets', { req: facetReq(id) })
    if (seq === facetSeq) Object.assign(facets, res)
  } catch {
    if (seq === facetSeq) Object.assign(facets, { rating: {}, favorite: 0, explicit: 0, shape: {}, kinds: {}, exts: {}, animatedExts: {}, animated: 0, folderColors: {} })
  }
}
let fieldFacetSeq = 0
async function loadFieldFacets(id) {
  const seq = ++fieldFacetSeq
  Object.assign(fieldFacets, { values: [], set: 0, total: 0 })
  try {
    const res = await call('field_facets', { req: facetReq(id), key: fieldKey(id) })
    if (seq === fieldFacetSeq) Object.assign(fieldFacets, res)
  } catch {}
}
const WITHIN = computed(() => [1, 7, 30, 90, 365].map((d) => [d, t(`filters.within.d${d}`)]))
const OPS = computed(() => [['=', '='], ['!=', '≠'], ['<', '<'], ['<=', '≤'], ['>', '>'], ['>=', '≥'], ['CONTAINS', t('filters.conditions.contains')], ['empty', t('filters.conditions.empty')], ['notempty', t('filters.conditions.notEmpty')]])

// what each filter keeps, so one chip can be emptied by itself
const FILTER_KEYS = {
  color: ['color', 'gray', 'colorAccuracy'], tags: ['tags', 'tagsNot', 'untagged'], folder: ['folders', 'foldersNot'], folderColor: ['folderColors', 'folderColorsNot'], shape: ['shapes', 'shapesNot', 'ratioW', 'ratioH'], rating: ['ratings', 'ratingsNot', 'favorite', 'explicit'],
  types: ['kinds', 'kindsNot', 'animated'], ext: ['exts', 'extsNot'], dimensions: ['minW', 'maxW', 'minH', 'maxH'], duration: ['durMin', 'durMax'], size: ['sizeMin', 'sizeMax'],
  note: ['note', 'noteHas'], url: ['url', 'urlHas'], added: ['addedWithin', 'addedFrom', 'addedTo'], modified: ['modifiedWithin', 'modifiedFrom', 'modifiedTo'], created: ['createdWithin', 'createdFrom', 'createdTo'], fields: ['fieldConds'], presets: ['preset'],
}
function clearOne(id) {
  const s = setOf(id)
  if (s) {
    for (const x of s.set) delete f.fieldPick[x.key]
    return requestSearch()
  }
  if (fieldKey(id)) {
    delete f.fieldPick[fieldKey(id)]
    return requestSearch()
  }
  // the view's own tag alone keeps this rule asking for something
  if (id === 'tags' && settledValues('tag').length && f.tagRule === 'EQUAL') f.tagRule = 'OR'
  const blank = emptyFilters()
  for (const k of FILTER_KEYS[id] || []) f[k] = blank[k]
  requestSearch()
}
const active = (id) => {
  const n = narrowing.value
  if (fieldKey(id)) return fieldPickActive(n.fieldPick[fieldKey(id)])
  if (setOf(id)) return setOf(id).set.some((x) => fieldPickActive(n.fieldPick[x.key]))
  switch (id) {
    case 'color': return !!n.color || n.gray != null
    case 'tags': return n.tags.length + n.tagsNot.length > 0 || n.untagged != null
    case 'folder': return n.folders.length + n.foldersNot.length > 0
    case 'folderColor': return n.folderColors.length + n.folderColorsNot.length > 0
    case 'shape': return n.shapes.length + n.shapesNot.length > 0
    case 'rating': return n.ratings.length + n.ratingsNot.length > 0 || n.favorite != null || n.explicit != null
    case 'types': return n.kinds.length + n.kindsNot.length > 0 || n.animated != null
    case 'ext': return n.exts.length + n.extsNot.length > 0
    case 'dimensions': return !!(n.minW || n.maxW || n.minH || n.maxH)
    case 'duration': return !!(n.durMin || n.durMax)
    case 'size': return !!(n.sizeMin || n.sizeMax)
    case 'note': return !!n.note.trim() || n.noteHas != null
    case 'url': return !!n.url.trim() || n.urlHas != null
    case 'added': case 'modified': case 'created': return !!(f[id + 'Within'] || f[id + 'From'] || f[id + 'To'])
    case 'fields': return n.fieldConds.length > 0
    case 'presets': return !!n.preset
  }
  return false
}
// What is chosen, right on the chip: "mp4, jpg, -json".
const named = (list, not) => [...list, ...not.map((v) => '-' + v)].join(', ')
const extName = (v) => (v.endsWith(':a') ? t('filters.chips.animatedExt', { ext: v.split(':')[0] }) : v.split(':')[0])
function pickText(field, c) {
  const range = (c.min != null && c.min !== '') || (c.max != null && c.max !== '') ? `${c.min ?? ''}–${c.max ?? ''}` : ''
  const has = c.has == null ? '' : c.has ? t('filters.chips.set') : t('filters.chips.empty')
  return [named(c.values.map((v) => fmtValue(field, v)), (c.not || []).map((v) => fmtValue(field, v))), c.contains, range, has].filter(Boolean).join(', ')
}
function chipText(p) {
  const n = narrowing.value
  // a field's name leads, since its icon alone doesn't say which field it is
  if (p.field) return fieldPickActive(n.fieldPick[p.field.key]) ? `${p.label}: ` + pickText(p.field, n.fieldPick[p.field.key]) : ''
  if (p.set) {
    const names = setNames(p)
    const parts = p.set.filter((x) => fieldPickActive(n.fieldPick[x.key])).map((x) => `${names[x.key]} ${pickText(x, n.fieldPick[x.key])}`)
    return parts.length ? `${p.label}: ` + parts.join(', ') : ''
  }
  switch (p.id) {
    case 'types': return [named(n.kinds.map(kindLabel), n.kindsNot.map(kindLabel)), n.animated === true ? t('filters.chips.animated') : n.animated === false ? '-' + t('filters.chips.animated') : ''].filter(Boolean).join(', ')
    case 'ext': return named(n.exts.map(extName), n.extsNot.map(extName))
    case 'shape': return named(n.shapes.map((v) => (v === 'custom' ? (n.ratioW && n.ratioH ? `${n.ratioW}:${n.ratioH}` : t('filters.bar.customShape')) : shapeName(v))), n.shapesNot.map(shapeName))
    case 'tags': return [n.untagged === true ? t('filters.chips.untagged') : n.untagged === false ? '-' + t('filters.chips.untagged') : '', named(n.tags, n.tagsNot)].filter(Boolean).join(', ')
    case 'folder': return named(n.folders.map(folderLabel), n.foldersNot.map(folderLabel))
    case 'folderColor': return named(n.folderColors.map(folderColorName), n.folderColorsNot.map(folderColorName))
    case 'rating': return [
      named(n.ratings.map((r) => (r ? r + '\u2605' : t('filters.value.none'))), n.ratingsNot.map((r) => (r ? r + '\u2605' : t('filters.value.none')))),
      n.favorite === true ? t('filters.chips.favorite') : n.favorite === false ? '-' + t('filters.chips.favorite') : '',
      n.explicit === true ? t('filters.chips.explicit') : n.explicit === false ? '-' + t('filters.chips.explicit') : '',
    ].filter(Boolean).join(', ')
    case 'added': case 'modified': case 'created': return dateText(p.id)
    case 'presets': return n.preset?.label || ''
  }
  return ''
}
// a date filter: one of the quick spans, or days from one to another (either end may be open)
const ymd = (d) => (d ? `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}` : null)
const dayOf = (s) => (s ? new Date(`${s}T00:00:00`) : null)
const shortDay = (s) => dayOf(s).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })
function dateText(k) {
  if (f[k + 'Within']) return WITHIN.value.find(([d]) => d === f[k + 'Within'])?.[1] || t('filters.within.days', { count: f[k + 'Within'] })
  const [a, b] = [f[k + 'From'], f[k + 'To']]
  if (a && b) return a === b ? shortDay(a) : `${shortDay(a)} – ${shortDay(b)}`
  return a ? t('filters.within.from', { day: shortDay(a) }) : b ? t('filters.within.until', { day: shortDay(b) }) : ''
}
function setWithin(k, d) {
  f[k + 'Within'] = f[k + 'Within'] === d ? null : d
  f[k + 'From'] = f[k + 'To'] = null
}
const dateRange = computed({
  get: () => {
    const k = current.value
    const [a, b] = [dayOf(f[k + 'From']), dayOf(f[k + 'To'])]
    return a || b ? [a, b] : null
  },
  set: (v) => {
    const k = current.value
    f[k + 'From'] = ymd(v?.[0])
    f[k + 'To'] = ymd(v?.[1])
    f[k + 'Within'] = null
  },
})
// One menu at a time: clicking another chip moves the menu there, its own chip closes it.
const openId = ref(null)
// the menu is on its way from one chip to another
let moving = false
let holdsSeq = 0
/** What the tags or folders popup lists: those the view's items have, by name or uid with how many have each, and without tags under null. A folder comes with those it is in. */
async function heldInView(id) {
  const res = await call('field_facets', { req: facetReq(id), key: id === 'tags' ? 'tag' : 'folder' }).catch(() => null)
  // a computer with an earlier version knows of neither, so all are listed
  if (res?.total == null) return null
  const out = new Map([[null, res.total - res.set]])
  const names = new Map(id === 'tags' ? S.sidebar.tags.map((x) => [x.id, x.name]) : [])
  for (const [x, n] of res.values) {
    if (names.has(x)) out.set(names.get(x), n)
    else if (id === 'folder') for (const uid of lineage(x)) out.set(uid, n)
  }
  return out
}
async function open(e, id) {
  const target = e.currentTarget
  const seq = ++holdsSeq
  // tags and folders use the same popups as adding them to items
  if (id === 'tags' || id === 'folder') {
    pop.value.hide()
    const isFolder = id === 'folder'
    const list = isFolder ? f.folders : f.tags
    const not = isFolder ? f.foldersNot : f.tagsNot
    const prop = isFolder ? 'folder' : 'tag'
    const norm = (arr) => (isFolder ? arr.map((v) => folderByRef(v)?.uid ?? v) : [...arr]).filter((v) => settled(prop, v) == null)
    const toggleRef = (a, b, v) => {
      const find = (arr) => arr.findIndex((x) => x === v || (isFolder && folderByRef(x)?.uid === v))
      const bi = find(b)
      if (bi >= 0) b.splice(bi, 1)
      const ai = find(a)
      if (ai >= 0) a.splice(ai, 1)
      else a.push(v)
    }
    const [value, excluded] = [[...settledValues(prop), ...norm(list)], norm(not)]
    const only = S.picker?.anchor === target ? null : await heldInView(id)
    if (seq !== holdsSeq) return
    // a ticked one always stays
    if (only) for (const v of [...value, ...excluded]) if (!only.has(v)) only.set(v, 0)
    openPicker(isFolder ? 'folders' : 'tags', { currentTarget: target }, {
      only,
      ...(isFolder ? { byUid: true } : {}),
      value,
      excluded,
      fixed: (v) => settled(prop, v) != null,
      onToggle: (v) => toggleRef(list, not, v),
      onExclude: (v) => toggleRef(not, list, v),
      onClose: () => trying.value === id && (trying.value = null),
      ...(id === 'tags'
        ? { rule: f.tagRule, onRule: (v) => (f.tagRule = v), untagged: settled('tag') == null ? f.untagged : settled('tag') ? null : true, untaggedFixed: settled('tag') != null, onUntagged: (v) => (f.untagged = v) }
        : {}),
    })
    return
  }
  if (openId.value === id) {
    pop.value.hide()
    return
  }
  pop.value.hide()
  current.value = id
  openId.value = id
  moving = true
  listQ.value = ''
  if (['rating', 'shape', 'types', 'ext', 'folderColor'].includes(id)) loadFacets(id)
  if (fieldKey(id)) {
    const p = pickOf(fieldKey(id))
    showPaired.value = Object.values(p.ranges || {}).some((r) => r.min != null || r.max != null)
    loadFieldFacets(id)
  }
  for (const x of setOf(id)?.set || []) pickOf(x.key)
  setTimeout(() => {
    moving = false
    pop.value.show({ currentTarget: target }, target)
  }, 0)
}
const ratingList = ref()
const typesList = ref()
const fieldList = ref()

// Focus the primary interactive control when a filter popover opens so keyboard navigation works immediately.
function focusSearch() {
  requestAnimationFrame(() => {
    const c = pop.value?.container
    if (!c) return
    const target = c.querySelector('.p-listbox-filter, .list-search input') || c.querySelector('.p-listbox-list') || c.querySelector('input:not([disabled]):not([tabindex="-1"]), textarea:not([disabled])') || c.querySelector('.panel')
    if (hasKeyboard || !target?.matches('input, textarea')) target?.focus()
  })
}
function extraInputs() {
  return [...(pop.value?.container?.querySelectorAll('.panel > .tri-one input, .panel > .pin-row, .panel .spans .tri-one') || [])]
}
function focusExtra(edge = 'first') {
  const list = extraInputs()
  if (!list.length) return
  list[edge === 'last' ? list.length - 1 : 0].focus()
}
function onPanelKey(e) {
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
  const extras = extraInputs()
  const idx = extras.indexOf(document.activeElement)
  if (idx < 0) {
    if (document.activeElement === pop.value?.container?.querySelector('.panel') && extras.length) {
      e.preventDefault()
      extras[e.key === 'ArrowDown' ? 0 : extras.length - 1].focus()
    }
    return
  }
  e.preventDefault()
  const lb = current.value === 'rating' ? ratingList.value : current.value === 'types' ? typesList.value : null
  if (e.key === 'ArrowDown') {
    if (idx + 1 < extras.length) extras[idx + 1].focus()
    else if (lb) lb.focusOption('first')
    else extras[0].focus()
  } else {
    if (idx > 0) extras[idx - 1].focus()
    else if (lb) lb.focusOption('last')
    else extras[extras.length - 1].focus()
  }
}
function onHide() {
  if (moving) return
  openId.value = null
  trying.value = null
  listQ.value = ''
}
function togglePin(id) {
  const i = S.ui.pinnedFilters.indexOf(id)
  if (i >= 0) S.ui.pinnedFilters.splice(i, 1)
  else S.ui.pinnedFilters.push(id)
  saveUi()
}
// the bar's filters are one list for every layout and screen, so Edit layout's Reset leaves them; this puts back the default ones in their order
const pinsDefault = computed(() => DEFAULT_UI().pinnedFilters.join() === S.ui.pinnedFilters.join())
function restorePins() {
  S.ui.pinnedFilters = DEFAULT_UI().pinnedFilters
  pinPop.value.hide()
  saveUi()
}
// a filter chosen in More filters: one on the bar opens there; any other comes onto the bar for this once, and leaves it when its menu closes with nothing chosen or when it is cleared later
const trying = ref(null)
async function useFilter(id) {
  pinPop.value.hide()
  if (!S.ui.pinnedFilters.includes(id) && !active(id)) trying.value = id
  await nextTick()
  const chip = [...bar.value.querySelectorAll('.fchip')].find((c) => c.dataset.filter === id)
  if (chip) open({ currentTarget: chip }, id)
}
// drag pinned filters to reorder them
function dragPin(e, i) {
  beginDrag(e, {
    drop: (target, zone) => {
      const order = pinned.value.filter((p) => !p.extra).map((p) => p.id)
      const [x] = order.splice(i, 1)
      order.splice(finalIndex(i, target, zone), 0, x)
      // one the bar has no chip for here, as of a field another library has, keeps its place
      const listed = new Set(order)
      S.ui.pinnedFilters = S.ui.pinnedFilters.map((id) => (listed.has(id) ? order.shift() : id))
      saveUi()
    },
  }, pinned.value[i]?.label || '', {
    sort: true,
    accept: (t) => t.startsWith('fpin:'),
    onStart: () => {
      pop.value?.hide()
      openId.value = null
      if (S.picker) S.picker = null
    },
  })
}
const presets = computed(() => S.contrib.filters.map((x) => ({ label: x.label, query: x.query })))

// ---------------------------------------------------------------- at the right end of the bar
const hasFilter = computed(() => !!filterQuery())
const anything = computed(() => hasFilter.value || !!S.search.trim())
const savedMenu = ref()
const filtersNow = () => ({ filters: JSON.parse(JSON.stringify(S.filters)), search: S.search })
const replaceSaved = (x, change) => keepEntry('filter-sets', { ...(S.savedFilters.find((y) => y.id === x.id) || x), ...change })
function saveCurrent() {
  S.dialogs.name = { title: t('filters.saved.saveTitle'), name: '', done: (name) => keepEntry('filter-sets', { id: Date.now().toString(36), name, ...filtersNow() }) }
}
function applySaved(x) {
  Object.assign(S.filters, emptyFilters(), JSON.parse(JSON.stringify(x.filters)))
  S.search = x.search || ''
  requestSearch()
}
// as the Actions menu: a row applies its filters, its button renames, updates or removes them
const savedItems = () => [
  ...S.savedFilters.map((x) => ({
    label: x.name,
    icon: 'filter',
    command: () => applySaved(x),
    more: [
      { label: t('filters.saved.rename'), icon: 'cursor-text', command: () => (S.dialogs.name = { title: t('filters.saved.renameTitle'), name: x.name, okLabel: t('filters.saved.rename'), done: (name) => replaceSaved(x, { name }) }) },
      { label: t('filters.saved.update'), icon: 'refresh', disabled: !anything.value, command: () => replaceSaved(x, filtersNow()) },
      { separator: true },
      { label: t('filters.saved.remove'), icon: 'trash', command: () => removeEntry('filter-sets', x.id) },
    ],
  })),
  { separator: true },
  { label: t('filters.saved.saveCurrent'), icon: 'device-floppy', disabled: !anything.value, command: saveCurrent },
  { label: t('filters.saved.saveSmart'), icon: 'layout-grid-add', disabled: !anything.value, command: saveAsSmart },
]
function saveAsSmart() {
  S.dialogs.smart = { id: null, name: t('filters.smart.newName'), query: fullQuery() }
}
watch(() => filterQuery(), () => requestSearch(150))
</script>

<template>
  <div ref="bar" class="filterbar" :class="mode" data-no-scrollbar>
    <button v-for="(p, i) in pinned" :key="p.id" class="fchip" :class="{ on: active(p.id), open: openId === p.id || S.picker?.anchor?.dataset?.filter === p.id }" :data-filter="p.id" :data-drop="p.extra ? undefined : 'fpin:' + i" v-tooltip.bottom="p.id === 'folder' && [...narrowing.folders, ...narrowing.foldersNot].some((v) => folderByRef(v)?.parent_id != null) ? { value: named(narrowing.folders.map((v) => folderPath(v) || folderLabel(v)), narrowing.foldersNot.map((v) => folderPath(v) || folderLabel(v))), showDelay: 800 } : undefined" @pointerdown="!p.extra && $event.button === 0 && dragPin($event, i)" @mousedown.middle.prevent @auxclick.prevent="$event.button === 1 && active(p.id) && clearOne(p.id)" @click="open($event, p.id)">
      <span v-if="p.id === 'color'" class="rainbow" :class="{ solid: f.color && f.color !== 'grayscale', gray: f.color === 'grayscale' }" :style="f.color && f.color !== 'grayscale' ? { background: f.color } : {}" />
      <AppIcon v-else :name="p.icon" :size="17" />
      <template v-if="chipText(p)"><span class="chip-picked ellipsis">{{ chipText(p) }}</span></template>
      <template v-else>{{ p.label }}</template>
      <span v-if="active(p.id)" class="chip-clear" :aria-label="$t('filters.tips.clearOne')" @pointerdown.stop @click.stop="clearOne(p.id)"><AppIcon name="x" :size="10" /></span>
    </button>
    <button class="icon-btn" v-tooltip.bottom="$t('filters.tips.more')" @click="pinPop.toggle($event)"><AppIcon name="plus" :size="18" /></button>

    <div v-if="anything || S.savedFilters.length" class="f-right">
      <button class="icon-btn" v-tooltip.bottom="$t('filters.tips.saved')" @click="savedMenu.toggle($event)"><AppIcon name="bookmarks" :size="18" /></button>
      <AppMenu ref="savedMenu" :model="savedItems" />
      <template v-if="anything">
        <button class="icon-btn" :class="{ on: S.filterLock }" v-tooltip.bottom="S.filterLock ? $t('filters.tips.unlock') : $t('filters.tips.lock')" @click="S.filterLock = !S.filterLock"><AppIcon :name="S.filterLock ? 'lock' : 'lock-open'" :size="18" /></button>
        <span class="f-sep" />
        <button class="icon-btn" :disabled="!hasFilter" v-tooltip.bottom="withKey($t('filters.tips.clear'), 'filters.clear')" @click="resetFilters"><AppIcon name="trash" :size="18" /></button>
      </template>
    </div>

    <Popover ref="pinPop" class="list-pop" @show="pinList?.reset()">
      <AppGroupedList
        ref="pinList"
        class="pins"
        mode="pin"
        :items="mainFilters"
        :groups="otherFields"
        :active="activeFilterIds"
        :pinned="S.ui.pinnedFilters"
        maxHeight="70vh"
        @select="(it) => useFilter(it.id)"
        @pin="(it) => togglePin(it.id)"
      >
        <template #footer>
          <div class="pins-foot">
            <button type="button" class="pins-reset" :disabled="pinsDefault" @click="restorePins"><AppIcon name="restore" :size="16" />{{ $t('filters.bar.restorePins') }}</button>
          </div>
        </template>
      </AppGroupedList>
    </Popover>

    <Popover ref="pop" class="fpop" @show="focusSearch" @hide="onHide">
      <div class="panel" tabindex="-1" :class="['menu-' + current, { fit: curKind === 'range' || !!curSet, paired: !!(curPaired && showPaired) }]" @keydown="onPanelKey">
        <template v-if="current === 'color'">
          <ColorPicker inline :modelValue="pickerHex.slice(1)" @update:modelValue="(v) => (f.color = '#' + v.toUpperCase())" />
          <div class="pal">
            <button class="pal-c none" :class="{ sel: !f.color }" v-tooltip="$t('filters.bar.anyColor')" @click="f.color = null" />
            <button v-for="c in PALETTE" :key="c" class="pal-c" :class="{ sel: f.color === c }" :style="{ background: c }" @click="f.color = c" />
          </div>
          <div class="hex-row">
            <InputText class="hex mono" :modelValue="f.color && f.color !== 'grayscale' ? f.color : ''" :placeholder="'#FF0000'" spellcheck="false" maxlength="7" @change="setHex($event.target.value)" />
            <span class="hex-sw" :style="{ background: pickerHex }" />
          </div>
          <div class="acc" :class="{ off: !f.color || f.color === 'grayscale' }" v-tooltip.bottom="$t('filters.bar.accuracy')"><span class="faint">{{ $t('filters.bar.accuracy') }}</span><Slider v-model="f.colorAccuracy" :min="0" :max="100" :step="5" :disabled="!f.color || f.color === 'grayscale'" class="grow" /><span class="acc-n mono faint">{{ f.colorAccuracy }}</span></div>
          <AppCheckboxTristate v-model="f.gray" :fixed="settled('color', 'grayscale')" :label="$t('filters.bar.grayscale')" />
        </template>
        <template v-else-if="current === 'folderColor'">
          <AppListboxTristate :options="folderColorOpts" :chosen="f.folderColors" :out="f.folderColorsNot" :empty="S.sidebar.folders.some((x) => x.color) ? '' : $t('filters.bar.noFolderColor')" @choose="(v) => pick(f.folderColors, f.folderColorsNot, v)" @leave-out="(v) => pick(f.folderColorsNot, f.folderColors, v)">
            <template #label="{ option }"><span class="fc-row"><span class="swatch-dot" :style="{ background: option.value }" />{{ option.label }}</span></template>
          </AppListboxTristate>
        </template>
        <template v-else-if="current === 'shape'">
          <AppListboxTristate :options="shapeOpts" :chosen="f.shapes" :out="f.shapesNot" @choose="(v) => pick(f.shapes, f.shapesNot, v)" @leave-out="(v) => pick(f.shapesNot, f.shapes, v)" />
          <div v-if="f.shapes.includes('custom')" class="minmax ratio">
            <InputNumber v-model="f.ratioW" class="mm grow" :min="1" :useGrouping="false" :maxFractionDigits="3" placeholder="W" />
            <span class="faint">:</span>
            <InputNumber v-model="f.ratioH" class="mm grow" :min="1" :useGrouping="false" :maxFractionDigits="3" placeholder="H" />
          </div>
        </template>
        <template v-else-if="current === 'rating'">
          <AppListboxTristate ref="ratingList" :options="ratingOpts" :chosen="f.ratings" :out="f.ratingsNot" hasExtras @choose="(v) => pick(f.ratings, f.ratingsNot, v)" @leave-out="(v) => pick(f.ratingsNot, f.ratings, v)" @exit-down="focusExtra('first')" @exit-up="focusExtra('last')">
            <template #label="{ option }"><span v-if="option.value" class="stars"><AppIcon v-for="n in 5" :key="n" name="star-filled" :size="16" :class="{ dim: n > option.value }" /></span><template v-else>{{ $t('filters.value.none') }}</template></template>
          </AppListboxTristate>
          <hr class="menu-hr" />
          <AppCheckboxTristate v-model="f.favorite" :fixed="settledFlag('favorite')" :label="$t('filters.bar.favorite')" :count="facets.favorite || 0" />
          <AppCheckboxTristate v-model="f.explicit" :fixed="settledFlag('explicit')" :label="$t('filters.bar.explicit')" :count="facets.explicit || 0" />
        </template>
        <template v-else-if="current === 'types'">
          <AppListboxTristate ref="typesList" :options="kindOpts" :chosen="f.kinds" :out="f.kindsNot" hasExtras @choose="(v) => pick(f.kinds, f.kindsNot, v)" @leave-out="(v) => pick(f.kindsNot, f.kinds, v)" @exit-down="focusExtra('first')" @exit-up="focusExtra('last')" />
          <hr class="menu-hr" />
          <AppCheckboxTristate v-model="f.animated" :fixed="settledFlag('animated')" :label="$t('filters.bar.animated')" :count="facets.animated || 0" />
        </template>
        <template v-else-if="current === 'ext'">
          <AppListboxTristate :options="extOpts" :chosen="f.exts" :out="f.extsNot" filter @choose="(v) => pick(f.exts, f.extsNot, v)" @leave-out="(v) => pick(f.extsNot, f.exts, v)" />
        </template>
        <template v-else-if="current === 'dimensions'">
          <div v-for="[a, b, l] in [['minW', 'maxW', 'W'], ['minH', 'maxH', 'H']]" :key="l" class="minmax dim">
            <span class="dim-l">{{ l }}</span>
            <InputNumber v-model="f[a]" class="mm" :min="0" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.min')" />
            <span class="faint">-</span>
            <InputNumber v-model="f[b]" class="mm" :min="0" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.max')" />
          </div>
        </template>
        <template v-else-if="current === 'duration'">
          <div class="minmax">
            <InputNumber v-model="f.durMin" class="mm" :min="0" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.min')" />
            <span class="faint">-</span>
            <InputNumber v-model="f.durMax" class="mm" :min="0" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.max')" />
            <Select v-model="f.durUnit" :options="DURATION_UNITS" :optionLabel="(u) => $t(`filters.units.${u}`)" class="unit" />
          </div>
        </template>
        <template v-else-if="current === 'size'">
          <div class="minmax">
            <InputNumber v-model="f.sizeMin" class="mm" :min="0" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.min')" />
            <span class="faint">-</span>
            <InputNumber v-model="f.sizeMax" class="mm" :min="0" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.max')" />
            <Select v-model="f.sizeUnit" :options="SIZE_UNITS" class="unit" />
          </div>
        </template>
        <template v-else-if="current === 'note' || current === 'url'">
          <AppCheckboxTristate v-if="current === 'note'" v-model="f.noteHas" :fixed="settled('annotation')" :label="$t('filters.bar.hasNote')" />
          <AppCheckboxTristate v-else v-model="f.urlHas" :fixed="settled('url')" :label="$t('filters.bar.hasUrl')" />
          <Textarea v-if="current === 'note'" v-model="f.note" class="kw" :placeholder="$t('filters.bar.keywords')" spellcheck="false" />
          <Textarea v-else v-model="f.url" class="kw" :placeholder="$t('filters.bar.keywords')" spellcheck="false" />
        </template>
        <template v-else-if="current === 'added' || current === 'modified' || current === 'created'">
          <DatePicker v-model="dateRange" selectionMode="range" inline :manualInput="false" class="range-cal" />
          <div class="spans">
            <label v-for="[d, l] in WITHIN" :key="d" class="tri-one" tabindex="0" @click.prevent="setWithin(current, d)" @keydown.enter.prevent="setWithin(current, d)" @keydown.space.prevent="setWithin(current, d)">
              <RadioButton :modelValue="f[current + 'Within']" :value="d" readonly tabindex="-1" class="span-radio" /><span class="grow">{{ l }}</span>
            </label>
          </div>
        </template>
        <template v-else-if="current === 'fields'">
          <div v-for="(c, i) in f.fieldConds" :key="i" class="row cond">
            <AppGroupedSelect v-model="c.key" :groups="conditionGroups" :placeholder="$t('filters.rules.field')" :showGroupHint="false" class="fsel" />
            <Select v-model="c.op" :options="OPS" :optionLabel="(o) => o[1]" :optionValue="(o) => o[0]" class="osel" />
            <InputText v-if="c.op !== 'empty' && c.op !== 'notempty'" v-model="c.value" class="vin" />
            <button class="icon-btn" @click="f.fieldConds.splice(i, 1)"><AppIcon name="minus" /></button>
          </div>
          <button class="icon-btn" @click="f.fieldConds.push({ key: '', op: '=', value: '' })"><AppIcon name="plus" /> {{ $t('filters.bar.addCondition') }}</button>
        </template>
        <div v-else-if="curSet" class="set-rows">
          <template v-for="x in curSet.set" :key="x.key">
            <span :class="{ 'dim-l': lettered }" v-tooltip.left="lettered ? x.label : null">{{ curNames[x.key] }}</span>
            <InputNumber :modelValue="f.fieldPick[x.key]?.min ?? null" class="mm" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.min')" :aria-label="$t('filters.value.from', { name: x.label })" @update:modelValue="(n) => (pickOf(x.key).min = n)" />
            <span class="faint">-</span>
            <InputNumber :modelValue="f.fieldPick[x.key]?.max ?? null" class="mm" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.max')" :aria-label="$t('filters.value.to', { name: x.label })" @update:modelValue="(n) => (pickOf(x.key).max = n)" />
          </template>
        </div>
        <template v-else-if="curField && curPick">
          <template v-if="curKind === 'range'">
            <div class="minmax">
              <InputNumber v-model="curPick.min" class="mm" :useGrouping="false" :maxFractionDigits="3" :placeholder="fieldSpan ? String(fmtValue(curField, fieldSpan[0])) : $t('filters.value.min')" />
              <span class="faint">-</span>
              <InputNumber v-model="curPick.max" class="mm" :useGrouping="false" :maxFractionDigits="3" :placeholder="fieldSpan ? String(fmtValue(curField, fieldSpan[1])) : $t('filters.value.max')" />
            </div>
          </template>
          <template v-else-if="curKind === 'list'">
            <AppListSearch v-model="listQ" class="field-search" @keydown="fieldList?.handleFilterKey($event)">
              <button v-if="curPaired" class="icon-btn" :class="{ on: showPaired }" :aria-pressed="showPaired" :aria-label="curPaired.label" v-tooltip.bottom="curPaired.label" @click="showPaired = !showPaired"><AppIcon name="adjustments-horizontal" :size="18" /></button>
            </AppListSearch>
            <AppListboxTristate ref="fieldList" :options="filteredFieldOpts" :chosen="curPick.values" :out="curPick.not" :empty="$t('filters.bar.nothingHere')" @choose="(v) => pick(curPick.values, curPick.not, v)" @leave-out="(v) => pick(curPick.not, curPick.values, v)">
              <template v-if="curPaired && showPaired" #extra="{ option }">
                <span class="pair-range" @click.stop @mousedown.stop @keydown.stop>
                  <InputNumber :modelValue="rangeOf(option.value).min ?? null" class="pr" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.min')" :aria-label="$t('filters.value.from', { name: curPaired.label })" @update:modelValue="(n) => setRange(option.value, 'min', n)" />
                  <span class="faint">-</span>
                  <InputNumber :modelValue="rangeOf(option.value).max ?? null" class="pr" :useGrouping="false" :maxFractionDigits="3" :placeholder="$t('filters.value.max')" :aria-label="$t('filters.value.to', { name: curPaired.label })" @update:modelValue="(n) => setRange(option.value, 'max', n)" />
                </span>
              </template>
            </AppListboxTristate>
          </template>
          <template v-else>
            <AppCheckboxTristate v-model="curPick.has" :fixed="settled(curField.key)" :label="$t('filters.bar.hasValue')" />
            <Textarea v-if="curKind === 'text'" v-model="curPick.contains" class="kw" :placeholder="$t('filters.bar.keywords')" spellcheck="false" />
          </template>
        </template>
        <template v-else-if="current === 'presets'">
          <div v-if="!presets.length" class="faint">{{ $t('filters.bar.noPresets') }}</div>
          <div v-for="p in presets" :key="p.label" class="pin-row" tabindex="0" :class="{ sel: f.preset?.label === p.label }" @click="f.preset = f.preset?.label === p.label ? null : p" @keydown.enter.prevent="f.preset = f.preset?.label === p.label ? null : p" @keydown.space.prevent="f.preset = f.preset?.label === p.label ? null : p">
            <AppIcon name="filter" /> {{ p.label }}</div>
        </template>
      </div>
    </Popover>
  </div>
</template>

<style scoped>
.pins-foot { border-top: 1px solid var(--border); padding: calc(0.28rem * var(--g)); }
.pins-reset { display: flex; align-items: center; gap: calc(0.49rem * var(--g)); width: 100%; height: round(2.1rem * var(--row), 1px); padding: 0 calc(0.49rem * var(--g)); border: 0; border-radius: calc(5px * var(--r)); background: transparent; color: var(--text); font: inherit; cursor: pointer; text-align: left; }
.pins-reset :deep(svg) { color: var(--text-muted); flex: none; }
.pins-reset:hover:not(:disabled) { background: var(--hover); }
.pins-reset:disabled { color: var(--text-faint); cursor: default; }
.f-right { margin-left: auto; display: inline-flex; align-items: center; gap: 0.14rem; flex: none; }
.f-sep { width: 1px; height: round(1.26rem, 1px); margin: 0 calc(0.28rem * var(--g)); background: var(--border); }
.chip-picked { max-width: 12.59rem; }
.panel.menu-types, .panel.menu-ext, .panel[class*='menu-field:'] { width: round(16.08rem, 1px); gap: 0; }
.panel[class*='menu-field:'] { width: round(18.18rem, 1px); }
/* room for a range beside each value */
.panel[class*='menu-field:'].paired { width: round(26.57rem, 1px); }
.menu-hr { width: 100%; border: 0; border-top: 1px solid var(--border); margin: calc(0.28rem * var(--g)) 0; }
.none { padding: calc(0.56rem * var(--g)); }
.filterbar { display: flex; align-items: center; gap: 0.14rem; flex-wrap: wrap; flex: 1; min-width: 0; }
.filterbar.panel { padding: calc(0.28rem * var(--g)) 0; flex: 1; }
.fchip { display: inline-flex; align-items: center; gap: calc(0.42rem * var(--g)); height: round(2.1rem, 1px); padding: 0 calc(0.49rem * var(--g)); border-radius: calc(6px * var(--r)); border: 0; background: transparent; color: var(--text); font: inherit; font-size: 1rem; cursor: pointer; white-space: nowrap; transition: background-color var(--anim), color var(--anim); }
.fchip .ico { color: var(--text-muted); transition: color var(--anim); }
.fchip:hover, .fchip.open { background: var(--active); }
.fchip { position: relative; }
.fchip.on { background: var(--active); color: var(--text); }
.fchip.on:hover .chip-clear { display: flex; }
.fchip.on .ico { color: var(--text); }
.rainbow { width: round(1.12rem, 1px); height: round(1.12rem, 1px); border-radius: var(--round); flex: none; background: conic-gradient(#ef4444, #facc15, #22c55e, #14b8a6, #3b82f6, #a855f7, #ec4899, #ef4444); -webkit-mask: radial-gradient(circle, transparent 4.5px, #000 5px); mask: radial-gradient(circle, transparent 4.5px, #000 5px); }
.rainbow.solid { -webkit-mask: none; mask: none; }
.rainbow.gray { -webkit-mask: none; mask: none; background: linear-gradient(135deg, #fff, #333); }
/* as wide as OpenVue's picker, whose parts are fixed in pixels */
.panel.menu-color { width: calc(176px + 0.98rem * var(--g)); gap: calc(0.7rem * var(--g)); padding: calc(0.49rem * var(--g)); }
.menu-color :deep(.p-colorpicker-panel-inline) { width: 176px; height: 150px; position: relative; }
.menu-color :deep(.p-colorpicker-color-selector) { inset-block-start: 0; inset-inline-start: 0; }
.menu-color :deep(.p-colorpicker-hue) { inset-block-start: 0; inset-inline-start: 159px; }
.pal { display: grid; grid-template-columns: repeat(7, 1fr); gap: 0.42rem; }
.pal-c { aspect-ratio: 1; padding: 0; border: 0; border-radius: var(--round); cursor: pointer; outline: 1px solid color-mix(in srgb, var(--text) 16%, transparent); outline-offset: -1px; }
.pal-c.sel { outline: 2px solid var(--accent); outline-offset: 1px; }
.pal-c.none { background: linear-gradient(135deg, transparent 46%, var(--danger) 46% 54%, transparent 54%); }
.pal-c.grayish { background: linear-gradient(135deg, #fff, #333); }
.hex-row { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); }
.hex { flex: 1; min-width: 0; height: round(1.96rem, 1px); padding: 0 calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); border: 1px solid var(--input-border); background: var(--input); color: var(--text); font-size: 0.92rem; outline: 0; transition: border-color var(--anim); }
.hex:focus { border-color: var(--accent); }
.hex-sw { width: round(1.96rem, 1px); height: round(1.96rem, 1px); border-radius: calc(6px * var(--r)); flex: none; }
.acc { display: flex; align-items: center; gap: calc(0.7rem * var(--g)); padding: 0 calc(0.28rem * var(--g)); font-size: 0.92rem; }
.acc.off { opacity: 0.5; }
.acc-n { width: 2.2em; text-align: right; font-size: 0.85rem; }
.spans { display: grid; grid-template-columns: 1fr 1fr; padding-top: calc(0.28rem * var(--g)); border-top: 1px solid var(--border); }
.span-radio { pointer-events: none; }
.panel { width: round(25.17rem, 1px); display: flex; flex-direction: column; gap: calc(0.7rem * var(--g)); outline: none; }
.pins { width: round(18.18rem, 1px); }
.stars { display: inline-flex; gap: 0.14rem; color: var(--text-muted); }
.stars .dim { opacity: 0.3; }
.panel.menu-rating { width: round(13.99rem, 1px); gap: 0; }
.panel.menu-folderColor { width: round(13.99rem, 1px); gap: 0; }
.fc-row { display: inline-flex; align-items: center; gap: calc(0.56rem * var(--g)); }
.fc-row .swatch-dot { cursor: inherit; }
.panel.menu-shape { width: round(15.52rem, 1px); gap: 0; }
.panel.menu-added, .panel.menu-modified, .panel.menu-created { width: round(23.08rem, 1px); gap: calc(0.42rem * var(--g)); }
.range-cal :deep(.p-datepicker-panel) { border: 0; padding: 0; background: transparent; }
/* the month and year in the middle between the menu's top and the line under them, as the menu has less room above than the header below */
.range-cal :deep(.p-datepicker-header) { padding-top: calc(0.14rem * var(--g)); }
.panel.menu-duration, .panel.menu-size { width: round(17.9rem, 1px); }
.panel.menu-dimensions { width: round(15.38rem, 1px); gap: 0; }
.panel.menu-note, .panel.menu-url, .panel[class*='menu-field:'], .panel[class*='menu-fset:'] { gap: 0; }
.panel.menu-note, .panel.menu-url { width: round(18.18rem, 1px); }
.panel.fit { width: max-content; }
.minmax.dim { padding: calc(0.28rem * var(--g)) calc(0.56rem * var(--g)); }
.dim-l { width: round(0.98rem, 1px); text-align: center; font-size: 1.08rem; }
/* a set's rows share their columns, so words as names keep the fields lined up */
.set-rows { display: grid; grid-template-columns: repeat(4, auto); align-items: center; gap: calc(0.56rem * var(--g)); padding: calc(0.28rem * var(--g)) calc(0.56rem * var(--g)); }
.kw { min-height: round(4.48rem, 1px); margin: calc(0.42rem * var(--g)) 0.14rem 0.14rem; padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); border: 1px solid var(--input-border); background: var(--input); color: var(--text); font: inherit; resize: vertical; outline: 0; transition: border-color var(--anim); }
.kw:focus { border-color: var(--accent); }
.kw::placeholder { color: var(--text-faint); }
.minmax { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); padding: calc(0.56rem * var(--g)); }
.minmax.ratio { padding: calc(0.42rem * var(--g)); }
.mm { width: round(4.9rem, 1px); min-width: 0; height: round(1.96rem, 1px); }
.pair-range { display: flex; align-items: center; gap: calc(0.28rem * var(--g)); flex: none; }
.field-search { margin: calc(-0.35rem * var(--g)) calc(-0.35rem * var(--g)) calc(0.28rem * var(--g)); }
.pr { width: round(3.92rem, 1px); min-width: 0; height: round(1.82rem, 1px); }
.pr :deep(.p-inputnumber-input) { width: 100%; height: round(1.82rem, 1px); padding: 0 calc(0.42rem * var(--g)); text-align: center; }
.mm :deep(.p-inputnumber-input) { width: 100%; height: round(1.96rem, 1px); padding: 0 calc(0.56rem * var(--g)); text-align: center; }
.unit { width: round(5.03rem, 1px); height: round(1.96rem, 1px); }
.unit :deep(.p-select-label) { padding: 0 0 0 calc(0.56rem * var(--g)); line-height: round(1.82rem, 1px); font-size: 1rem; }
.unit :deep(.p-select-dropdown) { width: round(1.68rem, 1px); }
.w { width: 100%; }
.cond { gap: calc(0.28rem * var(--g)); }
.fsel { width: round(9.09rem, 1px); }
.osel { width: round(6.99rem, 1px); }
.vin { width: round(6.29rem, 1px); }
</style>

<style>
.fpop .p-popover-content { padding: calc(0.35rem * var(--g)); }
/* a list's search reaches the menu's edges, over the padding */
.fpop .tri-list { --list-search-margin: calc(-0.35rem * var(--g)) calc(-0.35rem * var(--g)) calc(0.28rem * var(--g)); }
</style>
