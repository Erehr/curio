<script setup>
import { computed } from 'vue'
import { isDirectSvg, thumbOf } from '../formats/index.js'
import AppIcon from '../shared/AppIcon.vue'
import { rows } from './tools.js'

// An item's thumbnail by its lasting id, as the grid shows it; its row comes from loadRows.
const props = defineProps({ item: { type: String, required: true }, size: { type: Number, default: 40 } })
const row = computed(() => rows.get(props.item))
const url = computed(() => thumbOf(row.value))
const svg = computed(() => isDirectSvg(row.value))
</script>

<template>
  <div class="tool-thumb" :style="{ width: `${size}px`, height: `${size}px` }">
    <img v-if="url" :src="url" :class="{ svg }" alt="" draggable="false" />
    <AppIcon v-else name="photo" :size="Math.min(28, size / 2)" />
  </div>
</template>
