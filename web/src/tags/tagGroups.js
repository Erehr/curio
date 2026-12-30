// Tag groups as a tree: what is inside what, whose colour a group shows, and its rows as a list shows them.
import { computed } from 'vue'
import { S } from '../app/state.js'

/** What a list of tag groups holds; `groups` has each followed by those inside it, as the library lists them. */
export function groupTree(groups) {
  const byId = new Map(groups.map((g) => [g.id, g]))
  const kids = new Map()
  for (const g of groups) {
    const parent = byId.has(g.parent_id) ? g.parent_id : null
    if (!kids.has(parent)) kids.set(parent, [])
    kids.get(parent).push(g)
  }
  const trail = (id) => {
    const out = []
    for (let g = byId.get(id); g; g = byId.get(g.parent_id)) out.unshift(g)
    return out
  }
  return {
    byId,
    kidsOf: (id) => kids.get(id ?? null) || [],
    /** The group and those it is in, from the top. */
    trail,
    path: (id) => trail(id).map((g) => g.name).join(' / '),
    depth: (id) => trail(id).length - 1,
    /** Its own colour, else that of the group it is in. */
    color: (id) => trail(id).findLast((g) => g.color)?.color || null,
    /** The ids of a group and of all inside it. */
    within: (id) => {
      const out = new Set([id])
      for (const at of out) for (const g of kids.get(at) || []) out.add(g.id)
      return out
    },
  }
}

/** How many tags each group has with those inside it, each tag once; and how many are in none. */
export function countTags(tree, tags) {
  const byGroup = new Map()
  let none = 0
  for (const tag of tags) {
    if (!tag.group_ids?.length) none++
    else for (const id of new Set(tag.group_ids.flatMap((g) => tree.trail(g).map((x) => x.id)))) byGroup.set(id, (byGroup.get(id) || 0) + 1)
  }
  return { byGroup, none }
}

/** The open library's groups. */
export const tagTree = computed(() => groupTree(S.sidebar.tagGroups))
