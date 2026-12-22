<script setup>
import { computed, nextTick, ref, useId, watch } from 'vue'
import Checkbox from 'openvue/checkbox'
import AppIcon from './AppIcon.vue'
import AppListSearch from './AppListSearch.vue'
import AppHighlight from './AppHighlight.vue'
import { fuzzy } from './text.js'
import { hasKeyboard } from './keys.js'

// Shared searchable list with collapsible source groups: single-select, toggle + pin, or multi-select with optional group toggle.
const props = defineProps({
  items: { type: Array, default: () => [] },
  groups: { type: Array, default: () => [] },
  mode: { type: String, default: 'single' },
  modelValue: { default: null },
  active: { type: Array, default: () => [] },
  pinned: { type: Array, default: () => [] },
  searchable: { type: Boolean, default: true },
  groupToggle: { type: Boolean, default: false },
  maxHeight: { type: String, default: '' },
  emptyText: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue', 'select', 'pin', 'toggle', 'toggle-group'])

const q = ref('')
const openGroup = ref(null)
const focusIdx = ref(-1)
const listEl = ref()
const searchEl = ref()
const term = computed(() => q.value.trim())

const groupKey = (g) => g.id ?? g.label
const activeSet = computed(() => new Set(props.mode === 'multi' ? (Array.isArray(props.modelValue) ? props.modelValue : []) : props.active))
const pinnedSet = computed(() => new Set(props.pinned))

const mainShown = computed(() => (term.value ? props.items.filter((a) => fuzzy(a.label, term.value)) : props.items))
const groupsShown = computed(() =>
  props.groups
    .map((g) => ({
      ...g,
      _key: groupKey(g),
      _items: term.value && !fuzzy(g.label, term.value) ? g.items.filter((a) => fuzzy(a.label, term.value)) : g.items,
    }))
    .filter((g) => g._items.length),
)
const isOpen = (g) => !!term.value || openGroup.value === g._key
const groupCheckedCount = (g) => g.items.filter((it) => activeSet.value.has(it.id)).length

// flat order of visible rows for keyboard navigation
const flatRows = computed(() => {
  const out = []
  for (const item of mainShown.value) out.push({ kind: 'item', key: 'i:' + item.id, item, parent: null })
  for (const g of groupsShown.value) {
    out.push({ kind: 'group', key: 'g:' + g._key, group: g, parent: null })
    if (isOpen(g)) {
      for (const item of g._items) out.push({ kind: 'item', key: 'i:' + g._key + ':' + item.id, item, parent: g._key })
    }
  }
  return out
})
watch(term, () => {
  focusIdx.value = term.value ? flatRows.value.findIndex((r) => r.kind === 'item') : -1
})
watch(flatRows, (rows) => {
  if (focusIdx.value >= rows.length) focusIdx.value = rows.length - 1
})

function toggleGroupOpen(g) {
  openGroup.value = openGroup.value === g._key ? null : g._key
}
function clickItem(item) {
  if (props.mode === 'single') {
    emit('update:modelValue', item.id)
    emit('select', item)
  } else if (props.mode === 'pin') {
    emit('select', item)
  } else {
    emit('toggle', item)
  }
}
function scrollFocused() {
  nextTick(() => listEl.value?.querySelector('.gl-row.focused')?.scrollIntoView({ block: 'nearest' }))
}
function onKey(e) {
  const rows = flatRows.value
  if (!rows.length) return
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    focusIdx.value = (focusIdx.value + 1) % rows.length
    scrollFocused()
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    focusIdx.value = focusIdx.value <= 0 ? rows.length - 1 : focusIdx.value - 1
    scrollFocused()
  } else if (e.key === 'ArrowRight' && focusIdx.value >= 0) {
    const r = rows[focusIdx.value]
    if (r?.kind === 'group' && !isOpen(r.group)) {
      e.preventDefault()
      openGroup.value = r.group._key
    }
  } else if (e.key === 'ArrowLeft' && focusIdx.value >= 0) {
    const r = rows[focusIdx.value]
    if (r?.kind === 'group' && isOpen(r.group) && !term.value) {
      e.preventDefault()
      openGroup.value = null
    } else if (r?.kind === 'item' && r.parent && !term.value) {
      e.preventDefault()
      const parentKey = r.parent
      openGroup.value = null
      nextTick(() => {
        focusIdx.value = flatRows.value.findIndex((x) => x.kind === 'group' && x.group._key === parentKey)
        scrollFocused()
      })
    }
  } else if (e.key === ' ' && !term.value && props.mode === 'multi' && focusIdx.value >= 0) {
    const r = rows[focusIdx.value]
    if (r?.kind === 'item') {
      e.preventDefault()
      clickItem(r.item)
    }
  } else if (e.key === 'Enter') {
    e.preventDefault()
    const r = focusIdx.value >= 0 ? rows[focusIdx.value] : rows.find((x) => x.kind === 'item')
    if (!r) return
    if (r.kind === 'group') toggleGroupOpen(r.group)
    else clickItem(r.item)
  }
}
function reset(revealSelected = false) {
  q.value = ''
  focusIdx.value = -1
  openGroup.value = null
  if (revealSelected && props.mode === 'single' && props.modelValue != null) {
    const g = props.groups.find((x) => x.items.some((it) => it.id === props.modelValue))
    if (g) openGroup.value = groupKey(g)
  }
  nextTick(() => {
    if (props.searchable && hasKeyboard) searchEl.value?.focus()
    listEl.value?.querySelector('.gl-row.sel')?.scrollIntoView({ block: 'nearest' })
  })
}
const uid = useId()
const rowId = (key) => `${uid}-${flatRows.value.findIndex((r) => r.key === key)}`
const focusedId = computed(() => (focusIdx.value >= 0 ? `${uid}-${focusIdx.value}` : undefined))
const isChosen = (id) => (props.mode === 'single' ? props.modelValue === id : activeSet.value.has(id))
const isFocused = (key) => focusIdx.value >= 0 && flatRows.value[focusIdx.value]?.key === key

defineExpose({ reset, focus: () => searchEl.value?.focus() })
</script>

<template>
  <div class="gl-wrap" @keydown="!searchable && onKey($event)">
    <AppListSearch v-if="searchable" ref="searchEl" v-focus v-model="q" :aria-controls="uid" :aria-activedescendant="focusedId" @keydown="onKey" />
    <slot name="header" />
    <div :id="uid" ref="listEl" role="tree" :aria-multiselectable="mode !== 'single'" class="gl-list" :style="maxHeight ? { maxHeight } : undefined">
      <div
        v-for="it in mainShown"
        :key="it.id"
        :id="rowId('i:' + it.id)"
        role="treeitem"
        :aria-selected="isChosen(it.id)"
        class="gl-row"
        :class="{ sel: mode === 'single' && modelValue === it.id, focused: isFocused('i:' + it.id) }"
        @click="clickItem(it)"
      >
        <AppIcon v-if="it.icon" :name="it.icon" :size="16" class="gl-ico" />
        <span class="grow ellipsis"><AppHighlight :text="it.label" :q="term" /></span>
        <template v-if="mode === 'pin'">
          <span v-if="activeSet.has(it.id)" class="gl-dot" />
          <button type="button" class="icon-btn mini gl-pin" :class="{ on: pinnedSet.has(it.id) }" v-tooltip="pinnedSet.has(it.id) ? $t('filters.tips.unpin') : $t('filters.tips.pin')" @click.stop="emit('pin', it)">
            <AppIcon :name="pinnedSet.has(it.id) ? 'pin' : 'pinned-off'" :size="14" />
          </button>
        </template>
        <Checkbox v-else-if="mode === 'multi'" :modelValue="activeSet.has(it.id)" binary class="gl-chk" @click.stop @update:modelValue="emit('toggle', it)" />
      </div>

      <hr v-if="mainShown.length && groupsShown.length" class="gl-hr" />

      <template v-for="g in groupsShown" :key="g._key">
        <div :id="rowId('g:' + g._key)" role="treeitem" :aria-expanded="isOpen(g)" class="gl-row gl-grp" :class="{ focused: isFocused('g:' + g._key) }" @click="toggleGroupOpen(g)">
          <AppIcon :name="g.icon || 'forms'" :size="16" class="gl-ico" />
          <span class="gl-grp-lbl">
            <span class="ellipsis"><AppHighlight :text="g.label" :q="term" /></span>
            <AppIcon name="caret-right-filled" :size="11" class="gl-caret" :class="{ open: isOpen(g) }" />
          </span>
          <span class="faint gl-cnt">{{ mode === 'multi' && groupToggle ? `${groupCheckedCount(g)}/${g.items.length}` : g.items.length }}</span>
          <Checkbox
            v-if="mode === 'multi' && groupToggle"
            :modelValue="groupCheckedCount(g) === g.items.length"
            :indeterminate="groupCheckedCount(g) > 0 && groupCheckedCount(g) < g.items.length"
            binary
            class="gl-chk"
            v-tooltip="groupCheckedCount(g) < g.items.length ? $t('layout.search.selectAll') : $t('layout.search.selectNone')"
            @click.stop
            @update:modelValue="emit('toggle-group', g)"
          />
        </div>
        <div v-if="isOpen(g)" role="group" :aria-label="g.label" class="gl-sub">
          <div
            v-for="it in g._items"
            :key="g._key + ':' + it.id"
            :id="rowId('i:' + g._key + ':' + it.id)"
            role="treeitem"
            :aria-selected="isChosen(it.id)"
            class="gl-row"
            :class="{ sel: mode === 'single' && modelValue === it.id, focused: isFocused('i:' + g._key + ':' + it.id) }"
            @click="clickItem(it)"
          >
            <AppIcon v-if="it.icon" :name="it.icon" :size="16" class="gl-ico" />
            <span class="grow ellipsis"><AppHighlight :text="it.label" :q="term" /></span>
            <template v-if="mode === 'pin'">
              <span v-if="activeSet.has(it.id)" class="gl-dot" />
              <button type="button" class="icon-btn mini gl-pin" :class="{ on: pinnedSet.has(it.id) }" v-tooltip="pinnedSet.has(it.id) ? $t('filters.tips.unpin') : $t('filters.tips.pin')" @click.stop="emit('pin', it)">
                <AppIcon :name="pinnedSet.has(it.id) ? 'pin' : 'pinned-off'" :size="14" />
              </button>
            </template>
            <Checkbox v-else-if="mode === 'multi'" :modelValue="activeSet.has(it.id)" binary class="gl-chk" @click.stop @update:modelValue="emit('toggle', it)" />
          </div>
        </div>
      </template>

      <div v-if="!mainShown.length && !groupsShown.length" class="faint gl-none">{{ emptyText || $t('filters.bar.nothingFound') }}</div>
    </div>
    <slot name="footer" />
  </div>
</template>

<style scoped>
.gl-wrap { display: flex; flex-direction: column; min-width: round(15.38rem, 1px); font-size: 1rem; }
.gl-list { display: flex; flex-direction: column; gap: 1px; padding: calc(0.28rem * var(--g)) calc(0.49rem * var(--g)) calc(0.28rem * var(--g)) calc(0.28rem * var(--g)); max-height: 24rem; overflow-y: auto; }
.gl-hr { border: 0; border-top: 1px solid var(--border); margin: calc(0.28rem * var(--g)) calc(0.35rem * var(--g)); flex: none; }
.gl-row { display: flex; align-items: center; gap: calc(0.49rem * var(--g)); height: round(2.1rem * var(--row), 1px); padding: 0 calc(0.49rem * var(--g)); border-radius: calc(5px * var(--r)); color: var(--text); cursor: pointer; user-select: none; flex: none; }
.gl-row:hover, .gl-row.focused { background: var(--hover); }
.gl-row.sel { background: color-mix(in srgb, var(--accent) 14%, transparent); }
.gl-row.sel .gl-ico { color: var(--accent); }
.gl-ico { color: var(--text-muted); flex: none; }
.gl-grp { font-weight: 500; }
.gl-grp-lbl { display: inline-flex; align-items: center; gap: calc(0.35rem * var(--g)); min-width: 0; flex: 1; }
.gl-caret { opacity: 0; color: var(--text-muted); flex: none; transition: opacity var(--anim), transform var(--anim); }
.gl-caret.open { transform: rotate(90deg); }
.gl-grp:hover .gl-caret, .gl-grp.focused .gl-caret { opacity: 1; }
.gl-cnt { font-size: 0.85rem; font-variant-numeric: tabular-nums; flex: none; }
.gl-sub { margin-left: round(0.98rem, 1px); padding-left: calc(0.56rem * var(--g)); border-left: 1px solid var(--border); display: flex; flex-direction: column; gap: 1px; margin-top: 1px; margin-bottom: 1px; }
.gl-sub .gl-row { padding-left: calc(0.42rem * var(--g)); }
.gl-dot { width: round(0.42rem, 1px); height: round(0.42rem, 1px); border-radius: var(--round); background: var(--accent); flex: none; }
.gl-pin { min-width: round(1.68rem, 1px); height: round(1.68rem, 1px); padding: 0; color: var(--text-faint); opacity: 0.4; transition: opacity var(--anim), color var(--anim), background-color var(--anim); }
.gl-row:hover .gl-pin:not(.on) { opacity: 0.7; }
.gl-pin.on { background: transparent; color: var(--text); opacity: 1; }
.gl-pin:hover { color: var(--text); opacity: 1; }
.gl-chk { flex: none; }
.gl-none { padding: calc(0.56rem * var(--g)); font-size: 0.92rem; }
</style>
