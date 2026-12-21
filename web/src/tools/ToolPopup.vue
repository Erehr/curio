<script setup>
import { onBeforeUnmount, onMounted } from 'vue'
import Dialog from 'openvue/dialog'
import { S } from '../app/state.js'
import ToolContent from './ToolContent.vue'
import { closeTool } from './tools.js'

// One of Curio's tools over the library, where Curio has no windows of its own: a large dialog, or the whole screen when that is small.

// Escape goes back a step in these before it closes them
const ESCAPES = new Set(['duplicates', 'rename'])
// heard before anything it closes: a picker or a list open over the tool takes the key alone
function onKey(e) {
  if (e.key !== 'Escape' || !S.tool || ESCAPES.has(S.tool.tool) || S.apiAsk || S.picker || document.querySelector('.p-select-overlay')) return
  closeTool()
}
onMounted(() => addEventListener('keydown', onKey, true))
onBeforeUnmount(() => removeEventListener('keydown', onKey, true))
</script>

<template>
  <Dialog :visible="!!S.tool" modal :draggable="false" :close-on-escape="false" :header="S.tool ? $t(`tools.titles.${S.tool.tool}`) : ''" class="tool-popup" @update:visible="closeTool"><ToolContent /></Dialog>
</template>

<style>
.tool-popup.p-dialog { width: min(85rem, 100vw - 2rem); height: min(57rem, 100dvh - 2rem); max-height: none; }
.tool-popup .p-dialog-content { flex: 1; min-height: 0; padding: 0; overflow: hidden; }
@media (max-width: 700px), (max-height: 500px) {
  .tool-popup.p-dialog { width: 100vw; height: 100dvh; max-width: none; margin: 0; border: 0; border-radius: 0; }
}
</style>
