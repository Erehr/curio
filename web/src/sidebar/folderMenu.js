// The menu of folders, the same in the sidebar and on their cards in a view.
import { S, folderOpen as open } from '../app/state.js'
import { L } from '../layout/arrangement.js'
import { edit, isFavorite, pickFolderCover, resetFolderCover, toggleFavorite } from '../library/edits.js'
import { keepEntry } from '../library/offline.js'
import { saveUi } from '../app/preferences.js'
import { exportFiles } from '../library/lifecycle.js'
import { autoTransferEntry } from '../library/autoTransfer.js'
import { toLibraries } from '../library/transfers.js'
import { call } from '../platform/ipc.js'
import { placePlugins } from '../plugins/pluginActions.js'
import { shortcutLabel } from '../app/shortcuts.js'
import { t } from '../shared/i18n.js'
import { LOOK_COLORS, colorName, deleteSide, hasSubfolders, moveFolders, moveFoldersTo, setAllFoldersOpen, startNewFolder } from './sidebar.js'

async function allItems(ids) {
  const lists = await Promise.all(ids.map((id) => call('folder_items', { id })))
  return [...new Set(lists.flat())]
}

/** The entries for these folders; `rename` starts renaming the only one. `card` is for their cards in a view: without what opens the sidebar's tree, and with their covers. */
export function folderMenu(ids, { rename, card = false }) {
  const f = S.sidebar.folders.find((x) => x.id === ids[0])
  if (!f) return []
  const many = ids.length > 1
  // on a card these keys are for the folder in view
  const sc = (id) => (card ? undefined : shortcutLabel(S.ui.keys, id))
  const [copyInto, moveInto] = [false, true].map((move) => toLibraries((l) => edit.sendFoldersTo(l, ids, move)))
  const lay = L()
  const fav = isFavorite('folder', f.id)
  const parent = f.parent_id ?? null
  const kids = hasSubfolders([f.id])
  return [
    { label: t('sidebar.menu.recreateFolder'), icon: 'folder-plus', visible: !many && !!f.missing, command: () => edit.folder('make_dir', { id: f.id }) },
    { separator: true, visible: !many && !!f.missing },
    { label: t('sidebar.menu.newFolder'), icon: 'folder-plus', shortcut: sc('folder.new'), visible: !many && !card, command: () => startNewFolder() },
    { label: t('sidebar.menu.newSubfolder'), icon: 'folder-down', shortcut: sc('folder.newInside'), visible: !many, command: () => startNewFolder(f.id) },
    { label: t('sidebar.menu.moveTo'), icon: 'corner-up-right', command: () => moveFoldersTo(ids) },
    { label: t('sidebar.menu.moveToTop'), icon: 'arrow-bar-to-up', visible: many || parent != null, command: () => moveFolders(ids, null) },
    { separator: true },
    placePlugins([{ scope: 'folders', ids }]),
    { separator: true },
    { label: fav ? t('sidebar.menu.unpin') : t('sidebar.menu.pin'), icon: fav ? 'pinned-off' : 'pin', visible: !many, command: () => toggleFavorite('folder', f.id) },
    { separator: true },
    { label: t('sidebar.menu.rename'), icon: 'cursor-text', shortcut: 'F2', visible: !many, command: rename },
    { label: t('sidebar.menu.autoTag'), icon: 'tag', shortcut: sc('folder.defaultTags'), visible: !many, command: () => (S.dialogs.autoTag = { id: f.id, name: f.name, tags: [...(f.auto_tags || [])] }) },
    {
      label: t('sidebar.menu.orderFolders'), icon: 'arrows-sort', visible: !many,
      items: [
        { label: t('sidebar.menu.sortLevelAz'), icon: 'sort-ascending-letters', command: () => edit.folder('sort', { parent, value: 'asc' }) },
        { label: t('sidebar.menu.sortLevelZa'), icon: 'sort-descending-letters', command: () => edit.folder('sort', { parent, value: 'desc' }) },
        { label: t('sidebar.menu.sortAllAz'), icon: 'sort-ascending-letters', command: () => edit.folder('sort', { value: 'asc-all' }) },
        { label: t('sidebar.menu.sortAllZa'), icon: 'sort-descending-letters', command: () => edit.folder('sort', { value: 'desc-all' }) },
        { separator: true },
        { label: t('sidebar.menu.sortLevelCount'), icon: 'sort-descending-numbers', command: () => edit.folder('sort', { parent, value: 'count-desc' }) },
        { label: t('sidebar.menu.sortLevelCountUp'), icon: 'sort-ascending-numbers', command: () => edit.folder('sort', { parent, value: 'count-asc' }) },
        { label: t('sidebar.menu.sortAllCount'), icon: 'sort-descending-numbers', command: () => edit.folder('sort', { value: 'count-desc-all' }) },
        { separator: true, visible: kids },
        { label: t('sidebar.menu.sortSubAz'), icon: 'sort-ascending-letters', visible: kids, command: () => edit.folder('sort', { parent: f.id, value: 'asc' }) },
        { label: t('sidebar.menu.sortSubZa'), icon: 'sort-descending-letters', visible: kids, command: () => edit.folder('sort', { parent: f.id, value: 'desc' }) },
        { label: t('sidebar.menu.sortSubCount'), icon: 'sort-descending-numbers', visible: kids, command: () => edit.folder('sort', { parent: f.id, value: 'count-desc' }) },
      ],
    },
    { separator: true },
    { label: t('sidebar.menu.expand'), icon: 'list-tree', visible: !many && kids && !card, command: () => (open[f.id] = !open[f.id]) },
    { label: t('sidebar.menu.expandLevel'), icon: 'list-details', visible: !many && !card, command: () => setAllFoldersOpen(S.sidebar.folders.filter((x) => (x.parent_id ?? null) === parent).map((x) => x.id)) },
    { label: t('sidebar.menu.expandAll'), icon: 'binary-tree', shortcut: '/', visible: !card, command: () => setAllFoldersOpen() },
    { separator: true },
    { label: t('sidebar.menu.duplicate'), icon: 'copy-plus', command: () => ids.forEach((id) => edit.folder('clone', { id })) },
    { separator: true },
    keepEntry(ids.map((id) => ({ kind: 'folder', uid: S.sidebar.folders.find((x) => x.id === id)?.uid })).filter((c) => c.uid), many ? null : f.name),
    { label: t('sidebar.menu.exportFiles'), icon: 'upload', visible: S.can.files, command: async () => exportFiles(await allItems(ids)).catch(() => {}) },
    { label: t('sidebar.menu.copyTo'), icon: 'copy', visible: copyInto.length > 0, items: copyInto },
    { label: t('sidebar.menu.moveToLibrary'), icon: 'corner-up-right', visible: moveInto.length > 0, items: moveInto },
    autoTransferEntry('folder', f, many),
    { separator: true },
    { label: t('sidebar.menu.subfolders'), icon: 'folders', visible: hasSubfolders(ids) && !card, checked: !!lay.subfolders, command: () => { lay.subfolders = !lay.subfolders; saveUi() } },
    { separator: true },
    { label: t('sidebar.menu.setCover'), icon: 'photo-edit', visible: card && !many, command: () => pickFolderCover(f.id) },
    { label: t('sidebar.menu.resetCover'), icon: 'photo-off', visible: card && !many && (f.cover_ver || 0) > 0, command: () => resetFolderCover(f.id) },
    { label: t('sidebar.menu.icon'), icon: 'mood-smile', visible: !many, command: () => (S.dialogs.icon = { kind: 'folder', id: f.id, current: f.icon }) },
    { dots: LOOK_COLORS.map(([n, c]) => ({ label: colorName(n), color: c, selected: !many && (f.color || null) === c, command: () => ids.forEach((id) => edit.folder('color', { id, value: c })) })) },
    { separator: true },
    { label: many ? t('sidebar.menu.removeFolders', { count: ids.length }) : t('sidebar.menu.removeFolder'), icon: 'folder-x', shortcut: 'Delete', command: () => deleteSide('folder', ids) },
  ]
}
