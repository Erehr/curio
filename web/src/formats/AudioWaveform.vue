<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'

// A sound's loudness, played part in the accent colour and the rest in grey.
const props = defineProps({ peaks: Object, played: { type: Number, default: 0 } })
const canvas = ref()
const GREY = '#6b6c70'
// quiet stretches stay visible as a thin line
const MIN_BAR = 1
let accent = '#3b9dff'

function readAccent() {
  accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#3b9dff'
}
function draw() {
  const c = canvas.value
  if (!c) return
  const dpr = window.devicePixelRatio || 1
  const w = Math.max(1, Math.round(c.clientWidth * dpr))
  const h = Math.max(1, Math.round(c.clientHeight * dpr))
  if (c.width !== w || c.height !== h) {
    c.width = w
    c.height = h
  }
  const g = c.getContext('2d')
  g.clearRect(0, 0, w, h)
  const p = props.peaks
  if (!p?.length) return
  const mid = h / 2
  const cut = Math.max(0, Math.min(w, Math.round(props.played * w)))
  const len = p.length
  const scale = len / w
  if (cut > 0) {
    g.fillStyle = accent
    for (let x = 0; x < cut; x++) {
      const half = Math.max(MIN_BAR, (p[Math.min(len - 1, Math.floor(x * scale))] / 255) * mid)
      g.fillRect(x, mid - half, 1, half * 2)
    }
  }
  if (cut < w) {
    g.fillStyle = GREY
    for (let x = cut; x < w; x++) {
      const half = Math.max(MIN_BAR, (p[Math.min(len - 1, Math.floor(x * scale))] / 255) * mid)
      g.fillRect(x, mid - half, 1, half * 2)
    }
  }
}
let ro
onMounted(() => {
  readAccent()
  ro = new ResizeObserver(draw)
  ro.observe(canvas.value)
  draw()
})
onBeforeUnmount(() => ro?.disconnect())
watch(() => [props.peaks, props.played], draw)
watch(() => S.themeVer, () => {
  readAccent()
  draw()
})
</script>

<template>
  <canvas ref="canvas" class="wave" />
</template>

<style scoped>
.wave { display: block; width: 100%; height: 100%; }
</style>
