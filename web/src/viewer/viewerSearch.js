// Shared state and controller for in-document search (`v.search`), backed by whichever searchable viewer is open (TextView, ReaderView, etc.).
import { computed, reactive } from 'vue'
import { t } from '../shared/i18n.js'
import { closeCollapsed, openCollapsed } from '../layout/arrangement.js'

export const VIEWER_SEARCH_MAX = 1000
const LIVE_DEBOUNCE_MS = 80

let provider = null
let searchSeq = 0
let debounceTimer = null

// Registered UI surfaces: expanded sidebar instance(s) and fallback popover in ItemViewer.
const expandedSurfaces = new Set()
let fallbackSurface = null

export const viewerSearch = reactive({
  available: false,
  owner: '',
  itemKey: '',
  query: '',
  searchedQuery: '',
  groups: [],
  more: false,
  active: -1,
  status: '',
  placeholder: '',
  running: false,
})

export const viewerSearchHits = computed(() => viewerSearch.groups.flatMap((g) => g.items))

function stopPending() {
  clearTimeout(debounceTimer)
  debounceTimer = null
  searchSeq++
  viewerSearch.running = false
  provider?.stop?.()
}

function resetResults() {
  viewerSearch.searchedQuery = ''
  viewerSearch.groups = []
  viewerSearch.more = false
  viewerSearch.active = -1
  viewerSearch.status = provider?.hint?.() || ''
}

function updateStatus() {
  const hint = provider?.hint?.() || ''
  if (hint) {
    viewerSearch.status = hint
    return
  }
  const q = viewerSearch.query.trim()
  if (!q) {
    viewerSearch.status = ''
    return
  }
  const count = viewerSearchHits.value.length
  if (!count) {
    viewerSearch.status = t('reader.search.none')
    return
  }
  if (viewerSearch.active >= 0) {
    const current = (viewerSearch.active + 1).toLocaleString()
    viewerSearch.status = viewerSearch.more
      ? t('formats.textSearch.positionMore', { current, count: VIEWER_SEARCH_MAX.toLocaleString() })
      : t('formats.textSearch.position', { current, count: count.toLocaleString() })
  } else {
    viewerSearch.status = viewerSearch.more
      ? t('reader.search.foundMore', { count: VIEWER_SEARCH_MAX.toLocaleString() })
      : t('reader.search.found', { count: count.toLocaleString() }, count)
  }
}

/** Registers the active viewer's search implementation. Switching items clears previous query and results. */
export function setViewerSearch(next) {
  if (!next) return clearViewerSearch()
  const changedItem = next.owner !== viewerSearch.owner || next.itemKey !== viewerSearch.itemKey
  if (changedItem) stopPending()
  provider = next
  viewerSearch.available = true
  viewerSearch.owner = next.owner
  viewerSearch.itemKey = next.itemKey
  viewerSearch.placeholder = next.placeholder?.() || t('formats.textSearch.placeholder')
  if (changedItem) {
    viewerSearch.query = ''
    resetResults()
  } else if (viewerSearch.query.trim()) {
    refreshViewerSearch()
  } else {
    viewerSearch.status = next.hint?.() || ''
  }
}

export function clearViewerSearch(owner = null) {
  if (owner && provider?.owner !== owner) return
  stopPending()
  provider = null
  viewerSearch.available = false
  viewerSearch.owner = ''
  viewerSearch.itemKey = ''
  viewerSearch.query = ''
  viewerSearch.placeholder = ''
  resetResults()
  closeViewerSearch()
}

export function registerExpandedSearch(surface) {
  expandedSurfaces.add(surface)
  return () => expandedSurfaces.delete(surface)
}

export function registerFallbackSearch(surface) {
  fallbackSurface = surface
  return () => {
    if (fallbackSurface === surface) fallbackSurface = null
  }
}

/** Runs the current query against the active viewer (sync for TextView, async generator for ReaderView). */
export async function runViewerSearch({ scroll = true, keepIndex = false } = {}) {
  clearTimeout(debounceTimer)
  debounceTimer = null
  const run = ++searchSeq
  provider?.stop?.()
  const q = viewerSearch.query.trim()
  const hint = provider?.hint?.() || ''
  if (!provider || hint || !q) {
    viewerSearch.running = false
    resetResults()
    return
  }
  viewerSearch.searchedQuery = q
  const prevActive = keepIndex ? viewerSearch.active : -1
  viewerSearch.groups = []
  viewerSearch.more = false
  viewerSearch.active = -1

  const result = provider.search(q)
  if (!result) {
    viewerSearch.running = false
    updateStatus()
    return
  }

  // Synchronous provider (TextView)
  if (typeof result[Symbol.asyncIterator] !== 'function') {
    if (run !== searchSeq) return
    const items = (result.hits || []).map((it, i) => ({ ...it, idx: i }))
    viewerSearch.groups = items.length ? [{ label: '', items }] : []
    viewerSearch.more = !!result.more
    if (items.length) {
      const idx = prevActive >= 0 ? Math.min(prevActive, items.length - 1) : 0
      viewerSearch.active = idx
      provider.go?.(items[idx], { scroll })
    }
    updateStatus()
    return
  }

  // Async generator provider (ReaderView)
  viewerSearch.running = true
  viewerSearch.status = t('reader.search.searching')
  let count = 0
  try {
    for await (const r of result) {
      if (run !== searchSeq) return
      if (r.progress != null) {
        const percent = Math.round(r.progress * 100)
        viewerSearch.status = count
          ? t('reader.search.progressFound', { percent, count: count.toLocaleString() }, count)
          : t('reader.search.progress', { percent })
        continue
      }
      if (!r.items?.length) continue
      const items = []
      for (const it of r.items) {
        if (count >= VIEWER_SEARCH_MAX) {
          viewerSearch.more = true
          break
        }
        items.push({ key: it.key, pre: it.excerpt?.pre || '', match: it.excerpt?.match || '', post: it.excerpt?.post || '', idx: count })
        count++
      }
      if (items.length) viewerSearch.groups.push({ label: r.label || '', items })
      // the rest of a long book has nothing more to add to the list
      if (viewerSearch.more) break
    }
  } catch (e) {
    if (run === searchSeq) {
      viewerSearch.running = false
      viewerSearch.status = t('reader.search.failed', { error: e.message || e })
    }
    return
  }
  if (run !== searchSeq) return
  viewerSearch.running = false
  updateStatus()
}

export function refreshViewerSearch() {
  if (!provider || !viewerSearch.query.trim()) {
    if (provider) viewerSearch.status = provider.hint?.() || ''
    return
  }
  if (provider.live) runViewerSearch({ scroll: false, keepIndex: true })
}

export function onViewerSearchInput() {
  clearTimeout(debounceTimer)
  debounceTimer = null
  const q = viewerSearch.query.trim()
  if (!q) {
    stopPending()
    resetResults()
    return
  }
  if (provider?.live) {
    debounceTimer = setTimeout(() => runViewerSearch({ scroll: true }), LIVE_DEBOUNCE_MS)
  }
}

export function clearViewerSearchQuery() {
  viewerSearch.query = ''
  stopPending()
  resetResults()
}

export function pickViewerSearchHit(hit) {
  if (!hit || !provider) return
  viewerSearch.active = hit.idx
  provider.go?.(hit, { scroll: true })
  updateStatus()
}

export function stepViewerSearchHit(delta) {
  const list = viewerSearchHits.value
  if (!list.length || !provider) return
  const next = viewerSearch.active < 0 ? (delta > 0 ? 0 : list.length - 1) : (viewerSearch.active + delta + list.length) % list.length
  const hit = list[next]
  viewerSearch.active = hit.idx
  provider.go?.(hit, { scroll: true })
  updateStatus()
}

export function submitViewerSearch(shiftKey = false) {
  const q = viewerSearch.query.trim()
  if (!q || !provider) return
  if (debounceTimer) return runViewerSearch({ scroll: true })
  if (q === viewerSearch.searchedQuery && viewerSearchHits.value.length) stepViewerSearchHit(shiftKey ? -1 : 1)
  else runViewerSearch({ scroll: true })
}

/** Opens and focuses whichever `v.search` surface is active: an expanded sidebar panel, a collapsed toolbar/rail popover, or the viewer's fallback popover. */
export function openViewerSearch(initialText = null) {
  if (!provider) return false
  const text = initialText != null ? initialText : provider.selectedText?.() || null
  if (text) {
    viewerSearch.query = text
    runViewerSearch({ scroll: true })
  }
  for (const s of expandedSurfaces) {
    if (s.focus()) return true
  }
  if (openCollapsed('v.search')) return true
  if (fallbackSurface?.open()) return true
  return false
}

export function closeViewerSearch() {
  const closedCollapsed = closeCollapsed('v.search')
  const closedFallback = !!fallbackSurface?.close()
  return closedCollapsed || closedFallback
}
