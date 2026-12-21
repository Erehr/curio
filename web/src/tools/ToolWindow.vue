<script setup>
import { onBeforeUnmount, onMounted } from 'vue'
import { getCurrentWindow } from '../platform/windowFrame.js'
import { on } from '../platform/ipc.js'
import { S } from '../app/state.js'
import WindowControls from '../app/WindowControls.vue'
import MacWindowButtons from '../app/MacWindowButtons.vue'
import ApiAsk from '../app/ApiAsk.vue'
import PageOverlay from '../plugins/PageOverlay.vue'
import TagFolderPicker from '../tags/TagFolderPicker.vue'
import TheToasts from '../app/TheToasts.vue'
import ToolContent from './ToolContent.vue'
import { runAgain } from './tools.js'

// One of Curio's tools in a window of its own: the app's frame and title bar around it, its questions asked over it.
let off = null
let gone = false
// opened again for other items while open: the tool takes the new run
onMounted(async () => {
  const me = getCurrentWindow().label
  const unlisten = await on('tool-rerun', ({ to, run }) => {
    if (to === me) runAgain(run)
  })
  if (gone) unlisten()
  else off = unlisten
})
onBeforeUnmount(() => {
  gone = true
  off?.()
})
</script>

<template>
  <div class="app tool-window">
    <main class="center">
      <header class="tw-bar" :class="{ lights: S.lights }" data-window-drag>
        <MacWindowButtons v-if="S.lights" />
        <span class="tw-title ellipsis" data-window-drag>{{ $t(`tools.titles.${S.tool.tool}`) }}</span>
      </header>
      <div class="tw-page"><ToolContent /></div>
    </main>
    <TagFolderPicker />
    <ApiAsk />
    <PageOverlay />
    <WindowControls />
    <TheToasts />
  </div>
</template>

<style scoped>
.tool-window { height: 100%; }
.center { display: flex; flex-direction: column; height: 100%; min-width: 0; flex: 1; background: var(--bg); }
.tw-bar { flex: none; height: round(3.36rem, 1px); display: flex; align-items: center; padding: 0 calc(var(--wc-width, 0px) + 0.56rem) 0 var(--pane-pad); }
.tw-bar.lights { padding-left: 0.7rem; }
.tw-title { font-weight: 500; color: var(--text-muted); }
.tw-page { flex: 1; min-height: 0; }
</style>
