<script setup>
import { ref } from 'vue'
import Listbox from 'openvue/listbox'
import Checkbox from 'openvue/checkbox'
import AppIcon from './AppIcon.vue'

// A filter's values as OpenVue's Listbox, each with three states: chosen, left out, or neither.
// A click, Enter or Space chooses or unchooses; a right click, Shift+Enter or Delete leaves out. `options`: [{ value, label, count, tag, only, fixed }], `only` for a value that can be chosen but not left out, `fixed` for one that stays checked (true) or unchecked (false).
// The `extra` slot puts controls of a row's own after its count; keys typed into them stay theirs.
const props = defineProps({ options: { type: Array, required: true }, chosen: { type: Array, required: true }, out: { type: Array, default: () => [] }, filter: Boolean, scrollHeight: { type: String, default: '18.18rem' }, empty: { type: String, default: '' }, hasExtras: Boolean })
const emit = defineEmits(['choose', 'leaveOut', 'exitDown', 'exitUp'])
const list = ref()
const kbd = ref(false)

const NAV_KEYS = new Set(['ArrowDown', 'ArrowUp', 'Home', 'End', 'PageDown', 'PageUp'])

const isFixed = (v) => props.options.find((o) => o.value === v)?.fixed != null
// the Listbox hands back the whole selection; the value that changed is the one told
// a fixed one clicked stays in the Listbox's own selection, so it is passed over
function changed(next) {
  const was = new Set(props.chosen)
  const now = new Set(next || [])
  for (const v of now) if (!was.has(v) && !isFixed(v)) return emit('choose', v)
  for (const v of was) if (!now.has(v) && !isFixed(v)) return emit('choose', v)
}
function choose(v) {
  if (!isFixed(v)) emit('choose', v)
}
function leaveOut(o) {
  if (!o.only && o.fixed == null) emit('leaveOut', o.value)
}
function focusedOption() {
  const lb = list.value
  return lb && lb.focusedOptionIndex >= 0 ? lb.visibleOptions?.[lb.focusedOptionIndex] : null
}
// caught on the way down, before the Listbox takes Enter or wraps past sibling controls
function key(e) {
  const inInput = !!e.target.closest?.('input')
  const inExtra = inInput && !e.target.classList?.contains('p-listbox-filter')
  if (inExtra) return
  if (NAV_KEYS.has(e.key)) {
    kbd.value = true
    if (props.hasExtras && !inInput) {
      const lb = list.value
      const last = (lb?.visibleOptions?.length || 0) - 1
      if (e.key === 'ArrowDown' && last >= 0 && lb.focusedOptionIndex === last) {
        e.preventDefault()
        e.stopPropagation()
        lb.focusedOptionIndex = -1
        kbd.value = false
        return emit('exitDown')
      }
      if (e.key === 'ArrowUp' && last >= 0 && lb.focusedOptionIndex === 0) {
        e.preventDefault()
        e.stopPropagation()
        lb.focusedOptionIndex = -1
        kbd.value = false
        return emit('exitUp')
      }
    }
    return
  }
  // Space toggles the focused row from an empty filter input just like from the list itself
  if (inInput && e.key === ' ' && !e.target.value && focusedOption()) {
    e.preventDefault()
    e.stopPropagation()
    return choose(focusedOption().value)
  }
  if ((e.key === 'Delete' && !inInput) || (e.key === 'Enter' && e.shiftKey)) {
    const o = focusedOption()
    if (!o) return
    e.preventDefault()
    e.stopPropagation()
    leaveOut(o)
  }
}

// Forward keys from an external search box (e.g. FilterBar's AppListSearch for custom fields) into the Listbox.
function handleFilterKey(e) {
  const lb = list.value
  if (!lb) return
  if (NAV_KEYS.has(e.key)) {
    kbd.value = true
    lb.onFilterKeyDown(e)
    return
  }
  if (e.key === ' ' && !e.target.value && focusedOption()) {
    e.preventDefault()
    choose(focusedOption().value)
    return
  }
  if (e.key === 'Enter') {
    const o = focusedOption()
    if (!o) return
    e.preventDefault()
    if (e.shiftKey) leaveOut(o)
    else choose(o.value)
  }
}

function onListFocus() {
  if (!kbd.value && list.value) list.value.focusedOptionIndex = -1
}

function focusOption(edge = 'first') {
  const lb = list.value
  if (!lb) return
  const n = lb.visibleOptions?.length || 0
  kbd.value = true
  lb.list?.focus()
  if (n) {
    lb.focusedOptionIndex = edge === 'last' ? n - 1 : 0
    lb.scrollInView?.(lb.focusedOptionIndex)
  }
}

defineExpose({ handleFilterKey, focusOption })
</script>

<template>
  <Listbox ref="list" class="tri-list" :class="{ 'tri-kbd': kbd }" :options="options" optionLabel="label" optionValue="value" multiple :metaKeySelection="false" :autoOptionFocus="false" :modelValue="chosen" :filter="filter" :scrollHeight="scrollHeight" :emptyMessage="empty || $t('shared.nothingHere')" :emptyFilterMessage="empty || $t('shared.nothingHere')" @update:modelValue="changed" @keydown.capture="key" @focus="onListFocus" @pointermove="kbd = false" @blur="kbd = false">
    <template #option="{ option, selected }">
      <div class="tri-row" @contextmenu.prevent.stop="leaveOut(option)">
        <Checkbox :modelValue="option.fixed ?? selected" :indeterminate="option.fixed == null && out.includes(option.value)" :disabled="option.fixed != null" binary readonly tabindex="-1" class="tri-box" :class="{ out: option.fixed == null && out.includes(option.value) }">
          <template #icon="{ checked, indeterminate }"><AppIcon v-if="indeterminate" name="x" :size="12" class="tri-ico" /><AppIcon v-else-if="checked" name="check" :size="12" class="tri-ico" /></template>
        </Checkbox>
        <span class="grow ellipsis" :title="option.label"><slot name="label" :option="option">{{ option.label }}</slot><span v-if="option.tag" class="tri-tag">{{ option.tag }}</span></span>
        <span v-if="option.count != null" class="count">{{ option.count }}</span>
        <slot name="extra" :option="option" :selected="selected" />
      </div>
    </template>
  </Listbox>
</template>

<style>
.tri-list.p-listbox { border: 0; background: transparent; box-shadow: none; }
.tri-list .p-listbox-list { padding: 0; outline: none; }
.tri-list .p-listbox-option { padding: 0 calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); }
/* the box says what is chosen, so a chosen row isn't filled as well */
/* as specific as OpenVue's own rules for these rows, so they win */
.tri-list.p-listbox:not(.p-disabled) .p-listbox-option.p-listbox-option-selected.p-focus, .tri-list.p-listbox:not(.p-disabled) .p-listbox-option.p-listbox-option-selected, .tri-list.p-listbox:not(.p-disabled) .p-listbox-option:not(.p-listbox-option-selected):not(.p-disabled).p-focus { background: transparent; color: var(--text); }
/* the list takes focus when its menu opens; the focused row lights only once keyboard navigation starts or on hover */
.tri-list.p-listbox.tri-kbd .p-listbox-option.p-focus, .tri-list.p-listbox .p-listbox-option:not(.p-disabled):hover { background: var(--hover) !important; }
.tri-row { display: flex; align-items: center; gap: calc(0.63rem * var(--g)); width: 100%; height: round(2.17rem, 1px); }
.tri-tag { margin-left: calc(0.42rem * var(--g)); padding: 0 calc(0.35rem * var(--g)); border-radius: calc(4px * var(--r)); background: var(--button); color: var(--text-muted); font-size: 0.85rem; }
.tri-row .count { color: var(--text-faint); flex: none; }
</style>
