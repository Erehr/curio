<script setup>
import { computed, ref, watch } from 'vue'
import AppIcon from '../shared/AppIcon.vue'
import { S } from '../app/state.js'
import { call } from '../platform/ipc.js'
import { thumbUrl } from '../platform/fileUrls.js'
import { asset, fieldValues } from '../library/itemSelectors.js'
import { selectOnly } from '../library/selection.js'
import { openViewer } from '../viewer/session.js'
import { t } from './readerText.js'

const emit = defineEmits(['empty'])
const LIMIT = 500
const rows = ref([])
const badThumbs = ref(new Set())

const seriesName = computed(() => {
  const f = S.sidebar.fields.find((x) => x.key === 'series')
  return f ? fieldValues.value[f.id]?.[0]?.text || '' : ''
})

const quote = (s) => `"${String(s).replace(/["\\]/g, '\\$&')}"`
const stateIcon = (s) => (s === 'finished' ? 'check' : s === 'dropped' ? 'ban' : s === 'want' ? 'bookmark' : null)

let seq = 0
async function load() {
  const name = seriesName.value
  const curId = asset.value?.id
  if (!name || !curId) {
    rows.value = []
    emit('empty', true)
    return
  }
  const run = ++seq
  const found = await call('item.query', { query: `series = ${quote(name)}`, sort: 'field:series_index', descending: false, limit: LIMIT }).catch(() => ({ items: [] }))
  if (run !== seq) return
  if ((found.items?.length || 0) < 2) {
    rows.value = []
    emit('empty', true)
    return
  }
  const items = await call('item.getMany', { ids: found.items.map((x) => x.id), fields: true }).catch(() => [])
  if (run !== seq) return
  const list = (items || []).filter(Boolean).map((it) => {
    const f = it.fields || {}
    const cached = S.items.get(it.id)
    const ver = cached?.thumb_ver ?? it.thumb_ver ?? 0
    const uid = cached?.uid ?? it.uid ?? it.id
    return {
      id: it.id,
      uid,
      thumb: ver >= 0 && (cached ? cached.thumb_state === 1 : true) ? thumbUrl(uid, ver) : null,
      num: f.series_index != null ? String(f.series_index) : '',
      title: f.title || String(it.name || '').replace(/\.[^.]+$/, ''),
      readState: f.read_state || '',
      progress: Number(f.read_progress) || 0,
    }
  })
  rows.value = list
  emit('empty', list.length < 2)
}

watch([seriesName, () => asset.value?.id, () => S.itemsVer], load, { immediate: true })

function pick(row) {
  if (S.viewer) {
    if (S.viewer.id !== row.id) openViewer(row.id)
  } else {
    selectOnly(row.id)
  }
}

function open(row) {
  if (S.viewer?.id !== row.id) openViewer(row.id)
}

function markBad(url) {
  if (!url) return
  badThumbs.value = new Set([...badThumbs.value, url])
}
</script>

<template>
  <div v-if="rows.length >= 2" class="series-list">
    <div v-for="r in rows" :key="r.id" class="s-row" :class="{ current: r.id === asset?.id }" @click="pick(r)" @dblclick="open(r)">
      <div class="s-thumb">
        <img v-if="r.thumb && !badThumbs.has(r.thumb)" :src="r.thumb" alt="" loading="lazy" @error="markBad(r.thumb)" />
        <AppIcon v-else name="book" :size="16" class="faint" />
      </div>
      <span class="s-num">{{ r.num }}</span>
      <span class="s-title" :title="r.title">{{ r.title }}</span>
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
