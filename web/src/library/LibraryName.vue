<script setup>
import AppIcon from '../shared/AppIcon.vue'

// A library to choose, with the computer it is on: two devices may well have one of the same name.
defineProps({ library: { type: Object, required: true } })
</script>

<template>
  <span class="row library"><AppIcon :name="library.icon || 'books'" :size="17" :style="{ color: library.color || undefined }" /><span class="grow ellipsis">{{ library.name }}</span><span v-if="library.computer" class="faint ellipsis">{{ library.computer.name }}</span></span>
</template>

<style scoped>
.library { gap: calc(0.7rem * var(--g)); min-width: 0; width: 100%; }
</style>
