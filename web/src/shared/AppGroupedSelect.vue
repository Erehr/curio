<script setup>
import { computed, ref } from 'vue'
import Popover from 'openvue/popover'
import AppIcon from './AppIcon.vue'
import AppGroupedList from './AppGroupedList.vue'
import { rem } from './rem.js'

// Single-select dropdown trigger backed by AppGroupedList inside a Popover, for choosing among built-in and grouped fields.
const props = defineProps({
  modelValue: { default: null },
  items: { type: Array, default: () => [] },
  groups: { type: Array, default: () => [] },
  placeholder: { type: String, default: '' },
  disabled: { type: Boolean, default: false },
  fluid: { type: Boolean, default: false },
  joined: { type: Boolean, default: false },
  showGroupHint: { type: Boolean, default: true },
  ariaLabel: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue', 'change', 'open-change'])

const pop = ref()
const list = ref()
const btn = ref()
const popW = ref('')
const popMaxH = ref('')

const selected = computed(() => {
  for (const it of props.items) if (it.id === props.modelValue) return { item: it, group: null }
  let hit = null
  let group = null
  let matches = 0
  for (const g of props.groups) {
    const found = g.items.find((it) => it.id === props.modelValue)
    if (found) {
      if (!hit) {
        hit = found
        group = g.label
      }
      matches++
    }
  }
  return hit ? { item: hit, group: matches > 1 ? null : group } : null
})

function toggle(e) {
  if (props.disabled) return
  const r = btn.value?.getBoundingClientRect()
  if (r) {
    popW.value = `${Math.max(Math.round(r.width), Math.round(rem(15.38)))}px`
    const below = window.innerHeight - r.bottom - 12
    const above = r.top - 12
    const room = below >= 220 ? below : Math.max(below, above)
    popMaxH.value = `${Math.max(140, Math.floor(Math.min(room, window.innerHeight * 0.65) - rem(4.5)))}px`
  }
  pop.value.toggle(e)
}
function onShow() {
  emit('open-change', true)
  list.value?.reset(true)
}
function onHide() {
  // Defer so an Escape closing this popover does not also close a parent Popover listening on document.
  setTimeout(() => emit('open-change', false), 0)
}
function closeFromKey() {
  pop.value.hide()
  btn.value?.focus()
}
function onSelect(item) {
  emit('update:modelValue', item.id)
  emit('change', item.id)
  pop.value.hide()
  btn.value?.focus()
}
function onTriggerClick(e) {
  if (btn.value?.contains(e.target)) toggle(e)
}
function onTriggerKey(e) {
  if (!btn.value?.contains(e.target)) return
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === ' ') {
    e.preventDefault()
    toggle(e)
  }
}
</script>

<template>
  <div
    ref="btn"
    role="combobox"
    :tabindex="disabled ? -1 : 0"
    class="gsel p-inputwrapper"
    :class="{ fluid, joined, open: pop?.visible, empty: !selected, disabled }"
    :aria-disabled="disabled || undefined"
    :aria-label="ariaLabel || undefined"
    aria-haspopup="tree"
    :aria-expanded="!!pop?.visible"
    @click="onTriggerClick"
    @keydown="onTriggerKey"
  >
    <AppIcon v-if="selected?.item?.icon" :name="selected.item.icon" :size="16" class="gsel-ico" />
    <span class="grow ellipsis">
      <template v-if="selected">
        <span>{{ selected.item.label }}</span><span v-if="showGroupHint && selected.group" class="gsel-grp"> · {{ selected.group }}</span>
      </template>
      <span v-else class="gsel-ph">{{ placeholder }}</span>
    </span>
    <AppIcon name="chevron-down" :size="15" class="gsel-chev" />
    <Popover ref="pop" class="list-pop" @show="onShow" @hide="onHide">
      <AppGroupedList ref="list" mode="single" :modelValue="modelValue" :items="items" :groups="groups" :maxHeight="popMaxH" :style="popW ? { width: popW } : undefined" @select="onSelect" @keydown.esc.stop="closeFromKey" />
    </Popover>
  </div>
</template>

<style scoped>
:where(.gsel) { min-width: 0; }
.gsel { display: inline-flex; align-items: center; gap: calc(0.49rem * var(--g)); height: var(--control-h); padding: 0 calc(0.63rem * var(--g)); border: 1px solid var(--input-border); border-radius: calc(6px * var(--r)); background: var(--input); color: var(--text); font: inherit; font-size: 1rem; text-align: left; cursor: pointer; user-select: none; transition: border-color var(--anim), background-color var(--anim), color var(--anim); }
.gsel.fluid { width: 100%; }
.gsel.joined { flex: 1; border-top-right-radius: 0; border-bottom-right-radius: 0; }
.gsel:hover:not(.disabled) { border-color: var(--text-faint); }
.gsel:focus-visible, .gsel.open { outline: none; border-color: var(--accent); }
.gsel.disabled { opacity: 0.55; cursor: default; }
.gsel-ico { color: var(--text-muted); flex: none; }
.gsel-grp, .gsel-ph { color: var(--text-muted); }
.gsel-chev { color: var(--text-muted); flex: none; margin-left: auto; }
</style>
