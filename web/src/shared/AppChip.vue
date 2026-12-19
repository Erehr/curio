<script setup>
import Chip from 'openvue/chip'
import AppIcon from './AppIcon.vue'

// OpenVue's Chip in Curio's look, its remove button a Tabler cross: by default a corner badge shown on hover, or inline when `corner` is false. Middle-clicking a removable chip removes it too.
const props = defineProps({ label: { type: [String, Number], default: '' }, removable: Boolean, corner: { type: Boolean, default: true } })
const emit = defineEmits(['remove'])
function onMiddleDown(e) {
  if (props.removable) e.preventDefault()
}
function onAuxClick(e) {
  if (!props.removable || e.button !== 1) return
  e.preventDefault()
  e.stopPropagation()
  emit('remove')
}
</script>

<template>
  <Chip class="chip" :removable="removable" @remove="emit('remove')" @mousedown.middle="onMiddleDown" @auxclick="onAuxClick">
    <slot>{{ label }}</slot>
    <template #removeicon="{ removeCallback }">
      <button type="button" :class="corner ? 'chip-clear' : 'chip-x'" :aria-label="$t('shared.chip.remove')" @click.stop="removeCallback"><AppIcon name="x" :size="corner ? 10 : 12" /></button>
    </template>
  </Chip>
</template>
