<script setup>
import { computed } from 'vue'
import Slider from 'openvue/slider'
import { clampSize, columnSizes, columnStep, largestSize, SIZE_MIN } from '../display/cardSize.js'
import { saveUi } from '../app/preferences.js'
import AppIcon from '../shared/AppIcon.vue'
import { L } from './arrangement.js'

// The size of the cards, between a smaller and a larger button. On a phone it goes by the number of columns.
const STEP = 20
const lay = computed(() => L())
const sizes = computed(() => columnSizes(lay.value.layout))
const min = computed(() => (sizes.value ? 0 : SIZE_MIN))
const max = computed(() => (sizes.value ? sizes.value.length - 1 : largestSize(lay.value.layout)))
const at = computed({
  get: () => (sizes.value ? columnStep(lay.value.size) : clampSize(lay.value.size, lay.value.layout)),
  set: (v) => {
    const next = Math.max(min.value, Math.min(max.value, v))
    lay.value.size = sizes.value ? sizes.value[next] : next
    saveUi()
  },
})
const by = (d) => (at.value += sizes.value ? d : d * STEP)
</script>

<template>
  <span class="card-size">
    <button class="icon-btn small" @click="by(-1)"><AppIcon name="minus" :size="14" /></button>
    <Slider v-model="at" :min="min" :max="max" />
    <button class="icon-btn small" @click="by(1)"><AppIcon name="plus" :size="14" /></button>
  </span>
</template>

<style scoped>
.card-size { display: inline-flex; align-items: center; gap: 0.14rem; }
.icon-btn.small { min-width: round(1.54rem, 1px); height: round(1.68rem, 1px); padding: 0 calc(0.21rem * var(--g)); gap: 1px; }
.card-size > .p-slider { width: round(9.09rem, 1px); margin: 0 calc(0.56rem * var(--g)); }
</style>
