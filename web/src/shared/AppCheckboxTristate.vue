<script setup>
import Checkbox from 'openvue/checkbox'
import AppIcon from './AppIcon.vue'

// One value with three states, as a row of an AppListboxTristate: true chosen, false left out, null neither.
// `fixed` is a state that can't be changed: checked with true, unchecked with false.
// A click, Enter or Space chooses; a right click, Shift+Enter or Delete leaves out; doing either again clears it.
const model = defineModel({ default: null })
const props = defineProps({ label: String, count: Number, fixed: { type: Boolean, default: null } })
const set = (v) => props.fixed == null && (model.value = model.value === v ? null : v)
const choose = () => set(true)
const leaveOut = () => set(false)
function key(e) {
  if (e.key === 'Delete' || (e.key === 'Enter' && e.shiftKey)) {
    e.preventDefault()
    leaveOut()
  } else if (e.key === 'Enter') {
    e.preventDefault()
    choose()
  }
}
</script>

<template>
  <label class="tri-one" @contextmenu.prevent="leaveOut" @keydown="key">
    <Checkbox :modelValue="fixed ?? model === true" :indeterminate="fixed == null && model === false" :disabled="fixed != null" binary class="tri-box" :class="{ out: fixed == null && model === false }" @update:modelValue="choose">
      <template #icon="{ checked, indeterminate }"><AppIcon v-if="indeterminate" name="x" :size="12" class="tri-ico" /><AppIcon v-else-if="checked" name="check" :size="12" class="tri-ico" /></template>
    </Checkbox>
    <span class="grow">{{ label }}</span><span v-if="count != null" class="count">{{ count }}</span>
  </label>
</template>

<style>
.tri-one { display: flex; align-items: center; gap: calc(0.63rem * var(--g)); height: round(2.17rem, 1px); padding: 0 calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: default; }
.tri-one:hover, .tri-one:has(:focus-visible) { background: var(--hover); }
.tri-one .count { color: var(--text-faint); flex: none; }
</style>
