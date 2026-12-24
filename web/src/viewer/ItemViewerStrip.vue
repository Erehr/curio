<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { spacingScale } from '../app/appearance.js'
import { ensureItems } from '../library/results.js'
import { saveUi } from '../app/preferences.js'
import { showViewerAt, viewerPosition, viewerResultAt, viewerResults } from './session.js'
import { GRID_GAP, layoutFor, visibleItems } from '../shared/gridLayout.js'
import { rem } from '../shared/rem.js'
import AppIcon from '../shared/AppIcon.vue'
import AppMenu from '../shared/AppMenu.vue'
import { KIND_ICON, isDirectSvg, thumbOf } from '../formats/index.js'
import { t } from '../shared/i18n.js'

// The neighbours of an open item, in a row below it or a column beside it.
const props = defineProps({ side: { type: String, default: 'bottom' } })
const size = computed(() => (S.phone ? 60 : 84))
const across = computed(() => props.side === 'bottom')
// start/end insets inside the scroll content so item 0 aligns with sidebars and panels while scrolled items still clip cleanly at the frame edge
const padStart = computed(() => (across.value ? Math.round(rem(0.7) * spacingScale()) : Math.max(4, Math.round(rem(0.28) * spacingScale()))))
const padEnd = computed(() => (across.value ? Math.round(rem(0.7) * spacingScale()) : Math.round(rem(0.84) * spacingScale())))
const strip = ref()
const menu = ref()
const at = ref(0)
const length = ref(800)
const activePos = computed(() => {
  void S.resultsVer
  return viewerPosition().pos
})
const layout = computed(() => {
  void S.resultsVer
  return layoutFor(viewerResults(), across.value ? 'filmstrip' : 'column', 0, size.value, GRID_GAP, 0)
})

const visible = computed(() => {
  void S.itemsVer
  const cells = visibleItems(layout.value, at.value - 300, at.value + length.value + 300)
  ensureItems(cells.map((c) => c.id), cells.map((c) => viewerResultAt(c.i)))
  for (const c of cells) c.item = S.items.get(c.id)
  return cells
})
const thumb = thumbOf
function center() {
  const L0 = layout.value
  const el = strip.value
  // an item no longer listed at the end of the results stands past the last one
  const i = Math.min(activePos.value, (L0?.x.length ?? 0) - 1)
  if (i < 0 || !el) return
  if (across.value) el.scrollLeft = Math.max(0, L0.x[i] + padStart.value + L0.w[i] / 2 - el.clientWidth / 2)
  else el.scrollTop = Math.max(0, L0.y[i] + padStart.value + L0.h[i] / 2 - el.clientHeight / 2)
}
watch([activePos, across], center, { flush: 'post' })
const measure = () => (length.value = (across.value ? strip.value?.clientWidth : strip.value?.clientHeight) || 800)
let ro
onMounted(() => {
  ro = new ResizeObserver(measure)
  ro.observe(strip.value)
  center()
})
onBeforeUnmount(() => ro?.disconnect())
const scrolled = () => (at.value = across.value ? strip.value.scrollLeft : strip.value.scrollTop)
const away = computed(() => {
  void S.resultsVer
  return !!S.viewer?.away
})
const go = (i) => (i !== activePos.value || away.value) && showViewerAt(i)
function wheel(e) {
  if (across.value) strip.value.scrollLeft += e.deltaY || e.deltaX
  else strip.value.scrollTop += e.deltaY
}
const SIDES = [['left', 'layout-sidebar'], ['bottom', 'layout-bottombar'], ['right', 'layout-sidebar-right']]
const sideItems = () => SIDES.map(([v, icon]) => ({ label: t(`viewer.strip.${v}`), icon, current: props.side === v, command: () => { S.ui.viewerStripSide = v; saveUi() } }))
function cellStyle(i) {
  const L0 = layout.value
  return across.value ? { left: L0.x[i] + padStart.value + 'px', width: L0.w[i] + 'px' } : { top: L0.y[i] + padStart.value + 'px', height: L0.h[i] + 'px' }
}
</script>

<template>
  <div ref="strip" class="viewer-strip" data-no-scrollbar :class="[across ? 'across' : 'down', 'side-' + side]" :style="{ '--strip': size + 'px' }" @scroll="scrolled" @pointerdown.stop @dblclick.stop @wheel.stop.prevent="wheel" @contextmenu.prevent.stop="S.phone || menu.show($event)">
    <div class="inner" :style="across ? { width: (layout?.width || 0) + padStart + padEnd + 'px' } : { height: (layout?.height || 0) + padStart + padEnd + 'px' }">
      <div v-for="v in visible" :key="v.id" class="thumb" :class="{ on: activePos === v.i && !away }" :style="cellStyle(v.i)" @click="go(v.i)">
        <img v-if="thumb(v.item)" :src="thumb(v.item)" :class="{ svg: isDirectSvg(v.item) }" draggable="false" />
        <AppIcon v-else :name="KIND_ICON[v.item?.kind] || 'file'" :size="24" class="faint" />
      </div>
    </div>
    <AppMenu ref="menu" :model="sideItems" />
  </div>
</template>

<style scoped>
.viewer-strip { flex: none; background: transparent; scrollbar-width: none; }
.viewer-strip.across { height: calc(var(--strip) + 1.26rem * var(--g)); overflow-x: auto; overflow-y: hidden; overscroll-behavior: contain; touch-action: pan-x; }
.viewer-strip.down { width: calc(var(--strip) + 1.12rem * var(--g)); overflow-x: hidden; overflow-y: auto; }
.viewer-strip::-webkit-scrollbar { display: none; }
.inner { position: relative; }
.across .inner { height: 100%; }
.down .inner { width: 100%; }
.thumb { position: absolute; border-radius: calc(5px * var(--r)); overflow: hidden; background: var(--grid-item); display: flex; align-items: center; justify-content: center; cursor: pointer; }
.across .thumb { bottom: calc(0.84rem * var(--g)); height: var(--strip); }
.down.side-left .thumb { left: calc(0.7rem * var(--g)); width: var(--strip); }
.down.side-right .thumb { right: calc(0.7rem * var(--g)); width: var(--strip); }
.thumb img { width: 100%; height: 100%; object-fit: cover; display: block; }
.thumb img.svg { object-fit: contain; padding: 10%; box-sizing: border-box; }
.thumb.on { outline: 2px solid var(--selection-border); outline-offset: 1px; }
</style>
