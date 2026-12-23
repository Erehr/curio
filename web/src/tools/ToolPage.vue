<script setup>
import { onBeforeUnmount, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { swiped } from '../shared/touch.js'
import AppIcon from '../shared/AppIcon.vue'

// A tool's page: an optional side column, the body, and a footer with its buttons on the right. Where it is narrow the side column comes over the body from a button at the start of the footer; `sideFirst` has it there at the start, for a tool that shows nothing until it is told what to do.
const props = defineProps({ sideFirst: Boolean })
const open = ref(props.sideFirst)
// opened by the button it is a step for Back, which the one shown at the start isn't
function show(on) {
  open.value = S.toolSide = on
}
watch(() => S.toolSide, (on) => !on && (open.value = false))
onBeforeUnmount(() => (S.toolSide = false))
defineExpose({ closeSide: () => show(false) })

let from = null
function down(e) {
  from = e.pointerType === 'mouse' || e.target.closest('input, textarea, .p-slider') ? null : { x: e.clientX, y: e.clientY, at: e.timeStamp }
}
function up(e) {
  const dx = from ? e.clientX - from.x : 0
  if (dx < 0 && Math.abs(dx) > Math.abs(e.clientY - from.y) && swiped(dx, e.timeStamp - from.at)) show(false)
  from = null
}
</script>

<template>
  <div class="tool-page" :class="{ 'side-open': open }">
    <div class="tool-page-main">
      <aside v-if="$slots.side" class="tool-page-side" @pointerdown="down" @pointerup="up" @pointercancel="from = null"><slot name="side" /></aside>
      <div v-if="$slots.side" class="tool-page-back" @click="show(false)" />
      <main class="tool-page-body"><slot /></main>
    </div>
    <footer v-if="$slots.foot" class="tool-page-foot">
      <button v-if="$slots.side" class="icon-btn tool-page-options" :class="{ on: open }" :aria-label="$t('tools.options')" :aria-expanded="open" @click="show(!open)"><AppIcon name="adjustments-horizontal" :size="20" /></button>
      <slot name="foot" />
    </footer>
  </div>
</template>
