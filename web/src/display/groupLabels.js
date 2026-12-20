// Section heading labels for Group by spans and lazy cover fetching for Subfolders (folders and location directories).
import { computed, markRaw, ref, watch } from 'vue'
import { S, folderOpen, rootOpen } from '../app/state.js'
import { call } from '../platform/ipc.js'
import { thumbUrl } from '../platform/fileUrls.js'
import { setScope } from '../library/navigation.js'
import { clearSelection } from '../library/selection.js'
import { directRootDirs, deleteSide, loadRootDirs, createLocationDir, renameLocationDir, deleteLocationDir, locationDirToLibrary } from '../sidebar/sidebar.js'
import { edit, pickFolderCover, resetFolderCover } from '../library/edits.js'
import { run } from '../app/notify.js'
import { shortcutLabel } from '../app/shortcuts.js'
import { t } from '../shared/i18n.js'

const KNOWN_KINDS = new Set(['image', 'video', 'audio', 'document', 'code', 'link', 'archive', 'font', 'model', 'other'])
const KNOWN_DATES = new Set(['later', 'today', 'yesterday', 'thisWeek', 'lastWeek', 'thisMonth', 'lastMonth', 'thisYear', 'unknown'])
const KNOWN_SIZES = new Set(['empty', 'tiny', 'small', 'medium', 'large', 'huge'])

function currentFolderLabel() {
  const sc = S.resultsScope
  if (sc?.kind === 'folder') return S.sidebar.folders.find((f) => f.id === sc.id)?.name || t('grid.groups.contents')
  if (sc?.kind === 'smart') return S.sidebar.smart.find((f) => f.id === sc.id)?.name || t('grid.groups.contents')
  if (sc?.kind === 'rootdir') {
    const p = sc.path || ''
    return p.slice(p.lastIndexOf('/') + 1) || S.sidebar.roots.find((r) => r.id === sc.id)?.label || t('grid.groups.contents')
  }
  if (sc?.kind === 'root') return S.sidebar.roots.find((r) => r.id === sc.id)?.label || t('grid.groups.location')
  return t('grid.groups.contents')
}

/** Localized heading text for one layout section. */
export function sectionTitle(sec) {
  switch (sec.kind) {
    case 'contents': return t('grid.groups.contents')
    case 'current': return currentFolderLabel()
    case 'folder': return sec.val
    case 'kind': return KNOWN_KINDS.has(sec.val) ? t(`grid.groups.kinds.${sec.val}`) : sec.val
    case 'ptype': return sec.val
    case 'date': return KNOWN_DATES.has(sec.val) ? t(`grid.groups.dates.${sec.val}`) : sec.val
    case 'size': return KNOWN_SIZES.has(sec.val) ? t(`grid.groups.sizes.${sec.val}`) : sec.val
    case 'rating': {
      if (sec.val === 'favorite') return t('filters.chips.favorite')
      if (sec.val === 'explicit') return t('filters.chips.explicit')
      const n = Number(sec.val)
      return n > 0 ? t('grid.groups.rating', { count: n.toLocaleString() }, n) : t('grid.groups.unrated')
    }
    case 'location':
      if (sec.val === 'library') return t('grid.groups.library')
      if (sec.val === 'linked') return t('grid.groups.linked')
      return S.sidebar.roots.find((r) => String(r.id) === sec.val)?.label || t('grid.groups.location')
    case 'bool': return sec.val === '1' ? t('filters.value.yes') : t('filters.value.no')
    case 'empty': return t('grid.groups.empty')
    default: return sec.val
  }
}

/** Direct child subfolders of the displayed scope (Curio folder or indexed Location directory). */
export function scopeSubs(scope = S.resultsScope) {
  if (!scope) return []
  if (scope.kind === 'folder') {
    return S.sidebar.folders
      .filter((f) => f.parent_id === scope.id)
      .map((f) => ({ key: 'f:' + f.id, kind: 'folder', id: f.id, parentId: f.parent_id, name: f.name, count: f.count, color: f.color, icon: f.icon, createdAt: f.created_at, coverVer: f.cover_ver || 0, drop: 'folder:' + f.id }))
  }
  if (scope.kind === 'root' || scope.kind === 'rootdir') {
    return directRootDirs(scope.id, scope.kind === 'rootdir' ? scope.path || '' : '').map((d) => ({
      key: 'd:' + scope.id + ':' + d.path,
      kind: 'rootdir',
      rootId: scope.id,
      path: d.path,
      name: d.name,
      count: d.count,
      color: null,
      icon: null,
      createdAt: 0,
      drop: 'dir:' + scope.id + ':' + d.path,
    }))
  }
  return []
}

/** Navigate into a subfolder item produced by `scopeSubs()`. */
export function openSubfolder(sub) {
  if (sub.kind === 'folder') {
    folderOpen[sub.parentId] = true
    setScope('folder', sub.id)
  } else {
    rootOpen[sub.rootId] = true
    if (S.scope.kind === 'rootdir' && S.scope.path) rootOpen[sub.rootId + ':' + S.scope.path] = true
    setScope('rootdir', sub.rootId, null, sub.path)
  }
}

// ------------------------------------------------------------------ lazy subfolder covers

const covers = markRaw(new Map())
export const subCoversVer = ref(0)
let coversLib = null
const pendingFolders = new Map()
const pendingDirs = new Map()
let flushTimer = null

function checkLibrary() {
  if (coversLib === S.startup.current) return
  coversLib = S.startup.current
  covers.clear()
  pendingFolders.clear()
  pendingDirs.clear()
  clearTimeout(flushTimer)
  flushTimer = null
}

/** Drop cached covers that had no thumbnail yet so freshly built thumbnails can populate them. */
export function retryEmptyCovers() {
  let dropped = false
  for (const [k, v] of covers) {
    if (!v.thumbs?.length && v.count > 0) {
      covers.delete(k)
      dropped = true
    }
  }
  if (dropped) subCoversVer.value++
}

export function coverOf(sub) {
  void subCoversVer.value
  checkLibrary()
  return covers.get(sub.key) || null
}

export function coverPic(sub) {
  const thumb = coverOf(sub)?.thumbs?.[0]
  return thumb ? thumbUrl(thumb.uid, thumb.ver) : null
}

export function coverColor(sub) {
  return coverOf(sub)?.color || null
}

export function invalidateFolderCover(id) {
  if (covers.delete('f:' + id)) subCoversVer.value++
}

export function renameSubfolder(sub) {
  if (!sub) return
  if (sub.kind === 'rootdir') {
    const r = S.sidebar.roots.find((x) => x.id === sub.rootId)
    if (r?.access === 'organize') renameLocationDir(sub.rootId, sub.path)
    return
  }
  if (sub.kind !== 'folder') return
  const f = S.sidebar.folders.find((x) => x.id === sub.id)
  if (!f) return
  S.dialogs.name = {
    title: t('grid.subfolders.renameTitle'),
    name: f.name,
    okLabel: t('common.save'),
    done: (name) => name !== f.name && edit.folder('rename', { id: f.id, name }),
  }
}

export function deleteSubfolder(sub) {
  if (!sub) return
  if (sub.kind === 'rootdir') {
    const r = S.sidebar.roots.find((x) => x.id === sub.rootId)
    if (r?.access === 'organize') deleteLocationDir(sub.rootId, sub.path, sub.count)
    return
  }
  if (sub.kind !== 'folder') return
  deleteSide('folder', [sub.id])
}

export function subfolderMenuItems(sub) {
  if (!sub) return []
  if (sub.kind === 'rootdir') {
    const r = S.sidebar.roots.find((x) => x.id === sub.rootId)
    const full = r?.access === 'organize'
    return [
      { label: t('sidebar.menu.reveal'), icon: 'folder-open', command: () => run('location_dir_op', { op: 'reveal', root: sub.rootId, path: sub.path }) },
      { label: t('sidebar.menu.newSubfolder'), icon: 'folder-plus', visible: full, command: () => createLocationDir(sub.rootId, sub.path) },
      { label: t('sidebar.menu.rename'), icon: 'cursor-text', shortcut: 'F2', visible: full, command: () => renameLocationDir(sub.rootId, sub.path) },
      { separator: true },
      { label: t('sidebar.menu.moveIn'), icon: 'folder-up', visible: full, command: () => locationDirToLibrary(sub.rootId, sub.path, null, true) },
      { label: t('sidebar.menu.copyIn'), icon: 'copy-plus', disabled: !sub.count, command: () => run('transfer', { action: 'copy_in', ids: [], root: sub.rootId, path: sub.path }) },
      { separator: true, visible: full },
      { label: t('sidebar.menu.delete'), icon: 'trash', danger: true, shortcut: 'Delete', visible: full, command: () => deleteLocationDir(sub.rootId, sub.path, sub.count) },
    ]
  }
  if (sub.kind !== 'folder') return []
  const f = S.sidebar.folders.find((x) => x.id === sub.id)
  if (!f) return []
  return [
    { label: t('sidebar.menu.rename'), icon: 'cursor-text', shortcut: 'F2', command: () => renameSubfolder(sub) },
    { label: t('sidebar.menu.autoTag'), icon: 'tag', shortcut: shortcutLabel(S.ui.keys, 'folder.defaultTags'), command: () => (S.dialogs.autoTag = { id: f.id, name: f.name, tags: [...(f.auto_tags || [])] }) },
    { separator: true },
    { label: t('sidebar.menu.setCover'), icon: 'photo-edit', command: () => pickFolderCover(f.id) },
    { label: t('sidebar.menu.resetCover'), icon: 'photo-off', visible: (f.cover_ver || 0) > 0, command: () => resetFolderCover(f.id) },
    { separator: true },
    { label: t('sidebar.menu.removeFolder'), icon: 'folder-x', shortcut: 'Delete', command: () => deleteSide('folder', [f.id]) },
  ]
}

const subStamp = (sub) => `${sub.count}:${sub.coverVer || 0}`

export function ensureSubCovers(list) {
  checkLibrary()
  let any = false
  for (const sub of list) {
    const cached = covers.get(sub.key)
    if (cached && cached.stamp === subStamp(sub)) continue
    if (sub.kind === 'folder') {
      if (!pendingFolders.has(sub.id)) {
        pendingFolders.set(sub.id, sub)
        any = true
      }
    } else {
      let bucket = pendingDirs.get(sub.rootId)
      if (!bucket) pendingDirs.set(sub.rootId, (bucket = new Map()))
      if (!bucket.has(sub.path)) {
        bucket.set(sub.path, sub)
        any = true
      }
    }
  }
  if (any && !flushTimer) flushTimer = setTimeout(flushCovers, 0)
}

async function flushCovers() {
  flushTimer = null
  const lib = coversLib
  const folders = [...pendingFolders.values()]
  pendingFolders.clear()
  const dirsByRoot = [...pendingDirs.entries()].map(([rootId, map]) => [rootId, [...map.values()]])
  pendingDirs.clear()
  let changed = false
  if (folders.length) {
    const res = await call('folder_covers', { ids: folders.map((f) => f.id) }).catch(() => null)
    if (res && lib === coversLib) {
      for (const f of folders) {
        const hit = res[f.id]
        if (hit) covers.set(f.key, { thumbs: hit.thumbs || [], count: hit.count, color: hit.color || null, stamp: subStamp(f) })
      }
      changed = true
    }
  }
  for (const [rootId, subs] of dirsByRoot) {
    const res = await call('root_dir_covers', { root: rootId, paths: subs.map((d) => d.path) }).catch(() => null)
    if (res && lib === coversLib) {
      for (const d of subs) {
        const hit = res[d.path]
        if (hit) covers.set(d.key, { thumbs: hit.thumbs || [], count: hit.count, color: hit.color || null, stamp: subStamp(d) })
      }
      changed = true
    }
  }
  if (changed) subCoversVer.value++
}

/** Subfolder listing, selection and context-menu state shared by grid and spectrum views. */
export function useSubfolders(lay, subMenu, { scopeSource = () => S.resultsScope, onScopeChange } = {}) {
  watch(
    () => [S.scope.kind, S.scope.id],
    ([kind, id]) => {
      if (kind === 'root' || kind === 'rootdir') loadRootDirs(id)
    },
    { immediate: true },
  )
  const subs = computed(() => (lay.value.showSubfolders === false ? [] : scopeSubs()))
  const hasSubs = computed(() => subs.value.length > 0)
  const pickedSub = ref(null)
  const subMenuTarget = ref(null)
  let firstSubClick = null
  const clearPickedSub = () => {
    pickedSub.value = null
    firstSubClick = null
  }
  watch(scopeSource, () => {
    clearPickedSub()
    onScopeChange?.()
  })
  watch(() => S.selected.length, (n) => {
    if (n) pickedSub.value = null
  })
  function pickSub(e, sub) {
    if (e.detail === 1) firstSubClick = sub.key
    S.sideFocus = false
    pickedSub.value = sub.key
    clearSelection()
  }
  function goSub(sub) {
    clearPickedSub()
    openSubfolder(sub)
  }
  function openSub(e, sub) {
    if (e.detail >= 2 && firstSubClick !== sub.key) return
    goSub(sub)
  }
  function openSubMenu(e, sub) {
    if (sub.kind !== 'folder') return
    S.sideFocus = false
    pickedSub.value = sub.key
    clearSelection()
    subMenuTarget.value = sub
    subMenu.value.show(e)
  }
  const subMenuItems = () => subfolderMenuItems(subMenuTarget.value)
  const subCount = (sub) => coverOf(sub)?.count ?? sub.count
  return { subs, hasSubs, pickedSub, clearPickedSub, pickSub, goSub, openSub, openSubMenu, subMenuItems, subCount }
}
