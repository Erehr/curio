<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue'
import Button from 'openvue/button'
import { call } from '../platform/ipc.js'
import { run } from '../app/notify.js'

// Why the app for Android wants the local network and the way to allow it: Android's own question, or its settings where it no longer asks.
const emit = defineEmits(['allowed'])
const state = ref(null)
let over = false

function take(now) {
  if (over) return
  state.value = now
  if (now !== 'allowed') return
  over = true
  emit('allowed')
}
const look = () => document.hidden || call('local_network', { ask: false }).then(take, () => {})
const allow = () => run('local_network', { ask: true }).then(take, () => {})
// back from Android's settings
onMounted(() => {
  look()
  document.addEventListener('visibilitychange', look)
})
onBeforeUnmount(() => {
  over = true
  document.removeEventListener('visibilitychange', look)
})
</script>

<template>
  <div v-if="state" class="access">
    <p class="muted">{{ state === 'refused' ? $t('library.network.access.refused') : $t('library.network.access.why') }}</p>
    <Button v-if="state === 'refused'" :label="$t('library.network.access.settings')" @click="run('app_settings').catch(() => {})" />
    <Button v-else :label="$t('library.network.access.allow')" @click="allow" />
  </div>
</template>

<style scoped>
.access { display: flex; flex-direction: column; gap: calc(1.12rem * var(--g)); }
p { margin: 0; }
</style>
