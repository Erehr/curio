// Edits to items, folders and tags through the Rust core, with the recently used and favourites.
import { call, errorText, search } from '../platform/ipc.js'
import { onPhone, remote } from '../platform/webBridge.js'
import { pickPicture } from '../platform/pageFiles.js'
import { copyText } from '../platform/clipboard.js'
import { S, sameLibrary } from '../app/state.js'
import { t } from '../shared/i18n.js'
import { run, toast, playNotifySound } from '../app/notify.js'
import { requestSearch, viewRequest } from './results.js'
import { removeFromView, setScope } from './navigation.js'
import { saveUi } from '../app/preferences.js'
import { L } from '../layout/arrangement.js'
import { refreshSidebar, withInside } from '../sidebar/sidebar.js'
import { invalidateFolderCover } from '../display/groupLabels.js'
import { carry, isCarried, transferDone } from './transfers.js'

/** Reads these items' files again, with every reader or those filling `keys`; what was set by hand stays. */
export async function readMetadataAgain(ids, keys) {
  const r = await run('field.rescan', { items: ids, mode: 'all', ...(keys ? { keys } : {}) }).catch(() => null)
  if (r) toast(r.files ? t('library.rescanning', { count: r.files }) : t('library.nothingToRescan'), r.files ? 'doing' : 'info')
}

// ------------------------------------------------------------------ edits

const TAG_RENAMED_MS = 2500
const folderName = (id) => S.sidebar.folders.find((f) => f.id === id)?.name || t('library.views.folder')

// what is deleted for good has a bin of its own on a phone, and is otherwise in that of the library's computer
const purgeText = (what) => t(`library.purge.${what}${onPhone ? 'Phone' : remote ? 'Network' : ''}`)

const tagName = (id) => S.sidebar.tags.find((t) => t.id === id)?.name || t('library.views.tag')

/** Shows the mark on the cards at once; one the library refuses goes back to what it was. */
async function markAtOnce(ids, key, value) {
  const map = S.items
  const before = new Map(ids.filter((id) => map.has(id)).map((id) => [id, map.get(id)[key]]))
  for (const id of before.keys()) map.get(id)[key] = value
  S.itemsVer++
  try {
    return await run('item.update', { ids, [key]: value })
  } catch (e) {
    for (const [id, was] of before) if (map.has(id)) map.get(id)[key] = was
    S.itemsVer++
    throw e
  }
}

export const edit = {
  rating: (ids, rating) => markAtOnce(ids, 'rating', rating),
  favorite: (ids, favorite) => markAtOnce(ids, 'favorite', favorite),
  explicit: (ids, explicit) => markAtOnce(ids, 'explicit', explicit),
  addTags: (ids, names) => run('item.addTags', { ids, tags: names }),
  removeTag: (ids, tagId) => run('item.removeTags', { ids, tags: [tagId] }),
  clearTags: (ids) => run('item.removeTags', { ids, all: true }),
  /** Tag names kept for pasting onto other items in this window; also put on the clipboard as text. */
  copyTagNames: (names) => {
    S.copiedTags = [...new Set(names)]
    copyText(S.copiedTags.join(', ')).catch(() => {})
    toast(S.copiedTags.length === 1 ? t('library.copiedTag', { name: S.copiedTags[0] }) : t('library.copiedTags', { count: S.copiedTags.length }))
  },
  pasteTags: (ids) => (S.copiedTags?.length && ids.length ? edit.addTags(ids, S.copiedTags) : Promise.resolve()),
  /** `what` is name, annotation or url. */
  text: (ids, what, value) => run('item.update', { ids, [what]: value }),
  field: (ids, key, value) => run('item.update', { ids, fields: { [key]: value } }),
  defineField: ({ key, label, type }) => run('field.define', { key, label, type }),
  /** In a folder view, Delete trashes the items' entries in that folder; they stay in their other folders. */
  trash: async (ids, deleted) => {
    if (!ids.length) return
    const folder = deleted && S.scope.kind === 'folder' ? S.scope.id : null
    const go = (d) => (folder != null ? run('trash_in_folder', { ids, folder, deleted: d }) : run(d ? 'item.trash' : 'item.restore', { ids }))
    const here = sameLibrary()
    removeFromView(ids)
    try {
      await go(deleted)
    } catch {
      // the reason is on show; the items are where they were
      return requestSearch()
    }
    const undo = async () => {
      await go(!deleted)
      requestSearch()
    }
    toast(deleted ? t('library.trashed', { count: ids.length }) : t('library.restored', { count: ids.length }), 'info', undefined, here() ? undo : null, deleted ? 'deleteItem' : 'other')
  },
  /** Groups the items into `item`. Undoing gives each back its own files; what the group took over from them it keeps. */
  group: async (item, ids) => {
    const members = ids.filter((id) => id !== item)
    if (!members.length) return
    const here = sameLibrary()
    const [main] = await call('item_summaries', { ids: [item] })
    const grouped = (await call('item_summaries', { ids: members })).filter((x) => x.parts)
    const files = new Map()
    for (const { id } of grouped) files.set(id, (await call('asset_detail', { id })).parts.map((p) => p.id))
    if (!here()) return
    await run('item.group', { id: item, members })
    const undo = async () => {
      for (const id of members) await run('item.detach', { id, files: files.get(id) || [], undo: true })
      requestSearch()
    }
    toast(main?.by_hand ? t('library.group.added', { count: members.length, name: main.title }) : t('library.menu.grouped'), 'info', undefined, here() ? undo : null)
  },
  purge: (ids) => {
    if (!ids.length) return
    S.dialogs.confirm = {
      title: t('library.purge.title', { count: ids.length }),
      body: purgeText('body'),
      okLabel: t('library.purge.ok'),
      ok: async () => {
        const here = sameLibrary()
        await run('item.purge', { ids })
        if (here()) removeFromView(ids)
        playNotifySound('deleteItem')
      },
    }
  },
  emptyTrash: () => (S.dialogs.confirm = { title: t('library.purge.trashTitle'), body: purgeText('trash'), okLabel: t('library.purge.trashOk'), ok: () => run('item.purge', { all: true }) }),
  folder: async (op, args) => {
    const name = args.id != null ? folderName(args.id) : ''
    const n = args.ids?.length || 0
    const here = sameLibrary()
    // undoing leaves alone what the folder held already, or didn't hold
    const had = n && (op === 'add' || op === 'unadd') ? await heldBy(args.id) : null
    if (!here()) return
    const changed = had ? args.ids.filter((id) => had.has(id) === (op === 'unadd')) : args.ids
    if (op === 'add' && n && !changed.length) return
    const r = await folderOp(op, args)
    const again = (other) => (changed.length && here() ? () => folderOp(other, { ...args, ids: changed }) : undefined)
    if (op === 'add' && n) toast(t('library.folders.added', { count: changed.length, name }), 'info', undefined, again('unadd'))
    // taken out of a folder, an item stays in the library, at its top level when it was in no other
    else if ((op === 'unadd' || op === 'unadd_tree') && n) toast(t('library.folders.takenOut', { count: n, name }), 'info', undefined, op === 'unadd' || !L().subfolders ? again('add') : undefined)
    else if (op === 'clear' && n) toast(t('library.folders.cleared', { count: n }))
    else if (op === 'move_items' && n) toast(t('library.folders.moved', { count: n, name }))
    else if (op === 'delete') toast(t('library.folders.removed', { name }), 'info', undefined, null, 'deleteFolder')
    else if (op === 'rename' && args.name && args.name !== name) toast(t('library.renamed', { name, to: args.name }))
    return r
  },
  /** `look` is { icon } or { color }; null clears it. */
  locationLook: (id, look) => shownAtOnce('roots', setRow(id, look), () => run('location.setLook', { id, ...Object.fromEntries(Object.entries(look).map(([k, v]) => [k, v ?? ''])) })),
  locationAutoTags: (id, autoTags) => shownAtOnce('roots', setRow(id, { auto_tags: autoTags }), () => run('location.setAutoTags', { id, autoTags })),
  /** Items dragged out of the trash onto a folder come back in it alone. */
  restoreTo: async (ids, folder) => {
    if (!ids.length) return
    const here = sameLibrary()
    const name = folderName(folder)
    await run('restore_to_folder', { ids, folder })
    if (here()) removeFromView(ids)
    toast(t('library.restoredTo', { count: ids.length, name }))
  },
  /** Copy items to another library; a move verifies the copy and removes them from this library. */
  sendTo: async (lib, ids, move, dropFields = []) => {
    if (!ids.length) return
    if (isCarried(lib)) return carry(lib, { ids, move })
    const here = sameLibrary()
    try {
      const r = move ? await call('item.moveToLibrary', { ids, to: lib.path, dropFields }) : await call('item.copyToLibrary', { ids, to: lib.path })
      if (move && !r.kept.length && here()) removeFromView(ids)
      transferDone(lib, r, move, here() && ((left) => edit.sendTo(lib, left.ids, move, left.dropFields)))
    } catch (e) {
      toast(errorText(e), 'error')
    }
  },
  /** Copy or move folders (with their subfolders, metadata and items) to another library. */
  sendFoldersTo: async (lib, ids, move, only = {}) => {
    if (!ids.length) return
    if (isCarried(lib)) return carry(lib, { folders: ids, move })
    const moved = withInside(S.sidebar.folders, ids)
    const here = sameLibrary()
    try {
      const r = move ? await call('folder.moveToLibrary', { ids, to: lib.path, ...only }) : await call('folder.copyToLibrary', { ids, to: lib.path })
      if (move && !r.kept.length && !r.keptFolders.length && here()) {
        S.sideSel = { kind: null, ids: [], anchor: null }
        if ((S.scope.kind === 'folder' && moved.has(S.scope.id)) || (S.scope.kind === 'folders' && S.scope.ids?.some((i) => moved.has(i)))) setScope('all')
      }
      // a folder stays where any of its assets did
      transferDone(lib, r, move, here() && ((left) => edit.sendFoldersTo(lib, ids.filter((id) => S.sidebar.folders.some((f) => f.id === id)), move, { items: left.ids, dropFields: left.dropFields })))
    } catch (e) {
      toast(errorText(e), 'error')
    }
  },
  /** Move linked items' files into the library after a confirmation; with `folder` they join it and their files land there. */
  moveIn: (ids, folder = null) => {
    if (!ids.length) return
    S.dialogs.confirm = {
      title: t('library.moveIn.title', { count: ids.length }),
      body: folder != null ? t('library.moveIn.intoFolder', { name: folderName(folder) }) : t('library.moveIn.intoLibrary'),
      okLabel: t('library.moveIn.ok'),
      okSeverity: 'primary',
      ok: () => run('transfer', { action: 'move_in', ids, folder }),
    }
  },
  /** Independent copies of the items in `folder`: new items with their own bytes. */
  copyTo: async (ids, folder) => {
    if (!ids.length) return
    await run('copy_to_folder', { ids, folder })
    toast(t('library.copiedTo', { count: ids.length, name: folderName(folder) }))
  },
  tag: async (op, args) => {
    const name = args.id != null ? tagName(args.id) : ''
    const r = await tagOp(op, args)
    if (op === 'rename' && args.name && args.name !== name) toast(t('library.renamed', { name, to: args.name }), 'info', TAG_RENAMED_MS)
    return r
  },
  smart: (op, a) => {
    if (op === 'create') return run('smartFolder.create', { name: a.name ?? t('library.newSmartName'), query: a.query ?? '', parentId: a.parent ?? null, groupBy: a.groupBy ?? null, groupMin: a.groupMin > 1 ? a.groupMin : null })
    if (op === 'update') return shownAtOnce('smart', a.name !== undefined ? setRow(a.id, { name: a.name }) : () => {}, () => run('smartFolder.update', { id: a.id, name: a.name ?? null, query: a.query ?? null, groupBy: a.groupBy ?? null, groupMin: a.groupMin === undefined ? null : (a.groupMin || 0) }))
    if (op === 'delete') return run('smartFolder.delete', { id: a.id })
    if (op === 'place') return shownAtOnce('smart', placeRow(a.id, a.parent ?? null, a.before ?? null), () => run('smart_op', { op, id: null, name: null, query: null, icon: null, ...a }))
    if (op === 'icon') return shownAtOnce('smart', setRow(a.id, { icon: a.icon || null }), () => run('smartFolder.update', { id: a.id, icon: a.icon ?? '' }))
    if (op === 'auto_tags') return shownAtOnce('smart', setRow(a.id, { auto_tags: a.tags }), () => run('smartFolder.update', { id: a.id, autoTags: a.tags }))
    return run('smart_op', { op, id: null, name: null, query: null, icon: null, ...a })
  },
}

// The sidebar shows a change to its folders, locations, tags and smart folders at once; the sidebar read after the change confirms it, and a change refused is put back.
const nameOrder = (a, b) => (a.name.toLowerCase() < b.name.toLowerCase() ? -1 : a.name.toLowerCase() > b.name.toLowerCase() ? 1 : 0)
const placeOrder = (a, b) => a.sort_order - b.sort_order || nameOrder(a, b)
// as Db::folders and Db::smart_folders list them
const ORDER = { folders: placeOrder, smart: placeOrder }
async function shownAtOnce(list, change, request) {
  const rows = S.sidebar[list]
  const before = rows.map((r) => ({ ...r }))
  change(rows)
  if (ORDER[list]) rows.sort(ORDER[list])
  try {
    return await request()
  } catch (e) {
    if (S.sidebar[list] === rows) S.sidebar[list] = before
    throw e
  }
}
const setRow = (id, values) => (rows) => Object.assign(rows.find((r) => r.id === id) || {}, values)
// Db::place_folder and place_smart_folder: numbered again among its new siblings, before `before` or last
const placeRow = (id, parent, before) => (rows) => {
  const f = rows.find((r) => r.id === id)
  if (!f) return
  f.parent_id = parent
  const sibs = rows.filter((r) => r !== f && (r.parent_id ?? null) === parent).sort(placeOrder)
  const at = sibs.findIndex((r) => r.id === before)
  sibs.splice(at < 0 ? sibs.length : at, 0, f)
  sibs.forEach((r, i) => (r.sort_order = i + 1))
}
// Db::place_tag_group; these rows come in the order they show in, without a number for it
const placeGroup = (id, parent, before) => (rows) => {
  const g = rows.find((r) => r.id === id)
  if (!g) return
  rows.splice(rows.indexOf(g), 1)
  g.parent_id = parent
  const at = rows.findIndex((r) => r.id === before)
  rows.splice(at < 0 ? rows.length : at, 0, g)
}
// items moved out of the folder on show leave it at once, unless they land in a subfolder it shows too
function leavesView(from, to) {
  if (S.scope.kind !== 'folder' || S.scope.id !== from) return false
  if (!L().subfolders) return true
  for (let p = to; p != null; p = S.sidebar.folders.find((f) => f.id === p)?.parent_id ?? null) if (p === from) return false
  return true
}

/** The items in the folder itself, not those only in its subfolders. */
const heldBy = (id) => search({ ...viewRequest(''), scope: 'folder', scope_id: id, scope_ids: [], scope_path: '', subfolders: false }).then((r) => new Set(r.ids), () => new Set())

// Changes the API has operations for go through them; ordering, pinning, sorting and the like stay the window's own.
async function folderOp(op, a) {
  const into = (ids, id) => ({ ids, folders: [id] })
  switch (op) {
    case 'create': {
      const r = await run('folder.create', { name: a.name ?? t('library.newFolderName'), parent: a.parent ?? null })
      if (a.ids?.length) await run('item.addToFolders', into(a.ids, r.id))
      return r
    }
    case 'rename': return shownAtOnce('folders', setRow(a.id, { name: (a.name || '').trim() || folderName(a.id) }), () => run('folder.rename', { id: a.id, name: a.name }))
    case 'delete': return run('folder.delete', { id: a.id })
    case 'move': return shownAtOnce('folders', setRow(a.id, { parent_id: a.parent ?? null }), () => run('folder.move', { id: a.id, parent: a.parent ?? null }))
    case 'place': return shownAtOnce('folders', placeRow(a.id, a.parent ?? null, a.before ?? null), () => folderOpCall(op, a))
    case 'pin': return shownAtOnce('folders', setRow(a.id, { pinned: a.value === 'true' }), () => folderOpCall(op, a))
    case 'color': return shownAtOnce('folders', setRow(a.id, { color: a.value || null }), () => run('folder.update', { id: a.id, color: a.value ?? '' }))
    case 'icon': return shownAtOnce('folders', setRow(a.id, { icon: a.value || null }), () => run('folder.update', { id: a.id, icon: a.value ?? '' }))
    case 'auto_tags': return run('folder.update', { id: a.id, autoTags: a.tags })
    case 'add': return run('item.addToFolders', into(a.ids, a.id))
    case 'unadd': return run('item.removeFromFolders', into(a.ids, a.id))
    case 'unadd_tree': {
      if (S.scope.kind === 'folder' && S.scope.id === a.id) removeFromView(a.ids)
      try {
        return await folderOpCall('unadd_tree', a)
      } catch (e) {
        requestSearch()
        throw e
      }
    }
    case 'clear': {
      if (S.scope.kind === 'folder') removeFromView(a.ids)
      try {
        return await folderOpCall('clear', a)
      } catch (e) {
        requestSearch()
        throw e
      }
    }
    case 'move_items': {
      const from = a.value && a.value !== 'all' ? Number(a.value) : null
      if (from != null && leavesView(from, a.id)) removeFromView(a.ids)
      try {
        return await run('item.moveToFolder', { ids: a.ids, folder: a.id, from })
      } catch (e) {
        requestSearch()
        throw e
      }
    }
    default: return folderOpCall(op, a)
  }
}
const folderOpCall = (op, a) => run('folder_op', { op, id: null, ids: null, name: null, parent: null, value: null, before: null, ...a })

/** Deletes a tag or a group; a view of it gives way to All. */
async function leaving(kind, id, request) {
  const here = sameLibrary()
  await request()
  if (here() && S.scope.kind === kind && S.scope.id === id) setScope('all')
}

async function tagOp(op, a) {
  switch (op) {
    case 'rename': {
      const name = (a.name || '').trim() || tagName(a.id)
      const into = S.sidebar.tags.find((x) => x.id !== a.id && x.name.toLowerCase() === name.toLowerCase())
      await shownAtOnce('tags', setRow(a.id, { name }), () => run('tag.rename', { tag: a.id, newName: a.name }))
      // merged into another, whose view goes on from there
      if (into && S.scope.kind === 'tag' && S.scope.id === a.id) S.scope = { kind: 'tag', id: into.id }
      return
    }
    case 'delete': return leaving('tag', a.id, () => run('tag.delete', { tag: a.id }))
    case 'color': return shownAtOnce('tags', setRow(a.id, { color: a.color || null }), () => run('tag.setColor', { tag: a.id, color: a.color ?? '' }))
    case 'star': case 'unstar': return shownAtOnce('tags', setRow(a.id, { starred: op === 'star' }), () => run('tag_op', { op, id: null, name: null, group: null, color: null, ...a }))
    case 'rename_group': return shownAtOnce('tagGroups', setRow(a.id, { name: a.name }), () => run('tagGroup.update', { id: a.id, name: a.name }))
    case 'group_look': return shownAtOnce('tagGroups', setRow(a.id, { color: a.color || null, icon: a.name || null }), () => run('tagGroup.update', { id: a.id, color: a.color ?? '', icon: a.name ?? '' }))
    case 'group_description': return shownAtOnce('tagGroups', setRow(a.id, { description: a.name || null }), () => run('tagGroup.update', { id: a.id, description: a.name ?? '' }))
    case 'delete_group': return leaving('tagGroup', a.id, () => run('tagGroup.delete', { id: a.id }))
    case 'new_group': return run('tagGroup.create', { name: a.name ?? t('library.newGroupName'), color: a.color ?? null, parent: a.parent ?? null })
    case 'place_group': return shownAtOnce('tagGroups', placeGroup(a.id, a.parent ?? null, a.before ?? null), () => run('tagGroup.move', { id: a.id, parent: a.parent ?? null, before: a.before ?? null }))
    case 'add_to_group': return run('tagGroup.addTags', { groupId: a.group, tags: [a.id] })
    case 'remove_from_group': return run('tagGroup.removeTags', { groupId: a.group, tags: [a.id] })
    default: return run('tag_op', { op, id: null, name: null, group: null, color: null, ...a })
  }
}

// ------------------------------------------------------------------ recently used (per library)

const RECENT_MAX = 20

function recentStore() {
  const key = S.startup.current || ''
  return S.ui.recents[key] || (S.ui.recents[key] = { tags: [], folders: [] })
}
export const recentOf = (kind) => recentStore()[kind] || []
export function remember(kind, value) {
  const r = recentStore()
  r[kind] = [value, ...(r[kind] || []).filter((x) => x !== value)].slice(0, RECENT_MAX)
  saveUi()
}

// ------------------------------------------------------------------ favorites

export const isFavorite = (kind, id) => (S.sidebar.favorites || []).some((f) => f.kind === kind && f.id === id)
export function toggleFavorite(kind, id) {
  return run('favorite_op', { op: isFavorite(kind, id) ? 'remove' : 'add', kind, id, list: null })
}
export function reorderFavorites(list) {
  S.sidebar.favorites = list
  return run('favorite_op', { op: 'set', kind: null, id: null, list })
}

export function addToLastFolder(ids) {
  const id = recentOf('folders')[0]
  const f = S.sidebar.folders.find((x) => x.id === id)
  if (!f) return toast(t('library.noRecentFolder'), 'error')
  edit.folder('add', { id, ids })
}

export async function setFolderCover(id, item) {
  await run('folder.setCover', { id, item })
  invalidateFolderCover(id)
  refreshSidebar()
  toast(t('library.folders.coverSet', { name: folderName(id) }))
}

export async function pickFolderCover(id) {
  const picture = await pickPicture()
  if (!picture) return
  await run('folder.setCover', { id, ...picture })
  invalidateFolderCover(id)
  refreshSidebar()
  toast(t('library.folders.coverSet', { name: folderName(id) }))
}

export async function resetFolderCover(id) {
  await run('folder.setCover', { id, clear: true })
  invalidateFolderCover(id)
  refreshSidebar()
  toast(t('library.folders.coverReset', { name: folderName(id) }))
}
