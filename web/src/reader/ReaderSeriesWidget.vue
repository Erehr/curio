<script setup>
import { computed, ref } from 'vue'
import AppIcon from '../shared/AppIcon.vue'
import { S } from '../app/state.js'
import { call } from '../platform/ipc.js'
import { asset, fieldValues } from '../library/itemSelectors.js'
import { seriesRowsFor } from './seriesState.js'
import { t } from './readerText.js'

const badThumbs = ref(new Set())

const seriesName = computed(() => {
  const f = S.sidebar.fields.find((x) => x.key === 'series')
  return f ? fieldValues.value[f.id]?.[0]?.text || '' : ''
})
const rows = computed(() => seriesRowsFor(seriesName.value))

const stateIcon = (s) => (s === 'finished' ? 'check' : s === 'dropped' ? 'ban' : s === 'want' ? 'bookmark' : null)

function pick(row) {
  if (row.uid === asset.value?.uid) return
  if (S.viewer) call('viewer.open', { id: row.uid }).catch(() => {})
  else call('selection.set', { ids: [row.uid] }).catch(() => {})
}

function open(row) {
  if (row.uid === asset.value?.uid && S.viewer) return
  call('viewer.open', { id: row.uid }).catch(() => {})
}

function markBad(url) {
  if (!url) return
  badThumbs.value = new Set([...badThumbs.value, url])
}
</script>

<template>
  <div v-if="rows.length >= 2" class="series-list">
    <div v-for="r in rows" :key="r.uid" class="s-row" :class="{ current: r.uid === asset?.uid }" @click="pick(r)" @dblclick="open(r)">
      <div class="s-thumb">
        <img v-if="r.thumb && !badThumbs.has(r.thumb)" :src="r.thumb" alt="" loading="lazy" @error="markBad(r.thumb)" />
        <AppIcon v-else name="book" :size="16" class="faint" />
      </div>
      <span class="s-num">{{ r.num }}</span>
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
.s-num { flex: none; min-width: 2ch; text-align: right; color: var(--text-muted); font-size: 0.92rem; font-variant-numeric: tabular-nums; }
.s-title { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.s-state { flex: none; display: inline-flex; align-items: center; color: var(--text-muted); font-size: 0.92rem; font-variant-numeric: tabular-nums; }
.s-state.finished { color: var(--accent); }
</style>
