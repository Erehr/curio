// Tag colours, and the tag and folder picker.
import { computed } from 'vue'
import { S } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import { t } from '../shared/i18n.js'
import { tagTree } from './tagGroups.js'

// ------------------------------------------------------------------ tag colours

const tagByName = computed(() => new Map(S.sidebar.tags.map((x) => [x.name, x])))

/** A tag's colour comes from its first group, and shows wherever the tag does. */
export function tagColor(nameOrTag) {
  const t = typeof nameOrTag === 'string' ? tagByName.value.get(nameOrTag) : nameOrTag
  if (!t) return null
  return tagTree.value.color(t.group_ids?.[0]) || t.color || null
}
/** Colours for a tag chip. */
export function tagTint(name) {
  const c = tagColor(name)
  return c ? { '--tint': c } : {}
}

// ------------------------------------------------------------------ how the tag manager lists them

export const TAG_SORTS = ['az', 'za', 'high', 'low']
export const TAG_LAYOUTS = computed(() => [{ value: 'grid', label: t('layout.tags.grid'), icon: 'layout-grid' }, { value: 'list', label: t('layout.tags.list'), icon: 'menu-2' }])
export function setTagView(key, value) {
  S.ui.tagView[key] = value
  saveUi()
}

// ------------------------------------------------------------------ folder refs and labels

const folderById = computed(() => new Map(S.sidebar.folders.map((x) => [x.id, x])))
const folderByUid = computed(() => new Map(S.sidebar.folders.filter((x) => x.uid).map((x) => [x.uid, x])))
const folderNameCount = computed(() => {
  const m = new Map()
  for (const f of S.sidebar.folders) {
    const k = f.name.toLowerCase()
    m.set(k, (m.get(k) || 0) + 1)
  }
  return m
})

/** Folder by numeric id, stable UUID or unique case-insensitive name. */
export function folderByRef(ref) {
  if (typeof ref === 'number') return folderById.value.get(ref) || null
  if (ref == null || ref === '') return null
  const s = String(ref)
  const hit = folderByUid.value.get(s)
  if (hit) return hit
  const lo = s.toLowerCase()
  return folderNameCount.value.get(lo) === 1 ? S.sidebar.folders.find((f) => f.name.toLowerCase() === lo) || null : null
}

function folderTrail(f) {
  const parts = []
  let cur = f
  for (let i = 0; cur && i < 64; i++) {
    parts.unshift(cur.name)
    cur = cur.parent_id != null ? folderById.value.get(cur.parent_id) : null
  }
  return parts
}

const FOLDER_PATH_TIP_DELAY = 800

/** Full path of a folder or folder ref ("Photos / Screenshots / PC"). */
export function folderPath(ref) {
  const f = typeof ref === 'object' && ref ? ref : folderByRef(ref)
  return f ? folderTrail(f).join(' / ') : ''
}

/** Delayed full-path tooltip for nested folders only; undefined for top-level folders. */
export function folderPathTip(ref) {
  const f = typeof ref === 'object' && ref ? ref : folderByRef(ref)
  return f && f.parent_id != null ? { value: folderPath(f), showDelay: FOLDER_PATH_TIP_DELAY } : undefined
}

/** Display name of a folder or folder ref. */
export function folderLabel(ref) {
  const f = typeof ref === 'object' && ref ? ref : folderByRef(ref)
  if (!f) return typeof ref === 'number' ? '?' : String(ref ?? '?')
  return f.name
}

// ------------------------------------------------------------------ tag and folder popups

/** How wide the popup is: the Tags one is as narrow as a filter's list without its groups pane. */
export const pickerWidth = (kind, forFilter) => (kind !== 'tags' ? 400 : forFilter || S.ui.picker.sidebar ? 440 : 260)

const PICKER_H = { tags: 520, folders: 380 }
const EDGE = 6

function besideInspector(zone, kind, anchorRect) {
  const z = zone.getBoundingClientRect()
  const partRect = zone.querySelector(kind === 'tags' ? '.part-w-tags > *' : '.part-w-folders > *')?.getBoundingClientRect()
  const ref = anchorRect || (partRect?.height ? partRect : null)
  if (zone.classList.contains('bottom-inspector')) {
    return { x: ref ? ref.left : z.left + 8, y: 90, above: z.top - EDGE, end: null }
  }
  // beside the Inspector rather than over it, so its chips show each change; left of it keeps the right edge anchored as the groups pane toggles
  const onRight = z.left + z.width / 2 > window.innerWidth / 2
  return { x: onRight ? EDGE : z.right + EDGE, y: ref ? ref.top - 8 : z.top + 8, above: null, end: onRight ? z.left - EDGE : null }
}

function fromPoint(ax, ay, w, h) {
  let x = ax
  let end = null
  if (ax + w > window.innerWidth - EDGE) {
    if (ax - w >= EDGE) end = ax
    else x = Math.max(EDGE, window.innerWidth - w - EDGE)
  }
  let y = ay
  let above = null
  if (ay + h > window.innerHeight - EDGE) {
    if (ay - h >= EDGE) above = ay
    else y = Math.max(EDGE, window.innerHeight - h - EDGE)
  }
  return { x, y, above, end }
}

/** Open the popup beside whatever was clicked; clicking the same trigger again closes it. */
export function openPicker(kind, e, opts = {}) {
  const anchor = e?.currentTarget || null
  if (anchor && S.picker?.anchor === anchor && S.picker?.kind === kind) {
    S.picker = null
    return
  }
  const r = anchor?.getBoundingClientRect?.()
  const w = pickerWidth(kind, !!opts.onToggle)
  const h = PICKER_H[kind] || 380
  let pos = { x: (window.innerWidth - w) / 2, y: 90, above: null, end: null }
  const zone = e?.currentTarget?.closest?.('.zone.inspector')
  if (zone) {
    pos = besideInspector(zone, kind, r)
  } else if (r) {
    const onRight = r.left > window.innerWidth / 2
    pos = { x: onRight ? EDGE : r.left, y: onRight ? r.top - 56 : r.bottom + EDGE, above: null, end: onRight ? r.left - 12 : null }
  } else if (e?.clientX != null) {
    pos = fromPoint(e.clientX, e.clientY, w, h)
  } else {
    // shortcut: align beside the Inspector when hovering over it, otherwise slightly over the selected item and to its right (flipping upward/left like a context menu)
    const hovered = document.querySelector('.zone.inspector:hover') || document.querySelector('.pane.side:hover .zone.inspector, .reveal.side:hover .zone.inspector')
    if (hovered) {
      pos = besideInspector(hovered, kind, null)
    } else if (!S.viewer) {
      const cell = document.querySelector(`[data-item="${S.selected[S.selected.length - 1]}"]`)?.getBoundingClientRect()
      if (cell) {
        const ax = cell.left + Math.min(Math.round(cell.width * 0.5), 220)
        const ay = cell.top + Math.min(Math.round(cell.height * 0.45), 72)
        pos = fromPoint(ax, ay, w, h)
      }
    }
  }
  S.picker = { ...opts, kind, anchor, ids: opts.ids || [...S.selected], ...pos }
}
