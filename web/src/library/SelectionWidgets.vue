<script setup>
import { computed, shallowRef, watch } from 'vue'
import { S } from '../app/state.js'
import { edit } from './edits.js'
import { filterQuery } from '../filters/query.js'
import { scopeTitle } from './navigation.js'
import AppIcon from '../shared/AppIcon.vue'
import FieldEditor from './FieldEditor.vue'
import { fmtSize, selectedIds as ids } from './itemSelectors.js'
import { t } from '../shared/i18n.js'
import { search } from '../platform/ipc.js'
import { tagFocus } from '../tags/tagFocus.js'

// The current view when nothing is selected, or the items of the tags in focus in the Tags view (All, Random, a tag, a folder or several, a filter: its name, items, size and kinds), and the tools for several selected items that have no widget of their own.
const props = defineProps({ many: Boolean })
const tags = computed(() => (!props.many && S.view === 'tags' ? tagFocus.value : null))
const tagged = shallowRef(null)
let seq = 0
watch(tags, async (f) => {
  const mine = ++seq
  if (!f?.query) return void (tagged.value = null)
  const r = await search({ scope: 'all', scope_id: 0, scope_ids: [], scope_path: '', history: '', text: f.query, sort_key: 'imported', sort_field: '', descending: false, subfolders: false }).catch(() => null)
  if (mine === seq) tagged.value = r
}, { immediate: true })
const counts = computed(() => S.sidebar.counts || {})
const narrowed = computed(() => !!S.search.trim() || !!filterQuery())
const title = computed(() => (tags.value ? tags.value.title : narrowed.value ? t('inspector.summary.filtered', { view: scopeTitle() }) : scopeTitle()))
const shown = computed(() => { void S.resultsVer; return tags.value ? tagged.value : S.results })
const total = computed(() => shown.value?.total ?? shown.value?.ids.length ?? 0)
const viewSum = computed(() => shown.value?.summary || null)
const kindsText = computed(() => (viewSum.value?.kinds || []).map((k) => t(`inspector.kindCounts.${k.kind}`, { count: k.count })).join(', '))
</script>

<template>
  <div v-if="many" class="batch">
    <div class="label">{{ $t('inspector.batch.setField') }}</div>
    <FieldEditor batch :ids="ids()" />
    <template v-if="S.scope.kind === 'trash'">
      <button class="add-btn" @click="edit.trash(ids(), false)"><AppIcon name="restore" /> {{ $t('inspector.batch.restore') }}</button>
      <button class="add-btn danger" @click="edit.purge(ids())"><AppIcon name="trash-x" /> {{ $t('inspector.batch.purge') }}</button>
    </template>
    <button v-else class="add-btn danger" @click="edit.trash(ids(), true)"><AppIcon name="trash" /> {{ $t('inspector.batch.trash') }}</button>
  </div>

  <div v-else class="summary">
    <div class="folder-head ellipsis">{{ title }}</div>
    <div class="kv" v-if="tags && (tags.tags.length !== 1 || tags.open)"><span>{{ $t('sidebar.quick.tags') }}</span><span class="mono">{{ tags.tags.length.toLocaleString() }}</span></div>
    <div class="kv"><span>{{ $t('inspector.summary.items') }}</span><span class="mono">{{ total.toLocaleString() }}</span></div>
    <div class="kv" v-if="viewSum"><span>{{ $t('inspector.props.size') }}</span><span class="mono">{{ fmtSize(viewSum.size) }}</span></div>
    <div class="kv" v-if="kindsText"><span>{{ $t('inspector.props.types') }}</span><span class="mono long">{{ kindsText }}</span></div>
    <div class="kv" v-if="!tags && S.scope.kind === 'all' && counts.missing"><span class="warn">{{ $t('inspector.summary.unavailable') }}</span><span class="mono warn">{{ counts.missing }}</span></div>
  </div>
</template>

<style scoped>
.summary, .batch { font-size: 1rem; padding: 0 0 calc(0.84rem * var(--g)); display: flex; flex-direction: column; }
/* its heading sits level with the toolbar's first row, as a picture at the top does */
.summary { gap: 0.14rem; padding-top: calc(0.7rem * var(--g)); }
.batch { gap: calc(0.56rem * var(--g)); padding-top: calc(0.84rem * var(--g)); }
/* the same heading as the other widgets' */
.folder-head { padding: calc(0.56rem * var(--g)) 0 calc(0.42rem * var(--g)); font-size: 0.92rem; font-weight: 500; color: var(--text-faint); }
.kv { display: flex; justify-content: space-between; align-items: center; gap: calc(1.12rem * var(--g)); min-height: round(2.1rem * var(--row), 1px); line-height: 1.3; font-size: 1rem; }
.kv > span:first-child { flex: none; color: var(--text); white-space: nowrap; }
.kv > span:last-child { flex: 0 1 auto; min-width: 0; text-align: right; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.kv .mono { color: var(--text-muted); font-size: 0.92rem; }
.label { font-size: 0.92rem; font-weight: 500; color: var(--text-faint); margin-top: calc(0.84rem * var(--g)); padding-top: calc(0.84rem * var(--g)); }
.add-btn { display: inline-flex; align-items: center; justify-content: center; gap: calc(0.42rem * var(--g)); height: var(--control-h); padding: 0 calc(0.7rem * var(--g)); border-radius: calc(6px * var(--r)); border: 0; background: var(--button); color: var(--text); font: inherit; font-size: 0.92rem; cursor: pointer; transition: background-color var(--anim); }
.add-btn:hover { background: var(--button-hover); }
.add-btn.danger { color: var(--danger); }
.warn { color: var(--warning); }
</style>
