<script setup>
import { computed } from 'vue'
import Button from 'openvue/button'
import Select from 'openvue/select'
import Tag from 'openvue/tag'
import AppIcon from '../shared/AppIcon.vue'

// The options of a watched folder or an Auto-Transfer that aren't at their defaults, one in each row, with its value in the slot.
const props = defineProps({
  keys: { type: Array, required: true },
  label: { type: Function, required: true },
  /** What holds while there are none. */
  defaults: { type: String, required: true },
})
const rows = defineModel({ type: Array, required: true })
/** An option left the list, so its value is the default again. */
const emit = defineEmits(['reset'])

const unused = computed(() => props.keys.filter((k) => !rows.value.includes(k)))
const offered = (current) => props.keys.filter((k) => k === current || unused.value.includes(k)).map((v) => ({ v, l: props.label(v) }))
const add = (at) => (rows.value = [...rows.value.slice(0, at), unused.value[0], ...rows.value.slice(at)])
function remove(key) {
  rows.value = rows.value.filter((k) => k !== key)
  emit('reset', key)
}
function change(key, to) {
  if (key === to) return
  rows.value = rows.value.map((k) => (k === key ? to : k))
  emit('reset', key)
}
</script>

<template>
  <div class="options">
    <div class="head">
      <span class="title">{{ $t('settings.autoImport.optionsTitle') }} <Tag v-if="rows.length" severity="secondary" :value="String(rows.length)" /></span>
      <Button :label="$t('settings.autoImport.addOption')" severity="secondary" size="small" :disabled="!unused.length" @click="add(rows.length)"><template #icon><AppIcon name="plus" :size="14" /></template></Button>
    </div>
    <div v-if="!rows.length" class="s-desc">{{ defaults }}</div>
    <div v-for="(key, i) in rows" :key="key" class="option">
      <Select :modelValue="key" :options="offered(key)" optionLabel="l" optionValue="v" class="which" @update:modelValue="(v) => change(key, v)" />
      <div class="grow value"><slot :option="key" /></div>
      <Button severity="secondary" size="small" class="step-btn" :aria-label="$t('settings.autoImport.removeOption')" @click="remove(key)"><template #icon><AppIcon name="minus" :size="15" /></template></Button>
      <Button severity="secondary" size="small" class="step-btn" :disabled="!unused.length" :aria-label="$t('settings.autoImport.addOption')" @click="add(i + 1)"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
    </div>
  </div>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.options { display: flex; flex-direction: column; gap: calc(0.49rem * var(--g)); padding-top: calc(0.42rem * var(--g)); }
.head { display: flex; align-items: center; justify-content: space-between; gap: calc(0.56rem * var(--g)); }
.title { font-size: 0.88rem; font-weight: 500; display: inline-flex; align-items: center; gap: calc(0.42rem * var(--g)); }
.option { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); }
.which { width: round(11.2rem, 1px); flex: none; }
.value { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); min-width: 0; }
.step-btn { width: var(--control-h); min-width: var(--control-h); height: var(--control-h); padding: 0; flex: none; }
/* the value below, over the whole width */
@container (max-width: 31rem) {
  .options { gap: calc(0.77rem * var(--g)); }
  .option { flex-wrap: wrap; }
  .which { flex: 1; min-width: 0; }
  .value { order: 1; flex: 1 0 100%; }
}
</style>
