// What the open view already says of everything in it, so that no filter asks for it again: a folder's view that its items are in that folder, a tag's that they have that tag.
// Every view is read as a query, a View plugin's own as much as Curio's, so none needs an entry here for each filter.
// Smart folders are left out: they are rules, not the view of a value.
import { computed } from 'vue'
import { S } from '../app/state.js'
import { folderByRef } from '../tags/tags.js'
import { tagTree } from '../tags/tagGroups.js'
import { viewOf } from './query.js'
import { allProps, QUERY_PROP, queryToRules, quote, ruleKey, ruleType } from './smartRules.js'

function viewQuery() {
  const { kind, id, ids, view } = S.scope
  const folders = (ids || [id]).map((x) => folderByRef(x)?.uid).filter(Boolean)
  switch (kind) {
    case 'all': return viewOf(view)?.query
    case 'favorites': return 'favorite = 1'
    case 'untagged': return 'tag IS EMPTY'
    case 'uncategorized': return 'folder IS EMPTY'
    case 'folder': case 'folders': return folders.length ? `folder IN (${folders.map(quote).join(', ')})` : ''
    case 'tag': case 'tagGroup': {
      const groups = kind === 'tagGroup' && tagTree.value.within(id)
      const tags = S.sidebar.tags.filter((x) => (groups ? x.group_ids?.some((g) => groups.has(g)) : x.id === id))
      // a group of one tag is that tag's view as well
      return tags.length === 1 ? `tag = ${quote(tags[0].name)}` : 'tag IS NOT EMPTY'
    }
  }
  return ''
}

const low = (v) => String(v).toLowerCase()
const uidOf = (v) => folderByRef(v)?.uid ?? v
/** A folder and those it is in, which a filter by one of them finds it through as well. */
export function lineage(ref) {
  const out = []
  for (let f = folderByRef(ref), i = 0; f && i < 64; f = folderByRef(f.parent_id), i++) out.push(f.uid)
  return out
}
function inside(ref) {
  const own = folderByRef(ref)?.uid
  return own ? S.sidebar.folders.filter((f) => lineage(f.uid).includes(own)).map((f) => f.uid) : []
}

// by property: the values everything in the view has (`yes`) and those nothing has (`no`), by their lowercase text, and whether it has any at all (`any`), null while not known
const facts = computed(() => {
  const out = new Map()
  const props = allProps(S.sidebar.fields)
  const of = (prop) => out.get(low(prop)) || out.set(low(prop), { yes: new Map(), no: new Map(), any: null }).get(low(prop))
  const has = (prop, list) => {
    for (const v of list) of(prop).yes.set(low(v), v)
    if (list.length) of(prop).any = true
  }
  const lacks = (prop, list) => list.forEach((v) => of(prop).no.set(low(v), v))
  const note = (r) => {
    const prop = ruleKey(r)
    const type = ruleType(r, props)
    // a kind of field whose rows have no such choice, as a date's
    const empty = prop === QUERY_PROP[0] && r.value.match(/^(?:field\.)?([\w.]+)\s+IS\s+(NOT\s+)?EMPTY$/i)
    if (empty) return void (of(empty[1]).any = !!empty[2])
    if (r.op === 'IS EMPTY' || r.op === 'IS NOT EMPTY') return void (of(prop).any = r.op === 'IS NOT EMPTY')
    if (prop === 'tag_count' && Number(r.value) === 0 && (r.op === '=' || r.op === '>')) return void (of('tag').any = r.op === '>')
    const list = Array.isArray(r.value) ? r.value : [r.value]
    if (type === 'folders') {
      // in one of several folders is in what holds them all
      if (r.op === 'IN') has(prop, list.map(lineage).reduce((a, b) => a.filter((v) => b.includes(v))))
      else if (r.op === 'HAS ALL') has(prop, list.flatMap(lineage))
      else if (r.op === 'HAS NONE') lacks(prop, list.flatMap(inside))
    } else if (['HAS ALL', 'EXACTLY'].includes(r.op) || (r.op === 'IN' && list.length === 1)) has(prop, list)
    else if (r.op === 'HAS NONE') lacks(prop, list)
    else if (r.op === '=' || r.op === '!=') {
      const v = type === 'bool' || type === 'yesno' ? Number(r.value === 'true' || r.value === '1') : type === 'num' ? Number(r.value) : r.value
      if (r.op === '=') has(prop, [v])
      else lacks(prop, [v])
    }
  }
  const { match, truth, rules } = queryToRules(viewQuery(), S.sidebar.fields)
  if (truth === 'true' && (match === 'all' || rules.length === 1)) rules.filter((r) => !r.group).forEach(note)
  return out
})

/** Whether everything in the open view has this value of a property (true), nothing can (false), or a filter by it says something (null). Without a value: whether everything has one at all. */
export function settled(prop, value = null) {
  const f = facts.value.get(low(prop))
  if (!f || value == null) return f?.any ?? null
  const k = low(prop === 'folder' ? uidOf(value) : value)
  return f.yes.has(k) ? true : f.no.has(k) || f.any === false ? false : null
}
/** The same of a property that is on or off. */
export const settledFlag = (prop) => settled(prop, 1) ?? (settled(prop, 0) === true ? false : null)
/** The values everything in the open view has. */
export const settledValues = (prop) => [...(facts.value.get(low(prop))?.yes.values() || [])]

const LISTS = { kinds: 'kind', exts: 'ext', shapes: 'shape', ratings: 'rating', tags: 'tag', folders: 'folder', folderColors: 'folder_color' }
const FLAGS = { favorite: 'favorite', explicit: 'explicit', animated: 'animated' }
const FILLED = { noteHas: 'annotation', urlHas: 'url' }
const ranged = (c, v) => c.ranges?.[v]?.min != null || c.ranges?.[v]?.max != null

/** The filters without what the open view settles by itself, as one kept while moving to another view may hold: what the query asks and the chips tell. */
export const narrowing = computed(() => {
  const f = S.filters
  if (!facts.value.size) return f
  const out = { ...f, fieldPick: { ...f.fieldPick } }
  for (const [k, prop] of Object.entries(LISTS)) for (const list of [k, k + 'Not']) out[list] = f[list].filter((v) => settled(prop, v) == null)
  for (const [k, prop] of Object.entries(FLAGS)) if (settledFlag(prop) != null) out[k] = null
  for (const [k, prop] of Object.entries(FILLED)) if (settled(prop) != null) out[k] = null
  if (settled('color', 'grayscale') != null) out.gray = null
  if (settled('tag') != null) out.untagged = null
  // exactly these tags counts the ones the view is of
  if (f.tagRule === 'EQUAL') out.tags = [...settledValues('tag'), ...out.tags]
  for (const [key, c] of Object.entries(f.fieldPick)) {
    if (c && facts.value.has(low(key))) out.fieldPick[key] = { ...c, values: (c.values || []).filter((v) => settled(key, v) == null || ranged(c, v)), not: (c.not || []).filter((v) => settled(key, v) == null), has: settled(key) == null ? c.has : null }
  }
  return out
})
