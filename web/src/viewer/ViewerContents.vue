<script setup>
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import AppListSearch from '../shared/AppListSearch.vue'
import AppWidgetHeading from '../shared/AppWidgetHeading.vue'
import { L } from '../layout/arrangement.js'
import { saveUi } from '../app/preferences.js'
import { goViewerNav, registerExpandedContents, viewerNav } from './viewerNav.js'

// Table of contents widget (`v.contents`): collapsible list in sidebars; popover shows a filter input only for long tables of contents.
const FILTER_MIN = 12
const props = defineProps({ id: { type: String, default: 'v.contents' }, popup: Boolean })
const closePopup = inject('closeCollapsed', null)

const rootEl = ref()
const listEl = ref()
const filterInput = ref()
const query = ref('')

const state = computed(() => {
  const l = L()
  l.widgetState ||= {}
  return (l.widgetState[props.id] ||= {})
})
const collapsed = computed(() => !props.popup && !!state.value.collapsed)
function toggleCollapsed() {
  state.value.collapsed = !collapsed.value
  saveUi()
}

const showFilter = computed(() => props.popup && viewerNav.contents.length >= FILTER_MIN)
const filtered = computed(() => {
  const q = showFilter.value ? query.value.trim().toLowerCase() : ''
  const out = []
  viewerNav.contents.forEach((c, i) => {
    if (q && !c.label.toLowerCase().includes(q) && !String(c.num ?? '').includes(q)) return
    out.push({ ...c, index: i })
  })
  return out
})

function scrollCurrent() {
  nextTick(() => listEl.value?.querySelector('.vn-row.current')?.scrollIntoView({ block: 'nearest' }))
}

function onKey(e) {
  if (e.key === 'Enter' && filtered.value.length) {
    e.preventDefault()
    goViewerNav(filtered.value[0].key)
  }
}

function onEsc(e) {
  const inp = filterInput.value?.input?.()
  if (showFilter.value && document.activeElement === inp && query.value) {
    e.preventDefault()
    query.value = ''
    return
  }
  if (props.popup && closePopup) {
    e.preventDefault()
    closePopup()
  }
}

watch(() => viewerNav.contentsAt, () => {
  if (!query.value.trim()) scrollCurrent()
})

let unregister = null
onMounted(() => {
  if (props.popup) {
    scrollCurrent()
    if (showFilter.value) nextTick(() => filterInput.value?.focus())
  } else {
    unregister = registerExpandedContents({
      reveal() {
        const el = rootEl.value
        if (!el || !el.offsetParent) return false
        if (collapsed.value) {
          state.value.collapsed = false
          saveUi()
        }
        scrollCurrent()
        return true
      },
    })
  }
})
onBeforeUnmount(() => unregister?.())
</script>

<template>
  <div ref="rootEl" class="vn-root" :class="{ popup }">
    <AppWidgetHeading v-if="!popup" :title="$t('layout.parts.v.contents.label')" :collapsed="collapsed" @toggle="toggleCollapsed" />
    <div v-if="!collapsed" class="vn-box" :class="{ popup }" tabindex="-1" @keydown.esc.stop="onEsc">
      <AppListSearch v-if="showFilter" ref="filterInput" v-model="query" :placeholder="$t('reader.side.filterContents')" @keydown="onKey" />
      <div ref="listEl" class="vn-list">
        <p v-if="!viewerNav.contents.length" class="faint vn-empty">{{ $t('reader.side.noContents') }}</p>
        <p v-else-if="!filtered.length" class="faint vn-empty">{{ $t('reader.side.noMatches') }}</p>
        <div v-for="c in filtered" :key="c.index" class="vn-row" :class="{ current: c.index === viewerNav.contentsAt }" :style="c.depth ? { paddingInlineStart: `calc(${0.7 + c.depth * 0.9}rem * var(--g))` } : undefined" @click="goViewerNav(c.key)">
          <span class="grow ellipsis">{{ c.label }}</span>
          <span v-if="c.num != null" class="vn-num faint">{{ c.num }}</span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.vn-root { display: flex; flex-direction: column; min-height: 0; }
.vn-root.popup { flex: 1; }
.vn-box { display: flex; flex-direction: column; min-height: 0; font-size: 1rem; outline: none; }
.vn-box.popup { max-height: min(36rem, 72vh); flex: 1; }
.vn-box :deep(.list-search) { gap: 0.14rem; }
.vn-box :deep(.list-search .p-inputtext) { margin-inline-start: calc(0.42rem * var(--g)); }
.vn-list { flex: 1; min-height: 0; overflow: auto; }
.vn-box.popup .vn-list { padding: calc(0.28rem * var(--g)); }
.vn-box:not(.popup) .vn-list { max-height: min(24rem, 45vh); padding-bottom: calc(0.28rem * var(--g)); }
.vn-row { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); padding: calc(0.35rem * var(--g)) calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: pointer; }
.vn-row:hover { background: var(--hover); }
.vn-row.current { background: var(--active); color: var(--text); }
.vn-num { font-variant-numeric: tabular-nums; font-size: 0.85rem; flex: none; }
.vn-empty { padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)); margin: 0; font-size: 0.92rem; }
</style>
