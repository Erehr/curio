<script setup>
import { inject, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import AppIcon from '../shared/AppIcon.vue'
import AppListSearch from '../shared/AppListSearch.vue'
import { clearViewerSearchQuery, onViewerSearchInput, pickViewerSearchHit, registerExpandedSearch, stepViewerSearchHit, submitViewerSearch, viewerSearch, viewerSearchHits } from './viewerSearch.js'

// In-document search widget (`v.search`): headless input + results list in sidebars, and flush inside a popover when collapsed in a toolbar or compact rail.
const props = defineProps({ popup: Boolean })
const closePopup = inject('closeCollapsed', null)

const searchInput = ref()
const hitsEl = ref()
const rootEl = ref()

function focusInput() {
  searchInput.value?.focus()
  searchInput.value?.input?.()?.select?.()
}

function onKey(e) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
    e.preventDefault()
    e.stopPropagation()
    focusInput()
    return
  }
  if (e.key === 'F3') {
    e.preventDefault()
    stepViewerSearchHit(e.shiftKey ? -1 : 1)
    return
  }
  if (e.key === 'ArrowDown' && viewerSearchHits.value.length) {
    e.preventDefault()
    stepViewerSearchHit(1)
    return
  }
  if (e.key === 'ArrowUp' && viewerSearchHits.value.length) {
    e.preventDefault()
    stepViewerSearchHit(-1)
    return
  }
  if (e.key === 'Enter') {
    e.preventDefault()
    submitViewerSearch(e.shiftKey)
  }
}

function onEsc(e) {
  const inp = searchInput.value?.input?.()
  if (document.activeElement === inp && viewerSearch.query) {
    e.preventDefault()
    clearViewerSearchQuery()
    return
  }
  if (props.popup && closePopup) {
    e.preventDefault()
    closePopup()
  } else if (document.activeElement === inp) {
    e.preventDefault()
    inp.blur()
  }
}

watch(() => viewerSearch.active, (idx) => {
  if (idx < 0) return
  nextTick(() => hitsEl.value?.querySelector('.vs-hit.current')?.scrollIntoView({ block: 'nearest' }))
})

let unregister = null
onMounted(() => {
  if (props.popup) {
    nextTick(focusInput)
  } else {
    unregister = registerExpandedSearch({
      focus() {
        const el = rootEl.value
        if (!el || !el.offsetParent) return false
        nextTick(focusInput)
        return true
      },
    })
  }
})
onBeforeUnmount(() => unregister?.())
</script>

<template>
  <div ref="rootEl" class="vs-root" :class="{ popup }">
    <div class="vs-box" :class="{ popup }" tabindex="-1" @keydown.esc.stop="onEsc">
      <AppListSearch ref="searchInput" v-model="viewerSearch.query" :placeholder="viewerSearch.placeholder || $t('formats.textSearch.placeholder')" @input="onViewerSearchInput" @keydown="onKey">
        <button v-if="viewerSearch.query" type="button" class="icon-btn vs-head-btn" :aria-label="$t('layout.search.clear')" @click="clearViewerSearchQuery(); focusInput()"><AppIcon name="x" :size="14" /></button>
        <template v-if="viewerSearchHits.length">
          <button type="button" class="icon-btn vs-head-btn" v-tooltip.bottom="$t('reader.search.previous')" :aria-label="$t('reader.search.previous')" @click="stepViewerSearchHit(-1)"><AppIcon name="chevron-up" :size="16" /></button>
          <button type="button" class="icon-btn vs-head-btn" v-tooltip.bottom="$t('reader.search.next')" :aria-label="$t('reader.search.next')" @click="stepViewerSearchHit(1)"><AppIcon name="chevron-down" :size="16" /></button>
        </template>
      </AppListSearch>

      <div v-if="viewerSearch.status" class="vs-status faint">{{ viewerSearch.status }}</div>

      <div v-if="viewerSearch.groups.length" ref="hitsEl" class="vs-list">
        <template v-for="(g, gi) in viewerSearch.groups" :key="gi">
          <div v-if="g.label" class="vs-group faint">{{ g.label }}</div>
          <div v-for="hit in g.items" :key="hit.idx" class="vs-hit" :class="{ current: hit.idx === viewerSearch.active }" @click="pickViewerSearchHit(hit)">{{ hit.pre }}<mark>{{ hit.match }}</mark>{{ hit.post }}</div>
        </template>
      </div>
    </div>
  </div>
</template>

<style scoped>
.vs-root { display: flex; flex-direction: column; min-height: 0; }
.vs-root.popup { flex: 1; }
.vs-box { display: flex; flex-direction: column; min-height: 0; font-size: 1rem; outline: none; }
.vs-box.popup { max-height: min(36rem, 72vh); flex: 1; }
.vs-box:not(.popup) { border: 1px solid var(--border); border-radius: calc(7px * var(--r)); background: var(--surface); overflow: hidden; margin-bottom: calc(0.42rem * var(--g)); }
.vs-box :deep(.list-search) { gap: 0.14rem; }
.vs-box :deep(.list-search .p-inputtext) { margin-inline-start: calc(0.42rem * var(--g)); }
.vs-box:not(.popup) :deep(.list-search:last-child) { border-bottom: 0; }
.vs-head-btn { flex: none; min-width: round(1.82rem, 1px); height: round(1.82rem, 1px); padding: 0; }
.vs-status { padding: calc(0.42rem * var(--g)) calc(0.7rem * var(--g)); font-size: 0.85rem; border-bottom: 1px solid var(--border); flex: none; }
.vs-box:not(.popup) .vs-status:last-child { border-bottom: 0; }
.vs-list { flex: 1; min-height: 0; overflow: auto; padding: calc(0.28rem * var(--g)); }
.vs-box:not(.popup) .vs-list { max-height: min(24rem, 45vh); }
.vs-group { padding: calc(0.49rem * var(--g)) calc(0.56rem * var(--g)) calc(0.14rem * var(--g)); font-size: 0.85rem; }
.vs-hit { display: block; padding: calc(0.35rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); white-space: normal; font-size: 0.92rem; line-height: 1.35; color: var(--text-muted); cursor: pointer; }
.vs-hit:hover { background: var(--hover); }
.vs-hit.current { background: var(--active); color: var(--text); }
.vs-hit mark { background: color-mix(in srgb, var(--accent) 35%, transparent); color: var(--text); border-radius: calc(2px * var(--r)); }
</style>
