// What a drop inside the window does: items onto a folder, a location, a tag, the Trash or a plugin's page, and folders across Library Folders and Locations; drops.js words it while dragging.
import { S, folderOpen, rootOpen } from './state.js'
import { edit, remember } from '../library/edits.js'
import { L } from '../layout/arrangement.js'
import { run } from './notify.js'
import { moveFolders, loadRootDirs, moveLocationDir, locationDirToLibrary, libraryFolderToLocation } from '../sidebar/sidebar.js'
import { movesIn, parseLocationTarget, isFullLocation } from './drops.js'
import { onDrop, onDragHover } from './dragDrop.js'
import { dropOnFrame } from '../plugins/bridge.js'

function siblingsOf(id) {
  const f = S.sidebar.folders.find((x) => x.id === id)
  return S.sidebar.folders.filter((x) => (x.parent_id ?? null) === (f?.parent_id ?? null))
}
function handleDrop(target, payload, el, zone, mods) {
  const [kind, idStr] = target.split(':')
  const id = Number(idStr)
  const loc = parseLocationTarget(target)
  if (payload.drop) return payload.drop(target, zone)
  if (payload.type === 'items') {
    const ids = payload.ids
    if (kind === 'frame') dropOnFrame(id, ids, mods)
    else if (loc) run('transfer', { action: 'to_dir', ids, folder: null, root: loc.root, path: loc.path })
    else if (kind === 'folder') {
      // let go over the folder they are in
      if (payload.from === id && !mods?.ctrl && !L().subfolders) return
      remember('folders', id)
      if (payload.trashed) edit.restoreTo(ids, id)
      else if (mods?.ctrl) edit.copyTo(ids, id)
      else if (!mods?.shift && movesIn(S.sidebar, payload.root)) edit.moveIn(ids, id)
      else if (payload.from != null && payload.from !== id && !mods?.shift) edit.folder('move_items', { id, ids, value: String(payload.from) })
      else edit.folder('add', { id, ids })
    } else if (kind === 'all') {
      if (payload.trashed) edit.trash(ids, false)
      else if (movesIn(S.sidebar, payload.root)) edit.moveIn(ids, null)
      else if (payload.from != null) edit.folder('unadd_tree', { id: payload.from, ids })
    } else if (kind === 'uncategorized') {
      if (movesIn(S.sidebar, payload.root)) edit.moveIn(ids, null)
      else edit.folder('clear', { ids })
    } else if (kind === 'tag') edit.addTags(ids, [S.sidebar.tags.find((t) => t.id === id)?.name].filter(Boolean))
    else if (kind === 'trash') edit.trash(ids, true)
  } else if (payload.type === 'folder') {
    if (loc) {
      libraryFolderToLocation(payload.ids, loc.root, loc.path)
    } else if (kind === 'folders-root') {
      moveFolders(payload.ids, null)
    } else if (kind === 'folder') {
      if (zone === 'inside') {
        moveFolders(payload.ids.filter((f) => f !== id), id)
        folderOpen[id] = true
      } else {
        const t = S.sidebar.folders.find((x) => x.id === id)
        const sibs = siblingsOf(id).filter((x) => !payload.ids.includes(x.id))
        const at = sibs.findIndex((x) => x.id === id)
        const before = zone === 'before' ? id : sibs[at + 1]?.id ?? null
        moveFolders(payload.ids, t?.parent_id ?? null, before)
      }
    }
  } else if (payload.type === 'dir') {
    if (loc) {
      moveLocationDir(payload.root, payload.path, loc.root, loc.path)
    } else if (kind === 'folders-root') {
      locationDirToLibrary(payload.root, payload.path, null, isFullLocation(S.sidebar, payload.root) && !mods?.shift)
    } else if (kind === 'folder') {
      locationDirToLibrary(payload.root, payload.path, id, isFullLocation(S.sidebar, payload.root) && !mods?.shift)
    }
  }
}
// a closed folder or location opens while a drag rests on it
function handleHover(target) {
  if (target.startsWith('folder:')) folderOpen[Number(target.split(':')[1])] = true
  else if (target.startsWith('root:')) {
    const rid = Number(target.slice(5))
    rootOpen[rid] = true
    loadRootDirs(rid)
  } else if (target.startsWith('dir:')) {
    const loc = parseLocationTarget(target)
    if (loc) {
      rootOpen[loc.root] = true
      rootOpen[`${loc.root}:${loc.path}`] = true
    }
  }
}

export function installDrops() {
  onDrop(handleDrop)
  onDragHover(handleHover)
}
