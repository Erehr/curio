// The duplicate finder's page logic, without the page: groups as the search answers them, which member each rule keeps, how members match the kept one, and what removing the others frees.

export const WAYS = ['content', 'looks', 'covers', 'video', 'sound', 'archive']
/** The loosest similarity the search takes for each way, and the one unless set. */
export const RANGE = { looks: [0.8, 0.9], covers: [0.8, 0.9], video: [0.7, 0.9], sound: [0.4, 0.7], archive: [0.5, 0.9] }
export const MIN_SIZE_UNITS = ['kb', 'mb']
export const SIZE_DIFF_UNITS = ['kb', 'mb', 'pct']

/** The settings as last used, with what is missing filled in. */
export function complete(v = {}) {
  const ways = v.ways || {}
  const way = (w, on) => ({ on: ways[w]?.on ?? on, t: Math.min(1, Math.max(RANGE[w]?.[0] ?? 1, ways[w]?.t ?? RANGE[w]?.[1] ?? 1)) })
  const minSizeUnit = MIN_SIZE_UNITS.includes(v.minSizeUnit) ? v.minSizeUnit : 'kb'
  const minSize = Math.max(0, Number(v.minSize ?? v.minKb) || 0)
  const sizeDiffUnit = SIZE_DIFF_UNITS.includes(v.sizeDiffUnit) ? v.sizeDiffUnit : 'kb'
  const rawDiff = v.sizeDiff == null || v.sizeDiff === '' ? null : Math.max(0, Number(v.sizeDiff))
  const sizeDiff = rawDiff != null && Number.isFinite(rawDiff) ? (sizeDiffUnit === 'pct' ? Math.min(100, rawDiff) : rawDiff) : null
  return {
    ways: { content: way('content', true), looks: way('looks', true), covers: { ...way('covers', false), sameExt: ways.covers?.sameExt ?? true }, video: way('video', false), sound: way('sound', false), archive: way('archive', false) },
    scope: ['library', 'shown', 'selected', 'folder'].includes(v.scope) ? v.scope : 'library',
    against: v.against === 'library' ? 'library' : 'each',
    minSize,
    minSizeUnit,
    sizeDiff,
    sizeDiffUnit,
    keep: KEEP_RULES.some((r) => r.value === v.keep) ? v.keep : 'biggest',
    combine: v.combine !== false,
    rename: v.rename !== false,
  }
}

/** What `duplicates.find` takes for these settings, the scope aside. */
export function findArgs(s) {
  const on = WAYS.filter((w) => s.ways[w].on)
  const thresholds = Object.fromEntries(on.filter((w) => w !== 'content').map((w) => [w, s.ways[w].t]))
  const min = s.minSize ? { minSize: Math.round(s.minSize * (s.minSizeUnit === 'mb' ? 1048576 : 1024)) } : {}
  const diff = s.sizeDiff == null ? {} : s.sizeDiffUnit === 'pct' ? { maxSizeDiff: Math.min(100, s.sizeDiff) / 100 } : { maxSizeDiffBytes: Math.round(s.sizeDiff * (s.sizeDiffUnit === 'mb' ? 1048576 : 1024)) }
  return { ways: on, thresholds, ...(s.ways.covers.on ? { coverSameExt: !!s.ways.covers.sameExt } : {}), ...min, ...diff }
}

/** A search's group made ready for the page: its members with their items, the links between them by pair, and whether all of them are identical. */
export function prepare(g, items, key) {
  const members = g.members.map((m) => ({ ...m, item: items.get(m.id) || null }))
  const links = new Map()
  for (const [a, b, way, score] of g.links) links.set(pairKey(a, b), { way, score })
  const identical = members.every((m) => m.same != null && m.same === members[0].same)
  return { key, members, links, identical, keep: 0, remove: new Set(), include: !isOptional({ links }), touched: false }
}

/** Whether a group has the same file with other files grouped into each, which is only ever put away on purpose. */
export const isOptional = (g) => [...g.links.values()].some((l) => l.way === 'primary')

const pairKey = (a, b) => (a < b ? `${a}-${b}` : `${b}-${a}`)

/** How member `i` matches member `j`: identical, or the link between them. */
export function relation(g, i, j) {
  if (i === j) return null
  const a = g.members[i]
  const b = g.members[j]
  if (a.same != null && a.same === b.same) return { way: 'content', score: 1 }
  return g.links.get(pairKey(i, j)) || null
}

/** The strongest match way and similarity in a group, for its label. */
export function matchInfo(g) {
  if (g.identical) return { way: 'content', score: 1 }
  let best = null
  for (const l of g.links.values()) if (!best || l.score > best.score || (l.score === best.score && WAYS.indexOf(l.way) < WAYS.indexOf(best.way))) best = l
  return best || { way: 'looks', score: 1 }
}

/** The best similarity in a group that isn't identical, for sorting. */
export function likeness(g) {
  return matchInfo(g).score
}

/** A group without some of its members, the choices for the rest as they were, or null when fewer than two are left; `keep` is -1 when the kept one went. */
export function without(g, members) {
  const at = g.members.map((_, i) => i).filter((i) => !members.includes(i))
  if (at.length < 2) return null
  const left = prepare({ members: at.map((i) => g.members[i]), links: [] }, new Map(g.members.map((m) => [m.id, m.item])), g.key)
  at.forEach((a, i) => at.forEach((b, j) => {
    const r = i < j && relation(g, a, b)
    if (r && r.way !== 'content') left.links.set(pairKey(i, j), r)
  }))
  left.keep = at.indexOf(g.keep)
  left.remove = new Set(at.map((a, i) => (g.remove.has(a) ? i : -1)).filter((i) => i >= 0))
  left.include = g.include
  left.touched = g.touched
  return left
}

const pixels = (it) => (it?.width || 0) * (it?.height || 0)
const byBiggest = (a, b) => pixels(b.item) - pixels(a.item) || (b.item?.size || 0) - (a.item?.size || 0) || (a.item?.imported || 0) - (b.item?.imported || 0)

/** How each rule picks the item to keep: the first after sorting, ties going to the biggest picture and then the oldest. */
export const KEEP_RULES = [
  { value: 'biggest', order: byBiggest },
  { value: 'largest', order: (a, b) => (b.item?.size || 0) - (a.item?.size || 0) || byBiggest(a, b) },
  { value: 'smallest', order: (a, b) => (a.item?.size || 0) - (b.item?.size || 0) || byBiggest(a, b) },
  { value: 'oldest', order: (a, b) => (a.item?.imported || 0) - (b.item?.imported || 0) || byBiggest(a, b) },
  { value: 'newest', order: (a, b) => (b.item?.imported || 0) - (a.item?.imported || 0) || byBiggest(a, b) },
  { value: 'rated', order: (a, b) => (b.item?.rating || 0) - (a.item?.rating || 0) || (b.item?.tags?.length || 0) - (a.item?.tags?.length || 0) || byBiggest(a, b) },
  { value: 'store', order: (a, b) => Number(b.store) - Number(a.store) || byBiggest(a, b) },
  { value: 'linked', order: (a, b) => Number(a.store) - Number(b.store) || byBiggest(a, b) },
  { value: 'folder', order: byBiggest },
]

/** The member a rule keeps; with `folder`, one in that folder first. */
export function keeper(g, rule, folder = null) {
  const r = KEEP_RULES.find((x) => x.value === rule) || KEEP_RULES[0]
  const order = rule === 'folder' && folder != null ? (a, b) => Number(inFolder(b, folder)) - Number(inFolder(a, folder)) || byBiggest(a, b) : r.order
  const ranked = g.members.map((m, i) => ({ ...m, i })).filter((m) => m.item).sort(order)
  return ranked.length ? ranked[0].i : 0
}

const inFolder = (m, folder) => (m.item?.folders || []).some((f) => f.id === folder)

/** The members moved to the trash: all but the kept one and those kept too. */
export const removed = (g) => g.members.map((_, i) => i).filter((i) => i !== g.keep && !g.remove.has(i))

/** What removing a group's copies frees once the trash is emptied: files in the library's own folder only, each file once, none that a kept member is a hard link of. `stay` counts copies linked in place, whose files stay where they are. */
export function freed(g) {
  const gone = new Set(removed(g))
  const keptFiles = new Set(g.members.filter((m, i) => !gone.has(i) && m.file != null).map((m) => m.file))
  const counted = new Set()
  let bytes = 0
  let stay = 0
  for (const i of gone) {
    const m = g.members[i]
    if (!m.store) {
      stay++
      continue
    }
    if (m.file != null) {
      if (keptFiles.has(m.file) || counted.has(m.file)) continue
      counted.add(m.file)
    }
    bytes += m.item?.size || 0
  }
  return { bytes, stay, count: gone.size }
}

/** What `duplicates.resolve` takes for an included group: the kept item, the copies removed, and those of them found identical to it. */
export function settleArgs(g) {
  const gone = removed(g)
  return { keep: g.members[g.keep].id, remove: gone.map((i) => g.members[i].id), identical: gone.filter((i) => relation(g, i, g.keep)?.way === 'content').map((i) => g.members[i].id) }
}

export const SORTS = [
  { value: 'space', order: (a, b) => freed(b).bytes - freed(a).bytes || b.members.length - a.members.length },
  { value: 'copies', order: (a, b) => b.members.length - a.members.length || freed(b).bytes - freed(a).bytes },
  { value: 'alike', order: (a, b) => likeness(a) - likeness(b) },
  { value: 'name', order: (a, b) => (a.members[a.keep].item?.name || '').localeCompare(b.members[b.keep].item?.name || '', undefined, { sensitivity: 'base', numeric: true }) },
]

export function dateText(ms) {
  if (!ms) return ''
  const d = new Date(ms)
  return `${d.getFullYear()}/${String(d.getMonth() + 1).padStart(2, '0')}/${String(d.getDate()).padStart(2, '0')}`
}
