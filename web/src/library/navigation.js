// Where the window is: the scope, filters set from an item, and going back and forward.
import { markRaw, toRaw } from 'vue'
import { call } from '../platform/ipc.js'
import { S, emptyFilters } from '../app/state.js'
import { t } from '../shared/i18n.js'
import { toast } from '../app/notify.js'
import { clearSelection, selectOnly, stopPicking } from './selection.js'
import { filterKindOf, filtersPage, viewOf } from '../filters/query.js'
import { fieldName, quote } from '../filters/smartRules.js'
import { indexOf, landAt, requestSearch, searched } from './results.js'

const PLACE = 'curio.place'
const WITH_UID = { folder: 'folders', smart: 'smart', tagGroup: 'tagGroups' }

/** The card of the item shown nearest to the middle of the window, which may be the gap between two. */
function inTheMiddle() {
  const [x, y] = [innerWidth / 2, innerHeight / 2]
  const away = (r) => Math.hypot(Math.max(r.left - x, x - r.right, 0), Math.max(r.top - y, y - r.bottom, 0))
  const all = [...document.querySelectorAll('[data-item]')].map((el) => ({ el, away: away(el.getBoundingClientRect()) }))
  return all.reduce((best, one) => (best && best.away <= one.away ? best : one), null)?.el
}

/** Notes what the window shows, for a page that starts anew on the same library, or in `storage` for an app that is begun again. Its ids may mean other items then, so by those that stay. */
export function notePlace(storage = sessionStorage) {
  const { kind, id, ids } = S.scope
  const uid = S.sidebar[WITH_UID[kind]]?.find((x) => x.id === id)?.uid
  const item = S.items.get(S.viewer?.id ?? Number(inTheMiddle()?.dataset.item))?.uid
  storage.setItem(PLACE, JSON.stringify({ library: S.startup.current, scope: uid || (!id && !ids) ? { kind, uid } : null, search: S.search, filters: S.filters, item, open: !!S.viewer }))
}
/** What `notePlace` noted of this library, once. */
export function notedPlace() {
  const place = JSON.parse(sessionStorage.getItem(PLACE) || 'null')
  sessionStorage.removeItem(PLACE)
  return place?.library === S.startup.current ? place : null
}
/** Takes over the place noted before Android ended the app, or drops it if the person closed the app themselves. */
export function pickUpPlace(ended) {
  const place = localStorage.getItem(PLACE)
  localStorage.removeItem(PLACE)
  if (ended && place) sessionStorage.setItem(PLACE, place)
}
/** Shows a noted place, once the sidebar is there. */
export async function backToPlace({ scope, search, filters, item, open }) {
  const id = scope?.uid ? S.sidebar[WITH_UID[scope.kind]].find((x) => x.uid === scope.uid)?.id : 0
  if (scope && id != null) {
    S.scope = { kind: scope.kind, id }
    S.search = search
    Object.assign(S.filters, filters)
  }
  requestSearch()
  await searched()
  const [row] = item ? await call('item_summaries_by_uid', { uids: [item] }).catch(() => []) : []
  const i = row ? indexOf(row.id) : null
  if (i == null || S.viewer) return
  S.revealAt = i
  if (!open) return
  selectOnly(row.id, i)
  S.viewer = { index: i, id: row.id }
}

// Clicking a value on an item shows the whole library through the matching filter chip, where it can be seen, widened or taken off; holding Ctrl/Cmd adds to the active filters instead of replacing them.
function showAllWith(set, add = false) {
  if (add) {
    S.view = S.scope.view || 'grid'
    S.viewer = null
  } else showAll()
  set(S.filters)
  requestSearch()
}
export function filterByTag(name, add = false) {
  showAllWith((f) => {
    if (!add) return Object.assign(f, { tags: [name], tagsNot: [], untagged: null })
    if (f.tagsNot.includes(name)) f.tagsNot.splice(f.tagsNot.indexOf(name), 1)
    if (f.untagged === true) f.untagged = null
    if (!f.tags.includes(name)) {
      if (f.tags.length === 1 && f.tagRule === 'OR') f.tagRule = 'AND'
      f.tags.push(name)
    }
  }, add)
}
export function filterByFolder(name, add = false) {
  showAllWith((f) => {
    if (!add) return Object.assign(f, { folders: [name], foldersNot: [] })
    if (f.foldersNot.includes(name)) f.foldersNot.splice(f.foldersNot.indexOf(name), 1)
    if (!f.folders.includes(name)) f.folders.push(name)
  }, add)
}
/** Show All through the field's filter, set the way that filter asks: the value itself, a range of just it, or the text it contains. */
export function filterByField(key, value, add = false) {
  const field = S.sidebar.fields.find((x) => x.key === key)
  const kind = field ? filterKindOf(field) : 'list'
  showAllWith((f) => {
    const prev = add ? f.fieldPick[key] : null
    const pick = prev ? { values: [...(prev.values || [])], not: [...(prev.not || [])], contains: prev.contains || '', min: prev.min ?? null, max: prev.max ?? null, has: prev.has ?? null, ...(prev.ranges ? { ranges: { ...prev.ranges } } : {}) } : { values: [], not: [], contains: '', min: null, max: null, has: null }
    if (kind === 'range' && !Number.isNaN(Number(value))) {
      const num = Number(value)
      if (prev && (pick.min != null || pick.max != null)) {
        pick.min = pick.min != null ? Math.min(pick.min, num) : num
        pick.max = pick.max != null ? Math.max(pick.max, num) : num
      } else pick.min = pick.max = num
    } else if (kind === 'text') {
      const term = `"${String(value).replace(/"/g, '')}"`
      if (pick.contains) {
        if (!pick.contains.includes(term)) pick.contains = `${pick.contains}, ${term}`
      } else pick.contains = term
    } else if (kind === 'has') {
      pick.has = true
    } else {
      if (pick.not.includes(value)) pick.not.splice(pick.not.indexOf(value), 1)
      if (!pick.values.includes(value)) pick.values.push(value)
    }
    f.fieldPick[key] = pick
  }, add)
}

/** Clear the filters; the lock goes with them. */
export function resetFilters() {
  Object.assign(S.filters, emptyFilters())
  S.filterLock = false
}

// ------------------------------------------------------------------ navigation

/** The key of the View plugin on show, by its page or by the items it listed in the grid; null for the library's own views. */
export const shownView = () => (S.view.startsWith('view:') ? S.view : S.view === 'grid' && S.scope.kind === 'listed' ? S.scope.path : null)

/** What is on show, for Back and Forward, with its search, its filters and how far it is scrolled; `tags` is what the Tags view over it lists. */
function shownNow() {
  const now = { ...S.scope, search: S.search, filters: JSON.parse(JSON.stringify(toRaw(S.filters))) }
  return S.view === 'tags' ? { ...now, tags: S.tagPlace, at: document.querySelector('.tagsview .cols')?.scrollTop, under } : { ...now, at: scrolledTo() }
}
/** How far the results under the Tags view are scrolled. */
let under = null
/** How far the results are scrolled, by an item in sight as their cards may have another size by then; nothing at the top. */
function scrolledTo() {
  if (S.viewer) return { id: S.viewer.id, i: S.viewer.index }
  const el = inTheMiddle()
  if (!el) return null
  const at = { id: Number(el.dataset.item), i: Number(el.dataset.at) }
  const scroller = el.closest('.scroller')
  // the Spectrum moves both ways, and shows the item in the middle again
  if (!scroller) return at
  return scroller.scrollTop > 0 ? { ...at, y: el.getBoundingClientRect().top - scroller.getBoundingClientRect().top, top: scroller.scrollTop } : null
}
/** How many steps Back and Forward each keep, as a library can stay open for weeks. */
const STEPS = 100
function keepStep(list, step) {
  list.push(step)
  if (list.length > STEPS) list.shift()
}
function leaveScope(was = shownNow()) {
  keepStep(S.back, was)
  S.fwd = []
}
function showList(key, was) {
  // the page and the lists of one view take each other's place, and Back leads out of them all, except from a page with items of its own
  if (shownView() !== key || S.scope.view === key || (S.view === key && !filtersPage())) leaveScope(was)
  const { ids, title } = S.viewLists[key]
  S.scope = { kind: 'listed', id: 0, ids, path: key, title }
  S.view = 'grid'
  requestSearch()
}

/** What a View plugin's page is about: the whole library, or what the view's own `query` finds there. */
const pageScope = (key) => (viewOf(key)?.query == null ? { kind: 'all', id: 0 } : { kind: 'all', id: 0, view: key })

/** No row of the sidebar stays selected behind a page, where Delete would still remove it. */
const leaveSide = () => (S.sideSel = { kind: null, ids: [], anchor: null })

/** Goes to a View plugin: to the items it listed last, or its page. Asked for its list once more, it starts over at the page. */
export function showView(key, startOver = true) {
  const on = shownView() === key
  if (on && startOver && S.viewer) return void (S.viewer = null)
  leaveSide()
  const was = shownNow()
  // filters picked on its page are for the list to come
  if (!S.filterLock && (startOver || !on)) {
    resetFilters()
    if (viewOf(key)?.search == null) S.search = ''
  }
  if (on && startOver && S.viewLists[key]) {
    delete S.viewSearch[key]
    return listInView(key, null)
  }
  S.viewer = null
  if (S.viewLists[key]) return showList(key, was)
  S.view = key
  if (!filtersPage()) return
  if (!on) {
    leaveScope(was)
    S.scope = pageScope(key)
  }
  requestSearch()
}

/** What a View plugin lists from now on, null for its page; answers whether it is on show. */
export function listInView(key, list) {
  const on = shownView() === key
  if (list) S.viewLists[key] = list
  else delete S.viewLists[key]
  if (!on) return false
  if (list) showList(key)
  else if (S.scope.kind === 'listed') {
    if (S.back.at(-1)?.view === key) S.back.pop()
    S.scope = pageScope(key)
    S.view = key
    requestSearch()
  }
  return true
}

export function setScope(kind, id = 0, ids = null, path = null) {
  if (S.scope.kind === kind && S.scope.id === id && S.scope.path === (path ?? undefined) && S.view === 'grid' && !ids && !S.scope.ids) {
    // the view already shows it: an item open in the viewer closes, back to the same place with its search and filters
    if (S.viewer && !S.itemWindow) S.viewer = null
    return
  }
  leaveScope()
  S.scope = ids ? { kind, id, ids } : path != null ? { kind, id, path } : { kind, id }
  // rows selected in the sidebar stay lit only while they are what the view shows
  const sel = S.sideSel
  if (sel.kind && !(ids ? ids.every((i) => sel.ids.includes(i)) : sel.kind === kind && sel.ids.includes(id))) S.sideSel = { kind: null, ids: [], anchor: null }
  startClean()
}
/** The scope just set, in the grid or on its View plugin's page. A locked filter comes along; otherwise each view starts clean. */
function startClean(keep = S.filterLock) {
  if (!keep) {
    resetFilters()
    S.search = ''
  }
  S.view = (viewOf(S.scope.view) && S.scope.view) || 'grid'
  S.viewer = null
  requestSearch()
}

/** The Tags view, at all tags or a group's. */
export function showTags(place = 'all') {
  leaveSide()
  if (S.view !== 'tags') under = scrolledTo()
  S.tagPlace = place
  S.view = 'tags'
  S.viewer = null
}

/** The items of a tag, or of any of several, which All shows through the filter as no view is theirs. */
export function showTagged(tags) {
  if (tags.length === 1) return setScope('tag', tags[0].id)
  showAllWith((f) => Object.assign(f, { tags: tags.map((x) => x.name), tagsNot: [], untagged: null, tagRule: 'OR' }))
}

/** All, without the search and the filters that aren't locked, also when All is what is shown. */
export function showAll() {
  setScope('all')
  startClean()
}

/** What the view holds without these items; nothing where a size isn't known, until the search says. */
function summaryWithout(r, gone) {
  const rows = r.summary ? [...new Set(r.ids.filter((id) => gone.has(id)))].map((id) => S.items.get(id)) : []
  if (!r.summary || rows.some((it) => !it)) return null
  const kinds = r.summary.kinds.map((k) => ({ ...k, count: k.count - rows.filter((it) => it.kind === k.kind).length }))
  return { ...r.summary, size: r.summary.size - rows.reduce((n, it) => n + it.size, 0), kinds: kinds.filter((k) => k.count > 0) }
}

/** Take items off the screen at once; the selection moves to whatever took their place. */
export function removeFromView(ids) {
  const gone = new Set(ids)
  const r = S.results
  const keep = []
  let first = null
  for (let i = 0; i < r.ids.length; i++) {
    if (gone.has(r.ids[i])) {
      if (first == null) first = i
    } else keep.push(i)
  }
  let groups = null
  if (r.groups) {
    groups = []
    let start = 0
    for (const g of r.groups) {
      let count = 0
      const end = g.start + g.count
      for (let i = g.start; i < end; i++) if (!gone.has(r.ids[i])) count++
      if (count > 0) {
        groups.push({ ...g, start, count })
        start += count
      }
    }
  }
  const left = Uint32Array.from(keep, (i) => r.ids[i])
  S.results = markRaw({ ids: left, aspects: Float32Array.from(keep, (i) => r.aspects[i]), cardMeta: r.cardMeta ? Uint8Array.from(keep, (i) => r.cardMeta[i]) : null, groups, summary: summaryWithout(r, gone), total: r.total === r.ids.length ? left.length : new Set(left).size })
  S.resultsVer++
  // an item on show that was no longer listed went from where it had been
  if (first == null && S.viewer?.away && gone.has(S.viewer.id)) first = keep.findIndex((i) => i >= S.viewer.index)
  const next = keep.length ? Math.min(first < 0 ? keep.length - 1 : first ?? 0, keep.length - 1) : null
  if (next == null) {
    S.viewer = null
    return clearSelection()
  }
  // a page lists items in an order of its own, so what comes next here isn't next there
  if (S.view.startsWith('view:') && !S.viewer) return clearSelection()
  // nothing takes the place of items picked by touch
  if (S.picking && !S.viewer) return stopPicking()
  const id = S.results.ids[next]
  selectOnly(id, next)
  if (S.viewer) S.viewer = { index: next, id }
}

export const fileGone = (id) => {
  const it = S.items.get(id)
  return !!it && it.status !== 'Ok'
}

/** Says so when an item's file can't be read, as a viewer opened on it would show nothing. */
export function unreadable(id) {
  if (!fileGone(id)) return false
  const it = S.items.get(id)
  const offline = it.status === 'Offline'
  toast(offline ? t('library.offline', { name: it.title }) : t('library.missing', { name: it.title }), 'warn')
  return true
}
/** A plugin's format that opens as a filter (`open.show_with`), for this item's extension. */
export const openAsFilter = (it) => it && S.contrib.opensAsFilter?.find((x) => x.exts.includes(String(it.ext).toLowerCase()))
/** All, through the first of these fields set to this file's name as other items record it, the one more items record it in winning. */
export async function showMadeWith(id, fields) {
  const d = fields?.length && (await call('asset_detail', { id }).catch(() => null))
  if (!d) return
  const stem = d.asset.name.replace(/\.[^.]+$/, '')
  const counts = await Promise.all(fields.map((k) => call('item.count', { query: `${fieldName(k)} = ${quote(stem)}` }).then((r) => r.count, () => 0)))
  filterByField(fields[counts.indexOf(Math.max(...counts))], stem)
}

// a view of several folders or locations has them selected in the sidebar
const sideSelOf = (scope) => (scope.ids && scope.kind !== 'listed' ? { kind: scope.kind === 'folders' ? 'folder' : 'root', ids: [...scope.ids], anchor: scope.ids[scope.ids.length - 1] } : { kind: null, ids: [], anchor: null })

/** The View plugin a scope is from, by its page or a list of it. */
const viewKeyOf = (scope) => scope.view ?? (scope.kind === 'listed' ? scope.path : null)

/** Shows a view been to before; the one left goes to `to`. A View plugin's page and what was listed from it share their search and filters. */
function showAgain({ tags, at, under: below, search, filters, ...scope }, to) {
  const shared = viewKeyOf(scope) != null && viewKeyOf(scope) === viewKeyOf(S.scope)
  keepStep(to, shownNow())
  S.scope = scope
  if (scope.view) delete S.viewLists[scope.view]
  else if (scope.kind === 'listed') S.viewLists[scope.path] = { ids: scope.ids, title: scope.title }
  S.sideKey = null
  S.sideSel = sideSelOf(scope)
  const keep = S.filterLock || shared
  startClean(keep)
  if (!keep) {
    S.search = search
    Object.assign(S.filters, filters)
  }
  landAt(tags == null ? at : below)
  // a group removed since gives way to all tags
  if (tags != null) {
    showTags(typeof tags === 'number' && !S.sidebar.tagGroups.some((g) => g.id === tags) ? 'all' : tags)
    S.tagTop = at || null
    under = below
  }
}

export function goBack() {
  if (S.viewer) {
    S.viewer = null
    return
  }
  // under the Tags view is what it was opened from
  if (S.view === 'tags') {
    S.view = S.scope.view || 'grid'
    S.sideSel = sideSelOf(S.scope)
  }
  else if (S.back.length) showAgain(S.back.pop(), S.fwd)
}

export function goForward() {
  if (S.fwd.length) showAgain(S.fwd.pop(), S.back)
}

export function scopeTitle() {
  const { kind, id } = S.scope
  if (S.view === 'tags') return S.tagTitle || t('library.allTags', { count: S.sidebar.tags.length })
  const view = shownView()
  if (view) return (view !== S.view && S.scope.title) || S.contrib.views?.find((v) => `view:${v.plugin}/${v.id}` === view)?.title || t('library.plugin')
  if (['all', 'favorites', 'uncategorized', 'untagged', 'recent', 'random', 'trash', 'missing'].includes(kind)) return t(`library.views.${kind}`)
  const find = (list) => list.find((x) => x.id === id)
  if (kind === 'folder') return find(S.sidebar.folders)?.name || t('library.views.folder')
  if (kind === 'smart') return find(S.sidebar.smart)?.name || t('library.views.smart')
  if (kind === 'smartBucket') {
    const sf = find(S.sidebar.smart)
    const v = S.scope.path || ''
    const label = sf?.group_by === 'rating' ? (v === 'favorite' ? t('filters.bar.favorite') : v === 'explicit' ? t('filters.bar.explicit') : Number(v) ? `${v} ★` : t('filters.value.none')) : sf?.group_by === 'kind' ? t(`filters.kindNames.${v}`) : sf?.group_by === 'ext' ? v.toUpperCase() : v
    return sf ? `${sf.name} › ${label}` : label
  }
  if (kind === 'tagGroup') return find(S.sidebar.tagGroups)?.name || t('library.views.tagGroup')
  if (kind === 'tag') return '# ' + (find(S.sidebar.tags)?.name || t('library.views.tag'))
  if (kind === 'root') return find(S.sidebar.roots)?.label || t('library.views.root')
  if (kind === 'rootdir') return S.scope.path?.split('/').pop() || t('library.views.folder')
  if (kind === 'folders') return t('library.views.folders', { count: S.scope.ids?.length || 0 })
  if (kind === 'roots') return t('library.views.roots', { count: S.scope.ids?.length || 0 })
  return t('library.views.all')
}
