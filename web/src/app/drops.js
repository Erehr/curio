// What a drop will do, shown while dragging. The rules are written out in docs/features/organize/drag-drop.md.
import { t } from '../shared/i18n.js'
import { S } from './state.js'

const MAC = navigator.userAgent.includes('Mac')
const WINDOWS = navigator.userAgent.includes('Windows')
/** The key that makes a drop move, as a text names it. */
const MOVE_KEY = MAC ? 'Command' : 'Shift'

/** What the keys held say a drop does, as the system's own file manager has them: 'copy', 'move', 'link', or nothing. */
export function dropAction({ shift, ctrl, alt, meta } = {}) {
  if (MAC) return alt && meta ? 'link' : alt ? 'copy' : meta ? 'move' : ''
  if (ctrl) return shift ? 'link' : 'copy'
  return shift ? 'move' : alt && WINDOWS ? 'link' : ''
}

/** Parse `root:<id>` or `dir:<id>:<relPath>` drop target into `{ root, path }`, or null. */
export function parseLocationTarget(target) {
  if (!target) return null
  if (target.startsWith('root:')) return { root: Number(target.slice(5)), path: '' }
  if (target.startsWith('dir:')) {
    const rest = target.slice(4)
    const i = rest.indexOf(':')
    if (i < 0) return null
    return { root: Number(rest.slice(0, i)), path: rest.slice(i + 1) }
  }
  return null
}

/** Whether dragging may move a location's files on disk; not from another device. */
export function isFullLocation(sidebar, rootId) {
  return S.can.files && sidebar?.roots?.find((r) => r.id === rootId)?.access === 'organize'
}

function locationTargetName(sidebar, loc) {
  if (loc.path) return loc.path.split('/').pop()
  return sidebar?.roots?.find((r) => r.id === loc.root)?.label || t('app.drops.theFolder')
}

/** The drop target of an item's card: a group made by hand takes more files, while a file a rule grouped belongs to its main file. */
export const groupTarget = (it) => (it?.by_hand && it.status === 'Ok' ? `group:${it.id}` : undefined)

/** Whether an item drag accepts the target `kind:id` (or named target like `all`, `uncategorized`, `trash`). `ids` are the items dragged. */
export function acceptItemDrop(target, { ids = [], from = null, root = null, trashed = false, uncategorized = false, sidebar = null } = {}) {
  if (!target) return false
  if (target.startsWith('group:')) return !trashed && ids.length > 0 && !ids.includes(Number(target.slice(6)))
  if (target.startsWith('folder:') || target.startsWith('tag:') || target.startsWith('frame:')) return true
  if (target === 'trash') return !trashed
  if (target === 'all') return from != null || trashed || movesIn(sidebar, root)
  if (target === 'uncategorized') return !trashed && !uncategorized
  const loc = parseLocationTarget(target)
  if (loc) return !trashed && isFullLocation(sidebar, loc.root)
  return false
}

/** Items dragged inside the window, over the target `kind:id` (or nothing). `from` is the folder being viewed: dragged out of it they move, from anywhere else they are linked into the folder and stay where they are. `how` is what the keys held ask for instead (`dropAction`): 'copy' makes each an independent copy, 'move' takes them out of every other folder. `root` is the location being viewed: like another drive, its files move into the library only when asked to, and only from one with Full access. `trashed`: dragged out of the Trash, they are restored into the folder. */
export function itemDropText(target, n, sidebar, { how = '', from = null, root = null, trashed = false } = {}) {
  const loc = parseLocationTarget(target)
  if (loc) {
    const args = { count: n, name: locationTargetName(sidebar, loc) }
    return movesTo(sidebar, loc, root, how) ? t('app.drops.moveToLocation', args) : t('app.drops.copyToLocation', args)
  }
  const [kind, idStr] = (target || '').split(':')
  const id = Number(idStr)
  switch (kind) {
    case 'folder': {
      if (trashed) {
        const name = sidebar?.folders?.find((f) => f.id === id)?.name || t('app.drops.theFolder')
        return t('app.drops.restore', { count: n, name })
      }
      if (how === 'copy') return t('app.drops.copy')
      if (how === 'move') return root == null || movesIn(sidebar, root) ? t('app.drops.move') : t('app.drops.link')
      return how === 'link' ? t('app.drops.link') : ''
    }
    case 'all': {
      if (trashed) return t('app.drops.restoreLibrary', { count: n })
      if (movesIn(sidebar, root)) return t('app.drops.moveInLibrary', { count: n })
      if (from != null) {
        const out = sidebar?.folders?.find((f) => f.id === from)?.name || t('app.drops.thisFolder')
        return t('app.drops.takeOut', { count: n, from: out })
      }
      return ''
    }
    case 'uncategorized':
      return movesIn(sidebar, root) ? t('app.drops.moveInLibrary', { count: n }) : t('app.drops.clearFolders', { count: n })
    case 'tag': {
      const name = sidebar?.tags?.find((t) => t.id === id)?.name
      return t('app.drops.tag', { count: n, name: name || '' }).trim()
    }
    case 'group':
      return t('app.drops.group', { count: n })
    case 'trash':
      return t('app.drops.trash', { count: n })
    case 'frame':
      return t('app.drops.plugin', { count: n })
    default:
      return ''
  }
}

/** Label shown when dragging a Library folder over a Full-access location (empty when rearranging inside Folders). */
export function folderDropText(target, count, sidebar, { how = '' } = {}) {
  const loc = parseLocationTarget(target)
  if (!loc) return ''
  const args = { count, name: locationTargetName(sidebar, loc) }
  return movesTo(sidebar, loc, null, how) ? t('app.drops.moveFolderToLocation', args) : t('app.drops.copyFolderToLocation', args)
}

/** Label shown when dragging a Location directory over another location dir or into Library Folders. */
export function dirDropText(target, fromRoot, sidebar, { how = '' } = {}) {
  if (!target) return ''
  const loc = parseLocationTarget(target)
  if (loc) {
    const args = { name: locationTargetName(sidebar, loc) }
    return movesTo(sidebar, loc, fromRoot, how) ? t('app.drops.moveDirTo', args) : t('app.drops.copyDirTo', args)
  }
  const moveFiles = dirMoves(sidebar, fromRoot, how)
  const full = isFullLocation(sidebar, fromRoot)
  if (target === 'folders-root') return moveFiles ? t('app.drops.moveDirToLib') : full ? t('app.drops.linkOrMoveDirToLib', { key: MOVE_KEY }) : t('app.drops.linkDirToLib')
  if (target.startsWith('folder:')) {
    const id = Number(target.slice(7))
    const name = sidebar?.folders?.find((f) => f.id === id)?.name || t('app.drops.theFolder')
    return moveFiles ? t('app.drops.moveDirToLibFolder', { name }) : full ? t('app.drops.linkOrMoveDirToLibFolder', { name, key: MOVE_KEY }) : t('app.drops.linkDirToLibFolder', { name })
  }
  return ''
}

/** Whether what is dropped on a place in a location (`loc`) moves there: like another drive, it takes copies unless asked to move, and what is in the location already moves unless asked to copy. `root` is the location it comes from, null for the library; only one with Full access gives its files away. */
export function movesTo(sidebar, loc, root, how) {
  return how !== 'copy' && (how === 'move' || loc.root === root) && (root == null || isFullLocation(sidebar, root))
}

/** Whether the files of a location's folder dropped into the library move there; they stay in place unless asked to. */
export function dirMoves(sidebar, root, how) {
  return how === 'move' && isFullLocation(sidebar, root)
}

/** Whether items dragged from the location `root` can move into the library: its files may be organized. */
export function movesIn(sidebar, root) {
  return root != null && isFullLocation(sidebar, root)
}

/** Files dragged in from outside, which are copied in, or `moving` from another library; `folder` the folder under the pointer or shown, if any. */
export function fileDropText({ folder, library, moving }) {
  if (library) return t('app.drops.openLibrary')
  if (moving) return folder ? t('app.drops.moveInto', { name: folder }) : t('app.drops.moveIntoLibrary')
  return folder ? t('app.drops.copyInto', { name: folder }) : t('app.drops.copyIntoLibrary')
}
