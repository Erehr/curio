<script setup>
import { computed, ref, shallowRef, watch } from 'vue'
import { S } from '../app/state.js'
import { ensureItems } from '../library/results.js'
import { fileIsHere } from '../platform/fileUrls.js'
import { t } from '../shared/i18n.js'
import AppIcon from '../shared/AppIcon.vue'
import { KIND_ICON, isAnimated, kindOf, thumbOf } from './index.js'
import ImageView from './ImageView.vue'
import VideoPlayer from './VideoPlayer.vue'
import AudioPlayer from './AudioPlayer.vue'
import TextView from './TextView.vue'
import LinkView from './LinkView.vue'
import PluginFrame from '../plugins/PluginFrame.vue'
import FontView from './FontView.vue'
import ReaderView from '../reader/ReaderView.vue'
import ModelView from '../models/ModelView.vue'

// One item, shown by the viewer for its type. `compact` is the small version for the Inspector.
const props = defineProps({ id: Number, zoom: { type: Number, default: 1 }, pan: { type: Object, default: () => ({ x: 0, y: 0 }) }, compact: Boolean, rotation: { type: Number, default: 0 }, flip: Boolean, rawMode: String })
const emit = defineEmits(['loaded', 'rawSource'])
const row = computed(() => {
  void S.itemsVer
  ensureItems([props.id])
  return S.items.get(props.id)
})
// the item as last known: a change can drop it from the cache until it is read again, which mustn't close and reopen what is on show
const held = shallowRef(null)
watch(row, (v) => v && (held.value = v), { immediate: true })
const item = computed(() => row.value || (held.value?.id === props.id ? held.value : null))
const kind = computed(() => kindOf(item.value))
// a Format plugin's viewer takes its extensions over from Curio's own; the Inspector's small preview keeps the thumbnail
const viewer = computed(() => (!props.compact && item.value ? S.contrib.viewers?.find((v) => v.exts.includes(String(item.value.ext).toLowerCase())) : null))
const shown = computed(() => item.value && { id: item.value.uid, ext: item.value.ext, kind: item.value.kind, name: item.value.name })
const thumb = computed(() => thumbOf(item.value))
// the small preview of a file the viewer does show says so, rather than that there is none
const opens = computed(() => props.compact && (['reader', 'model', 'font'].includes(kind.value) || S.contrib.viewers?.some((v) => v.exts.includes(String(item.value?.ext).toLowerCase()))))
const failed = ref(false)
watch(() => [props.id, props.rawMode, item.value?.thumb_ver], () => (failed.value = false))
// a library's copy on this device has the files kept here alone: null until that is known, asked once as an item opens. A picture is tried in any case, since a smaller one may be here
const here = ref(true)
watch(() => item.value?.id, async () => {
  const it = item.value
  here.value = true
  if (!S.copyFrom || !it || it.status !== 'Ok' || ['image', 'link'].includes(kind.value)) return
  here.value = null
  const found = await fileIsHere(kind.value, it)
  if (item.value?.id === it.id) here.value = found || !S.copyFrom
}, { immediate: true })
// what is open stays as it is when the computer goes away or comes back; what wasn't here is there again
watch(() => S.copyFrom, (copy) => {
  if (!copy && !here.value) here.value = true
  if (!copy) failed.value = false
})
const gone = computed(() => {
  if (item.value?.status !== 'Ok') return item.value?.status === 'Offline' ? t('formats.preview.offline') : t('formats.preview.missing')
  return here.value === false || (failed.value && S.copyFrom) ? t('formats.preview.notKept') : ''
})
</script>

<template>
  <div class="preview" :class="{ compact }">
    <!-- a viewer plugin's page stays loaded while its file is replaced or briefly gone, and says itself when it can't read it -->
    <PluginFrame v-if="viewer?.page" class="viewer-page" :plugin="viewer.plugin" :page="viewer.page" role="viewer" :run="{ item: shown.id }" :item="shown" />
    <template v-else-if="item">
      <template v-if="gone && thumb">
        <img :src="thumb" class="media" draggable="false" />
        <span class="gone-note"><AppIcon name="alert-triangle" :size="13" /> {{ gone }}</span>
      </template>
      <div v-else-if="gone" class="none">
        <AppIcon :name="KIND_ICON[item.kind] || 'file'" :size="compact ? 40 : 72" class="faint" />
        <span class="faint">{{ gone }}</span>
      </div>
      <template v-else-if="here === null">
        <img v-if="thumb" :src="thumb" class="media" draggable="false" />
      </template>
      <FontView v-else-if="kind === 'font' && !compact && item.status === 'Ok'" :item="item" />
      <ReaderView v-else-if="kind === 'reader' && !compact && item.status === 'Ok'" :item="item" />
      <ModelView v-else-if="kind === 'model' && !compact && item.status === 'Ok'" :item="item" />
      <LinkView v-else-if="kind === 'link'" :item="item" :compact="compact" />
      <VideoPlayer v-else-if="kind === 'video' && !compact" :item="item" :rotation="rotation" :flip="flip" />
      <AudioPlayer v-else-if="kind === 'audio' && !compact" :item="item" />
      <TextView v-else-if="kind === 'text'" :item="item" :compact="compact" />
      <ImageView v-else-if="kind === 'image' && !(compact && isAnimated(item) && thumb) && !failed" :item="item" :zoom="zoom" :pan="pan" :compact="compact" :flip="flip" :raw-mode="rawMode" @failed="failed = true" @loaded="emit('loaded', $event)" @raw-source="emit('rawSource', $event)" />
      <img v-else-if="thumb" :src="thumb" class="media" draggable="false" />
      <div v-else class="none">
        <AppIcon :name="KIND_ICON[item.kind] || 'file'" :size="compact ? 40 : 72" class="faint" />
        <span v-if="kind !== 'audio' && kind !== 'video'" class="faint">{{ opens ? $t('formats.preview.opens') : $t('formats.preview.none', { ext: item.ext }) }}</span>
      </div>
    </template>
  </div>
</template>

<style scoped>
.preview { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; overflow: hidden; }
.media { max-width: 100%; max-height: 100%; object-fit: contain; user-select: none; }
.compact .media { border-radius: calc(6px * var(--r)); }
.none { display: flex; flex-direction: column; align-items: center; gap: calc(0.7rem * var(--g)); text-align: center; padding: calc(0.7rem * var(--g)); }
.gone-note { position: absolute; bottom: calc(0.56rem * var(--g)); display: inline-flex; align-items: center; gap: calc(0.35rem * var(--g)); padding: 0.14rem calc(0.56rem * var(--g)); border-radius: calc(4px * var(--r)); background: rgba(0, 0, 0, .6); color: #fff; font-size: 0.85rem; }
</style>
