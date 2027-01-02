// What a drop inside the window does: items onto a folder, a location, a tag, the Trash or a plugin's page, and folders across Library Folders and Locations; drops.js words it while dragging.
import { S, folderOpen, rootOpen } from './state.js'
import { edit, remember } from '../library/edits.js'
import { L } from '../layout/arrangement.js'
import { run } from './notify.js'
import { moveFolders, loadRootDirs, moveLocationDir, copyLocationDir, locationDirToLibrary, libraryFolderToLocation } from '../sidebar/sidebar.js'
import { dirMoves, movesIn, movesTo, parseLocationTarget } from './drops.js'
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
    // a file of a group stays in it: what is dropped is a copy
    const how = payload.part ? 'copy' : mods?.how
    if (kind === 'frame') dropOnFrame(id, ids, mods)
    else if (loc) run('transfer', { action: movesTo(S.sidebar, loc, payload.root, how) ? 'to_dir' : 'copy_to_dir', ids, folder: null, root: loc.root, path: loc.path })
    else if (kind === 'folder') {
      // let go over the folder they are in
      if (payload.from === id && how !== 'copy' && !L().subfolders) return
      remember('folders', id)
      if (payload.trashed) edit.restoreTo(ids, id)
      else if (how === 'copy') edit.copyTo(ids, id)
      else if (how === 'move' && movesIn(S.sidebar, payload.root)) edit.moveIn(ids, id)
      else if (how !== 'link' && payload.from != null && payload.from !== id) edit.folder('move_items', { id, ids, value: String(payload.from) })
      // out of every other folder; the files of a location that can't be organized stay, so its items are linked
      else if (how === 'move' && payload.from == null && payload.root == null) edit.folder('move_items', { id, ids })
      else edit.folder('add', { id, ids })
    } else if (kind === 'all') {
      if (payload.trashed) edit.trash(ids, false)
      else if (movesIn(S.sidebar, payload.root)) edit.moveIn(ids, null)
      else if (payload.from != null) edit.folder('unadd_tree', { id: payload.from, ids })
    } else if (kind === 'uncategorized') {
      if (movesIn(S.sidebar, payload.root)) edit.moveIn(ids, null)
      else edit.folder('clear', { ids })
    } else if (kind === 'tag') edit.addTags(ids, [S.sidebar.tags.find((t) => t.id === id)?.name].filter(Boolean))
    else if (kind === 'group') edit.group(id, ids).catch(() => {})
    else if (kind === 'trash') edit.trash(ids, true)
  } else if (payload.type === 'folder') {
    if (loc) {
      libraryFolderToLocation(payload.ids, loc.root, loc.path, movesTo(S.sidebar, loc, null, mods?.how))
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
      const bring = movesTo(S.sidebar, loc, payload.root, mods?.how) ? moveLocationDir : copyLocationDir
      bring(payload.root, payload.path, loc.root, loc.path)
    } else if (kind === 'folders-root') {
      locationDirToLibrary(payload.root, payload.path, dirMoves(S.sidebar, payload.root, mods?.how) ? 'move' : 'link')
    } else if (kind === 'folder') {
      locationDirToLibrary(payload.root, payload.path, dirMoves(S.sidebar, payload.root, mods?.how) ? 'move' : 'link', id)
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
