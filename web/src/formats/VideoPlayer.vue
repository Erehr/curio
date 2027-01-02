<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { cantDecode, releaseMedia, thumbOf } from './index.js'
import { cantPlay } from './mediaEngine.js'
import { keyframesUrl, playUrl, playCompatUrl } from '../platform/fileUrls.js'
import { openVideo } from './converting.js'
import { remote } from '../platform/webBridge.js'
import { P, fillSubtitle, loadSubtitleTracks, resetPlayer, showSubtitle } from './playerState.js'
import PlayerBar from './PlayerBar.vue'
import { DOUBLE_TAP_MS, FLOATING } from '../shared/touch.js'

// A video: played as the file is, always fitted to fill the stage (including fullscreen and rotated), turned or mirrored only on screen. Settings → Preview chooses whether it starts by itself and picks up where it was left.
// null while a file the player can't read gets its copy, though that plays already
const baseSrc = ref(null)
const src = ref(null)
const resumeAt = ref(0)
const props = defineProps({ item: Object, rotation: { type: Number, default: 0 }, flip: Boolean })
const el = ref(null)
const area = ref()
const box = ref({ w: 0, h: 0 })
// by the item's uid, which no item of another library shares
const POSITIONS_KEY = 'curio.video.places'
const KEEP_POSITIONS = 200
// the last few seconds count as finished
const END_MARGIN = 3
// the first seconds count as not started, so skimming through videos remembers nothing
const START_MARGIN = 10
// A thumbnail that isn't the frame the video opens with (a chosen one, or playing on from the middle) would jump when it plays.
const poster = computed(() => (props.item?.opening && !resumeAt.value ? thumbOf(props.item) || undefined : undefined))
// Android takes the poster away a moment before it paints the video, so the same picture stays behind until then
const painted = ref(false)
function playing() {
  const m = el.value
  if (painted.value || !m) return
  const show = () => m === el.value && (painted.value = true)
  if (m.requestVideoFrameCallback) m.requestVideoFrameCallback(() => requestAnimationFrame(show))
  else show()
}
const goingOn = ref(P.goOn)
P.goOn = false
const autoplay = computed(() => S.ui.videoAutoplay !== false || goingOn.value)
// in full screen the bar lies over the picture, shown while the pointer moves near the bottom; the bar and the pointer go once nothing was moved or pressed for a while
const BAR_ZONE_PX = 110
const REST_MS = 2500
const barShown = ref(false)
const resting = ref(false)
let restTimer = null
// a press that began on the bar, such as a drag along the timeline, keeps it wherever it goes
let barHeld = false
function rest() {
  if (barHeld || document.querySelector(FLOATING)) return stir()
  barShown.value = false
  resting.value = true
}
function stir() {
  resting.value = false
  clearTimeout(restTimer)
  restTimer = S.fullscreen ? setTimeout(rest, REST_MS) : null
}
function pointer(e) {
  if (!S.fullscreen || barHeld || e.pointerType === 'touch') return
  barShown.value = e.currentTarget.getBoundingClientRect().bottom - e.clientY < BAR_ZONE_PX
  stir()
}
function holdBar() {
  barHeld = true
  window.addEventListener('pointerup', letGoBar)
  window.addEventListener('pointercancel', letGoBar)
}
function letGoBar() {
  barHeld = false
  window.removeEventListener('pointerup', letGoBar)
  window.removeEventListener('pointercancel', letGoBar)
  stir()
}
watch(() => S.fullscreen, (on) => {
  barShown.value = on
  stir()
})
const style = computed(() => {
  const turned = props.rotation % 180 !== 0
  const parts = []
  if (props.rotation) parts.push(`rotate(${props.rotation}deg)`)
  if (props.flip) parts.push('scaleX(-1)')
  const s = parts.length ? { transform: parts.join(' ') } : {}
  if (poster.value && !painted.value) s.backgroundImage = `url("${poster.value}")`
  // Size the video and its poster to fill the stage cleanly in both normal view and fullscreen, including 90°/270° rotations.
  const { width: w, height: h } = props.item || {}
  if (w > 0 && h > 0 && box.value.w && box.value.h) {
    const [bw, bh] = turned ? [box.value.h, box.value.w] : [box.value.w, box.value.h]
    const k = Math.min(bw / w, bh / h)
    s.width = Math.round(w * k) + 'px'
    s.height = Math.round(h * k) + 'px'
  } else if (turned && box.value.w && box.value.h) {
    s.width = box.value.h + 'px'
    s.height = box.value.w + 'px'
  }
  return s
})
// a click plays or pauses at once, and a second one takes that back and goes in or out of full screen
let clicked = -Infinity
function pressed(e) {
  const twice = e.pointerType === 'touch' ? e.timeStamp - clicked < DOUBLE_TAP_MS : e.detail % 2 === 0 && e.detail > 0
  clicked = twice ? -Infinity : e.timeStamp
  // a finger has no pointer to bring to the bottom: a tap in full screen shows the bar and hides it
  if (S.fullscreen && e.pointerType === 'touch') {
    barShown.value = !barShown.value
    stir()
  } else toggle()
  // a mouse's second click may close the viewer instead (ItemViewer.vue)
  if (twice && (e.pointerType === 'touch' || S.ui.viewerDoubleClick !== 'close')) S.fullscreen = !S.fullscreen
}
function toggle() {
  const m = el.value
  if (!m) return
  if (m.paused) m.play().catch(() => {})
  else m.pause()
}
const positions = () => {
  try {
    const kept = JSON.parse(localStorage.getItem(POSITIONS_KEY))
    return kept && typeof kept === 'object' ? kept : {}
  } catch {
    return {}
  }
}
const savedPosition = (uid) => {
  if (!uid || !S.ui.videoRememberPosition) return 0
  const t = Number(positions()[uid])
  return Number.isFinite(t) && t >= START_MARGIN ? t : 0
}
const withResume = (url, at) => (url && at > 0 ? `${url}#t=${at.toFixed(3)}` : url)
// `uid`: the item that was playing, which on a switch is no longer props.item
function remember(uid = props.item?.uid) {
  const m = el.value
  if (!m || !uid || !S.ui.videoRememberPosition || !Number.isFinite(m.duration)) return
  const all = positions()
  // set anew, so the ones past the most kept go from the longest unwatched
  delete all[uid]
  if (m.currentTime >= START_MARGIN && m.currentTime < m.duration - END_MARGIN) all[uid] = m.currentTime
  const keys = Object.keys(all)
  if (keys.length > KEEP_POSITIONS) delete all[keys[0]]
  try {
    localStorage.setItem(POSITIONS_KEY, JSON.stringify(all))
  } catch {
    // a browser may keep nothing for a page
  }
}
// where a jump on the progress bar is quick; from this computer's own disk every place is
const keys = ref(null)
async function readKeys() {
  const id = props.item?.id
  const got = await fetch(keyframesUrl(id)).then((r) => (r.ok ? r.json() : null)).catch(() => null)
  if (id === props.item?.id) keys.value = got
}
function metadata() {
  if (remote) readKeys()
  const m = el.value
  // only its sound is in a format the web view knows
  if (m && !m.videoWidth && props.item?.width) return convert()
  if (!m || !resumeAt.value) return
  if (Number.isFinite(m.duration) && resumeAt.value >= m.duration - END_MARGIN) m.currentTime = 0
  else if (Math.abs(m.currentTime - resumeAt.value) > 1) m.currentTime = resumeAt.value
}
let retried = false
function failed() {
  if (!src.value) return
  if (cantDecode(el.value)) convert()
  else toast(cantPlay(props.item.ext), 'error')
}
// the browser can report a codec as playable (such as HEVC on Windows) and still fail to decode the stream; fall back once to a re-encoded H.264/AAC copy
function convert() {
  if (retried || props.item?.id == null) return void toast(cantPlay(props.item.ext), 'error')
  retried = true
  load()
}
// what plays the item now, or is about to
let opened = null
// it was paused as its player changed
const still = ref(false)
async function load() {
  opened?.stop?.()
  const mine = (opened = {})
  const [id, compat] = [props.item?.id, retried]
  baseSrc.value = null
  src.value = null
  if (id == null) return
  const whole = compat ? playCompatUrl(id) : playUrl(id)
  const got = await openVideo(id, {
    at: resumeAt.value,
    compat,
    media: () => el.value,
    made: () => opened === got && (baseSrc.value = whole),
    lost: (at) => {
      if (opened !== got) return
      still.value = !!el.value?.paused
      resumeAt.value = at
      load()
    },
  })
  if (opened !== mine) return got.stop()
  opened = got
  if (!got.url) return convert()
  if (got.whole) baseSrc.value = got.url
  src.value = got.whole ? withResume(got.url, resumeAt.value) : got.url
}
watch(() => props.item?.id, () => {
  retried = false
  painted.value = false
  keys.value = null
  still.value = false
  resumeAt.value = savedPosition(props.item?.uid)
  load()
}, { immediate: true })
watch(el, (m, old) => {
  P.el = m
  if (old && old !== m) releaseMedia(old)
})
// runs before the new video replaces the old one, so el is still the old item's
watch(() => props.item, (item, old) => {
  if (old && old.id !== item?.id) remember(old.uid)
})
watch(() => props.item?.id, (id) => {
  goingOn.value = P.goOn
  P.goOn = false
  resetPlayer()
  if (id != null) loadSubtitleTracks(id)
})
// a track added by Load Subtitles shows at once
watch(() => P.subtitles.length, () => setTimeout(() => showSubtitle(P.subtitle), 50))
let ro
onMounted(() => {
  P.el = el.value
  if (props.item?.id != null) loadSubtitleTracks(props.item.id)
  box.value = { w: area.value.clientWidth, h: area.value.clientHeight }
  ro = new ResizeObserver(() => (box.value = { w: area.value.clientWidth, h: area.value.clientHeight }))
  ro.observe(area.value)
})
onBeforeUnmount(() => {
  opened?.stop?.()
  opened = null
  remember()
  letGoBar()
  clearTimeout(restTimer)
  ro?.disconnect()
  releaseMedia(el.value)
  P.el = null
  resetPlayer()
})
</script>

<template>
  <div class="video-player" :class="{ full: S.fullscreen, resting }" @pointermove="pointer" @pointerleave="(e) => e.pointerType !== 'touch' && !barHeld && (barShown = false)">
    <div ref="area" class="video-area" @click="pressed">
      <video ref="el" :key="item.id" :src="src || undefined" :poster="poster" :autoplay="autoplay && !still" class="video" :style="style" @loadedmetadata="metadata" @playing="playing" @pause="remember()" @timeupdate="fillSubtitle" @error="failed">
        <track v-for="s in P.subtitles" :key="s.url" kind="captions" srclang="en" :src="s.url" :label="s.name" />
      </video>
    </div>
    <PlayerBar :class="{ shown: barShown }" @pointerdown.capture="holdBar" @wheel.capture="stir" :media="el" :preview-src="baseSrc || undefined" :keys="keys" :aspect="item.width && item.height ? item.width / item.height : 16 / 9" />
  </div>
</template>

<style scoped>
.video-player { position: absolute; inset: 0; display: flex; flex-direction: column; }
.video-area { flex: 1; min-height: 0; position: relative; display: flex; align-items: center; justify-content: center; overflow: hidden; }
.video { width: 100%; height: 100%; object-fit: contain; background: center / contain no-repeat; display: block; flex: none; }
.video-player.full.resting { cursor: none; }
.video-player.full .player-bar { position: absolute; left: 0; right: 0; bottom: 0; opacity: 0; pointer-events: none; transition: opacity var(--anim); border-top: 0; background: color-mix(in srgb, var(--bg) 82%, transparent); }
.video-player.full .player-bar.shown { opacity: 1; pointer-events: auto; }
</style>
