<script setup>
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { S, themeShown } from '../app/state.js'
import { itemHistogram } from '../platform/ipc.js'
import { isRaw } from '../formats/index.js'
import { effectiveRawMode, shownId } from '../viewer/viewerControls.js'
import { numberText, percentText } from '../shared/numbers.js'

const props = defineProps({ item: Object, mode: { type: String, default: 'rgb' } })

const BINS = 256
const VIEW_H = 84
const TOP_PAD = 18
const USABLE_H = VIEW_H - TOP_PAD
const EDGE_BINS = 6
const CLIP_WARN = 0.005

const targetL = new Float32Array(BINS)
const targetR = new Float32Array(BINS)
const targetG = new Float32Array(BINS)
const targetB = new Float32Array(BINS)
const dispL = new Float32Array(BINS)
const dispR = new Float32Array(BINS)
const dispG = new Float32Array(BINS)
const dispB = new Float32Array(BINS)
const rawLuma = new Uint32Array(BINS)
const cdfLuma = new Float32Array(BINS)

const version = ref(0)
const ready = ref(false)
const hoverBin = ref(null)
const hoverX = ref(0)
const totalWeight = ref(0)
const meanVal = ref(0)
const medianVal = ref(0)
const shadowClip = ref(0)
const highlightClip = ref(0)
const gradId = `hist-luma-${Math.random().toString(36).slice(2, 9)}`

const isLight = computed(() => {
  void S.themeVer
  return !themeShown.theme.dark
})
const channelStyle = computed(() => ({ mixBlendMode: isLight.value ? 'multiply' : 'screen' }))

function peakOf(counts) {
  let max = 0
  for (let i = EDGE_BINS; i < BINS - EDGE_BINS; i++) if (counts[i] > max) max = counts[i]
  if (max <= 0) for (let i = 0; i < BINS; i++) if (counts[i] > max) max = counts[i]
  return max
}

function normalizeChannel(counts, peak, dst) {
  if (peak <= 0) {
    dst.fill(0)
    return
  }
  const k = USABLE_H / peak
  for (let i = 0; i < BINS; i++) dst[i] = Math.min(counts[i] * k, USABLE_H)
}

// Light 3-tap smoothing removes single-bin jitter while preserving real peaks, valleys and banding gaps.
function buildAreaPath(vals) {
  let d = `M 0,${VIEW_H}`
  for (let i = 0; i < BINS; i++) {
    const prev = vals[i > 0 ? i - 1 : 0]
    const next = vals[i < BINS - 1 ? i + 1 : BINS - 1]
    const v = Math.min(USABLE_H, (prev + vals[i] * 2 + next) * 0.25)
    d += ` L ${i},${(VIEW_H - v).toFixed(1)}`
  }
  return `${d} L ${BINS - 1},${VIEW_H} Z`
}

const pathL = computed(() => { void version.value; return buildAreaPath(dispL) })
const pathR = computed(() => { void version.value; return buildAreaPath(dispR) })
const pathG = computed(() => { void version.value; return buildAreaPath(dispG) })
const pathB = computed(() => { void version.value; return buildAreaPath(dispB) })

let rafId = null
let loadSeq = 0
const reducedMotion = () => window.matchMedia?.('(prefers-reduced-motion: reduce)').matches

function stopAnim() {
  if (rafId != null) {
    cancelAnimationFrame(rafId)
    rafId = null
  }
}

function lerpChannel(target, disp) {
  let changed = false
  for (let i = 0; i < BINS; i++) {
    const diff = target[i] - disp[i]
    if (Math.abs(diff) < 0.35) {
      disp[i] = target[i]
    } else {
      disp[i] += diff * 0.34
      changed = true
    }
  }
  return changed
}

function animateToTarget() {
  stopAnim()
  if (reducedMotion() || !ready.value) {
    dispL.set(targetL); dispR.set(targetR); dispG.set(targetG); dispB.set(targetB)
    version.value++
    return
  }
  const step = () => {
    const a = lerpChannel(targetL, dispL)
    const b = lerpChannel(targetR, dispR)
    const c = lerpChannel(targetG, dispG)
    const d = lerpChannel(targetB, dispB)
    version.value++
    if (a || b || c || d) rafId = requestAnimationFrame(step)
    else rafId = null
  }
  rafId = requestAnimationFrame(step)
}

function clearData() {
  stopAnim()
  ready.value = false
  hoverBin.value = null
  totalWeight.value = 0
  meanVal.value = 0
  medianVal.value = 0
  shadowClip.value = 0
  highlightClip.value = 0
  targetL.fill(0); targetR.fill(0); targetG.fill(0); targetB.fill(0)
  dispL.fill(0); dispR.fill(0); dispG.fill(0); dispB.fill(0)
  rawLuma.fill(0); cdfLuma.fill(0)
  version.value++
}

const activeRawMode = computed(() => {
  const it = props.item
  if (!isRaw(it)) return null
  if (S.viewer && shownId() === it.id && effectiveRawMode.value) return effectiveRawMode.value
  return S.ui.rawPreview || 'embedded'
})

async function load() {
  const it = props.item
  if (!it || it.kind !== 'image') {
    clearData()
    return
  }
  const seq = ++loadSeq
  const data = await itemHistogram(it.id, activeRawMode.value).catch(() => null)
  if (seq !== loadSeq) return
  if (!data || !data.total) {
    clearData()
    return
  }
  const peakRgb = Math.max(peakOf(data.red), peakOf(data.green), peakOf(data.blue))
  normalizeChannel(data.luma, peakOf(data.luma), targetL)
  normalizeChannel(data.red, peakRgb, targetR)
  normalizeChannel(data.green, peakRgb, targetG)
  normalizeChannel(data.blue, peakRgb, targetB)
  rawLuma.set(data.luma)
  totalWeight.value = data.total

  let sum = 0
  let acc = 0
  let med = 0
  let medFound = false
  const half = data.total * 0.5
  for (let i = 0; i < BINS; i++) {
    const c = data.luma[i]
    sum += i * c
    acc += c
    cdfLuma[i] = acc / data.total
    if (!medFound && acc >= half) {
      med = i
      medFound = true
    }
  }
  meanVal.value = sum / data.total
  medianVal.value = med
  const lowMax = Math.max(data.luma[0], data.red[0], data.green[0], data.blue[0])
  const hiMax = Math.max(data.luma[255], data.red[255], data.green[255], data.blue[255])
  shadowClip.value = lowMax / data.total
  highlightClip.value = hiMax / data.total
  animateToTarget()
  ready.value = true
}

watch(() => [props.item?.id, props.item?.thumb_ver, activeRawMode.value], load, { immediate: true })
onBeforeUnmount(() => {
  ++loadSeq
  stopAnim()
})

function onMove(e) {
  const rect = e.currentTarget.getBoundingClientRect()
  if (rect.width <= 0) return
  const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width))
  hoverX.value = ratio * (BINS - 1)
  hoverBin.value = Math.max(0, Math.min(BINS - 1, Math.round(ratio * (BINS - 1))))
}
function onLeave() {
  hoverBin.value = null
}

const stats = computed(() => {
  void version.value
  const b = hoverBin.value
  if (b != null && ready.value) {
    if (props.mode === 'luma') {
      const share = totalWeight.value ? rawLuma[b] / totalWeight.value : 0
      return [
        { k: 'level', v: `${b} / 255` },
        { k: 'luma', v: percentText(dispL[b] / USABLE_H, 0) },
        { k: 'share', v: percentText(share, 2) },
        { k: 'cumulative', v: percentText(cdfLuma[b], 1) },
      ]
    }
    return [
      { k: 'level', v: `${b} / 255` },
      { k: 'luma', v: percentText(dispL[b] / USABLE_H, 0) },
      { k: 'redGreen', v: `${percentText(dispR[b] / USABLE_H, 0)} / ${percentText(dispG[b] / USABLE_H, 0)}` },
      { k: 'blue', v: percentText(dispB[b] / USABLE_H, 0) },
    ]
  }
  return [
    { k: 'mean', v: ready.value ? numberText(meanVal.value, { digits: 1, grouping: false }) : '-' },
    { k: 'median', v: ready.value ? String(medianVal.value) : '-' },
    { k: 'shadowClip', v: ready.value ? percentText(shadowClip.value, 1) : '-', warn: shadowClip.value >= CLIP_WARN },
    { k: 'highlightClip', v: ready.value ? percentText(highlightClip.value, 1) : '-', warn: highlightClip.value >= CLIP_WARN },
  ]
})
</script>

<template>
  <div class="hist-wrap">
    <div class="hist-box" :class="{ light: isLight }" @mousemove="onMove" @mouseleave="onLeave">
      <div class="zone-labels">
        <span>{{ $t('inspector.histogram.shadows') }}</span>
        <span>{{ $t('inspector.histogram.midtones') }}</span>
        <span>{{ $t('inspector.histogram.highlights') }}</span>
      </div>

      <svg :viewBox="`0 0 ${BINS - 1} ${VIEW_H}`" class="hist-svg" preserveAspectRatio="none">
        <defs>
          <linearGradient :id="gradId" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" :stop-color="isLight ? 'rgba(51,65,85,0.68)' : 'rgba(203,213,225,0.72)'" />
            <stop offset="100%" :stop-color="isLight ? 'rgba(51,65,85,0.2)' : 'rgba(203,213,225,0.2)'" />
          </linearGradient>
        </defs>
        <g class="grid-lines">
          <line x1="85" y1="0" x2="85" :y2="VIEW_H" stroke="currentColor" stroke-width="0.6" />
          <line x1="170" y1="0" x2="170" :y2="VIEW_H" stroke="currentColor" stroke-width="0.6" />
        </g>
        <template v-if="ready && mode === 'luma'">
          <path :d="pathL" :fill="`url(#${gradId})`" />
        </template>
        <template v-else-if="ready">
          <path :d="pathR" :fill="isLight ? 'rgba(220,38,38,0.48)' : 'rgba(239,68,68,0.58)'" :style="channelStyle" />
          <path :d="pathG" :fill="isLight ? 'rgba(22,163,74,0.48)' : 'rgba(34,197,94,0.58)'" :style="channelStyle" />
          <path :d="pathB" :fill="isLight ? 'rgba(37,99,235,0.48)' : 'rgba(59,130,246,0.58)'" :style="channelStyle" />
        </template>
        <line v-if="ready && hoverBin !== null" :x1="hoverX" y1="0" :x2="hoverX" :y2="VIEW_H" class="hover-line" stroke="currentColor" stroke-width="0.9" />
      </svg>
    </div>

    <div class="hist-stats">
      <div v-for="s in stats" :key="s.k" class="stat-row">
        <span class="stat-k">{{ $t(`inspector.histogram.${s.k}`) }}</span>
        <span class="stat-v" :class="{ warn: s.warn }">{{ s.v }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.hist-wrap { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); user-select: none; }
.hist-box { position: relative; width: 100%; height: round(6.5rem, 1px); border-radius: calc(6px * var(--r)); background: color-mix(in srgb, var(--text) 4%, transparent); overflow: hidden; cursor: crosshair; }
.hist-svg { display: block; width: 100%; height: 100%; }
.grid-lines { color: color-mix(in srgb, var(--text) 14%, transparent); }
.hover-line { color: var(--accent); }
.zone-labels { position: absolute; top: 0.24rem; left: 0; right: 0; display: grid; grid-template-columns: 1fr 1fr 1fr; pointer-events: none; text-align: center; font-size: 0.72rem; font-weight: 600; letter-spacing: 0.01em; color: var(--text-muted); opacity: 0.65; }
.hist-stats { display: grid; grid-template-columns: 1fr 1fr; gap: 0.14rem calc(0.84rem * var(--g)); font-size: 0.85rem; line-height: 1.3; font-variant-numeric: tabular-nums; }
.stat-row { display: flex; justify-content: space-between; align-items: baseline; gap: 0.28rem; min-width: 0; }
.stat-k { color: var(--text-muted); white-space: nowrap; }
.stat-v { color: var(--text-muted); font-weight: 500; white-space: nowrap; }
.stat-v.warn { color: var(--warning); }
</style>
