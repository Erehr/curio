<script setup>
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue'
import { S } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import AppIcon from '../shared/AppIcon.vue'
import { fmtTime, preconnectYoutube, releaseMedia, YT_ORIGIN } from './index.js'
import { playUrl } from '../platform/fileUrls.js'
import { openVideo } from './converting.js'
import { loadWave } from './mediaEngine.js'
import AudioWaveform from './AudioWaveform.vue'

// Trying a clip from the grid without opening it.
// Video (and YouTube links): starts muted (the mute button is remembered for the whole app).
// Scrubbing defaults to clicking/dragging the bottom progress bar; Settings › Preview › Scrubbing can switch to sliding across the card.
// Audio: plays, its waveform fills the card and pressing skips there; a button pauses, and that is
// remembered too. Both use the player's volume.
// whole: the clip is shown whole on a card of another shape, in place of its picture
// compact: a list row's small picture, with the clip or waveform and its progress only, its buttons and text left out
const props = defineProps({ item: Object, compact: Boolean, whole: Boolean, reveal: { type: Boolean, default: true } })
// what it plays shows, or never will
const emit = defineEmits(['started'])
const root = ref()
const el = ref()
const ytEl = ref()
const barEl = ref()
const now = ref(0)
const total = ref(0)
const ready = ref(false)
const ytFailed = ref(false)
const hover = ref(null)
const barHover = ref(null)
const scrubbing = ref(false)
const showTime = ref(false)
const wave = shallowRef(null)
const isAudio = computed(() => props.item.kind === 'audio')
const isYoutube = computed(() => !!props.item.youtube)
const barScrub = computed(() => !isAudio.value && !props.compact && S.ui.hoverScrub !== 'cursor')
const cursorScrub = computed(() => !isAudio.value && S.ui.hoverScrub === 'cursor')
const shown = computed(() => ready.value && props.reveal)
const ytVertical = computed(() => (props.item.height || 0) > (props.item.width || 0))
const ytScale = ref('')
let ytRo = null
function updateYtScale() {
  const box = root.value
  if (!box || !isYoutube.value) return
  const r = box.getBoundingClientRect()
  if (!r.width || !r.height) return
  // Render YouTube at desktop 16:9 (640×360) and scale down so it starts a lighter stream than 720p/1080p.
  const baseW = ytVertical.value ? 360 : 640
  const baseH = ytVertical.value ? 640 : 360
  const s = props.compact ? Math.min(r.width / baseW, r.height / baseH) : Math.max(r.width / baseW, r.height / baseH)
  ytScale.value = { width: `${baseW}px`, height: `${baseH}px`, transform: `translate(-50%, -50%) scale(${s})` }
}
const muted = computed(() => S.ui.hoverMuted !== false)
const audioPlays = computed(() => S.ui.hoverAudioAutoplay !== false)
const fraction = computed(() => (total.value ? Math.min(1, now.value / total.value) : 0))
const stampTime = computed(() => (barScrub.value && !scrubbing.value && barHover.value != null && total.value ? barHover.value * total.value : now.value))
const stampShown = computed(() => (barScrub.value ? (scrubbing.value || barHover.value != null) && total.value > 0 : showTime.value))
// how often moves count, how soon the clip plays on after the last one, how long the time stays visible
const MOVE_EVERY_MS = 40
const YT_PING_MS = 35
const YT_PING_MAX = 80
const YT_SEEK_MS = 180
const YT_SCRUB_HOLD_MS = 450
const RESUME_AFTER_MS = 300
const TIME_SHOWN_MS = 900
// a song starts over shortly after it ends
const RESTART_AFTER_MS = 400
const src = ref(null)
// compact video lies over the thumbnail beside it, which is fitted inside a box of another shape, so the bar runs along the picture's edge
const over = ref(null)
let opened = null
let resumeTimer = null
let timeTimer = null
let endedTimer = null
let ytPingTimer = null
let ytSeekTimer = null
let ytReady = false
let ytHeldForReveal = false
let ytHoldUntil = 0
let ytPendingFrac = null
let lastMove = 0
let frame = 0

function ytPost(payload) {
  ytEl.value?.contentWindow?.postMessage(JSON.stringify(payload), YT_ORIGIN)
}
function ytCmd(func, args = []) {
  ytPost({ event: 'command', func, args })
}
function ytListen() {
  ytPost({ event: 'listening', id: props.item.id, channel: 'widget' })
}
function startYtHandshake() {
  ytListen()
  clearInterval(ytPingTimer)
  let tries = 0
  ytPingTimer = setInterval(() => {
    if (ytReady || ++tries > YT_PING_MAX) return clearInterval(ytPingTimer)
    ytListen()
  }, YT_PING_MS)
}
function ytLoaded() {
  if (!ytReady) startYtHandshake()
}
function ytApplyAudio() {
  if (!ytReady) return
  ytCmd('setVolume', [Math.round((S.ui.playerVolume ?? 1) * 100)])
  ytCmd(muted.value || !props.reveal ? 'mute' : 'unMute')
}
function ytOnPlaying() {
  ready.value = true
  if (!props.reveal && !ytHeldForReveal) {
    ytHeldForReveal = true
    ytCmd('pauseVideo')
  }
}
function ytSeekFraction(f) {
  if (!total.value) {
    ytPendingFrac = f
    return
  }
  const sec = Math.round(f * total.value * 100) / 100
  now.value = sec
  ytHoldUntil = performance.now() + YT_SCRUB_HOLD_MS
  ytCmd('seekTo', [sec, true])
}
function onYtMessage(e) {
  if (!ytEl.value || e.source !== ytEl.value.contentWindow || typeof e.data !== 'string') return
  let d
  try {
    d = JSON.parse(e.data)
  } catch {
    return
  }
  if (!d || typeof d !== 'object') return
  if (d.event === 'onError') {
    ytFailed.value = true
    ready.value = false
    clearInterval(ytPingTimer)
    return
  }
  if (!ytReady && (d.event === 'onReady' || d.event === 'initialDelivery' || d.event === 'infoDelivery')) {
    ytReady = true
    clearInterval(ytPingTimer)
    ytApplyAudio()
  }
  if (d.event === 'onStateChange') {
    if (d.info === 1) ytOnPlaying()
    else if (d.info === 0) {
      ytCmd('seekTo', [0, true])
      ytCmd('playVideo')
    }
    return
  }
  const info = d.info
  if (!info || typeof info !== 'object') return
  if (typeof info.duration === 'number' && info.duration > 0) {
    total.value = info.duration
    if (ytPendingFrac != null) {
      const f = ytPendingFrac
      ytPendingFrac = null
      ytSeekFraction(f)
    }
  }
  if (typeof info.currentTime === 'number' && Number.isFinite(info.currentTime) && performance.now() >= ytHoldUntil) {
    now.value = info.currentTime
  }
  if (info.playerState === 1) ytOnPlaying()
  else if (info.playerState === 0) {
    ytCmd('seekTo', [0, true])
    ytCmd('playVideo')
  }
}
watch(muted, () => {
  if (isYoutube.value) ytApplyAudio()
})
watch(() => props.reveal, (on) => {
  if (!isYoutube.value) return
  ytApplyAudio()
  if (on && ytHeldForReveal) {
    ytHeldForReveal = false
    ytCmd('playVideo')
  }
})

watch(() => shown.value || isAudio.value || ytFailed.value, (on) => on && emit('started'), { immediate: true })

function sync() {
  const m = el.value
  if (!m) return
  now.value = m.currentTime
  if (Number.isFinite(m.duration)) total.value = m.duration
}
// the bar follows the clip every frame, not only when the browser reports the time
function tick() {
  sync()
  frame = requestAnimationFrame(tick)
}
function setUp() {
  const m = el.value
  if (m) m.volume = S.ui.playerVolume ?? 1
  sync()
}
function pointerFraction(e) {
  const r = root.value.getBoundingClientRect()
  return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width))
}
// a seek is only sent when the last one has landed, or a long clip falls behind the pointer
let seeking = false
let wanted = null
function seek(f) {
  const m = el.value
  if (!m || !total.value) return
  if (seeking) {
    wanted = f
    return
  }
  seeking = true
  m.currentTime = Math.round(f * total.value * 100) / 100
}
function seeked() {
  seeking = false
  ready.value = true
  if (wanted != null) {
    const f = wanted
    wanted = null
    seek(f)
  }
}
function move(e) {
  const f = pointerFraction(e)
  hover.value = f
  if (!cursorScrub.value || !shown.value) return
  if (isYoutube.value) {
    if (!ytReady || !total.value) return
    now.value = Math.round(f * total.value * 100) / 100
    ytHoldUntil = performance.now() + YT_SCRUB_HOLD_MS
    showTime.value = true
    clearTimeout(timeTimer)
    timeTimer = setTimeout(() => (showTime.value = false), TIME_SHOWN_MS)
    const t = performance.now()
    clearTimeout(ytSeekTimer)
    if (t - lastMove >= YT_SEEK_MS) {
      lastMove = t
      ytSeekFraction(f)
    } else {
      ytSeekTimer = setTimeout(() => {
        lastMove = performance.now()
        ytSeekFraction(f)
      }, YT_SEEK_MS - (t - lastMove))
    }
    return
  }
  const t = performance.now()
  if (t - lastMove < MOVE_EVERY_MS) return
  lastMove = t
  seek(f)
  const m = el.value
  if (!m) return
  m.pause()
  showTime.value = true
  clearTimeout(timeTimer)
  timeTimer = setTimeout(() => (showTime.value = false), TIME_SHOWN_MS)
  clearTimeout(resumeTimer)
  resumeTimer = setTimeout(() => el.value?.play().catch(() => {}), RESUME_AFTER_MS)
}
function barFraction(e) {
  const r = (barEl.value || root.value).getBoundingClientRect()
  return r.width ? Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) : 0
}
let lastBarSeek = null
let barDownX = 0
let barDragged = false
function seekBar(f, immediate = false) {
  if (!total.value) return
  if (isYoutube.value) {
    if (!ytReady) return
    now.value = Math.round(f * total.value * 100) / 100
    ytHoldUntil = performance.now() + YT_SCRUB_HOLD_MS
    clearTimeout(ytSeekTimer)
    ytSeekTimer = null
    const t = performance.now()
    if (immediate || t - lastMove >= YT_SEEK_MS) {
      lastMove = t
      lastBarSeek = f
      ytSeekFraction(f)
    } else {
      ytSeekTimer = setTimeout(() => {
        ytSeekTimer = null
        lastMove = performance.now()
        lastBarSeek = f
        ytSeekFraction(f)
      }, YT_SEEK_MS - (t - lastMove))
    }
    return
  }
  const t = performance.now()
  if (!immediate && t - lastMove < MOVE_EVERY_MS) return
  lastMove = t
  lastBarSeek = f
  seek(f)
}
function barDown(e) {
  if (e.button !== 0 || !total.value) return
  scrubbing.value = true
  barDownX = e.clientX
  barDragged = false
  lastBarSeek = null
  const f = barFraction(e)
  barHover.value = f
  e.currentTarget?.setPointerCapture?.(e.pointerId)
  if (!isYoutube.value) el.value?.pause()
  seekBar(f, true)
}
function barMove(e) {
  const f = barFraction(e)
  barHover.value = f
  if (!scrubbing.value) return
  if (!barDragged && Math.abs(e.clientX - barDownX) < 3) return
  barDragged = true
  seekBar(f)
}
function barUp(e) {
  if (!scrubbing.value) return
  const f = barFraction(e)
  const dragged = barDragged
  scrubbing.value = false
  barDragged = false
  if (e.currentTarget?.hasPointerCapture?.(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId)
  if (dragged && (ytSeekTimer != null || lastBarSeek == null || Math.abs(f - lastBarSeek) > 1e-4)) seekBar(f, true)
  if (!isYoutube.value) el.value?.play().catch(() => {})
}
function barLeave() {
  if (!scrubbing.value) barHover.value = null
}
function press(e) {
  if (isAudio.value && e.button === 0 && !e.target.closest('button')) seek(pointerFraction(e))
}
function ended() {
  clearTimeout(endedTimer)
  endedTimer = setTimeout(() => {
    endedTimer = null
    const m = el.value
    if (!m) return
    m.currentTime = 0
    m.play().catch(() => {})
  }, RESTART_AFTER_MS)
}
function toggleMute() {
  S.ui.hoverMuted = !muted.value
  saveUi()
}
function toggleAudio() {
  const m = el.value
  S.ui.hoverAudioAutoplay = !audioPlays.value
  if (m) {
    if (S.ui.hoverAudioAutoplay) m.play().catch(() => {})
    else m.pause()
  }
  saveUi()
}
onMounted(async () => {
  const pic = props.compact && !isAudio.value ? root.value.parentElement?.querySelector(':scope > img') : null
  if (pic) over.value = { inset: 'auto', left: pic.offsetLeft + 'px', top: pic.offsetTop + 'px', width: pic.offsetWidth + 'px', height: pic.offsetHeight + 'px' }
  if (isYoutube.value) {
    preconnectYoutube()
    window.addEventListener('message', onYtMessage)
    updateYtScale()
    ytRo = new ResizeObserver(updateYtScale)
    if (root.value) ytRo.observe(root.value)
    const id = props.item.youtube
    const orig = /^https?:\/\//.test(window.location.origin) ? `&origin=${encodeURIComponent(window.location.origin)}` : ''
    // #curio-hover signals the native init script to strip YouTube's embed overlays without affecting LinkView's full player.
    src.value = `${YT_ORIGIN}/embed/${id}?autoplay=1&mute=${muted.value || !props.reveal ? 1 : 0}&controls=0&disablekb=1&fs=0&rel=0&iv_load_policy=3&cc_load_policy=0&playsinline=1&enablejsapi=1${orig}#curio-hover`
    startYtHandshake()
    return
  }
  frame = requestAnimationFrame(tick)
  if (isAudio.value) src.value = playUrl(props.item.id, true)
  else {
    const got = await openVideo(props.item.id, { glance: true, media: () => el.value, lost: () => (src.value = playUrl(props.item.id, true)) })
    if (!root.value) return got.stop()
    opened = got
    src.value = got.url
  }
  if (isAudio.value) {
    try {
      wave.value = await loadWave(props.item.id)
    } catch {
      wave.value = new Uint8Array(0)
    }
  }
})
onBeforeUnmount(() => {
  opened?.stop()
  clearTimeout(resumeTimer)
  clearTimeout(timeTimer)
  clearTimeout(endedTimer)
  clearTimeout(ytSeekTimer)
  clearInterval(ytPingTimer)
  cancelAnimationFrame(frame)
  ytRo?.disconnect()
  if (isYoutube.value) window.removeEventListener('message', onYtMessage)
  releaseMedia(el.value)
})
</script>

<template>
  <div ref="root" class="hover-player" data-drag-skip :class="{ audio: isAudio, compact, whole, warming: !reveal }" :style="over" @pointermove="move" @pointerleave="hover = null" @pointerdown="press">
    <div v-if="whole && shown && !isAudio" class="matte" />
    <template v-if="src && !ytFailed">
      <audio v-if="isAudio" ref="el" :src="src" :autoplay="audioPlays" @loadedmetadata="setUp" @seeked="seeked" @ended="ended" />
      <iframe v-else-if="isYoutube" ref="ytEl" :src="src" class="clip yt-clip" :class="{ ready: shown }" :style="ytScale" referrerpolicy="strict-origin-when-cross-origin" allow="autoplay; encrypted-media" @load="ytLoaded" />
      <video v-else ref="el" :src="src" :muted="muted" autoplay loop playsinline class="clip" :class="{ ready: shown }" @loadedmetadata="setUp" @playing="ready = true" @seeked="seeked" />
    </template>

    <template v-if="isAudio">
      <div class="dim" />
      <AudioWaveform v-if="wave?.length" :peaks="wave" :played="fraction" class="audio-wave" />
      <div class="now" :style="{ left: fraction * 100 + '%' }" />
      <div v-if="hover != null" class="line" :style="{ left: hover * 100 + '%' }" />
      <div v-if="!compact" class="audio-foot"><span class="ellipsis">{{ item.title }}</span><span class="mono">{{ fmtTime(hover != null ? hover * total : now) }}</span></div>
      <button v-if="!compact" class="auto" v-tooltip.top="audioPlays ? $t('formats.player.pause') : $t('formats.player.playOnHover')" @pointerdown.stop @click.stop="toggleAudio" @dblclick.stop>
        <AppIcon :name="audioPlays ? 'player-pause-filled' : 'player-play-filled'" :size="14" />
      </button>
    </template>
    <template v-else-if="!ytFailed">
      <div v-if="shown && barScrub" class="bar-hit" :class="{ scrubbing }" @pointerdown.stop.prevent="barDown" @pointermove.stop="barMove" @pointerup.stop="barUp" @pointercancel="barUp" @pointerleave="barLeave" @click.stop @dblclick.stop>
        <div ref="barEl" class="bar-track">
          <div v-if="barHover != null && !scrubbing" class="bar-hover" :style="{ width: barHover * 100 + '%' }" />
          <div class="bar-done" :style="{ width: fraction * 100 + '%' }" />
          <div class="bar-knob" :style="{ left: fraction * 100 + '%' }" />
        </div>
      </div>
      <div v-else-if="shown" class="bar"><div class="bar-done" :style="{ width: fraction * 100 + '%' }" /></div>
      <span v-if="!compact && shown" class="stamp mono" :class="{ show: stampShown, raised: barScrub }">{{ fmtTime(stampTime) }}</span>
      <button v-if="!compact && shown" class="mute" :class="{ raised: barScrub }" v-tooltip.top="muted ? $t('formats.player.unmute') : $t('formats.player.mute')" @click.stop="toggleMute" @pointerdown.stop @dblclick.stop>
        <AppIcon :name="muted ? 'volume-off' : 'volume'" :size="15" />
      </button>
    </template>
  </div>
</template>

<style scoped>
.hover-player { position: absolute; inset: 0; z-index: 2; overflow: hidden; }
.hover-player.warming { pointer-events: none; }
.clip { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; display: block; opacity: 0; }
.clip.ready { opacity: 1; }
.yt-clip { inset: auto; left: 50%; top: 50%; border: 0; pointer-events: none; background: #000; transform-origin: center center; }
.compact { border-radius: calc(3px * var(--r)); }
.compact .clip, .whole .clip { object-fit: contain; }
.compact .audio-wave { top: 15%; height: 70%; }
.bar { position: absolute; left: 0; right: 0; bottom: 0; height: 0.21rem; background: rgba(255, 255, 255, 0.25); }
.bar-hit { position: absolute; left: 0; right: 0; bottom: 0; height: round(1.19rem, 1px); padding: 0 0.42rem 0.35rem; display: flex; align-items: flex-end; cursor: pointer; background: linear-gradient(transparent, rgba(0, 0, 0, 0.45)); }
.bar-track { position: relative; width: 100%; height: 0.25rem; border-radius: var(--round); background: rgba(255, 255, 255, 0.28); transition: height var(--anim); }
.bar-hit:hover .bar-track, .bar-hit.scrubbing .bar-track { height: 0.42rem; }
.bar-hover { position: absolute; left: 0; top: 0; bottom: 0; border-radius: inherit; background: rgba(255, 255, 255, 0.35); pointer-events: none; }
.bar-done { position: relative; height: 100%; border-radius: inherit; background: var(--accent); pointer-events: none; }
.bar-knob { position: absolute; top: 50%; width: round(0.77rem, 1px); height: round(0.77rem, 1px); border-radius: var(--round); background: var(--accent); transform: translate(-50%, -50%) scale(0); transition: transform var(--anim); pointer-events: none; }
.bar-hit:hover .bar-knob, .bar-hit.scrubbing .bar-knob { transform: translate(-50%, -50%) scale(1); }
.stamp { position: absolute; left: 0.42rem; bottom: 0.49rem; padding: 1px calc(0.35rem * var(--g)); border-radius: calc(4px * var(--r)); background: rgba(0, 0, 0, 0.6); color: #fff; font-size: 0.85rem; opacity: 0; transition: opacity var(--anim); pointer-events: none; }
.stamp.raised { bottom: 1.26rem; }
.stamp.show { opacity: 1; }
.auto { position: absolute; right: 0.42rem; top: 0.42rem; width: round(1.68rem, 1px); height: round(1.68rem, 1px); display: flex; align-items: center; justify-content: center; border: 0; border-radius: calc(5px * var(--r)); background: rgba(0, 0, 0, 0.6); color: #fff; cursor: pointer; }
.mute { position: absolute; right: 0.42rem; bottom: 0.49rem; width: round(1.68rem, 1px); height: round(1.68rem, 1px); display: flex; align-items: center; justify-content: center; border: 0; border-radius: calc(5px * var(--r)); background: rgba(0, 0, 0, 0.6); color: #fff; cursor: pointer; }
.mute.raised { bottom: 1.26rem; }
.mute:hover { background: rgba(0, 0, 0, 0.85); }
.matte { position: absolute; inset: 0; background: #000; }
.dim { position: absolute; inset: 0; background: rgba(15, 16, 18, 0.72); }
.audio-wave { position: absolute; left: 0; top: 10%; width: 100%; height: 68%; }
.now { position: absolute; top: 0; bottom: 0; width: 1px; background: var(--accent); pointer-events: none; }
.line { position: absolute; top: 0; bottom: 0; width: 0.14rem; margin-left: -1px; background: #fff; pointer-events: none; }
.audio-foot { position: absolute; left: 0.56rem; right: 0.56rem; bottom: 0.42rem; display: flex; gap: calc(0.56rem * var(--g)); align-items: center; justify-content: space-between; color: #fff; font-size: 0.92rem; pointer-events: none; }
.audio-foot .mono { flex: none; }
</style>
