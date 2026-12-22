<script setup>
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { playUrl, playCompatUrl, previewUrl, thumbUrl } from '../platform/fileUrls.js'
import AppIcon from '../shared/AppIcon.vue'
import { toast } from '../app/notify.js'
import { t } from '../shared/i18n.js'
import { cantDecode, releaseMedia } from './index.js'
import { loadWave } from './mediaEngine.js'
import PlayerBar from './PlayerBar.vue'

// A song: its cover stays on screen while it plays, with the waveform as the timeline.
const props = defineProps({ item: Object })
const el = ref(null)
const src = ref(null)
let retried = false
const wave = shallowRef(null)
const hasCover = computed(() => props.item?.thumb_state === 1)
const smallCover = computed(() => (hasCover.value ? thumbUrl(props.item.uid, props.item.thumb_ver) : null))
// .cover caps at ~510px CSS: on 1x displays the 512px thumbnail on disk is already 1:1; on HiDPI cap server extraction to 1024px
const cover = computed(() => {
  if (!hasCover.value) return null
  const need = Math.ceil(512 * (window.devicePixelRatio || 1))
  if (need <= 512) return smallCover.value
  return previewUrl(props.item.id, Math.min(1024, Math.ceil(need / 256) * 256), props.item.thumb_ver)
})
function failed() {
  if (!src.value || props.item?.id == null) return
  if (!retried && cantDecode(el.value)) {
    retried = true
    src.value = playCompatUrl(props.item.id)
    return
  }
  toast(t('formats.video.cantPlay', { ext: props.item.ext }), 'error')
}
watch(() => props.item?.id, async (id) => {
  retried = false
  src.value = id != null ? playUrl(id) : null
  wave.value = null
  if (id == null) return
  try {
    const b = await loadWave(id)
    if (id === props.item?.id) wave.value = b.length ? b : null
  } catch {
    /* no waveform: a plain line */
  }
}, { immediate: true })
watch(el, (m, old) => old && old !== m && releaseMedia(old))
onBeforeUnmount(() => releaseMedia(el.value))
function toggle() {
  const m = el.value
  if (!m) return
  if (m.paused) m.play().catch(() => {})
  else m.pause()
}
</script>

<template>
  <div class="audio-player">
    <div class="audio-area" @click="toggle">
      <div class="cover" :style="smallCover ? { backgroundImage: `url(${smallCover})` } : {}">
        <img v-if="cover" :src="cover" draggable="false" />
        <AppIcon v-else name="music" :size="96" class="faint" />
      </div>
      <div class="title ellipsis">{{ item.title }}</div>
      <audio ref="el" :key="item.id" :src="src || undefined" autoplay @error="failed" />
    </div>
    <PlayerBar :media="el" :wave="wave" />
  </div>
</template>

<style scoped>
.audio-player { position: absolute; inset: 0; display: flex; flex-direction: column; }
.audio-area { flex: 1; min-height: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: calc(1.12rem * var(--g)); padding: calc(1.12rem * var(--g)); }
.cover { flex: 0 1 auto; min-height: 0; height: min(72%, 39.16rem); aspect-ratio: 1; display: flex; align-items: center; justify-content: center; border-radius: calc(10px * var(--r)); overflow: hidden; background: var(--grid-item) center / cover no-repeat; }
.cover img { width: 100%; height: 100%; object-fit: cover; display: block; }
.title { max-width: 80%; font-size: 1.15rem; color: var(--text-muted); flex: none; }
</style>
