<script setup>
import { computed, markRaw, nextTick, onBeforeUnmount, onMounted, reactive, ref, toRaw, watch } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import Column from 'openvue/column'
import DataTable from 'openvue/datatable'
import InputGroup from 'openvue/inputgroup'
import InputNumber from 'openvue/inputnumber'
import Message from 'openvue/message'
import ProgressBar from 'openvue/progressbar'
import RadioButton from 'openvue/radiobutton'
import Select from 'openvue/select'
import SelectButton from 'openvue/selectbutton'
import Slider from 'openvue/slider'
import ToggleSwitch from 'openvue/toggleswitch'
import { call, errorText } from '../platform/ipc.js'
import { previewUrl } from '../platform/fileUrls.js'
import { fmtTime, isDirectSvg, svgUrl } from '../formats/index.js'
import { S } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import { toast } from '../app/notify.js'
import { askHere } from '../app/windowRequests.js'
import { t } from '../shared/i18n.js'
import { percentText, sizeText } from '../shared/numbers.js'
import { rem } from '../shared/rem.js'
import AppIcon from '../shared/AppIcon.vue'
import AppImageCompare from '../shared/AppImageCompare.vue'
import ToolPage from './ToolPage.vue'
import ToolThumbnail from './ToolThumbnail.vue'
import { asJob, closeTool, itemsOf, loadRows, rows as gridRows } from './tools.js'
import { WAYS, RANGE, KEEP_RULES, SORTS, complete, findArgs, prepare, isOptional, without, keeper, freed, removed, settleArgs, matchInfo, relation, dateText } from './duplicatesEngine.js'

// The duplicate finder: where to look and the ways to compare in the side column, the groups found beside the active one with its members compared, and moving the copies to the trash in the footer.
const title = (way) => t(`tools.duplicates.ways.${way}.title`)
const hint = (way) => t(`tools.duplicates.ways.${way}.hint`)
const WAY_ICON = { content: 'copy', looks: 'photo', covers: 'layout-grid', video: 'video', sound: 'music', archive: 'file-zip' }
const ARCHIVE_EXTS = new Set(['zip', 'cbz', 'epub', '7z', 'cb7'])
const isArchiveItem = (it) => ARCHIVE_EXTS.has((it?.ext || '').toLowerCase())
// a count in a message: shown with its digits grouped, its form chosen by the number
const tc = (key, n, named = {}) => t(key, { ...named, count: n.toLocaleString() }, n)
// a score, rounded down: 99.6% alike isn't identical
const percent = (score) => percentText(Math.floor(score * 100) / 100)
const options = (values, label) => values.map((value) => ({ value, label: label(value) }))
const ROW_H = 4.06
const rowPx = () => Math.round(rem(ROW_H))
const CHUNK = 100
const POLL_MS = 500
function shapeText(it) {
  if (!it) return ''
  if (it.kind === 'video') {
    const parts = []
    if (it.width && it.height) parts.push(`${it.width} × ${it.height}`)
    if (it.duration) parts.push(fmtTime(it.duration))
    return parts.join(' · ')
  }
  if (it.kind === 'audio') {
    const parts = []
    if (it.duration) parts.push(fmtTime(it.duration))
    const br = Number(it.fields?.bit_rate)
    if (br > 0) parts.push(t('tools.duplicates.detail.kbps', { n: Math.round(br).toLocaleString() }))
    return parts.join(' · ')
  }
  const pages = Number(it.fields?.pages)
  if (pages > 0) return tc('tools.duplicates.detail.pages', Math.round(pages))
  return it.width && it.height ? `${it.width} × ${it.height}` : ''
}
const placeText = (m) => [(m.item?.folders || []).map((f) => f.name).join(', '), m.store ? '' : t('tools.duplicates.detail.linked')].filter(Boolean).join(' · ')

const s = reactive(complete(S.ui.duplicates || {}))
const open = ref(WAYS.find((w) => w !== 'content' && s.ways[w].on) || null)
const opened = ref({ items: [], action: null })
const view = ref(null)
const folder = ref(null)
const keepFolder = ref(null)
const job = ref(null)
const progress = ref(null)
const result = ref(null)
const groups = ref([])
// the group shown beside the list, by key, so it stays the same one while the list changes
const active = ref(null)
// the groups' order, set when they come and when another order is chosen, so a group never moves while it is worked on
const order = ref([])
const focus = ref(null)
const previewIdx = ref(null)
const show = ref('all')
const sort = ref('space')
const mode = ref('preview')
const archiveFilter = ref('diff')
const archiveState = ref({ key: null, loading: false, data: null, error: null })
const archiveCache = new Map()
let archiveReq = 0
const busy = ref(null)
const done = ref(null)
const page = ref(null)
const loading = ref(null)
const tick = ref(0)
const bump = () => tick.value++

// ------------------------------------------------------------ settings, kept with Curio's
watch(s, () => {
  S.ui.duplicates = structuredClone(toRaw(s))
  saveUi()
}, { deep: true })

// what the window was opened for wins over the scope used last time, until another is chosen
let wanted = null
// a scope that can't apply now (nothing selected, no folder shown or chosen) falls back to the library
function want() {
  if (wanted) Object.assign(s, wanted)
  wanted = null
  const n = opened.value.items.length
  const can = { library: true, selected: n > 0, shown: !view.value || shownUsable.value, folder: !!folder.value }
  if (!can[s.scope]) s.scope = 'library'
}
// several selected: those; one picked from the item menu: its copies anywhere
const tool = S.tool
watch(() => tool.seq, () => {
  const run = tool.run
  const items = run.items || []
  opened.value = { items, action: run.action || null }
  wanted = items.length > 1 || (items.length === 1 && run.action === 'find') ? { scope: 'selected' } : null
  want()
  refreshView()
}, { immediate: true })
async function refreshView() {
  view.value = await call('view.get').catch(() => null)
  want()
}
const onFocus = () => refreshView()

// ------------------------------------------------------------ the search
const shownUsable = computed(() => view.value?.show === 'folder' && view.value.view === 'grid')
const scopeOptions = computed(() => [
  { value: 'library', label: t('tools.duplicates.scope.library') },
  { value: 'shown', label: t('tools.duplicates.scope.shown'), disabled: !shownUsable.value },
  { value: 'selected', label: opened.value.items.length ? t('tools.duplicates.scope.selectedCount', { n: opened.value.items.length.toLocaleString() }) : t('tools.duplicates.scope.selected'), disabled: !opened.value.items.length },
  { value: 'folder', label: folder.value ? folder.value.name : t('tools.duplicates.scope.folder') },
])
function scopeArgs() {
  if (s.scope === 'selected') return { ids: opened.value.items }
  if (s.scope === 'folder' && folder.value) return { folder: folder.value.id }
  if (s.scope === 'shown' && shownUsable.value) {
    const v = view.value
    const out = v.show === 'folder' ? { folder: v.id } : {}
    if (v.query) out.query = v.query
    return Object.keys(out).length ? out : null
  }
  return null
}
const canFind = computed(() => WAYS.some((w) => s.ways[w].on) && !(s.scope === 'folder' && !folder.value))
const canRunFind = computed(() => canFind.value && !job.value && !loading.value)
async function chooseFolder(title, selected = []) {
  const picked = await askHere({ kind: 'folders', title, selected, single: true }).catch(() => null)
  const id = picked?.[0]
  if (id == null) return null
  const f = await call('folder.get', { id }).catch(() => null)
  return { id, name: f?.name || t('tools.duplicates.folder') }
}
async function pickFolder() {
  const f = await chooseFolder(t('tools.duplicates.scope.pick'), folder.value ? [folder.value.id] : [])
  if (!f) return false
  folder.value = f
  return true
}
// one item selected has nothing to be compared with but the library; the choice for several stays as it was
const single = computed(() => s.scope === 'selected' && opened.value.items.length === 1)
const against = computed(() => (single.value ? 'library' : s.against))
async function setScope(v) {
  if (v === 'folder' && !(await pickFolder()) && !folder.value) return
  s.scope = v
}

async function find() {
  if (!canRunFind.value) return
  const scope = scopeArgs()
  const args = { ...findArgs(s), ...(scope || {}), ...(scope && against.value === 'library' ? { withLibrary: true } : {}) }
  done.value = null
  result.value = null
  groups.value = []
  archiveCache.clear()
  archiveState.value = { key: null, loading: false, data: null, error: null }
  progress.value = { done: 0, total: 0, text: t('tools.duplicates.starting') }
  page.value?.closeSide()
  try {
    const r = await call('duplicates.find', args)
    job.value = r.job
    watchJob(r.job)
  } catch (e) {
    progress.value = null
    toast(errorText(e), 'error')
  }
}
// the job's progress, looked at while it runs
let polling = 0
function watchJob(id) {
  clearInterval(polling)
  polling = setInterval(async () => {
    const j = await call('job.get', { job: id }).catch(() => null)
    if (!j || j.id !== job.value) return
    if (j.state === 'running') progress.value = { done: j.done, total: j.total, text: j.text }
    else finished(j)
  }, POLL_MS)
}
async function finished(j) {
  clearInterval(polling)
  job.value = null
  progress.value = null
  if (j.state === 'failed') return toast(j.error || t('tools.duplicates.failed'), 'error')
  if (!j.result) return
  await present(j.result)
}
async function stop() {
  if (job.value) await call('job.cancel', { job: job.value }).catch(() => {})
}

/** The groups with their items, the kept one chosen by the rule. */
async function present(r) {
  const ids = [...new Set(r.groups.flatMap((g) => g.members.map((m) => m.id)))]
  const items = new Map()
  loading.value = { done: 0, total: ids.length }
  try {
    for (const it of await itemsOf(ids, (n) => (loading.value = { done: n, total: ids.length }))) items.set(it.id, markRaw(it))
    await loadRows(ids)
  } catch (e) {
    return toast(errorText(e), 'error')
  } finally {
    loading.value = null
  }
  const list = r.groups.map((g, n) => prepare(g, items, `g${n}`)).filter((g) => g.members.every((m) => m.item))
  for (const g of list) g.keep = keeper(g, s.keep, keepFolder.value?.id)
  groups.value = list.map(markRaw)
  result.value = r
  reorder()
  active.value = null
  focus.value = null
  previewIdx.value = null
  archiveCache.clear()
  archiveState.value = { key: null, loading: false, data: null, error: null }
  bump()
}

// ------------------------------------------------------------ the groups
function reorder() {
  const by = SORTS.find((x) => x.value === sort.value).order
  order.value = groups.value.slice().sort(by).map((g) => g.key)
}
const shown = computed(() => {
  tick.value
  const byKey = new Map(groups.value.map((g) => [g.key, g]))
  return order.value.map((k) => byKey.get(k)).filter((g) => g && (show.value === 'all' || (show.value === 'identical') === g.identical))
})
const current = computed(() => {
  tick.value
  return active.value ? shown.value.find((g) => g.key === active.value) || null : null
})
/** After groups went: the one now where the active one was. */
function keepPlace(at) {
  if (!active.value) return
  const list = shown.value
  active.value = list[Math.min(at, list.length - 1)]?.key ?? null
}
const totals = computed(() => {
  tick.value
  let count = 0
  let bytes = 0
  let stay = 0
  for (const g of shown.value) {
    if (!g.include) continue
    const f = freed(g)
    count += f.count
    bytes += f.bytes
    stay += f.stay
  }
  return { count, bytes, stay }
})

function setKeep(g, i) {
  g.keep = i
  g.remove.delete(i)
  g.include = true
  g.touched = true
  if (focus.value === i) focus.value = null
  bump()
}
function setIncluded(g, on) {
  g.include = on
  g.touched = true
  bump()
}
function applyRule(rule, folderId = keepFolder.value?.id) {
  for (const g of groups.value) {
    g.keep = keeper(g, rule, folderId)
    g.remove.delete(g.keep)
  }
  focus.value = null
  previewIdx.value = null
  bump()
}
async function setRule(v) {
  if (v === 'folder') {
    const f = await chooseFolder(t('tools.duplicates.keep.pick'))
    if (!f) return
    keepFolder.value = f
  }
  s.keep = v
  applyRule(v)
}
/** Drops groups, or members of them, from what is shown; a group left with one member goes. */
function drop(g, members = null) {
  const left = members && without(g, members)
  if (left) {
    if (left.keep < 0) left.keep = keeper(left, s.keep, keepFolder.value?.id)
    groups.value = groups.value.map((x) => (x === g ? markRaw(left) : x))
    focus.value = null
    previewIdx.value = null
    return bump()
  }
  const wasActive = active.value === g.key
  const at = shown.value.indexOf(g)
  groups.value = groups.value.filter((x) => x !== g)
  if (wasActive) {
    keepPlace(at)
    focus.value = null
    previewIdx.value = null
  }
  bump()
}
// skipping takes a group, or one member of it, out of these results only; nothing is changed in the library
const skip = (g, i = null) => drop(g, i == null ? null : [i])
/** Has no search group these again: a whole group, or one member with the others. */
async function notDuplicates(g, i = null) {
  const ids = g.members.map((m) => m.id)
  const scan = result.value
  try {
    if (i == null) await call('duplicates.ignore', { ids })
    else for (const id of ids) if (id !== ids[i]) await call('duplicates.ignore', { ids: [ids[i], id] })
  } catch (e) {
    return toast(errorText(e), 'error')
  }
  skip(g, i)
  toast(t('tools.duplicates.marked'), 'info', undefined, async () => {
    // a group has no marks between its members before, so none from earlier goes
    await call('duplicates.unignore', { ids, between: true }).catch((e) => toast(errorText(e), 'error'))
    if (result.value !== scan) return
    groups.value = [...groups.value.filter((x) => x.key !== g.key), g]
    bump()
  })
}

function clearResults() {
  if (busy.value || job.value || loading.value) return
  groups.value = []
  order.value = []
  result.value = null
  done.value = null
  active.value = null
  focus.value = null
  previewIdx.value = null
  archiveCache.clear()
  archiveState.value = { key: null, loading: false, data: null, error: null }
  bump()
}

// ------------------------------------------------------------ moving to the trash
async function apply() {
  const list = shown.value.filter((g) => g.include && removed(g).length)
  if (!list.length || busy.value) return
  const n = totals.value.count
  const ok = await askHere({ kind: 'confirm', title: tc('tools.duplicates.confirm.title', n), body: s.combine ? t('tools.duplicates.confirm.combine') : t('tools.duplicates.confirm.plain'), okLabel: t('tools.duplicates.confirm.ok') }).catch(() => false)
  if (!ok) return
  busy.value = { done: 0, total: list.length }
  let removedCount = 0
  const skipped = []
  const settled = new Set()
  try {
    await asJob(tc('tools.duplicates.moving', n), list, CHUNK, async (part) => {
      const r = await call('duplicates.resolve', { groups: part.map(settleArgs), combine: s.combine, rename: s.rename })
      removedCount += r.removed
      skipped.push(...r.skipped)
      part.forEach((g) => settled.add(g))
    }, (k) => (busy.value = { done: k, total: list.length }))
  } catch (e) {
    toast(errorText(e), 'error')
  } finally {
    busy.value = null
  }
  const left = new Set(skipped.map((x) => x.id))
  const at = Math.max(0, shown.value.indexOf(current.value))
  groups.value = groups.value.map((g) => {
    // nothing of a group is moved when its kept item can't be kept
    if (!settled.has(g) || left.has(g.members[g.keep].id)) return g
    const gone = removed(g).filter((i) => !left.has(g.members[i].id))
    const rest = gone.length < removed(g).length && without(g, gone)
    return rest ? markRaw(rest) : null
  }).filter(Boolean)
  keepPlace(at)
  done.value = { removed: removedCount, skipped }
  toast(tc('tools.duplicates.moved', removedCount))
  bump()
}

function leaveGroup() {
  active.value = null
  focus.value = null
  previewIdx.value = null
}

// ------------------------------------------------------------ keys
const typing = (e) => e.target.closest?.('input, textarea, [contenteditable], .p-select, .p-slider')
function onKey(e) {
  if (S.apiAsk || S.picker) return
  if (e.key === 'Escape' && !document.querySelector('.p-select-overlay')) {
    return active.value ? leaveGroup() : closeTool()
  }
  if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
    e.preventDefault()
    return groups.value.length ? apply() : find()
  }
  if (typing(e) || !shown.value.length) return
  const g = current.value
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault()
    const list = shown.value
    const at = g ? Math.max(0, Math.min(list.length - 1, list.indexOf(g) + (e.key === 'ArrowDown' ? 1 : -1))) : e.key === 'ArrowDown' ? 0 : list.length - 1
    active.value = list[at]?.key ?? null
    focus.value = null
    previewIdx.value = null
    scrollToActive()
  } else if (g && /^[1-9]$/.test(e.key) && Number(e.key) <= g.members.length) {
    setKeep(g, Number(e.key) - 1)
  }
}
onMounted(() => {
  addEventListener('keydown', onKey)
  addEventListener('focus', onFocus)
})
onBeforeUnmount(() => {
  removeEventListener('keydown', onKey)
  removeEventListener('focus', onFocus)
  clearInterval(polling)
})
const list = ref(null)
function scrollToActive() {
  const at = shown.value.indexOf(current.value)
  if (at < 0) return
  nextTick(() => list.value?.$el?.querySelector('.p-virtualscroller')?.scrollTo?.({ top: Math.max(0, (at - 1) * rowPx()) }))
}

// ------------------------------------------------------------ the side column
const flip = (w) => (open.value = open.value === w ? null : w)
function headKey(e, w) {
  if ((e.key === 'Enter' || e.key === ' ') && e.target === e.currentTarget) {
    e.preventDefault()
    flip(w)
  }
}
const minSizeUnits = computed(() => [
  { value: 'kb', label: t('filters.units.KB') },
  { value: 'mb', label: t('filters.units.MB') },
])
const sizeDiffUnits = computed(() => [
  { value: 'kb', label: t('filters.units.KB') },
  { value: 'mb', label: t('filters.units.MB') },
  { value: 'pct', label: t('tools.duplicates.percentUnit') },
])
function setSizeDiffUnit(u) {
  s.sizeDiffUnit = u
  if (u === 'pct' && s.sizeDiff != null && s.sizeDiff > 100) s.sizeDiff = 100
}
function setThreshold(w, v) {
  s.ways[w].t = v / 100
  s.ways[w].on = true
}

// ------------------------------------------------------------ the body
const problems = computed(() => {
  const r = result.value
  if (!r) return []
  const lines = []
  if (r.stopped) lines.push(t('tools.duplicates.problems.stopped'))
  for (const k of ['missing', 'noThumbnail', 'noFfmpeg', 'plain']) if (r[k]) lines.push(tc(`tools.duplicates.problems.${k}`, r[k]))
  if (r.unreadableCount) {
    const named = r.unreadable.slice(0, 3).map((u) => `${u.name} (${u.error})`).join(', ')
    lines.push(tc('tools.duplicates.problems.unreadable', r.unreadableCount, { list: r.unreadableCount > 3 ? t('tools.duplicates.problems.unreadableMore', { list: named }) : named }))
  }
  return lines
})
const outcome = computed(() => {
  const d = done.value
  if (!d) return null
  const reasons = {}
  for (const x of d.skipped) reasons[x.reason] = (reasons[x.reason] || 0) + 1
  const left = Object.entries(reasons).map(([why, n]) => tc('tools.duplicates.outcome.reason', n, { why: why.charAt(0).toLowerCase() + why.slice(1) }))
  return { moved: tc('tools.duplicates.outcome.moved', d.removed), left: left.length ? t('tools.duplicates.outcome.left', { list: left.join('; ') }) : '' }
})
const showOptions = computed(() => options(['all', 'identical', 'similar'], (v) => t(`tools.duplicates.show.${v}`)))
const sortOptions = computed(() => options(SORTS.map((x) => x.value), (v) => t(`tools.duplicates.sorts.${v}`)))
const keepOptions = computed(() => KEEP_RULES.map((r) => ({ value: r.value, label: r.value === 'folder' && keepFolder.value ? t('tools.duplicates.keep.inFolder', { folder: keepFolder.value.name }) : t(`tools.duplicates.keep.rules.${r.value}`) })))
const againstOptions = computed(() => [{ value: 'each', label: t('tools.duplicates.against.each'), disabled: single.value }, { value: 'library', label: t('tools.duplicates.against.library') }])
function setShow(v) {
  show.value = v
  if (active.value && !shown.value.some((g) => g.key === active.value)) {
    active.value = null
    focus.value = null
    previewIdx.value = null
  }
}
function setSort(v) {
  sort.value = v
  reorder()
}
// a click on a thumbnail keeps that copy
function keepTile(g, i) {
  if (i !== g.keep) setKeep(g, i)
  active.value = g.key
}
// a row redraws only when its object changes, so each drawing gives every group a new one with what it shows
const groupRows = computed(() => {
  tick.value
  return shown.value.map((g) => {
    const f = freed(g)
    const m = matchInfo(g)
    const matchLabel = m.way === 'content' ? t('tools.duplicates.group.identical') : m.way === 'primary' ? t('tools.duplicates.group.primary') : t(`tools.duplicates.group.${m.way}`, { percent: percent(m.score) })
    return { key: g.key, g, keepId: g.members[g.keep].id, name: g.members[g.keep].item?.name || '', matchLabel, copies: g.members.length.toLocaleString(), freedLabel: g.include && f.bytes ? sizeText(f.bytes) : '—', optional: isOptional(g), included: g.include }
  })
})
const selectedRow = computed(() => groupRows.value.find((r) => r.key === current.value?.key) || null)
function pickRow(r) {
  active.value = r ? r.key : null
  focus.value = null
  previewIdx.value = null
}

/** The member compared with the kept one: the one clicked, else the least like it. */
function other(g) {
  const f = focus.value
  if (f != null && f !== g.keep && f < g.members.length) return f
  let best = -1
  let low = 2
  g.members.forEach((_, i) => {
    if (i === g.keep) return
    const score = relation(g, i, g.keep)?.score ?? 0
    if (score < low) [best, low] = [i, score]
  })
  return best
}
const PREVIEW = 2048
const previewOf = (uid) => {
  const r = gridRows.get(uid)
  return r ? (isDirectSvg(r) ? svgUrl(r) : previewUrl(r.id, PREVIEW, r.thumb_ver)) : ''
}
watch(() => current.value?.key, () => {
  const g = current.value
  if (!g) return
  for (const m of g.members.slice(0, 8)) {
    const u = previewOf(m.id)
    if (u) new Image().src = u
  }
})
const detail = computed(() => {
  tick.value
  const g = current.value
  if (!g) return null
  const o = other(g)
  const p = previewIdx.value != null && previewIdx.value < g.members.length ? previewIdx.value : g.keep
  const k = g.members[g.keep]
  const b = g.members[o]
  const pm = g.members[p]
  const differs = (i, f) => i !== g.keep && f(g.members[i].item) !== f(k.item)
  const members = g.members.map((m, i) => ({
    i,
    m,
    g,
    key: m.id,
    kept: i === g.keep,
    differs: { size: differs(i, (it) => it?.size), shape: differs(i, shapeText), added: differs(i, (it) => dateText(it?.imported)) },
  }))
  return { g, k, b, o, p, previewImage: previewOf(pm.id), previewName: pm.item?.fileName || pm.item?.name || '', images: [previewOf(k.id), previewOf(b.id)], labels: [t('tools.duplicates.keep.keptNamed', { name: k.item?.name || '' }), b.item?.name || ''], compareKey: `${g.key}-${g.keep}-${o}`, members }
})

const canCompareArchive = computed(() => !!(detail.value && isArchiveItem(detail.value.k.item) && isArchiveItem(detail.value.b?.item)))
const modeOptions = computed(() => options(['preview', 'side', 'slider', 'difference', ...(canCompareArchive.value ? ['contents'] : [])], (v) => t(`tools.duplicates.modes.${v}`)))
watch(canCompareArchive, (ok) => {
  if (!ok && mode.value === 'contents') mode.value = 'preview'
})

const archivePair = computed(() => (mode.value === 'contents' && canCompareArchive.value ? { a: detail.value.k.id, b: detail.value.b.id, key: `${detail.value.k.id}|${detail.value.b.id}` } : null))
watch(archivePair, async (pair) => {
  if (!pair) return
  const cached = archiveCache.get(pair.key)
  if (cached) {
    archiveState.value = { key: pair.key, loading: false, data: cached, error: null }
    archiveFilter.value = cached.onlyACount + cached.onlyBCount > 0 ? 'diff' : 'shared'
    return
  }
  const req = ++archiveReq
  archiveState.value = { key: pair.key, loading: true, data: null, error: null }
  try {
    const data = await call('archive.compare', { a: pair.a, b: pair.b })
    archiveCache.set(pair.key, data)
    if (req !== archiveReq) return
    archiveState.value = { key: pair.key, loading: false, data, error: null }
    archiveFilter.value = data.onlyACount + data.onlyBCount > 0 ? 'diff' : 'shared'
  } catch (e) {
    if (req !== archiveReq) return
    archiveState.value = { key: pair.key, loading: false, data: null, error: errorText(e) }
  }
}, { immediate: true })

const archiveFilterOptions = computed(() => {
  const d = archiveState.value.data
  if (!d) return []
  const diff = d.onlyACount + d.onlyBCount
  const all = d.sharedCount + diff
  return [
    { value: 'diff', label: t('tools.duplicates.archive.filter.diff', { count: diff.toLocaleString() }) },
    { value: 'shared', label: t('tools.duplicates.archive.filter.shared', { count: d.sharedCount.toLocaleString() }) },
    { value: 'all', label: t('tools.duplicates.archive.filter.all', { count: all.toLocaleString() }) },
  ]
})
const archiveRows = computed(() => {
  const d = archiveState.value.data
  if (!d) return { rows: [], total: 0 }
  const onlyA = d.onlyA.map((e, i) => ({ key: `a-${i}`, status: 'onlyA', name: e.name, size: e.size }))
  const onlyB = d.onlyB.map((e, i) => ({ key: `b-${i}`, status: 'onlyB', name: e.name, size: e.size }))
  const shared = d.shared.map((e, i) => ({ key: `s-${i}`, status: 'shared', name: e.nameA === e.nameB ? e.nameA : `${e.nameA} → ${e.nameB}`, size: e.size }))
  if (archiveFilter.value === 'diff') return { rows: [...onlyA, ...onlyB], total: d.onlyACount + d.onlyBCount }
  if (archiveFilter.value === 'shared') return { rows: shared, total: d.sharedCount }
  return { rows: [...onlyA, ...onlyB, ...shared], total: d.onlyACount + d.onlyBCount + d.sharedCount }
})
const archiveSummary = computed(() => {
  const d = archiveState.value.data
  if (!d) return ''
  return t('tools.duplicates.archive.summary', { percent: percent(d.similarity), shared: d.sharedCount.toLocaleString(), onlyA: d.onlyACount.toLocaleString(), onlyB: d.onlyBCount.toLocaleString() })
})

async function openInWindow(id) {
  try {
    await call('item.open', { id, how: 'window' })
  } catch (e) {
    toast(errorText(e), 'error')
  }
}

function focusMember(e) {
  previewIdx.value = e.data.i
  if (!e.data.kept) focus.value = e.data.i
  bump()
}

const summary = computed(() => {
  const n = totals.value
  if (!groups.value.length) return ''
  if (!n.count) return t('tools.duplicates.summary.none')
  const parts = [tc('tools.duplicates.summary.toTrash', n.count)]
  if (n.bytes) parts.push(t('tools.duplicates.summary.freed', { size: sizeText(n.bytes) }))
  if (n.stay) parts.push(tc('tools.duplicates.summary.stay', n.stay))
  return parts.join(', ')
})
const fraction = (p) => (p.total ? Math.round((p.done / p.total) * 100) : 0)
</script>

<template>
  <ToolPage ref="page" class="duplicates-tool" :side-first="!groups.length">
    <template #side>
      <div class="side-scroll">
        <div class="scope">
        <div class="opt">
          <span class="side-label">{{ $t('tools.duplicates.scope.label') }}</span>
          <Select :model-value="s.scope" :options="scopeOptions" option-label="label" option-value="value" option-disabled="disabled" :aria-label="$t('tools.duplicates.scope.label')" @update:model-value="setScope" />
        </div>
        <Button v-if="s.scope === 'folder'" :label="$t('tools.duplicates.scope.other')" text size="small" severity="secondary" class="add-pair" @click="pickFolder" />
        <div class="opt">
          <span class="side-label">{{ $t('tools.duplicates.against.label') }}</span>
          <SelectButton :model-value="against" :options="againstOptions" option-label="label" option-value="value" option-disabled="disabled" :allow-empty="false" :disabled="s.scope === 'library'" @update:model-value="(v) => (s.against = v)" />
        </div>
      </div>
      <div class="methods">
        <div v-for="w in WAYS" :key="w" class="method" :class="{ open: w !== 'content' && open === w, on: s.ways[w].on, plain: w === 'content' }" :data-way="w">
          <div v-if="w === 'content'" v-tooltip.right="hint(w)" class="method-head" @click="s.ways[w].on = !s.ways[w].on">
            <AppIcon :name="WAY_ICON[w]" :size="16" class="method-icon" />
            <span class="method-name">{{ title(w) }}</span>
            <span class="method-sum faint" />
            <span class="method-toggle" @click.stop><ToggleSwitch v-model="s.ways[w].on" :aria-label="$t('tools.duplicates.use', { way: title(w) })" /></span>
          </div>
          <div v-else class="method-head" role="button" tabindex="0" :aria-expanded="open === w" @click="flip(w)" @keydown="headKey($event, w)">
            <AppIcon :name="WAY_ICON[w]" :size="16" class="method-icon" />
            <span class="method-name">{{ title(w) }}</span>
            <span class="method-sum faint">{{ open === w ? '' : percent(s.ways[w].t) }}</span>
            <span class="method-toggle" @click.stop><ToggleSwitch v-model="s.ways[w].on" :aria-label="$t('tools.duplicates.use', { way: title(w) })" /></span>
          </div>
          <div v-if="w !== 'content' && open === w" class="method-body">
            <p class="hint">{{ hint(w) }}</p>
            <div class="opt">
              <span class="side-label">{{ $t('tools.duplicates.similarityAt', { percent: percent(s.ways[w].t) }) }}</span>
              <Slider :model-value="Math.round(s.ways[w].t * 100)" :min="Math.round(RANGE[w][0] * 100)" :max="100" :aria-label="$t('tools.duplicates.similarity')" @update:model-value="(v) => setThreshold(w, v)" />
            </div>
            <label v-if="w === 'covers'" class="tool-check"><Checkbox v-model="s.ways.covers.sameExt" binary /><span>{{ $t('tools.duplicates.sameExt') }}</span></label>
          </div>
        </div>
      </div>
      <div class="side-more">
        <div class="opt">
          <span class="side-label">{{ $t('tools.duplicates.minSize') }}</span>
          <InputGroup class="size-unit-group">
            <InputNumber :model-value="s.minSize" :min="0" :max-fraction-digits="s.minSizeUnit === 'mb' ? 2 : 0" :use-grouping="false" :aria-label="$t('tools.duplicates.minSize')" @input="(e) => (s.minSize = e.value ?? 0)" @update:model-value="(v) => (s.minSize = v ?? 0)" />
            <Select v-model="s.minSizeUnit" :options="minSizeUnits" option-label="label" option-value="value" class="unit-select" :aria-label="$t('tools.duplicates.minSizeUnit')" />
          </InputGroup>
        </div>
        <div class="opt">
          <span class="side-label">{{ $t('tools.duplicates.sizeDiff') }}</span>
          <InputGroup v-tooltip.right="$t('tools.duplicates.sizeDiffHint')" class="size-unit-group">
            <InputNumber :model-value="s.sizeDiff" :min="0" :max="s.sizeDiffUnit === 'pct' ? 100 : null" :max-fraction-digits="s.sizeDiffUnit === 'mb' ? 2 : 0" :use-grouping="false" :placeholder="$t('tools.duplicates.sizeDiffAny')" :aria-label="$t('tools.duplicates.sizeDiff')" @input="(e) => (s.sizeDiff = e.value ?? null)" @update:model-value="(v) => (s.sizeDiff = v ?? null)" />
            <Select :model-value="s.sizeDiffUnit" :options="sizeDiffUnits" option-label="label" option-value="value" class="unit-select" :aria-label="$t('tools.duplicates.sizeDiffUnit')" @update:model-value="setSizeDiffUnit" />
          </InputGroup>
        </div>
          <div class="side-checks">
            <label v-tooltip.right="$t('tools.duplicates.foot.combineHint')" class="tool-check"><Checkbox v-model="s.combine" binary /><span>{{ $t('tools.duplicates.foot.combine') }}</span></label>
            <label v-tooltip.right="$t('tools.duplicates.foot.renameHint')" class="tool-check"><Checkbox v-model="s.rename" binary /><span>{{ $t('tools.duplicates.foot.rename') }}</span></label>
          </div>
        </div>
      </div>
      <div class="side-foot">
        <Button :label="job ? $t('tools.duplicates.scanning') : $t('tools.duplicates.find')" :loading="!!job" :disabled="!canRunFind" class="find" @click="find" />
      </div>
    </template>

    <div v-if="progress" class="working">
      <span class="working-text">{{ progress.text || $t('tools.duplicates.searching') }}</span>
      <ProgressBar v-if="progress.total" :value="fraction(progress)" :show-value="false" />
      <ProgressBar v-else mode="indeterminate" />
      <Button :label="$t('tools.duplicates.stop')" size="small" severity="secondary" @click="stop" />
    </div>
    <div v-else-if="loading" class="working">
      <span class="working-text">{{ tc('tools.duplicates.loading', loading.total) }}</span>
      <ProgressBar :value="fraction(loading)" :show-value="false" />
    </div>
    <template v-else>
      <div v-if="busy" class="working">
        <span class="working-text">{{ tc('tools.duplicates.movingGroups', busy.total, { done: busy.done.toLocaleString() }) }}</span>
        <ProgressBar :value="fraction(busy)" :show-value="false" />
      </div>
      <Message v-if="outcome" :severity="outcome.left ? 'warn' : 'success'" :closable="false" class="note"><div>{{ outcome.moved }}</div><div v-if="outcome.left">{{ outcome.left }}</div></Message>
      <Message v-if="problems.length" severity="warn" :closable="false" class="note"><div v-for="(l, i) in problems" :key="i">{{ l }}</div></Message>
      <div v-if="!groups.length" class="empty">
        <AppIcon name="copy-check" :size="40" class="faint" />
        <p>{{ result ? $t('tools.duplicates.empty.none') : $t('tools.duplicates.empty.start') }}</p>
        <p v-if="result" class="faint">{{ $t('tools.duplicates.empty.more') }}</p>
      </div>
      <template v-else>
        <div class="results-bar">
          <SelectButton :model-value="show" :options="showOptions" option-label="label" option-value="value" :allow-empty="false" size="small" @update:model-value="setShow" />
          <span class="grow" />
          <Select :model-value="sort" :options="sortOptions" option-label="label" option-value="value" :aria-label="$t('tools.duplicates.sorts.label')" class="sort" @update:model-value="setSort" />
          <div class="keep-rule">
            <span class="side-label">{{ $t('tools.duplicates.keep.label') }}</span>
            <Select :model-value="s.keep" :options="keepOptions" option-label="label" option-value="value" :aria-label="$t('tools.duplicates.keep.rule')" class="keep" @update:model-value="setRule" />
          </div>
        </div>
        <div class="split">
          <div class="groups" :class="{ wide: !detail }">
            <DataTable ref="list" :value="groupRows" data-key="key" selection-mode="single" :selection="selectedRow" :meta-key-selection="false" size="small" class="tool-table group-table" striped-rows scrollable scroll-height="flex" :table-style="{ tableLayout: 'fixed', width: '100%' }" :virtual-scroller-options="{ itemSize: rowPx() }" @update:selection="pickRow">
              <Column header="" :style="{ width: '4.5rem' }" :header-style="{ width: '4.5rem' }">
                <template #body="{ data: r }">
                  <div class="dup-thumb"><ToolThumbnail :item="r.keepId" :size="44" /></div>
                </template>
              </Column>
              <Column :header="$t('tools.duplicates.columns.itemsCount', { count: shown.length.toLocaleString() })">
                <template #body="{ data: r }">
                  <div class="dup-cell-item">
                    <span class="dup-title ellipsis" :title="r.name">{{ r.name }}</span>
                    <span class="faint small ellipsis">{{ r.matchLabel }}</span>
                  </div>
                </template>
              </Column>
              <Column :header="$t('tools.duplicates.columns.copies')" :style="{ width: '5rem' }" :header-style="{ width: '5rem' }">
                <template #body="{ data: r }"><span class="faint">{{ r.copies }}</span></template>
              </Column>
              <Column :header="$t('tools.duplicates.columns.freed')" :style="{ width: '5.8rem' }" :header-style="{ width: '5.8rem' }">
                <template #body="{ data: r }"><span class="faint">{{ r.freedLabel }}</span></template>
              </Column>
              <Column header="" :style="{ width: '3.7rem' }" :header-style="{ width: '3.7rem' }">
                <template #body="{ data: r }">
                  <div class="dup-actions">
                    <span v-if="r.optional" v-tooltip.bottom="$t('tools.duplicates.results.include')" class="dup-include" @click.stop><Checkbox :model-value="r.included" binary :aria-label="$t('tools.duplicates.results.include')" @update:model-value="(v) => setIncluded(r.g, v)" /></span>
                    <Button severity="secondary" text size="small" v-tooltip.bottom="$t('tools.duplicates.results.skip')" :aria-label="$t('tools.duplicates.results.skip')" @click.stop="skip(r.g)"><template #icon><AppIcon name="x" :size="15" /></template></Button>
                  </div>
                </template>
              </Column>
            </DataTable>
          </div>
          <div v-if="detail" class="detail">
            <div class="detail-head">
              <Button class="detail-back" severity="secondary" text size="small" :aria-label="$t('tools.duplicates.detail.back')" @click="leaveGroup"><template #icon><AppIcon name="arrow-left" :size="16" /></template></Button>
              <SelectButton v-model="mode" :options="modeOptions" option-label="label" option-value="value" :allow-empty="false" size="small" :aria-label="$t('tools.duplicates.detail.compare')" />
              <span class="grow" />
              <Button :label="$t('tools.duplicates.mark')" size="small" severity="secondary" v-tooltip.bottom="$t('tools.duplicates.markHint')" :disabled="!!busy" @click="notDuplicates(detail.g)" />
            </div>
            <div class="compare">
              <div v-if="mode === 'contents' && canCompareArchive" class="archive-compare">
                <div v-if="archiveState.loading" class="archive-empty faint">{{ $t('tools.duplicates.archive.loading') }}</div>
                <Message v-else-if="archiveState.error" severity="warn" :closable="false" class="note">{{ archiveState.error }}</Message>
                <template v-else-if="archiveState.data">
                  <div class="archive-bar">
                    <span class="faint small">{{ archiveSummary }}</span>
                    <span class="grow" />
                    <SelectButton v-model="archiveFilter" :options="archiveFilterOptions" option-label="label" option-value="value" :allow-empty="false" size="small" />
                  </div>
                  <div v-if="!archiveRows.rows.length" class="archive-empty faint">{{ archiveFilter === 'diff' ? $t('tools.duplicates.archive.emptyDiff') : $t('tools.duplicates.archive.emptyShared') }}</div>
                  <DataTable v-else :value="archiveRows.rows" data-key="key" size="small" striped-rows scrollable scroll-height="flex" class="tool-table archive-table" :table-style="{ tableLayout: 'fixed', width: '100%' }">
                    <Column :header="$t('tools.duplicates.archive.columns.status')" :style="{ width: '7.5rem' }" :header-style="{ width: '7.5rem' }">
                      <template #body="{ data }"><span class="archive-badge" :class="data.status">{{ $t(`tools.duplicates.archive.state.${data.status}`) }}</span></template>
                    </Column>
                    <Column :header="$t('tools.duplicates.archive.columns.entry')">
                      <template #body="{ data }"><span class="ellipsis archive-entry-name" :title="data.name">{{ data.name }}</span></template>
                    </Column>
                    <Column :header="$t('tools.duplicates.archive.columns.size')" :style="{ width: '6rem' }" :header-style="{ width: '6rem' }">
                      <template #body="{ data }"><span class="faint">{{ sizeText(data.size) }}</span></template>
                    </Column>
                  </DataTable>
                  <div v-if="archiveRows.total > archiveRows.rows.length" class="archive-foot faint small">{{ $t('tools.duplicates.archive.truncated', { shown: archiveRows.rows.length.toLocaleString(), total: archiveRows.total.toLocaleString() }) }}</div>
                </template>
              </div>
              <AppImageCompare v-else :images="mode === 'preview' ? [detail.previewImage] : detail.images" :mode="mode" :labels="mode === 'preview' ? [detail.previewName] : detail.labels" :reset-key="detail.g.key" />
            </div>
            <DataTable :value="detail.members" data-key="key" size="small" striped-rows class="tool-table members" :table-style="{ tableLayout: 'fixed', width: '100%' }" :row-class="(r) => ({ focused: mode === 'preview' ? r.i === detail.p : r.i === detail.o, kept: r.kept })" @row-click="focusMember" @row-dblclick="(e) => openInWindow(e.data.m.id)">
              <Column :header="$t('tools.duplicates.columns.keep')" :style="{ width: '3.36rem' }" :header-style="{ width: '3.36rem' }">
                <template #body="{ data }"><span @click.stop><RadioButton :model-value="data.kept" :value="true" :name="`keep-${data.g.key}`" :aria-label="$t('tools.duplicates.keep.named', { name: data.m.item?.name || '' })" @update:model-value="setKeep(data.g, data.i)" /></span></template>
              </Column>
              <Column header="" :style="{ width: '3.64rem' }" :header-style="{ width: '3.64rem' }">
                <template #body="{ data }"><div v-tooltip.top="data.kept ? $t('tools.duplicates.keep.kept') : $t('tools.duplicates.keep.this')" class="thumb-cell" @click.stop="keepTile(data.g, data.i)"><ToolThumbnail :item="data.m.id" :size="40" /></div></template>
              </Column>
              <Column :header="$t('tools.duplicates.columns.name')">
                <template #body="{ data }">
                  <div class="name-cell">
                    <span class="name">{{ data.m.item?.fileName || data.m.item?.name || '' }}</span>
                    <span class="meta-compact faint">
                      <span :class="{ differs: data.differs.size }">{{ sizeText(data.m.item?.size || 0) }}</span>
                      <template v-if="shapeText(data.m.item)"> · <span :class="{ differs: data.differs.shape }">{{ shapeText(data.m.item) }}</span></template>
                      <template v-if="dateText(data.m.item?.imported)"> · <span :class="{ differs: data.differs.added }">{{ dateText(data.m.item?.imported) }}</span></template>
                    </span>
                    <span v-if="placeText(data.m)" class="faint place">{{ placeText(data.m) }}</span>
                  </div>
                </template>
              </Column>
              <Column :header="$t('tools.duplicates.columns.size')" :style="{ width: '7.55rem' }" :header-style="{ width: '7.55rem' }">
                <template #body="{ data }"><div class="name-cell"><span :class="{ differs: data.differs.size }">{{ sizeText(data.m.item?.size || 0) }}</span><span :class="{ differs: data.differs.shape }">{{ shapeText(data.m.item) }}</span></div></template>
              </Column>
              <Column :header="$t('tools.duplicates.columns.added')" :style="{ width: '6.43rem' }" :header-style="{ width: '6.43rem' }">
                <template #body="{ data }"><span :class="{ differs: data.differs.added }">{{ dateText(data.m.item?.imported) }}</span></template>
              </Column>
              <Column header="" :style="{ width: '3.7rem' }" :header-style="{ width: '3.7rem' }">
                <template #body="{ data }">
                  <div v-if="!data.kept" class="dup-actions" @click.stop>
                    <Button v-if="detail.members.length > 2" severity="secondary" text size="small" v-tooltip.top="$t('tools.duplicates.markOne')" :aria-label="$t('tools.duplicates.markOne')" :disabled="!!busy" @click="notDuplicates(data.g, data.i)"><template #icon><AppIcon name="copy-off" :size="15" /></template></Button>
                    <Button severity="secondary" text size="small" v-tooltip.top="$t('tools.duplicates.results.skip')" :aria-label="$t('tools.duplicates.results.skip')" @click="skip(data.g, data.i)"><template #icon><AppIcon name="x" :size="15" /></template></Button>
                  </div>
                </template>
              </Column>
            </DataTable>
          </div>
        </div>
      </template>
    </template>

    <template #foot>
      <span class="grow faint">{{ summary }}</span>
      <Button :label="$t('tools.duplicates.foot.clear')" severity="secondary" :disabled="(!groups.length && !result && !done) || !!busy || !!job" @click="clearResults" />
      <Button :label="totals.count ? tc('tools.duplicates.foot.apply', totals.count) : $t('tools.duplicates.foot.applyNone')" :disabled="!totals.count || !!busy || !!job" :loading="!!busy" @click="apply" />
    </template>
  </ToolPage>
</template>

<style>
.duplicates-tool .tool-page-side { width: round(20.98rem, 1px); overflow: hidden; }
.duplicates-tool .side-scroll { flex: 1; min-height: 0; overflow-y: auto; display: flex; flex-direction: column; }
.duplicates-tool .method-sum { text-align: right; }
.duplicates-tool .scope { display: flex; flex-direction: column; gap: calc(0.7rem * var(--g)); padding: calc(0.84rem * var(--g)) var(--pane-pad) calc(0.98rem * var(--g)); border-bottom: 1px solid var(--border); }
.duplicates-tool .scope .p-select { width: 100%; }
.duplicates-tool .scope .p-selectbutton { display: flex; }
.duplicates-tool .scope .p-selectbutton .p-togglebutton { flex: 1; }
.duplicates-tool .method-body .p-slider { margin: calc(0.42rem * var(--g)) calc(0.42rem * var(--g)) 0; }
.duplicates-tool .side-more { display: flex; flex-direction: column; gap: calc(0.7rem * var(--g)); padding: calc(0.84rem * var(--g)) var(--pane-pad); }
.duplicates-tool .side-more .p-inputnumber-input { width: 100%; min-width: 0; }
.duplicates-tool .side-more .size-unit-group .unit-select { flex: none; min-width: round(5.8rem, 1px); width: auto; }
.duplicates-tool .side-checks { display: flex; flex-direction: column; gap: calc(0.45rem * var(--g)); padding-top: calc(0.28rem * var(--g)); }
.duplicates-tool .side-foot { display: flex; align-items: center; gap: 0.56rem; padding: calc(0.7rem * var(--g)) var(--pane-pad); border-top: 1px solid var(--border); flex: none; }
.duplicates-tool .side-foot .find { flex: 1; }
.duplicates-tool .note { margin: calc(0.7rem * var(--g)) var(--pane-pad) 0; }
.duplicates-tool .empty { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 0.42rem; text-align: center; padding: 1.68rem; }
.duplicates-tool .empty p { margin: 0; }
.duplicates-tool .results-bar { display: flex; flex-wrap: wrap; align-items: center; gap: calc(0.56rem * var(--g)); padding: calc(0.56rem * var(--g)) var(--pane-pad); border-bottom: 1px solid var(--border); flex: none; }
.duplicates-tool .results-bar .sort { width: round(11.89rem, 1px); }
.duplicates-tool .results-bar .keep { width: round(13.99rem, 1px); }
.duplicates-tool .keep-rule { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); margin-left: auto; }
.duplicates-tool .split { flex: 1; min-height: 0; display: flex; }
.duplicates-tool .groups { width: clamp(round(20rem, 1px), 38%, round(28rem, 1px)); flex: none; border-right: 1px solid var(--border); min-height: 0; display: flex; flex-direction: column; }
.duplicates-tool .groups .p-datatable { flex: 1; min-height: 0; }
.duplicates-tool .groups.wide { flex: 1; width: auto; border-right: 0; }
.duplicates-tool .group-table .p-datatable-tbody > tr { height: round(4.06rem, 1px); cursor: pointer; }
.duplicates-tool .group-table td { vertical-align: middle; }
.duplicates-tool .dup-thumb { width: round(2.9rem, 1px); height: round(2.9rem, 1px); border-radius: calc(6px * var(--r)); overflow: hidden; }
.duplicates-tool .dup-thumb .tool-thumb { width: round(2.9rem, 1px) !important; height: round(2.9rem, 1px) !important; border-radius: calc(6px * var(--r)); }
.duplicates-tool .dup-cell-item { display: flex; flex-direction: column; gap: calc(0.14rem * var(--g)); min-width: 0; }
.duplicates-tool .dup-title { font-weight: 500; min-width: 0; max-width: 100%; }
.duplicates-tool .dup-actions { display: flex; align-items: center; justify-content: flex-end; }
.duplicates-tool .dup-include { display: inline-flex; }
.duplicates-tool .detail { flex: 1; min-width: 0; display: flex; flex-direction: column; min-height: 0; container-type: inline-size; container-name: dup-detail; }
.duplicates-tool .detail-head { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); padding: calc(0.56rem * var(--g)) calc(0.98rem * var(--g)); border-bottom: 1px solid var(--border); }
.duplicates-tool .detail-back { display: none; flex: none; }
.duplicates-tool .compare { flex: 1; min-height: round(11.19rem, 1px); display: flex; flex-direction: column; overflow: hidden; }
.duplicates-tool .compare .curio-compare { flex: 1; min-height: 0; }
.duplicates-tool .archive-compare { flex: 1; min-height: 0; display: flex; flex-direction: column; }
.duplicates-tool .archive-bar { display: flex; align-items: center; flex-wrap: wrap; gap: calc(0.56rem * var(--g)); padding: calc(0.56rem * var(--g)) calc(0.98rem * var(--g)); border-bottom: 1px solid var(--border); flex: none; }
.duplicates-tool .archive-table { flex: 1; min-height: 0; }
.duplicates-tool .archive-entry-name { display: block; min-width: 0; max-width: 100%; }
.duplicates-tool .archive-badge { font-size: 0.85rem; }
.duplicates-tool .archive-badge.shared { color: var(--text-muted); }
.duplicates-tool .archive-badge.onlyA { color: var(--accent); }
.duplicates-tool .archive-badge.onlyB { color: var(--warning); }
.duplicates-tool .archive-empty { flex: 1; display: flex; align-items: center; justify-content: center; padding: 1.4rem; text-align: center; }
.duplicates-tool .archive-foot { padding: calc(0.42rem * var(--g)) calc(0.98rem * var(--g)); border-top: 1px solid var(--border); flex: none; }
.duplicates-tool .members { flex: none; max-height: 40%; overflow: auto; border-top: 1px solid var(--border); }
.duplicates-tool .members td { vertical-align: middle; }
.duplicates-tool .members tr { cursor: pointer; }
.duplicates-tool .members tr.focused > td { background: var(--hover); }
.duplicates-tool .members .differs { color: var(--warning); }
.duplicates-tool .meta-compact { display: none; font-size: 0.85rem; }
@container dup-detail (max-width: 38rem) {
  .duplicates-tool .members :is(th, td):nth-child(4), .duplicates-tool .members :is(th, td):nth-child(5) { display: none; }
  .duplicates-tool .meta-compact { display: block; }
}
@container tool (max-width: 44rem) {
  .duplicates-tool .results-bar :is(.sort, .keep) { flex: 1; width: auto; }
  .duplicates-tool .keep-rule { flex-basis: 100%; }
  .duplicates-tool .groups:not(.wide) { display: none; }
  .duplicates-tool .detail-back { display: inline-flex; }
}
.duplicates-tool .thumb-cell { width: round(2.8rem, 1px); height: round(2.24rem, 1px); cursor: pointer; }
.duplicates-tool .thumb-cell .tool-thumb { width: round(2.8rem, 1px) !important; height: round(2.24rem, 1px) !important; border-radius: calc(4px * var(--r)); }
.duplicates-tool .name-cell { display: flex; flex-direction: column; min-width: 0; gap: calc(0.1rem * var(--g)); }
.duplicates-tool .name { overflow-wrap: anywhere; line-height: 1.3; }
.duplicates-tool .place { font-size: 0.85rem; overflow-wrap: anywhere; }
</style>
