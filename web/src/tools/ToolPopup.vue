<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Dialog from 'openvue/dialog'
import { S } from '../app/state.js'
import PluginFrame from '../plugins/PluginFrame.vue'
import ToolContent from './ToolContent.vue'
import { overlay } from '../plugins/pageOverlay.js'
import { closeTool } from './tools.js'

// One of Curio's tools or a plugin's window over the library, where Curio has no windows of its own: a large dialog, or the whole screen when that is small.
const frame = ref(null)
// opened again for other items: the page hears plugin.run once more
watch(() => S.tool?.seq, (now, was) => was && now > was && frame.value?.run(S.tool.run))

// Escape goes back a step in these before it closes them
const ESCAPES = new Set(['duplicates', 'rename'])
// heard before anything it closes: a picker or a list open over the tool takes the key alone, and a plugin's page isn't closed from within, as its window isn't
function onKey(e) {
  if (e.key !== 'Escape' || !S.tool || e.fromPage || overlay.popover || overlay.choose || ESCAPES.has(S.tool.tool) || S.apiAsk || S.picker || document.querySelector('.p-select-overlay')) return
  closeTool()
}
onMounted(() => addEventListener('keydown', onKey, true))
onBeforeUnmount(() => removeEventListener('keydown', onKey, true))
</script>

<template>
  <Dialog :visible="!!S.tool" modal :draggable="false" :close-on-escape="false" :header="S.tool ? S.tool.title || $t(`tools.titles.${S.tool.tool}`) : ''" class="tool-popup" @update:visible="closeTool">
    <PluginFrame v-if="S.tool?.tool === 'plugin'" ref="frame" :key="`${S.tool.plugin}/${S.tool.window}`" :plugin="S.tool.plugin" :page="S.tool.page" :run="S.tool.run" />
    <ToolContent v-else />
  </Dialog>
</template>

<style>
/* the bar and colors of a tool's own window (ToolWindow.vue) */
.tool-popup.p-dialog { width: min(85rem, 100vw - 2rem); height: min(57rem, 100dvh - 2rem); max-height: none; background: var(--bg); }
html.fx-see-through .tool-popup.p-dialog { background: color-mix(in srgb, var(--bg) 92%, transparent); }
.tool-popup .p-dialog-header { height: round(3.36rem, 1px); padding: 0 0.56rem 0 var(--pane-pad); }
.tool-popup .p-dialog-title { font-size: inherit; font-weight: 500; color: var(--text-muted); }
.tool-popup .p-dialog-content { flex: 1; min-height: 0; padding: 0; overflow: hidden; }
@media (max-width: 700px), (max-height: 500px) {
  .tool-popup.p-dialog { width: 100vw; height: 100dvh; max-width: none; margin: 0; border: 0; border-radius: 0; }
}
</style>
