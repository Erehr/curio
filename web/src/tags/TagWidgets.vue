<script setup>
import { computed, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { ensureItems } from '../library/results.js'
import { setScope, showTagged } from '../library/navigation.js'
import { call, search } from '../platform/ipc.js'
import { KIND_ICON, thumbOf } from '../formats/index.js'
import AppChip from '../shared/AppChip.vue'
import AppIcon from '../shared/AppIcon.vue'
import { ratedOf, tagFocus } from './tagFocus.js'
import { tagTint } from './tags.js'

// About the tags in focus (`tagFocus`): their best-rated items, and the tags most often on the same items.
const props = defineProps({ id: { type: String, default: 't.best' } })
const SHOWN = 12
const similar = computed(() => props.id === 't.similar')
const focus = computed(() => (tagFocus.value?.open || !tagFocus.value?.tags.length ? null : tagFocus.value))
const ids = ref([])
const together = ref([])
let seq = 0
watch([focus, similar], async ([f]) => {
  const mine = ++seq
  if (!f) {
    ids.value = []
    together.value = []
    return
  }
  const r = similar.value
    ? await call('tags_together', { ids: f.tags.map((x) => x.id), limit: SHOWN }).catch(() => [])
    : await search({ scope: 'all', scope_id: 0, scope_ids: [], scope_path: '', history: '', text: ratedOf(f), sort_key: 'rating', sort_field: '', descending: true, subfolders: false }).catch(() => null)
  if (mine !== seq) return
  if (similar.value) return void (together.value = r)
  ids.value = r ? Array.from(r.ids.subarray(0, SHOWN)) : []
  ensureItems(ids.value)
}, { immediate: true })
const items = computed(() => {
  void S.itemsVer
  return ids.value.map((id) => ({ id, item: S.items.get(id) }))
})
const alike = computed(() => together.value.map(([id, count]) => ({ tag: S.sidebar.tags.find((x) => x.id === id), count })).filter((x) => x.tag))
function showAll() {
  const f = S.tagFocus
  if (S.view !== 'tags') return
  if (!f.names.length && typeof f.place === 'number') return setScope('tagGroup', f.place)
  showTagged(focus.value.tags)
}
</script>

<template>
  <div v-if="similar && alike.length" class="tag-widget">
    <div class="tb-head">{{ $t('tags.similar.title') }}</div>
    <div class="chips"><AppChip v-for="x in alike" :key="x.tag.id" class="chip-link" :style="tagTint(x.tag.name)" v-tooltip.bottom="$t('tags.similar.shared', { count: x.count })"><span @click="showTagged([x.tag])">{{ x.tag.name }} <span class="shared">{{ x.count.toLocaleString() }}</span></span></AppChip></div>
  </div>
  <div v-else-if="!similar && items.length" class="tag-widget">
    <div class="tb-head">{{ $t('tags.best.title') }}</div>
    <div class="tb-grid">
      <button v-for="x in items" :key="x.id" class="tb-cell" v-tooltip.bottom="x.item?.title" @click="showAll">
        <img v-if="thumbOf(x.item)" :src="thumbOf(x.item)" draggable="false" />
        <AppIcon v-else :name="KIND_ICON[x.item?.kind] || 'file'" :size="22" class="faint" />
        <span v-if="x.item?.rating" class="tb-stars"><AppIcon name="star-filled" :size="11" />{{ x.item.rating }}</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.tag-widget { padding: 0 0.14rem calc(0.84rem * var(--g)); font-size: 1rem; }
.tb-head { padding: calc(0.56rem * var(--g)) 0 calc(0.42rem * var(--g)); font-size: 0.92rem; font-weight: 500; color: var(--text-faint); }
.chips { display: flex; flex-wrap: wrap; gap: calc(0.42rem * var(--g)); }
.chip-link { cursor: pointer; }
.shared { color: var(--text-faint); }
.tb-grid { display: grid; grid-template-columns: repeat(3, 1fr); gap: calc(0.42rem * var(--g)); }
.tb-cell { position: relative; aspect-ratio: 1; padding: 0; border: 0; border-radius: calc(6px * var(--r)); overflow: hidden; background: var(--grid-item); display: flex; align-items: center; justify-content: center; cursor: pointer; }
.tb-cell img { width: 100%; height: 100%; object-fit: cover; display: block; }
.tb-stars { position: absolute; right: 0.21rem; bottom: 0.21rem; display: inline-flex; align-items: center; gap: 0.14rem; padding: 0 0.28rem; border-radius: calc(4px * var(--r)); background: rgba(0, 0, 0, .55); color: var(--star); font-size: 0.75rem; line-height: round(1.12rem, 1px); }
</style>
