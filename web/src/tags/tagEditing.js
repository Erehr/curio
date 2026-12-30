// Renaming, adding, dragging and the menus of tags and tag groups, for each list that shows them.
import { ref } from 'vue'
import { S, tagGroupOpen } from '../app/state.js'
import { t } from '../shared/i18n.js'
import { edit } from '../library/edits.js'
import { toLibraries } from '../library/transfers.js'
import { toast } from '../app/notify.js'
import { beginDrag } from '../app/dragDrop.js'
import { call, errorText } from '../platform/ipc.js'
import { LOOK_COLORS, colorName, treeGuides } from '../sidebar/sidebar.js'
import { tagTree } from './tagGroups.js'

/** `onRemoved` runs once a group is removed. */
export function useTagGroups({ onRemoved } = {}) {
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
  function remove(g) {
    S.dialogs.confirm = {
      title: t('tags.view.removeGroup.title', { name: g.name }),
      body: tagTree.value.kidsOf(g.id).length ? t('tags.view.removeGroup.bodyInside') : t('tags.view.removeGroup.body'),
      ok: () => {
        edit.tag('delete_group', { id: g.id })
        onRemoved?.(g)
      },
    }
  }
  function menu(g) {
    const copyTo = toLibraries((l) => call('tag_group_items', { id: g.id }).then((ids) => edit.sendTo(l, ids, false), (err) => toast(errorText(err), 'error')))
    return [
      { label: t('tags.view.menu.newSubgroup'), icon: 'bookmark-plus', command: () => add(g.id) },
      { label: t('sidebar.menu.moveToTop'), icon: 'arrow-bar-to-up', visible: g.parent_id != null, command: () => edit.tag('place_group', { id: g.id }) },
      { separator: true },
      { label: t('tags.view.menu.rename'), icon: 'cursor-text', shortcut: 'F2', command: () => rename(g) },
      { label: t('tags.view.menu.changeIcon'), icon: 'mood-smile', command: () => (S.dialogs.icon = { kind: 'tagGroup', id: g.id, current: g.icon, color: g.color }) },
      { label: t('tags.view.menu.remove'), icon: 'trash', shortcut: 'Delete', command: () => remove(g) },
      { separator: true, visible: copyTo.length > 0 },
      { label: t('tags.view.menu.copyTo'), icon: 'books', visible: copyTo.length > 0, items: copyTo },
      { separator: true },
      { dots: LOOK_COLORS.map(([n, c]) => ({ label: colorName(n), color: c, selected: (g.color || null) === c, command: () => edit.tag('group_look', { id: g.id, color: c, name: g.icon }) })) },
    ]
  }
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

  /** The rows of the open part of the tree, with the field for a new group where it will be. */
  function rows() {
    const out = []
    const walk = (parent, depth, tail) => {
      const list = tagTree.value.kidsOf(parent)
      const here = !!adding.value && adding.value.parent === parent
      if (here) out.push({ adding: true, key: 'adding', depth, tail: depth ? [...tail, !list.length] : [], first: true })
      list.forEach((g, i) => {
        const own = depth ? [...tail, i === list.length - 1] : []
        out.push({ g, key: g.id, depth, tail: own, first: i === 0 && !here, kids: tagTree.value.kidsOf(g.id).length > 0 })
        if (tagGroupOpen[g.id]) walk(g.id, depth + 1, own)
      })
    }
    walk(null, 0, [])
    return out
  }
  return { renaming, adding, add, finishAdd, rename, finishRename, remove, menu, drag, rows }
}
