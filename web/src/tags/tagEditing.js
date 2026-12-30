// Renaming, adding, dragging and the menus of tags and tag groups, for each list that shows them.
import { ref } from 'vue'
import { S, tagGroupOpen } from '../app/state.js'
import { t } from '../shared/i18n.js'
import { edit } from '../library/edits.js'
import { setScope, showTagged } from '../library/navigation.js'
import { toLibraries } from '../library/transfers.js'
import { toast } from '../app/notify.js'
import { beginDrag } from '../app/dragDrop.js'
import { call, errorText } from '../platform/ipc.js'
import { LOOK_COLORS, colorName, treeGuides } from '../sidebar/sidebar.js'
import { tagTree } from './tagGroups.js'

/** Rows of tags under `parent`, a group or 'none'; `after` where others come before them there. */
export function tagRows(tags, more, parent, depth, tail, after = false) {
  const row = (i, last) => ({ depth, tail: depth ? [...tail, last] : [], first: !after && i === 0, parent, together: !after })
  const out = tags.map((tag, i) => ({ tag, key: `${parent}:${tag.id}`, ...row(i, i === tags.length - 1 && !more) }))
  if (more) out.push({ more, key: `${parent}:more`, ...row(tags.length, true) })
  return out
}

/** Asks first; `onRemoved` runs once they are gone. */
export function removeTags(list, onRemoved) {
  S.dialogs.confirm = {
    title: list.length === 1 ? t('tags.view.confirm.one', { name: list[0].name }) : t('tags.view.confirm.many', { count: list.length }),
    body: t('tags.view.confirm.body'),
    ok: () => {
      list.forEach((x) => edit.tag('delete', { id: x.id }))
      onRemoved?.()
    },
  }
}

/** Out of a group and of those inside it, as it lists their tags too. */
function takeOut(tags, group) {
  const within = tagTree.value.within(group)
  return Promise.all(tags.flatMap((x) => x.group_ids.filter((g) => within.has(g)).map((g) => edit.tag('remove_from_group', { id: x.id, group: g }))))
}

/** The menu of the chosen tags; `here` is the group they are listed in, and `keys` whether F2 and Delete work there. */
export function tagMenu(list, { here = null, keys = false, rename, remove = () => removeTags(list) }) {
  const one = list.length === 1
  const groups = S.sidebar.tagGroups
  const each = (fn) => Promise.all(list.map(fn))
  const pick = (how) => groups.map((g) => ({ label: tagTree.value.path(g.id), icon: g.icon || 'bookmark', iconColor: tagTree.value.color(g.id), ...how(g) }))
  return [
    { label: t('tags.view.menu.showItems'), icon: 'photo-search', command: () => showTagged(list) },
    { separator: true },
    { label: t('tags.view.menu.star'), icon: 'star', disabled: list.every((x) => x.starred), command: () => each((x) => edit.tag('star', { id: x.id })) },
    { label: t('tags.view.menu.unstar'), icon: 'star-off', disabled: !list.some((x) => x.starred), command: () => each((x) => edit.tag('unstar', { id: x.id })) },
    { label: t('tags.view.menu.rename'), icon: 'cursor-text', shortcut: keys ? 'F2' : undefined, visible: one, command: rename },
    { separator: true },
    { label: t('tags.view.menu.addToGroup'), icon: 'bookmark-plus', disabled: !groups.length, items: pick((g) => ({ checked: list.every((x) => x.group_ids?.includes(g.id)), command: () => each((x) => edit.tag('add_to_group', { id: x.id, group: g.id })) })) },
    { label: t('tags.view.menu.moveToGroup'), icon: 'bookmarks', disabled: !groups.length, items: pick((g) => ({ command: () => each((x) => edit.tag('group', { id: x.id, group: g.id })) })) },
    { label: t('tags.view.menu.removeFromGroup'), icon: 'bookmark-minus', visible: here != null, command: () => takeOut(list, here) },
    { label: t('tags.view.menu.removeFromAll'), icon: 'bookmark-off', visible: here == null && list.some((x) => x.group_ids?.length), command: () => each((x) => edit.tag('group', { id: x.id, group: null })) },
    { separator: true },
    { label: one ? t('tags.view.deleteTag') : t('tags.view.deleteTags', { count: list.length }), icon: 'trash', shortcut: keys ? 'Delete' : undefined, command: remove },
  ]
}

/** Drags tags to a group, Starred or Uncategorized. */
export function dragTags(e, tags) {
  beginDrag(e, {
    drop: (target) => {
      const g = target.split(':')[1]
      if (target === 'tgroup:star') return tags().forEach((x) => edit.tag('star', { id: x.id }))
      tags().forEach((x) => edit.tag('group', { id: x.id, group: g === 'none' ? null : Number(g) }))
    },
  }, () => (tags().length > 1 ? `${tags().length} tags` : tags()[0].name), { count: () => tags().length, accept: (x) => x.startsWith('tgroup:') })
}

/** Asks first; `onRemoved` runs once they are gone. */
export function removeGroups(groups, onRemoved) {
  S.dialogs.confirm = {
    title: groups.length === 1 ? t('tags.view.removeGroup.title', { name: groups[0].name }) : t('tags.view.removeGroup.many', { count: groups.length }),
    body: groups.some((g) => tagTree.value.kidsOf(g.id).length) ? t('tags.view.removeGroup.bodyInside') : t('tags.view.removeGroup.body'),
    ok: async () => {
      for (const g of groups) await edit.tag('delete_group', { id: g.id })
      onRemoved?.()
    },
  }
}

/** Renames a group in a dialog, where its name is no field. */
export function renameGroup(g) {
  S.dialogs.name = { title: t('tags.view.renameGroup'), name: g.name, okLabel: t('common.save'), done: (name) => name !== g.name && edit.tag('rename_group', { id: g.id, name }) }
}

/** The menu of a group; `add` begins a new one inside it, and `keys` says whether F2 and Delete work there. */
export function groupMenu(g, { add, rename = () => renameGroup(g), remove = () => removeGroups([g]), keys = false } = {}) {
  const copyTo = toLibraries((l) => call('tag_group_items', { id: g.id }).then((ids) => edit.sendTo(l, ids, false), (err) => toast(errorText(err), 'error')))
  return [
    { label: t('tags.view.menu.showItems'), icon: 'photo-search', command: () => setScope('tagGroup', g.id) },
    { separator: true },
    { label: t('tags.view.menu.newSubgroup'), icon: 'bookmark-plus', visible: !!add, command: add },
    { label: t('sidebar.menu.moveToTop'), icon: 'arrow-bar-to-up', visible: g.parent_id != null, command: () => edit.tag('place_group', { id: g.id }) },
    { separator: true },
    { label: t('tags.view.menu.rename'), icon: 'cursor-text', shortcut: keys ? 'F2' : undefined, command: rename },
    { label: t('tags.view.menu.changeIcon'), icon: 'mood-smile', command: () => (S.dialogs.icon = { kind: 'tagGroup', id: g.id, current: g.icon, color: g.color }) },
    { label: t('tags.view.menu.remove'), icon: 'trash', shortcut: keys ? 'Delete' : undefined, command: remove },
    { separator: true, visible: copyTo.length > 0 },
    { label: t('tags.view.menu.copyTo'), icon: 'books', visible: copyTo.length > 0, items: copyTo },
    { separator: true },
    { dots: LOOK_COLORS.map(([n, c]) => ({ label: colorName(n), color: c, selected: (g.color || null) === c, command: () => edit.tag('group_look', { id: g.id, color: c, name: g.icon }) })) },
  ]
}

/** `onRemoved` runs once a group is removed, and `keys` says whether F2 and Delete work in the list. */
export function useTagGroups({ onRemoved, keys = false } = {}) {
  const renaming = ref(null) // { id, name }
  const adding = ref(null) // { parent, name }

  function add(parent = null) {
    if (parent != null) tagGroupOpen[parent] = true
    adding.value = { parent, name: '' }
  }
  async function finishAdd() {
    const a = adding.value
    adding.value = null
    if (a?.name.trim()) await edit.tag('new_group', { name: a.name.trim(), parent: a.parent })
  }
  const rename = (g) => (renaming.value = { id: g.id, name: g.name })
  async function finishRename() {
    const r = renaming.value
    renaming.value = null
    if (r?.name.trim()) await edit.tag('rename_group', { id: r.id, name: r.name.trim() })
  }
  const remove = (g) => removeGroups([g], () => onRemoved?.(g))
  const menu = (g) => groupMenu(g, { add: () => add(g.id), rename: () => rename(g), remove: () => remove(g), keys })
  function drag(e, g) {
    const own = tagTree.value.within(g.id)
    beginDrag(e, {
      drop: (target, zone) => {
        if (target === 'tgroup-root') return edit.tag('place_group', { id: g.id })
        const at = Number(target.split(':')[1])
        if (zone === 'inside') {
          tagGroupOpen[at] = true
          return edit.tag('place_group', { id: g.id, parent: at })
        }
        const parent = tagTree.value.byId.get(at)?.parent_id ?? null
        const beside = tagTree.value.kidsOf(parent).filter((x) => x.id !== g.id)
        const before = zone === 'before' ? at : beside[beside.findIndex((x) => x.id === at) + 1]?.id ?? null
        edit.tag('place_group', { id: g.id, parent, before })
      },
    }, g.name, { zones: true, guides: treeGuides, accept: (x) => x === 'tgroup-root' || (/^tgroup:\d+$/.test(x) && !own.has(Number(x.split(':')[1]))) })
  }

  /**
   * The rows of the open part of the tree, with the field for a new group where it will be.
   * `tagsIn(group)` has the tags right in a group listed after the groups inside it: `{ tags, more }`, `more` counting those left out.
   */
  function rows(tagsIn = null) {
    const out = []
    const walk = (parent, depth, tail) => {
      const list = tagTree.value.kidsOf(parent)
      const { tags = [], more = 0 } = (parent != null && tagsIn?.(parent)) || {}
      const here = !!adding.value && adding.value.parent === parent
      const tailOf = (last) => (depth ? [...tail, last] : [])
      if (here) out.push({ adding: true, key: 'adding', depth, tail: tailOf(!list.length && !tags.length), first: true })
      list.forEach((g, i) => {
        const own = tailOf(i === list.length - 1 && !tags.length)
        out.push({ g, key: g.id, depth, tail: own, first: i === 0 && !here, kids: tagTree.value.kidsOf(g.id).length > 0 || !!tagsIn?.(g.id).tags.length })
        if (tagGroupOpen[g.id]) walk(g.id, depth + 1, own)
      })
      out.push(...tagRows(tags, more, parent, depth, tail, list.length > 0 || here))
    }
    walk(null, 0, [])
    return out
  }
  return { renaming, adding, add, finishAdd, rename, finishRename, remove, menu, drag, rows }
}
