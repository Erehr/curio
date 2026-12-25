<script setup>
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import Dialog from 'openvue/dialog'
import InputText from 'openvue/inputtext'
import InputNumber from 'openvue/inputnumber'
import Button from 'openvue/button'
import Tag from 'openvue/tag'
import Message from 'openvue/message'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import { S } from '../app/state.js'
import { edit } from '../library/edits.js'
import { requestSearch } from '../library/results.js'
import { countOf } from '../library/lifecycle.js'
import SmartFolderDialogRules from './SmartFolderDialogRules.vue'
import { groupsToQuery, queryToGroups, newGroup, allProps, fieldName } from './smartRules.js'
import { groupFields, indexedFields } from './query.js'
import { t } from '../shared/i18n.js'
import { errorText } from '../platform/ipc.js'

const sf = ref(null)
const found = ref(null)
const sfError = ref(null)
watch(() => S.dialogs.smart, (d) => {
  found.value = null
  sfError.value = null
  if (!d) return (sf.value = null)
  const existing = S.sidebar.smart.find((x) => x.id === d.id)
  const parent = d.parent ?? existing?.parent_id ?? null
  const groupBy = d.group_by ?? existing?.group_by ?? ''
  const groupMin = d.group_min ?? existing?.group_min ?? null
  const groups = d.query?.trim() ? queryToGroups(d.query, S.sidebar.fields) : d.id ? [] : [newGroup(allProps(S.sidebar.fields))]
  sf.value = { id: d.id, name: d.name, parent, groupBy, groupMin, groups }
})
const groupByItems = computed(() => [
  { id: '', label: t('filters.smart.groupNone'), icon: 'minus' },
  { id: 'year:added', label: t('filters.smart.groups.yearAdded'), icon: 'calendar-plus' },
  { id: 'month:added', label: t('filters.smart.groups.monthAdded'), icon: 'calendar-plus' },
  { id: 'year:created', label: t('filters.smart.groups.yearCreated'), icon: 'calendar' },
  { id: 'month:created', label: t('filters.smart.groups.monthCreated'), icon: 'calendar' },
  { id: 'year:modified', label: t('filters.smart.groups.yearModified'), icon: 'calendar-cog' },
  { id: 'month:modified', label: t('filters.smart.groups.monthModified'), icon: 'calendar-cog' },
  { id: 'rating', label: t('filters.smart.groups.rating'), icon: 'star' },
  { id: 'kind', label: t('filters.smart.groups.kind'), icon: 'category' },
  { id: 'ext', label: t('filters.smart.groups.ext'), icon: 'file-code' },
  { id: 'tag', label: t('filters.smart.groups.tag'), icon: 'bookmark' },
])
const groupByGroups = computed(() => groupFields(indexedFields(), 'field:'))
// a subfolder finds only what the folders above it find
const sfParents = computed(() => {
  const out = []
  let p = sf.value?.parent
  while (p != null && out.length < 64) {
    const x = S.sidebar.smart.find((s) => s.id === p)
    if (!x) break
    out.unshift(x)
    p = x.parent_id
  }
  return out
})
// with automatic subfolders a smart folder holds only what falls into one of them, as smart_has_group_value_cond in Rust says
const GROUPED = { rating: 'rating > 0 OR favorite = true OR explicit = true', tag: 'tag IS NOT EMPTY', ext: 'ext IS NOT EMPTY', 'year:created': 'created IS NOT EMPTY', 'month:created': 'created IS NOT EMPTY', 'year:modified': 'modified IS NOT EMPTY', 'month:modified': 'modified IS NOT EMPTY' }
const groupedOnly = (by) => (by?.startsWith('field:') ? `${fieldName(by.slice(6))} IS NOT EMPTY` : GROUPED[by] || '')
let vTimer = null
// one without rules finds what its subfolders find, which isn't counted here
const noRules = computed(() => !sf.value?.groups.length)
const sfQuery = computed(() => (!sf.value || noRules.value ? '' : groupsToQuery(sf.value.groups, S.sidebar.fields)))
// rows still to be filled in write no query, which is not the same as having none
const unfilled = computed(() => !noRules.value && !sfQuery.value.trim())
const sfCombined = computed(() => (noRules.value ? '' : [...sfParents.value.flatMap((x) => [x.query, groupedOnly(x.group_by)]), sfQuery.value, groupedOnly(sf.value.groupBy)].filter((q) => q?.trim()).map((q) => `(${q})`).join(' AND ')))
let valSeq = 0
watch([sfQuery, sfCombined], ([q, all]) => {
  clearTimeout(vTimer)
  const seq = ++valSeq
  vTimer = setTimeout(async () => {
    if (!all.trim()) {
      found.value = null
      sfError.value = null
      return
    }
    try {
      if (q.trim()) await countOf(q)
      if (seq !== valSeq) return
      const n = await countOf(all)
      if (seq !== valSeq) return
      found.value = n
      sfError.value = null
    } catch (e) {
      if (seq !== valSeq) return
      sfError.value = errorText(e)
      found.value = null
    }
  }, 250)
}, { immediate: true })
onBeforeUnmount(() => {
  valSeq++
  clearTimeout(vTimer)
})
// a second click while the first is on its way would make another folder
const saving = ref(false)
async function saveSmart() {
  const s = sf.value
  const q = sfQuery.value
  if (saving.value || !s?.name.trim() || unfilled.value || sfError.value) return
  const groupMin = s.groupBy ? (s.groupMin || 0) : 0
  saving.value = true
  try {
    if (s.id) await edit.smart('update', { id: s.id, name: s.name, query: q, groupBy: s.groupBy || '', groupMin })
    else await edit.smart('create', { name: s.name, query: q, parent: s.parent, groupBy: s.groupBy || '', groupMin })
  } finally {
    saving.value = false
  }
  S.dialogs.smart = null
  if (s.id && (S.scope.kind === 'smart' || S.scope.kind === 'smartBucket') && S.scope.id === s.id) requestSearch()
}
</script>

<template>
  <Dialog :visible="!!S.dialogs.smart" @update:visible="(v) => !v && (S.dialogs.smart = null)" :header="$t('filters.smart.title')" modal :style="{ width: 'min(54rem, 94vw)' }">
    <div v-if="sf" class="sf-body">
      <div class="sf-head-row">
        <div class="sf-field grow">
          <label class="sf-lbl">{{ $t('filters.smart.name') }}</label>
          <InputText v-model="sf.name" v-focus fluid />
        </div>
        <div class="sf-field gb-col">
          <label class="sf-lbl">{{ $t('filters.smart.groupBy') }}</label>
          <AppGroupedSelect v-model="sf.groupBy" :items="groupByItems" :groups="groupByGroups" :placeholder="$t('filters.smart.groupNone')" fluid />
        </div>
        <div v-if="sf.groupBy" class="sf-field min-col" v-tooltip.top="$t('filters.smart.groupMinTip')">
          <label class="sf-lbl">{{ $t('filters.smart.groupMin') }}</label>
          <InputNumber v-model="sf.groupMin" :min="1" :useGrouping="false" placeholder="1" fluid />
        </div>
      </div>

      <p v-if="!noRules" class="sf-hint">{{ sfParents.length ? $t('filters.smart.collectsWithin', { path: sfParents.map((x) => x.name).join(' › ') }) : $t('filters.smart.collects') }}</p>

      <SmartFolderDialogRules :groups="sf.groups" :emptyText="sf.groupBy ? $t('filters.smart.noRulesGrouped') : $t('filters.smart.noRules')" />

      <Message v-if="sfError" severity="error" :closable="false">{{ sfError }}</Message>
    </div>

    <template #footer>
      <div class="sf-foot">
        <div class="sf-foot-left">
          <Tag v-if="!sfError && found != null" severity="info" :value="$t('filters.smart.found', { count: found, n: found.toLocaleString() }, found)" />
        </div>
        <div class="sf-foot-right">
          <Button :label="$t('common.saveChanges')" @click="saveSmart" :disabled="saving || !!sfError || unfilled" />
          <Button :label="$t('common.cancel')" severity="secondary" @click="S.dialogs.smart = null" />
        </div>
      </div>
    </template>
  </Dialog>
</template>

<style scoped>
.sf-body { display: flex; flex-direction: column; gap: calc(0.84rem * var(--g)); }
.sf-head-row { display: flex; gap: calc(0.84rem * var(--g)); align-items: flex-end; }
.sf-field { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); min-width: 0; }
.sf-lbl { font-size: 0.82rem; font-weight: 500; color: var(--text-muted); }
.gb-col { width: round(16.1rem, 1px); flex: none; }
.min-col { width: round(6.5rem, 1px); flex: none; }
.sf-hint { margin: 0; font-size: 0.85rem; color: var(--text-muted); }
.sf-foot { display: flex; align-items: center; justify-content: space-between; gap: calc(0.7rem * var(--g)); width: 100%; }
.sf-foot-left { display: flex; align-items: center; }
.sf-foot-right { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); }
</style>
