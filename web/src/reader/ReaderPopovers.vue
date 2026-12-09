<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import Popover from 'openvue/popover'
import InputText from 'openvue/inputtext'
import AppIcon from '../shared/AppIcon.vue'
import AppListSearch from '../shared/AppListSearch.vue'
import { Grid } from './grid.js'
import { t } from './readerText.js'

const FOUND_MAX = 1000

const props = defineProps({
  keyOf: { type: Function, default: () => '' },
  searchFn: { type: Function, default: null },
})

const emit = defineEmits(['go', 'menu', 'toggleMark', 'removeMark', 'renameMark', 'stopSearch', 'stateChange'])

const navPop = ref()
const searchPop = ref()
const navInput = ref()
const searchInput = ref()
const fallbackAnchor = ref()
const contentsEl = ref()
const pagesHost = ref()
const hitsEl = ref()

const navVisible = ref(false)
const searchVisible = ref(false)

const tabs = ref(['contents', 'bookmarks'])
const navTab = ref('contents')
const navQueries = ref({ contents: '', bookmarks: '', pages: '' })
const contents = ref([])
const marks = ref([])
const place = ref({ contentsAt: -1, shown: new Set(), markText: '', pages: [] })

const renamingKey = ref(null)
const renameDraft = ref('')
const renameInput = ref()

const searchQuery = ref('')
const searchedQuery = ref('')
const searchStatus = ref('')
const searchGroups = ref([])
const searchActive = ref(-1)
let searchSeq = 0

let grid = null
let picturesSource = null

const hasContents = computed(() => contents.value.length > 0)
const hasPages = computed(() => tabs.value.includes('pages'))
const navQuery = computed({
  get: () => navQueries.value[navTab.value] || '',
  set: (v) => {
    navQueries.value[navTab.value] = v
  },
})
const navPlaceholder = computed(() => {
  if (navTab.value === 'contents') return t('reader.side.filterContents')
  if (navTab.value === 'bookmarks') return t('reader.side.filterBookmarks')
  return t('reader.side.goToPage')
})
const isCurrentMarked = computed(() => place.value.shown.size > 0)
const markButtonLabel = computed(() => {
  const base = place.value.markText || (isCurrentMarked.value ? t('reader.marks.remove') : t('reader.marks.add'))
  const k = props.keyOf('bookmark')
  return k ? `${base} (${k})` : base
})
const emptyMarksText = computed(() => {
  const k = props.keyOf('bookmark')
  return k ? t('reader.marks.noneKey', { key: k }) : t('reader.marks.noneYet')
})

const filteredContents = computed(() => {
  const q = (navQueries.value.contents || '').trim().toLowerCase()
  const out = []
  contents.value.forEach((c, i) => {
    if (q && !c.label.toLowerCase().includes(q) && !String(c.num ?? '').includes(q)) return
    out.push({ ...c, index: i })
  })
  return out
})

const filteredMarks = computed(() => {
  const q = (navQueries.value.bookmarks || '').trim().toLowerCase()
  return marks.value.filter((b) => !q || b.text.toLowerCase().includes(q) || String(b.num ?? '').toLowerCase().includes(q))
})

const flatHits = computed(() => searchGroups.value.flatMap((g) => g.items))

function anchorFor(toolId) {
  return document.querySelector(`.toolbar [data-tool="${toolId}"]`) || document.querySelector(`[data-tool="${toolId}"]`) || fallbackAnchor.value
}

function defaultNavTab() {
  if (contents.value.length) return 'contents'
  if (tabs.value.includes('pages')) return 'pages'
  return 'bookmarks'
}

function ensurePagesGrid() {
  if (!pagesHost.value) return
  if (!grid) {
    grid = new Grid(pagesHost.value, {
      pictures: picturesSource,
      onOpen: (p) => emit('go', p),
      onMenu: (p, pages) => emit('menu', p, pages),
      onSelect: () => {},
    })
  } else if (grid.pictures !== picturesSource) {
    grid.pictures = picturesSource
    grid.clear()
  }
  const w = pagesHost.value.clientWidth || 320
  grid.show({ gridStyle: 'masonry', gridSize: w }, place.value.pages[0] ?? 0)
  grid.showCurrent(place.value.pages)
}

function destroyGrid() {
  grid?.destroy()
  grid = null
}

function selectNavTab(tab) {
  if (tab === 'contents' && !contents.value.length && tabs.value.includes('pages')) tab = 'pages'
  if (tab === 'pages' && !tabs.value.includes('pages')) tab = defaultNavTab()
  if (tab === 'contents' && !contents.value.length && !tabs.value.includes('pages')) tab = 'bookmarks'
  if (navTab.value === 'pages' && tab !== 'pages') destroyGrid()
  navTab.value = tab
  renamingKey.value = null
  nextTick(() => {
    if (tab === 'pages') ensurePagesGrid()
    else if (tab === 'contents' && !(navQueries.value.contents || '').trim()) {
      contentsEl.value?.querySelector('.rp-row.current')?.scrollIntoView({ block: 'nearest' })
    }
    navInput.value?.focus()
  })
}

function openNav(tab) {
  const targetTab = tab || (navTab.value && (navTab.value === 'bookmarks' || (navTab.value === 'contents' && contents.value.length) || (navTab.value === 'pages' && tabs.value.includes('pages'))) ? navTab.value : defaultNavTab())
  if (searchVisible.value) searchPop.value?.hide()
  if (navVisible.value) {
    selectNavTab(targetTab)
    return
  }
  navTab.value = targetTab
  const anchor = anchorFor('side')
  if (!anchor) return
  navPop.value?.show({ currentTarget: anchor }, anchor)
}

function toggleNav(tab) {
  if (navVisible.value) {
    if (tab && tab !== navTab.value && !(tab === 'contents' && navTab.value === 'pages')) {
      selectNavTab(tab)
    } else {
      navPop.value?.hide()
    }
    return
  }
  openNav(tab)
}

function openSearch(text) {
  if (navVisible.value) navPop.value?.hide()
  if (text != null) searchQuery.value = text
  if (!searchVisible.value) {
    const anchor = anchorFor('search')
    if (!anchor) return
    searchPop.value?.show({ currentTarget: anchor }, anchor)
  } else {
    nextTick(() => focusSearchInput())
  }
  if (text) runSearch(text)
}

function toggleSearch() {
  if (searchVisible.value) searchPop.value?.hide()
  else openSearch()
}

function focusNavInput() {
  navInput.value?.focus()
  navInput.value?.input?.()?.select?.()
}

function focusSearchInput() {
  searchInput.value?.focus()
  searchInput.value?.input?.()?.select?.()
}

function onNavShow() {
  navVisible.value = true
  emit('stateChange')
  nextTick(() => {
    if (navTab.value === 'pages') ensurePagesGrid()
    else if (navTab.value === 'contents' && !(navQueries.value.contents || '').trim()) {
      contentsEl.value?.querySelector('.rp-row.current')?.scrollIntoView({ block: 'nearest' })
    }
    focusNavInput()
  })
}

function onNavHide() {
  navVisible.value = false
  renamingKey.value = null
  destroyGrid()
  emit('stateChange')
}

function onSearchShow() {
  searchVisible.value = true
  emit('stateChange')
  nextTick(() => focusSearchInput())
}

function onSearchHide() {
  searchVisible.value = false
  emit('stateChange')
}

function onNavInput() {
  if (navTab.value === 'pages' && grid) {
    const n = parseInt((navQueries.value.pages || '').trim(), 10)
    const count = grid.pictures?.pages?.length || 0
    if (Number.isInteger(n) && n >= 1 && n <= count) grid.show({ gridStyle: 'masonry', gridSize: pagesHost.value?.clientWidth || 320 }, n - 1)
  }
}

function onNavKey(e) {
  if (e.key === 'Enter') {
    e.preventDefault()
    if (navTab.value === 'pages') {
      const n = parseInt((navQueries.value.pages || '').trim(), 10)
      const count = picturesSource?.pages?.length || 0
      if (Number.isInteger(n) && count) emit('go', Math.max(0, Math.min(count - 1, n - 1)))
    } else if (navTab.value === 'contents' && filteredContents.value.length) {
      goRow(filteredContents.value[0].key)
    } else if (navTab.value === 'bookmarks' && filteredMarks.value.length) {
      goRow(filteredMarks.value[0].key)
    }
  }
}

function onSearchInput() {
  if (!searchQuery.value.trim()) {
    stopSearch()
    searchedQuery.value = ''
    searchGroups.value = []
    searchStatus.value = ''
    searchActive.value = -1
  }
}

function onSearchKey(e) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
    e.preventDefault()
    e.stopPropagation()
    focusSearchInput()
    return
  }
  if (e.key === 'Enter') {
    e.preventDefault()
    const q = searchQuery.value.trim()
    if (!q) return
    if (q === searchedQuery.value && flatHits.value.length) stepHit(e.shiftKey ? -1 : 1)
    else runSearch(q)
  }
}

function onPopoverEsc(which, e) {
  if (which === 'nav') {
    if (renamingKey.value != null) return
    const inp = navInput.value?.input?.()
    if (document.activeElement === inp && navQuery.value) {
      e.preventDefault()
      navQuery.value = ''
      onNavInput()
      return
    }
    e.preventDefault()
    navPop.value?.hide()
  } else {
    const inp = searchInput.value?.input?.()
    if (document.activeElement === inp && searchQuery.value) {
      e.preventDefault()
      searchQuery.value = ''
      onSearchInput()
      return
    }
    e.preventDefault()
    searchPop.value?.hide()
  }
}

function goRow(key) {
  emit('go', key)
}

function startRename(b) {
  renamingKey.value = b.key
  renameDraft.value = b.label || b.text
  nextTick(() => {
    const el = renameInput.value?.$el || (Array.isArray(renameInput.value) ? renameInput.value[0]?.$el : null)
    el?.focus?.()
    el?.select?.()
  })
}

function finishRename(b, keep) {
  if (renamingKey.value !== b.key) return
  renamingKey.value = null
  const next = renameDraft.value.trim()
  if (keep && next !== (b.label || b.text)) emit('renameMark', b.key, next)
}

function stopSearch() {
  searchSeq++
  emit('stopSearch')
}

async function runSearch(text) {
  stopSearch()
  const run = searchSeq
  const q = text.trim()
  searchedQuery.value = q
  searchGroups.value = []
  searchActive.value = -1
  if (!q || !props.searchFn) {
    searchStatus.value = ''
    return
  }
  searchStatus.value = t('reader.search.searching')
  let count = 0
  try {
    for await (const r of props.searchFn(q)) {
      if (run !== searchSeq) return
      if (r.progress != null) {
        const percent = Math.round(r.progress * 100)
        searchStatus.value = count ? t('reader.search.progressFound', { percent, count: count.toLocaleString() }, count) : t('reader.search.progress', { percent })
        continue
      }
      if (!r.items?.length) continue
      const items = []
      for (const it of r.items) {
        if (count >= FOUND_MAX) break
        items.push({ key: it.key, pre: it.excerpt?.pre || '', match: it.excerpt?.match || '', post: it.excerpt?.post || '', idx: count })
        count++
      }
      if (items.length) searchGroups.value.push({ label: r.label || '', items })
    }
  } catch (e) {
    if (run === searchSeq) searchStatus.value = t('reader.search.failed', { error: e.message || e })
    return
  }
  if (run !== searchSeq) return
  searchStatus.value = !count ? t('reader.search.none') : count >= FOUND_MAX ? t('reader.search.foundMore', { count: count.toLocaleString() }) : t('reader.search.found', { count: count.toLocaleString() }, count)
}

function pickHit(hit) {
  searchActive.value = hit.idx
  emit('go', hit.key)
}

function stepHit(delta) {
  const list = flatHits.value
  if (!list.length) return
  const next = searchActive.value < 0 ? (delta > 0 ? 0 : list.length - 1) : (searchActive.value + delta + list.length) % list.length
  const hit = list[next]
  searchActive.value = hit.idx
  emit('go', hit.key)
  nextTick(() => hitsEl.value?.querySelector('.rp-hit.current')?.scrollIntoView({ block: 'nearest' }))
}

function setTabs(ids) {
  tabs.value = ids || []
}

function setPictures(pictures) {
  picturesSource = pictures
  if (grid && grid.pictures !== pictures) {
    grid.pictures = pictures
    grid.clear()
  }
}

function load(nextContents, nextMarks) {
  contents.value = nextContents || []
  marks.value = nextMarks || []
  navQueries.value = { contents: '', bookmarks: '', pages: '' }
  renamingKey.value = null
  stopSearch()
  searchQuery.value = ''
  searchedQuery.value = ''
  searchGroups.value = []
  searchStatus.value = ''
  searchActive.value = -1
  if (navVisible.value) {
    if (navTab.value === 'contents' && !contents.value.length) navTab.value = defaultNavTab()
    else if (navTab.value === 'pages' && !tabs.value.includes('pages')) navTab.value = defaultNavTab()
    if (navTab.value === 'pages') nextTick(() => ensurePagesGrid())
  }
}

function setMarks(nextMarks) {
  marks.value = nextMarks || []
  grid?.marked?.()
}

function setPlace(nextPlace) {
  place.value = { contentsAt: -1, shown: new Set(), markText: '', pages: [], ...nextPlace }
  if (navVisible.value && navTab.value === 'pages') grid?.showCurrent(place.value.pages)
}

function closeAll() {
  let closed = false
  if (navVisible.value) {
    navPop.value?.hide()
    closed = true
  }
  if (searchVisible.value) {
    searchPop.value?.hide()
    closed = true
  }
  return closed
}

function onFrameDown() {
  closeAll()
}

onMounted(() => window.addEventListener('curio-frame-down', onFrameDown))
onBeforeUnmount(() => {
  window.removeEventListener('curio-frame-down', onFrameDown)
  stopSearch()
  closeAll()
})

defineExpose({
  get open() {
    return navVisible.value || searchVisible.value
  },
  get navOpen() {
    return navVisible.value
  },
  get searchOpen() {
    return searchVisible.value
  },
  setTabs,
  setPictures,
  load,
  setMarks,
  setPlace,
  openNav,
  toggleNav,
  openSearch,
  toggleSearch,
  closeAll,
  stopSearch,
})
</script>

<template>
  <span ref="fallbackAnchor" class="rp-fallback" aria-hidden="true" />

  <Popover ref="navPop" class="list-pop" @show="onNavShow" @hide="onNavHide">
    <div class="rp-box" tabindex="-1" @keydown.esc.stop="onPopoverEsc('nav', $event)">
      <AppListSearch ref="navInput" v-model="navQuery" :placeholder="navPlaceholder" @input="onNavInput" @keydown="onNavKey">
        <button v-if="hasContents" type="button" class="icon-btn rp-head-btn" :class="{ on: navTab === 'contents' }" v-tooltip.bottom="$t('reader.side.contents')" :aria-label="$t('reader.side.contents')" @click="selectNavTab('contents')"><AppIcon name="list" :size="16" /></button>
        <button v-if="hasPages" type="button" class="icon-btn rp-head-btn" :class="{ on: navTab === 'pages' }" v-tooltip.bottom="$t('reader.side.pages')" :aria-label="$t('reader.side.pages')" @click="selectNavTab('pages')"><AppIcon name="layout-grid" :size="16" /></button>
        <button type="button" class="icon-btn rp-head-btn" :class="{ on: navTab === 'bookmarks' }" v-tooltip.bottom="$t('reader.side.bookmarks')" :aria-label="$t('reader.side.bookmarks')" @click="selectNavTab('bookmarks')"><AppIcon name="bookmark" :size="16" /></button>
      </AppListSearch>

      <div v-if="navTab === 'contents'" ref="contentsEl" class="rp-list">
        <p v-if="!contents.length" class="faint rp-empty">{{ $t('reader.side.noContents') }}</p>
        <p v-else-if="!filteredContents.length" class="faint rp-empty">{{ $t('reader.side.noMatches') }}</p>
        <div v-for="c in filteredContents" :key="c.index" class="rp-row" :class="{ current: c.index === place.contentsAt }" :style="c.depth ? { paddingInlineStart: `calc(${0.7 + c.depth * 0.9}rem * var(--g))` } : undefined" :title="c.label" @click="goRow(c.key)">
          <span class="grow ellipsis">{{ c.label }}</span>
          <span v-if="c.num != null" class="rp-num faint">{{ c.num }}</span>
        </div>
      </div>

      <div v-else-if="navTab === 'bookmarks'" class="rp-marks-wrap">
        <button type="button" class="rp-mark-toggle" @click="emit('toggleMark')">
          <AppIcon :name="isCurrentMarked ? 'bookmark-off' : 'bookmark-plus'" :size="16" />
          <span class="grow ellipsis">{{ markButtonLabel }}</span>
        </button>
        <div class="rp-list">
          <p v-if="!marks.length" class="faint rp-empty">{{ emptyMarksText }}</p>
          <p v-else-if="!filteredMarks.length" class="faint rp-empty">{{ $t('reader.side.noMatches') }}</p>
          <div v-for="b in filteredMarks" :key="b.key" class="rp-row" :class="{ current: place.shown.has(b.key) }" :title="b.text" @click="renamingKey !== b.key && goRow(b.key)">
            <InputText v-if="renamingKey === b.key" ref="renameInput" v-model="renameDraft" :maxlength="120" class="rp-rename grow" @click.stop @keydown.enter.prevent.stop="finishRename(b, true)" @keydown.esc.prevent.stop="finishRename(b, false)" @blur="finishRename(b, true)" />
            <span v-else class="grow ellipsis" @dblclick.stop="startRename(b)">{{ b.text }}</span>
            <span v-if="b.num != null" class="rp-num faint">{{ b.num }}</span>
            <button type="button" class="icon-btn rp-del" v-tooltip.bottom="$t('reader.marks.remove')" :aria-label="$t('reader.marks.remove')" @click.stop="emit('removeMark', b.key)"><AppIcon name="x" :size="14" /></button>
          </div>
        </div>
      </div>

      <div v-else class="rp-pages">
        <div ref="pagesHost" class="rp-pages-host" />
      </div>
    </div>
  </Popover>

  <Popover ref="searchPop" class="list-pop" @show="onSearchShow" @hide="onSearchHide">
    <div class="rp-box rp-search-box" tabindex="-1" @keydown.esc.stop="onPopoverEsc('search', $event)">
      <AppListSearch ref="searchInput" v-model="searchQuery" :placeholder="$t('reader.search.placeholder')" @input="onSearchInput" @keydown="onSearchKey">
        <button v-if="searchQuery" type="button" class="icon-btn rp-head-btn" :aria-label="$t('layout.search.clear')" @click="searchQuery = ''; onSearchInput(); focusSearchInput()"><AppIcon name="x" :size="14" /></button>
        <template v-if="flatHits.length">
          <button type="button" class="icon-btn rp-head-btn" v-tooltip.bottom="$t('reader.search.previous')" :aria-label="$t('reader.search.previous')" @click="stepHit(-1)"><AppIcon name="chevron-up" :size="16" /></button>
          <button type="button" class="icon-btn rp-head-btn" v-tooltip.bottom="$t('reader.search.next')" :aria-label="$t('reader.search.next')" @click="stepHit(1)"><AppIcon name="chevron-down" :size="16" /></button>
        </template>
      </AppListSearch>

      <div v-if="searchStatus" class="rp-status faint">{{ searchStatus }}</div>

      <div v-if="searchGroups.length" ref="hitsEl" class="rp-list">
        <template v-for="(g, gi) in searchGroups" :key="gi">
          <div v-if="g.label" class="rp-group faint">{{ g.label }}</div>
          <div v-for="hit in g.items" :key="hit.idx" class="rp-row rp-hit" :class="{ current: hit.idx === searchActive }" @click="pickHit(hit)">{{ hit.pre }}<mark>{{ hit.match }}</mark>{{ hit.post }}</div>
        </template>
      </div>
    </div>
  </Popover>
</template>

<style scoped>
.rp-fallback { position: absolute; top: 0; right: calc(0.7rem * var(--g)); width: 1px; height: 1px; pointer-events: none; }
.rp-box { width: round(25.17rem, 1px); max-height: min(36rem, 72vh); display: flex; flex-direction: column; font-size: 1rem; outline: none; }
.rp-search-box { width: round(26.57rem, 1px); }
.rp-box :deep(.list-search) { gap: 0.14rem; }
.rp-box :deep(.list-search .p-inputtext) { margin-inline-start: calc(0.42rem * var(--g)); }
.rp-head-btn { flex: none; min-width: round(1.82rem, 1px); height: round(1.82rem, 1px); padding: 0; }
.rp-list { flex: 1; min-height: 0; overflow: auto; padding: calc(0.28rem * var(--g)); }
.rp-marks-wrap { display: flex; flex-direction: column; flex: 1; min-height: 0; }
.rp-mark-toggle { display: flex; align-items: center; gap: calc(0.49rem * var(--g)); width: 100%; border: 0; border-bottom: 1px solid var(--border); padding: calc(0.42rem * var(--g)) calc(0.7rem * var(--g)); background: transparent; color: var(--text); font: inherit; text-align: left; cursor: pointer; flex: none; transition: background-color var(--anim); }
.rp-mark-toggle:hover { background: var(--hover); }
.rp-row { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); padding: calc(0.35rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: pointer; }
.rp-row:hover { background: var(--hover); }
.rp-row.current { background: var(--active); color: var(--text); }
.rp-num { font-variant-numeric: tabular-nums; font-size: 0.85rem; flex: none; }
.rp-rename { min-width: 0; padding: 0.14rem 0.42rem; height: auto; }
.rp-del { flex: none; min-width: round(1.4rem, 1px); height: round(1.4rem, 1px); padding: 0; color: var(--text-faint); visibility: hidden; }
.rp-row:hover .rp-del, .rp-del:focus-visible { visibility: visible; }
.rp-empty { padding: calc(0.56rem * var(--g)); margin: 0; font-size: 0.92rem; }
.rp-status { padding: calc(0.42rem * var(--g)) calc(0.7rem * var(--g)); font-size: 0.85rem; border-bottom: 1px solid var(--border); flex: none; }
.rp-group { padding: calc(0.49rem * var(--g)) calc(0.56rem * var(--g)) calc(0.14rem * var(--g)); font-size: 0.85rem; }
.rp-hit { display: block; white-space: normal; font-size: 0.92rem; line-height: 1.35; color: var(--text-muted); }
.rp-hit mark { background: color-mix(in srgb, var(--accent) 35%, transparent); color: var(--text); border-radius: calc(2px * var(--r)); }
.rp-pages { position: relative; height: min(28rem, 58vh); min-height: round(12rem, 1px); }
.rp-pages-host { position: absolute; inset: 0; overflow: hidden; }
.rp-pages-host :deep(.grid) { position: absolute; inset: 0; overflow: auto; outline: none; overscroll-behavior: contain; }
.rp-pages-host :deep(.cell) { position: absolute; cursor: pointer; border-radius: calc(4px * var(--r)); overflow: hidden; background: color-mix(in srgb, var(--text) 5%, transparent); }
.rp-pages-host :deep(.cell img) { display: block; width: 100%; height: 100%; user-select: none; -webkit-user-drag: none; }
.rp-pages-host :deep(.cell:hover) { outline: 2px solid color-mix(in srgb, var(--accent) 50%, transparent); outline-offset: 1px; }
.rp-pages-host :deep(.cell.current) { outline: 2px solid var(--accent); outline-offset: 1px; }
.rp-pages-host :deep(.cell::before), .rp-pages-host :deep(.cell:has(img)::before) { content: attr(data-page); position: absolute; inset: auto 0.28rem 0.28rem auto; display: block; padding: 0 0.35rem; border-radius: calc(4px * var(--r)); background: rgb(0 0 0 / 0.55); color: #fff; font-size: 0.85rem; z-index: 1; }
</style>
