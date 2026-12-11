// Shared state and actions for viewer Contents (`v.contents`) and Bookmarks (`v.bookmarks`) panel widgets.
import { reactive } from 'vue'
import { closeCollapsed, openCollapsed } from '../layout/arrangement.js'
import { closeViewerSearch } from './viewerSearch.js'

let actions = null
const expandedContents = new Set()

export const viewerNav = reactive({
  available: false,
  contents: [],
  marks: [],
  contentsAt: -1,
  shown: new Set(),
  markText: '',
  keyOf: () => '',
})

export function setViewerNav(next) {
  actions = next
  viewerNav.available = !!next
  viewerNav.keyOf = next?.keyOf || (() => '')
}

export function clearViewerNav() {
  actions = null
  viewerNav.available = false
  viewerNav.contents = []
  viewerNav.marks = []
  viewerNav.contentsAt = -1
  viewerNav.shown = new Set()
  viewerNav.markText = ''
  viewerNav.keyOf = () => ''
  closeViewerNav()
}

export function loadViewerNav(contents, marks) {
  viewerNav.contents = contents || []
  viewerNav.marks = marks || []
  viewerNav.contentsAt = -1
  viewerNav.shown = new Set()
  viewerNav.markText = ''
}

export function setViewerMarks(marks) {
  viewerNav.marks = marks || []
}

export function setViewerPlace(place) {
  viewerNav.contentsAt = place?.contentsAt ?? -1
  viewerNav.shown = place?.shown || new Set()
  viewerNav.markText = place?.markText || ''
}

export const goViewerNav = (key) => actions?.go?.(key)
export const toggleViewerMark = () => actions?.toggleMark?.()
export const removeViewerMark = (key) => actions?.removeMark?.(key)
export const renameViewerMark = (key, label) => actions?.renameMark?.(key, label)

export function registerExpandedContents(surface) {
  expandedContents.add(surface)
  return () => expandedContents.delete(surface)
}

export function openViewerContents() {
  if (!viewerNav.available || !viewerNav.contents.length) return false
  closeViewerSearch()
  closeCollapsed('v.bookmarks')
  for (const s of expandedContents) {
    if (s.reveal()) return true
  }
  return openCollapsed('v.contents')
}

export function openViewerBookmarks() {
  if (!viewerNav.available) return false
  closeViewerSearch()
  closeCollapsed('v.contents')
  return openCollapsed('v.bookmarks')
}

export function closeViewerNav() {
  const c = closeCollapsed('v.contents')
  const b = closeCollapsed('v.bookmarks')
  return c || b
}
