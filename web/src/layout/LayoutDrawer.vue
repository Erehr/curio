<script setup>
import { computed, nextTick, reactive, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { STILL_PX } from '../shared/touch.js'
import { pulled } from './arrangement.js'
import LayoutZone from './LayoutZone.vue'

// On a phone the sidebars come over the screen, one at a time: the Library from the left, the Inspector from below, or from the right on a phone held sideways.
// A press beside it, a swipe back where it came from or choosing what to look at puts it away. The Inspector is there from when a finger begins to pull it up (`pulled`), and stays once that lets go far enough.

const el = ref()
const CLOSE_PX = 70
const moved = reactive({ x: 0, y: 0, on: false })
const shown = computed(() => S.drawer || (pulled.value == null ? null : 'inspector'))
const close = () => (S.drawer = null)
watch(() => [S.scope, S.view, S.tool, S.dialogs.prefs], () => S.drawer === 'library' && close())
watch(() => S.drawer, () => {
  if (S.drawer === 'library' && S.drawerAt) el.value?.querySelector(`.part-${S.drawerAt} > *`)?.scrollIntoView({ block: 'start' })
  S.drawerAt = null
}, { flush: 'post' })
// an item the Inspector was opened for may be gone from the screen, but stepping to the next keeps it
watch(() => !!S.viewer, (on) => !on && S.drawer === 'inspector' && close())
// the view already shown is chosen too, though nothing changes by it
function chosen(e) {
  if (S.drawer === 'library' && e.target.closest('.item.active') && !e.target.closest('.caret')) nextTick(close)
}

const wide = () => window.innerWidth > window.innerHeight
const back = (dx, dy) => (S.drawer === 'library' ? [Math.min(0, dx), 0] : wide() ? [Math.max(0, dx), 0] : [0, Math.max(0, dy)])
let from = null
/** `grip`: the handle goes with the finger at once, while the rest of the drawer scrolls and goes only sideways. */
function down(e, grip) {
  if (e.pointerType === 'mouse' || from || e.target.closest('input, textarea, .p-slider, .drawer-scrub')) return
  from = { id: e.pointerId, x: e.clientX, y: e.clientY, grip }
}
function move(e) {
  if (e.pointerId !== from?.id) return
  const dx = e.clientX - from.x
  const dy = e.clientY - from.y
  if (!moved.on) {
    if (Math.abs(dx) + Math.abs(dy) < STILL_PX) return
    if (!from.grip && Math.abs(dy) >= Math.abs(dx)) return (from = null)
    moved.on = true
  }
  ;[moved.x, moved.y] = back(dx, dy)
}
function up(e) {
  if (e.pointerId !== from?.id) return
  const far = Math.abs(moved.x) + Math.abs(moved.y) > CLOSE_PX && e.type === 'pointerup'
  from = null
  Object.assign(moved, { x: 0, y: 0, on: false })
  if (far) close()
}

const pulling = computed(() => !S.drawer && pulled.value != null)
const at = computed(() => (moved.on ? { transform: `translate(${moved.x}px, ${moved.y}px)` } : pulling.value ? { transform: `translateY(max(0px, 100% - ${pulled.value}px))` } : undefined))
const dim = computed(() => (pulling.value ? { opacity: el.value ? Math.min(1, pulled.value / el.value.offsetHeight) : 0 } : undefined))
/** Vue leaves the style of what goes away as it was, which would keep a drawer let go of where the finger was. */
function leave(over) {
  const drawer = over.querySelector('.drawer')
  drawer.classList.remove('held')
  drawer.style.transform = ''
}
</script>

<template>
  <Transition name="drawer" @before-leave="leave">
    <div v-if="shown" class="drawer-over" @pointermove="move" @pointerup="up" @pointercancel="up">
      <div class="drawer-back" :style="dim" @click="close" />
      <aside ref="el" class="drawer side" :class="[shown, { held: moved.on || pulling }]" :style="at" @click="chosen" @pointerdown="down($event, false)">
        <div v-if="shown === 'inspector'" class="drawer-grip" @touchmove.prevent @pointerdown.stop="down($event, true)" @click="close"><i /></div>
        <LayoutZone :name="shown" mode="panel" class="drawer-zone" />
      </aside>
    </div>
  </Transition>
</template>

<style scoped>
.drawer-over { position: fixed; inset: 0; z-index: 70; }
.drawer-back { position: absolute; inset: 0; background: rgba(0, 0, 0, 0.5); transition: opacity 0.2s ease-out; }
.drawer { position: absolute; display: flex; flex-direction: column; background: var(--panel); transition: transform 0.2s ease-out; touch-action: pan-y; }
.drawer.held { transition: none; }
.drawer.library { left: 0; top: 0; bottom: 0; width: min(86vw, 24rem); border-right: 1px solid var(--border); }
.drawer.inspector { left: 0; right: 0; bottom: 0; height: 72dvh; border-top: 1px solid var(--border); border-radius: calc(14px * var(--r)) calc(14px * var(--r)) 0 0; }
.drawer-zone { flex: 1; min-height: 0; }
.drawer-grip { flex: none; display: flex; align-items: center; justify-content: center; height: 1.9rem; touch-action: none; cursor: grab; }
.drawer-grip i { width: 2.6rem; height: 0.3rem; border-radius: var(--round); background: color-mix(in srgb, var(--text) 28%, transparent); }
.drawer-enter-active, .drawer-leave-active { transition: opacity 0.2s ease-out; }
.drawer-enter-from, .drawer-leave-to { opacity: 0; }
.drawer-enter-from .drawer.library, .drawer-leave-active .drawer.library { transform: translateX(-100%); }
.drawer-enter-from .drawer.inspector, .drawer-leave-active .drawer.inspector { transform: translateY(100%); }
@media (orientation: landscape) {
  .drawer.inspector { left: auto; top: 0; height: auto; width: min(60vw, 26rem); border-top: 0; border-left: 1px solid var(--border); border-radius: 0; }
  .drawer-grip { display: none; }
  .drawer-enter-from .drawer.inspector, .drawer-leave-active .drawer.inspector { transform: translateX(100%); }
}
@media (prefers-reduced-motion: reduce) { .drawer, .drawer-enter-active, .drawer-leave-active { transition: none; } }
</style>
