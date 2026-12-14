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
let greyBuf = null
let accentBuf = null
let lastW = 0
let lastH = 0

function readAccent() {
  accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim() || '#3b9dff'
}
function paintBars(buf, color, p, w, h) {
  buf.width = w
  buf.height = h
  const g = buf.getContext('2d')
  g.clearRect(0, 0, w, h)
  g.fillStyle = color
  const mid = h / 2
  const len = p.length
  const scale = len / w
  for (let x = 0; x < w; x++) {
    const half = Math.max(MIN_BAR, (p[Math.min(len - 1, Math.floor(x * scale))] / 255) * mid)
    g.fillRect(x, mid - half, 1, half * 2)
  }
}
function rebuild() {
  const c = canvas.value
  if (!c) return
  const dpr = window.devicePixelRatio || 1
  const w = Math.max(1, Math.round(c.clientWidth * dpr))
  const h = Math.max(1, Math.round(c.clientHeight * dpr))
  if (c.width !== w || c.height !== h) {
    c.width = w
    c.height = h
  }
  lastW = w
  lastH = h
  const p = props.peaks
  if (!p?.length) {
    greyBuf = accentBuf = null
    draw()
    return
  }
  greyBuf ||= document.createElement('canvas')
  accentBuf ||= document.createElement('canvas')
  paintBars(greyBuf, GREY, p, w, h)
  paintBars(accentBuf, accent, p, w, h)
  draw()
}
function draw() {
  const c = canvas.value
  if (!c || !lastW || !lastH) return
  const g = c.getContext('2d')
  g.clearRect(0, 0, lastW, lastH)
  if (!greyBuf || !accentBuf) return
  const cut = Math.max(0, Math.min(lastW, Math.round(props.played * lastW)))
  if (cut > 0) g.drawImage(accentBuf, 0, 0, cut, lastH, 0, 0, cut, lastH)
  if (cut < lastW) g.drawImage(greyBuf, cut, 0, lastW - cut, lastH, cut, 0, lastW - cut, lastH)
}
let ro
onMounted(() => {
  readAccent()
  ro = new ResizeObserver(rebuild)
  ro.observe(canvas.value)
  rebuild()
})
onBeforeUnmount(() => {
  ro?.disconnect()
  greyBuf = accentBuf = null
})
watch(() => props.peaks, rebuild)
watch(() => props.played, draw)
watch(() => S.themeVer, () => {
  readAccent()
  rebuild()
})
</script>

<template>
  <canvas ref="canvas" class="wave" />
</template>

<style scoped>
.wave { display: block; width: 100%; height: 100%; }
</style>
