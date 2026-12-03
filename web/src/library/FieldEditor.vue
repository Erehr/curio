<script setup>
import { computed, ref, watch } from 'vue'
import Select from 'openvue/select'
import ToggleSwitch from 'openvue/toggleswitch'
import InputText from 'openvue/inputtext'
import InputGroup from 'openvue/inputgroup'
import InputGroupAddon from 'openvue/inputgroupaddon'
import Textarea from 'openvue/textarea'
import { S } from '../app/state.js'
import { edit } from './edits.js'
import { toast } from '../app/notify.js'
import { call } from '../platform/ipc.js'
import { filterByField } from './navigation.js'
import { fieldFitsAsset, groupFields, indexedFields } from '../filters/query.js'
import AppIcon from '../shared/AppIcon.vue'
import AppChip from '../shared/AppChip.vue'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import { t } from '../shared/i18n.js'

// Type-aware editor for one custom field (or, with `batch`, a picker that sets any field
// on many items). Values are validated by the core (types, options, min/max, patterns).
// `readonly`: values a plugin reads from the file or read-only custom fields, shown as Properties-style rows; `suffixes` adds something in brackets to each (a LoRA's strength).
const props = defineProps({ field: Object, values: { type: Array, default: () => [] }, ids: Array, batch: Boolean, readonly: Boolean, noLabel: Boolean, suffixes: Array })
const chosenKey = ref(null)
const f = computed(() => (props.batch ? S.sidebar.fields.find((x) => x.key === chosenKey.value) : props.field))
const KNOWN_TYPES = new Set(['text', 'integer', 'float', 'boolean', 'date', 'datetime', 'single_select', 'multi_select', 'json', 'url', 'file_ref'])
const unknownType = computed(() => f.value && !KNOWN_TYPES.has(f.value.type))
// a scoped field is offered only when every selected file matches its kinds/extensions
const batchFields = computed(() => {
  if (!props.batch || S.itemsVer < 0) return []
  const items = (props.ids || []).map((id) => S.items.get(id)).filter(Boolean)
  return indexedFields().filter((x) => KNOWN_TYPES.has(x.type) && items.every((it) => fieldFitsAsset(x, it)))
})
const batchGroups = computed(() => groupFields(batchFields.value))
watch(batchFields, (list) => {
  if (chosenKey.value && !list.some((x) => x.key === chosenKey.value)) chosenKey.value = null
})

function display(field, vals) {
  if (!field) return ''
  return vals
    .map((v) => {
      switch (field.type) {
        case 'boolean': return v.num ? 'true' : 'false'
        case 'integer': return v.num != null ? String(Math.round(v.num)) : ''
        case 'float': return v.num != null ? String(+v.num.toFixed(6)) : ''
        case 'date': case 'datetime': return v.text || (v.num ? new Date(v.num).toISOString().slice(0, 10) : '')
        default: return v.text ?? (v.num != null ? String(v.num) : '')
      }
    })
    .join(', ')
}
const current = computed(() => display(f.value, props.batch ? [] : props.values))
// a read-only box starts as tall as its text, up to four lines (about this many characters to a line in a sidebar)
const RO_LINE_CHARS = 40
const roRows = computed(() => Math.min(4, Math.max(1, String(current.value || '').split('\n').reduce((n, l) => n + Math.max(1, Math.ceil(l.length / RO_LINE_CHARS)), 0))))
const text = ref('')
watch(current, (c) => (text.value = c), { immediate: true })
const block = computed(() => f.value && (f.value.widget === 'block' || f.value.widget === 'code' || f.value.type === 'json' || (!(props.readonly && (props.values.length > 1 || props.suffixes?.length)) && current.value.length > 48)))
const multi = computed(() => f.value?.type === 'multi_select')
const chips = computed(() => (props.batch ? [] : props.values.map((v) => v.text).filter(Boolean)))
const newChip = ref('')

function commit(value) {
  if (!f.value) return
  edit.field(props.ids, f.value.key, value === '' ? null : value)
}
function save() {
  if (text.value === current.value) return
  if (['integer', 'float'].includes(f.value.type) && text.value.includes(',')) commit(text.value.split(',').map((x) => x.trim()))
  else commit(text.value)
}
function addChip() {
  const parts = newChip.value.split(',').map((x) => x.trim()).filter(Boolean)
  newChip.value = ''
  if (parts.length) commit([...chips.value, ...parts])
}
// the selected words when there are some, else the start of the text
function find(e) {
  const box = e.currentTarget.closest('.fe')?.querySelector('textarea')
  const picked = box ? box.value.slice(box.selectionStart, box.selectionEnd).trim() : ''
  filterByField(f.value.key, picked || current.value.slice(0, 60).trim(), e.ctrlKey || e.metaKey)
}
const copy = (s = current.value) => {
  navigator.clipboard?.writeText(s)
  toast(t('inspector.copied'), 'info', 750)
}
const openUrl = (u) => u && call('open_url', { url: u })
// one row per value, each found by itself
const roRows2 = computed(() => props.values.map((v, i) => {
  const shown = display(f.value, [v])
  const value = ['integer', 'float', 'boolean'].includes(f.value?.type) ? v.num : v.text
  const s = props.suffixes?.[i]
  return { value, label: s ? shown + ' (' + s + ')' : shown, copy: shown }
}).filter((r) => r.label))
const rowLabel = computed(() => f.value?.label)
// a value set by hand on a field readers fill; clearing it takes the file's value again
// switched off: read from the file just now, so it can't be filtered by or edited
const off = computed(() => f.value?.indexed === false)
const byHand = computed(() => !props.batch && props.ids?.length === 1 && f.value?.readers?.length && S.detail?.asset?.id === props.ids[0] && (S.detail.overridden || []).includes(f.value.id))
const labelMode = computed(() => (props.noLabel ? 'hidden' : ['hidden', 'inline', 'above'].includes(f.value?.label_style) ? f.value.label_style : 'hidden'))
const typeHint = computed(() => ({ date: 'YYYY-MM-DD', datetime: 'YYYY-MM-DD HH:MM', integer: t('inspector.field.number'), float: t('inspector.field.number'), url: 'https://example.com', file_ref: t('inspector.field.path') })[f.value?.type] || '')
const hint = computed(() => (labelMode.value === 'hidden' ? f.value?.label || typeHint.value : typeHint.value))
// for whoever writes queries and plugins: the field's key, type and owner
const fieldTip = (x) => [x.label, x.key, x.type, x.owner].filter(Boolean).join(' · ') + (typeHint.value && labelMode.value === 'hidden' ? ` (${typeHint.value})` : '') + (x.description ? '\n' + x.description : '')
const showAbove = computed(() => !props.noLabel && (labelMode.value === 'above' || (labelMode.value === 'inline' && (block.value || multi.value))))
const showLabelRow = computed(() => showAbove.value || byHand.value || (block.value && !props.batch && current.value))
const inlineAddon = computed(() => !props.noLabel && labelMode.value === 'inline' && !block.value && !multi.value)
</script>

<template>
  <div class="fe" :class="{ 'ro-long': readonly && block }">
    <AppGroupedSelect v-if="batch" v-model="chosenKey" :groups="batchGroups" :placeholder="$t('inspector.field.choose')" fluid />
    <!-- read-only: a long value in a box with find and copy, a short one as a row like Properties -->
    <template v-if="f && (readonly || off || unknownType)">
      <template v-if="block">
        <div class="lab row block ro">
          <span class="name ellipsis">{{ f.label }}</span>
          <button v-if="byHand" class="icon-btn mini" v-tooltip="$t('inspector.field.restoreTip')" :aria-label="$t('inspector.field.restore')" @click="commit(null)"><AppIcon name="pencil-check" :size="13" /></button>
          <button v-if="f.type === 'url' && current" class="icon-btn mini" v-tooltip.bottom="$t('inspector.openUrl')" :aria-label="$t('inspector.openUrl')" @click="openUrl(current)"><AppIcon name="external-link" :size="13" /></button>
          <button v-if="!off" class="icon-btn mini" v-tooltip="$t('inspector.field.find')" @click="find"><AppIcon name="search" :size="13" /></button>
          <button class="icon-btn mini" v-tooltip="$t('inspector.field.copy')" @click="copy()"><AppIcon name="copy" :size="13" /></button>
        </div>
        <textarea class="ro-block" :class="{ mono: f.type === 'json' || f.widget === 'code' }" :value="current" :rows="roRows" readonly spellcheck="false" />
      </template>
      <template v-else><div v-for="(r, i) in roRows2" :key="i" class="ro-row" :class="{ off }" v-tooltip="off ? { value: $t('inspector.field.notIndexed'), showDelay: 800 } : undefined" @click="!off && filterByField(f.key, r.value, $event.ctrlKey || $event.metaKey)" @contextmenu.prevent="copy(r.copy)">
        <span class="ro-name">{{ rowLabel }}</span><span class="ro-val" :title="r.label">{{ r.label }}</span>
        <button v-if="f.type === 'url'" class="icon-btn mini" v-tooltip.bottom="$t('inspector.openUrl')" :aria-label="$t('inspector.openUrl')" @click.stop="openUrl(r.copy)"><AppIcon name="external-link" :size="13" /></button>
        <button v-if="byHand && i === 0" class="icon-btn mini" v-tooltip="$t('inspector.field.restoreTip')" :aria-label="$t('inspector.field.restore')" @click.stop="commit(null)"><AppIcon name="pencil-check" :size="13" /></button>
      </div></template>
    </template>
    <template v-else-if="f">
      <div v-if="f.type === 'boolean'" class="lab row toggle-row">
        <span class="name ellipsis" v-tooltip.bottom="{ value: fieldTip(f), showDelay: 500 }">{{ f.label }}</span>
        <button v-if="byHand" class="icon-btn mini" v-tooltip="$t('inspector.field.restoreTip')" :aria-label="$t('inspector.field.restore')" @click="commit(null)"><AppIcon name="pencil-check" :size="13" /></button>
        <ToggleSwitch :modelValue="!!values[0]?.num" @update:modelValue="(b) => commit(b)" />
      </div>
      <template v-else>
        <div v-if="showLabelRow" class="lab row stacked">
          <span v-if="showAbove" class="name ellipsis" v-tooltip.bottom="{ value: fieldTip(f), showDelay: 500 }">{{ f.label }}</span>
          <span v-else class="grow" />
          <button v-if="byHand" class="icon-btn mini" v-tooltip="$t('inspector.field.restoreTip')" :aria-label="$t('inspector.field.restore')" @click="commit(null)"><AppIcon name="pencil-check" :size="13" /></button>
          <template v-if="block && !batch && current">
            <button class="icon-btn mini" v-tooltip="$t('inspector.field.find')" @click="find"><AppIcon name="search" :size="13" /></button>
            <button class="icon-btn mini" v-tooltip="$t('inspector.field.copy')" @click="copy()"><AppIcon name="copy" :size="13" /></button>
          </template>
        </div>
        <Textarea v-if="block" v-model="text" class="field" :class="{ mono: f.type === 'json' || f.widget === 'code' }" :spellcheck="f.type !== 'json' && f.widget !== 'code'" :rows="f.type === 'json' ? 5 : 3" :placeholder="hint" v-tooltip.bottom="showAbove ? undefined : { value: fieldTip(f), showDelay: 700 }" @blur="save" />
        <div v-else-if="multi" class="chips">
          <AppChip v-for="(c, i) in chips" :key="i + ':' + c" :label="c" removable @remove="commit(chips.filter((_, j) => j !== i))" />
          <InputText v-model="newChip" class="field small" :placeholder="showAbove ? $t('inspector.field.add') : f.label" v-tooltip.bottom="showAbove ? undefined : { value: fieldTip(f), showDelay: 700 }" @keydown.enter="addChip" @blur="addChip" />
        </div>
        <InputGroup v-else-if="inlineAddon || f.type === 'url'">
          <InputGroupAddon v-if="inlineAddon" class="fe-addon" v-tooltip.bottom="{ value: fieldTip(f), showDelay: 500 }"><span class="ellipsis">{{ f.label }}</span></InputGroupAddon>
          <Select v-if="f.type === 'single_select' && f.options.length" :modelValue="current || null" :options="f.options" :placeholder="hint" showClear class="field full" @update:modelValue="(v) => commit(v || null)" />
          <InputText v-else v-model="text" class="field" :placeholder="hint" v-tooltip.bottom="inlineAddon || showAbove ? undefined : { value: fieldTip(f), showDelay: 700 }" @blur="save" @keydown.enter="$event.target.blur()" />
          <InputGroupAddon v-if="f.type === 'url' && current"><button class="addon-btn" v-tooltip.bottom="$t('inspector.openUrl')" :aria-label="$t('inspector.openUrl')" @click="openUrl(current)"><AppIcon name="external-link" :size="16" /></button></InputGroupAddon>
        </InputGroup>
        <Select v-else-if="f.type === 'single_select' && f.options.length" :modelValue="current || null" :options="f.options" :placeholder="hint" showClear class="field full" v-tooltip.bottom="showAbove ? undefined : { value: fieldTip(f), showDelay: 700 }" @update:modelValue="(v) => commit(v || null)" />
        <InputText v-else v-model="text" class="field full" :placeholder="hint" v-tooltip.bottom="showAbove ? undefined : { value: fieldTip(f), showDelay: 700 }" @blur="save" @keydown.enter="$event.target.blur()" />
      </template>
      <button v-if="batch" class="clear" @click="commit(null)">{{ $t('inspector.field.clearAll') }}</button>
    </template>
  </div>
</template>

<style scoped>
.fe { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); }
.fe.ro-long { margin-bottom: calc(0.56rem * var(--g)); }
.lab { gap: calc(0.42rem * var(--g)); }
.lab.stacked { min-height: round(1.26rem, 1px); }
.lab.stacked .name { flex: 1; min-width: 0; color: var(--text-muted); font-size: 0.85rem; }
.lab.toggle-row { min-height: round(2.1rem * var(--row), 1px); justify-content: space-between; }
.lab.toggle-row .name { flex: 1; min-width: 0; color: var(--text); font-size: 1rem; }
.lab.block { min-height: round(2.1rem, 1px); }
.lab.block .name { flex: 1; }
.fe-addon { font-size: 0.85rem; color: var(--text-muted); max-width: round(7.5rem, 1px); padding-inline: calc(0.56rem * var(--g)); }
.full { width: 100%; }
.field { min-height: round(2.38rem, 1px); }
.ro-row { display: flex; justify-content: space-between; align-items: center; gap: calc(1.12rem * var(--g)); min-height: round(2.1rem * var(--row), 1px); margin: 0 calc(-0.42rem * var(--g)); padding: 0 calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); line-height: 1.3; font-size: 1rem; cursor: pointer; }
/* read-only values look as Properties' rows do: the name in the text's colour, the value muted in the fixed-width font */
.ro-name { flex: none; color: var(--text); white-space: nowrap; }
.ro-val { flex: 1; min-width: 0; text-align: right; color: var(--text-muted); font-family: var(--mono-font); font-size: 0.92rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.lab.ro .name { color: var(--text); font-size: 1rem; }
.ro-row:not(.off):hover { background: var(--hover); }
.ro-row.off { cursor: default; }
/* dragging its corner shows more */
.ro-block { display: block; width: 100%; box-sizing: border-box; resize: vertical; background: var(--input); border: 1px solid var(--input-border); border-radius: calc(6px * var(--r)); padding: calc(0.49rem * var(--g)) calc(0.7rem * var(--g)); color: var(--text); font: inherit; font-size: 0.92rem; line-height: 1.4; white-space: pre-wrap; word-break: break-word; overflow-y: auto; outline: none; cursor: text; }
.ro-block:focus { border-color: var(--accent); }
.ro-block.mono { font-family: var(--mono-font); font-size: 0.85rem; }
.val { flex: 1; min-width: 0; padding: calc(0.28rem * var(--g)) calc(0.56rem * var(--g)); }
.icon-btn.mini { min-width: round(1.54rem, 1px); height: round(1.54rem, 1px); }
textarea.field { font-size: 0.92rem; }
textarea.mono { font-family: var(--mono-font); font-size: 0.85rem; }
.chips { display: flex; flex-wrap: wrap; gap: calc(0.28rem * var(--g)); align-items: center; }
.field.small { width: round(6.29rem, 1px); padding: calc(0.21rem * var(--g)) calc(0.42rem * var(--g)); }
.clear { align-self: flex-start; border: 0; background: transparent; color: var(--text-faint); font: inherit; font-size: 0.85rem; cursor: pointer; padding: 0; }
.clear:hover { color: var(--danger); }
</style>
