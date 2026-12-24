<script setup>
import { onBeforeUnmount, onMounted, ref } from 'vue'
import Button from 'openvue/button'
import { S } from '../app/state.js'
import { call } from '../platform/ipc.js'
import AppIcon from '../shared/AppIcon.vue'
import { aboveDialogs } from '../shared/layers.js'

// Reads a sign-in link's QR code with the camera; the app's shell finds the code in the picture.
const emit = defineEmits(['found'])
const SIDE = 480
const EVERY_MS = 250
// a computer's address with an invitation after the # (src/core/remote/sharing.rs)
const LINK = /^https?:\/\/[^\s#]+#\S+$/i
const video = ref()
const refused = ref(false)
const wrong = ref(false)
const canvas = Object.assign(document.createElement('canvas'), { width: SIDE, height: SIDE })
const picture = canvas.getContext('2d', { willReadFrequently: true })
// over the dialog it was opened from
const layer = aboveDialogs(1950)
let stream = null
let starting = false
let timer = null
let over = false

const release = (s) => s?.getTracks().forEach((track) => track.stop())
function stop() {
  clearTimeout(timer)
  release(stream)
  stream = null
}
async function start() {
  if (stream || starting || over || refused.value) return
  starting = true
  const got = await navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment' } }).catch(() => null)
  starting = false
  if (over || document.hidden) return release(got)
  if (!got) return (refused.value = true)
  stream = got
  video.value.srcObject = got
  video.value.play().catch(() => {})
  read()
}

/** The middle square of the picture as grey values, one byte each, in Base64. */
function pixels() {
  const { videoWidth: w, videoHeight: h } = video.value
  const side = Math.min(w, h)
  if (!side) return null
  picture.drawImage(video.value, (w - side) / 2, (h - side) / 2, side, side, 0, 0, SIDE, SIDE)
  const { data } = picture.getImageData(0, 0, SIDE, SIDE)
  let text = ''
  for (let y = 0; y < SIDE; y++) {
    const row = new Uint8Array(SIDE)
    for (let x = 0, i = y * SIDE * 4; x < SIDE; x++, i += 4) row[x] = (data[i] * 77 + data[i + 1] * 150 + data[i + 2] * 29) >> 8
    text += String.fromCharCode(...row)
  }
  return btoa(text)
}
async function read() {
  const mine = stream
  const seen = pixels()
  const text = seen && (await call('qr_read', { pixels: seen, width: SIDE, height: SIDE }).catch(() => null))
  if (over || !mine || stream !== mine) return
  if (text && LINK.test(text.trim())) {
    over = true
    stop()
    emit('found', text.trim())
    return
  }
  if (text) wrong.value = true
  timer = setTimeout(read, EVERY_MS)
}

const seen = () => (document.hidden ? stop() : start())
const close = () => (S.dialogs.scan = false)
function escape(e) {
  if (e.key !== 'Escape') return
  e.stopPropagation()
  close()
}
onMounted(() => {
  start()
  document.addEventListener('visibilitychange', seen)
  window.addEventListener('keydown', escape, true)
})
onBeforeUnmount(() => {
  over = true
  stop()
  document.removeEventListener('visibilitychange', seen)
  window.removeEventListener('keydown', escape, true)
})
</script>

<template>
  <Teleport to="body">
    <div class="scan" :style="{ zIndex: layer }" role="dialog" aria-modal="true" :aria-label="$t('library.network.scan.title')">
      <video v-show="!refused" ref="video" muted playsinline />
      <div v-if="!refused" class="aim" />
      <div class="bar"><Button severity="secondary" :aria-label="$t('common.cancel')" @click="close"><template #icon><AppIcon name="x" :size="20" /></template></Button></div>
      <div class="said" :class="{ alone: refused }">
        <p>{{ refused ? $t('library.network.scan.refused') : wrong ? $t('library.network.scan.wrong') : $t('library.network.scan.aim') }}</p>
        <Button :label="$t('library.network.scan.type')" severity="secondary" @click="close" />
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.scan { position: fixed; inset: 0; overflow: hidden; background: var(--bg); color: var(--text); }
video { width: 100%; height: 100%; object-fit: cover; }
.aim { position: absolute; top: 45%; left: 50%; width: min(70vw, 50vh); aspect-ratio: 1; transform: translate(-50%, -50%); border: 2px solid var(--accent); border-radius: calc(14px * var(--r)); outline: 100vmax solid rgba(0, 0, 0, 0.45); }
.bar { position: absolute; top: calc(0.7rem * var(--g)); right: calc(0.7rem * var(--g)); }
.said { position: absolute; bottom: 0; left: 0; right: 0; display: flex; flex-direction: column; align-items: center; gap: calc(0.84rem * var(--g)); padding: calc(1.4rem * var(--g)); background: var(--bg); text-align: center; }
.said.alone { top: 0; justify-content: center; }
p { margin: 0; max-width: 28rem; }
</style>
