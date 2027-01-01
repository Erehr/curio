<script setup>
import { computed, ref } from 'vue'
import AppIcon from '../shared/AppIcon.vue'
import { S } from '../app/state.js'
import { KIND_ICON } from '../formats/index.js'
import { call } from '../platform/ipc.js'
import { asset, seriesOf } from '../library/itemSelectors.js'
import { itemFiles, showFile, viewerFile } from '../viewer/session.js'
import { seriesRowsFor } from './seriesState.js'
import { t } from './readerText.js'

// the Series widget, and the Album one of audio
const props = defineProps({ type: String })
const badThumbs = ref(new Set())

const rows = computed(() => seriesRowsFor(seriesOf(props.type)))
const numWidth = computed(() => `${Math.max(2, ...rows.value.map((r) => r.num.length))}ch`)

const stateIcon = (s) => (s === 'finished' ? 'check' : s === 'dropped' ? 'ban' : s === 'want' ? 'bookmark' : null)

// in the viewer an item may show a file grouped into it
const inViewer = computed(() => !!S.viewer && S.viewer.id === asset.value?.id)
const isCurrent = (row) => (inViewer.value && itemFiles().length ? row.id === viewerFile() : row.uid === asset.value?.uid)

function pick(row) {
  if (isCurrent(row)) return
  const item = row.of || row.uid
  if (inViewer.value && item === asset.value.uid) showFile(row.id)
  else if (S.viewer) call('viewer.open', { id: row.uid }).catch(() => {})
  else if (item !== asset.value?.uid) call('selection.set', { ids: [item] }).catch(() => {})
}

function open(row) {
  if (S.viewer && isCurrent(row)) return
  call('viewer.open', { id: row.uid }).catch(() => {})
}

function markBad(url) {
  if (!url) return
  badThumbs.value = new Set([...badThumbs.value, url])
}
</script>

<template>
  <div v-if="rows.length >= 2" class="series-list">
    <div v-for="r in rows" :key="r.uid" class="s-row" :class="{ current: isCurrent(r) }" @click="pick(r)" @dblclick="open(r)">
      <div class="s-thumb">
        <img v-if="r.thumb && !badThumbs.has(r.thumb)" :src="r.thumb" alt="" loading="lazy" @error="markBad(r.thumb)" />
        <AppIcon v-else :name="type === 'audio.album' ? KIND_ICON.audio : 'book'" :size="16" class="faint" />
      </div>
      <span class="s-num" :style="{ minWidth: numWidth }">{{ r.num }}</span>
      <span class="s-title">{{ r.title }}</span>
      <span v-if="stateIcon(r.readState)" class="s-state" :class="r.readState" v-tooltip.left="t(`reader.states.${r.readState}`)" :aria-label="t(`reader.states.${r.readState}`)">
        <AppIcon :name="stateIcon(r.readState)" :size="14" />
      </span>
      <span v-else-if="r.readState === 'reading' || r.progress > 0" class="s-state reading">{{ r.progress }}%</span>
    </div>
  </div>
</template>

<style scoped>
.series-list { display: flex; flex-direction: column; gap: 0.08rem; }
.s-row { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); padding: 0.14rem calc(0.42rem * var(--g)) 0.14rem 0.14rem; border-radius: calc(6px * var(--r)); cursor: pointer; }
.s-row:hover { background: var(--hover); }
.s-row.current { background: var(--active); }
.s-thumb { flex: none; width: round(2.8rem, 1px); height: round(2.8rem, 1px); display: grid; place-items: center; overflow: hidden; border-radius: calc(3px * var(--r)); }
.s-thumb img { max-width: 100%; max-height: 100%; object-fit: contain; border-radius: calc(3px * var(--r)); }
.s-num { flex: none; text-align: right; color: var(--text-muted); font-size: 0.92rem; font-variant-numeric: tabular-nums; }
.s-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.s-state { flex: none; display: inline-flex; align-items: center; color: var(--text-muted); font-size: 0.92rem; font-variant-numeric: tabular-nums; }
.s-state.finished { color: var(--accent); }
</style>
