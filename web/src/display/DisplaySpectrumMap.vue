<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { spectrumView as V } from './spectrumView.js'

// The whole Spectrum view small, each picture as its main colour, with the part on screen marked; a click or a drag goes there.
const box = ref()
const canvas = ref()
const width = ref(0)
const PAD = 4
let base = null
let baseLayout = null
let baseRgb = null
let basePx = 0
let baseTheme = -1
let strokeColor = '#fff'

function frame() {
  const A = V.layout
  const spanX = A.max[0] - A.min[0] || 1
  const spanY = A.max[1] - A.min[1] + 1
  // a panel dragged almost shut still needs a scale above nothing: the place clicked is divided by it
  const k = Math.max(1, width.value - PAD * 2) / Math.max(spanX, spanY)
  return { k, ox: width.value / 2 - ((A.min[0] + A.max[0]) / 2) * k, oy: width.value / 2 - ((A.min[1] + A.max[1]) / 2) * k }
}
function ensureBase(cv, A, dpr, px, fr) {
  if (base && baseLayout === A && baseRgb === V.rgb && basePx === px && baseTheme === S.themeVer) return
  base ||= document.createElement('canvas')
  if (base.width !== px || base.height !== px) base.width = base.height = px
  const g = base.getContext('2d')
  const { k, ox, oy } = fr
  // one bitmap, filled here: half a million rectangles drawn one by one held the window up
  const bitmap = g.createImageData(px, px)
  const out = new Uint32Array(bitmap.data.buffer)
  const { rgb } = V
  const least = Math.max(1, Math.round(dpr))
  const tall = Math.max(least, Math.round((1 - A.gap) * k * dpr))
  for (let j = 0; j < A.n; j++) {
    const x0 = Math.max(0, Math.round((ox + A.x[j] * k) * dpr))
    const y0 = Math.max(0, Math.round((oy + (A.row[j] - 0.5) * k) * dpr))
    const x1 = Math.min(px, x0 + Math.max(least, Math.round(A.w[j] * k * dpr)))
    const y1 = Math.min(px, y0 + tall)
    const color = 0xff000000 | (rgb[j * 3 + 2] << 16) | (rgb[j * 3 + 1] << 8) | rgb[j * 3]
    for (let y = y0; y < y1; y++) out.fill(color, y * px + x0, y * px + x1)
  }
  g.putImageData(bitmap, 0, 0)
  g.setTransform(dpr, 0, 0, dpr, 0, 0)
  const cs = getComputedStyle(cv)
  strokeColor = cs.getPropertyValue('--text').trim() || '#fff'
  if (A.folders?.count) {
    const F = A.folders
    g.fillStyle = cs.getPropertyValue('--text-faint').trim() || '#888'
    for (let i = 0; i < F.count; i++) {
      g.fillRect(ox + F.x[i] * k, oy + (F.row[i] - 0.5) * k, Math.max(1.5, F.w * k), Math.max(1.5, (1 - A.gap) * k))
    }
  }
  baseLayout = A
  baseRgb = V.rgb
  basePx = px
  baseTheme = S.themeVer
}
function paint() {
  const cv = canvas.value
  const A = V.layout
  if (!cv || !A || !width.value) return
  const dpr = window.devicePixelRatio || 1
  const px = Math.round(width.value * dpr)
  const fr = frame()
  ensureBase(cv, A, dpr, px, fr)
  if (cv.width !== px || cv.height !== px) cv.width = cv.height = px
  const g = cv.getContext('2d')
  g.setTransform(dpr, 0, 0, dpr, 0, 0)
  g.clearRect(0, 0, width.value, width.value)
  g.drawImage(base, 0, 0, width.value, width.value)
  const { k, ox, oy } = fr
  g.strokeStyle = strokeColor
  g.lineWidth = 1.5
  g.strokeRect(ox + (V.x - V.w / 2) * k, oy + (V.y - V.h / 2) * k, V.w * k, V.h * k)
}
let raf = 0
watch(() => [V.layout, V.rgb, V.x, V.y, V.w, V.h, width.value, S.themeVer], () => {
  if (!raf) raf = requestAnimationFrame(() => ((raf = 0), paint()))
}, { immediate: true })

let dragOff = null
function down(e) {
  if (e.button !== 0 || !V.layout) return
  dragOff?.()
  const go = (ev) => {
    // a change may empty the view under the pointer
    if (!canvas.value || !V.layout) return
    const r = canvas.value.getBoundingClientRect()
    const { k, ox, oy } = frame()
    V.x = (ev.clientX - r.left - ox) / k
    V.y = (ev.clientY - r.top - oy) / k
  }
  go(e)
  const up = () => dragOff?.()
  dragOff = () => {
    window.removeEventListener('pointermove', go)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    dragOff = null
  }
  window.addEventListener('pointermove', go)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}

let ro
onMounted(() => {
  ro = new ResizeObserver(() => (width.value = box.value.clientWidth))
  ro.observe(box.value)
  width.value = box.value.clientWidth
})
onBeforeUnmount(() => {
  dragOff?.()
  ro?.disconnect()
  cancelAnimationFrame(raf)
})
</script>

<template>
  <div ref="box" class="spectrum-map">
    <canvas v-if="V.layout?.n || V.layout?.folders?.count" ref="canvas" :style="{ width: width + 'px', height: width + 'px' }" :aria-label="$t('grid.spectrum.map')" @pointerdown="down" />
    <div v-if="V.missing" class="note faint">{{ $t('grid.spectrum.missing', { count: V.missing.toLocaleString() }, V.missing) }}</div>
  </div>
</template>

<style scoped>
.spectrum-map { margin-top: calc(0.84rem * var(--g)); }
.note { font-size: 0.85rem; margin-top: calc(0.42rem * var(--g)); }
.spectrum-map canvas { display: block; cursor: crosshair; border-radius: calc(8px * var(--r)); background: color-mix(in srgb, var(--text) 5%, transparent); touch-action: none; }
</style>
