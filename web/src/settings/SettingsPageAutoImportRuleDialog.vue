<script setup>
import { computed, ref, watch } from 'vue'
import Dialog from 'openvue/dialog'
import Select from 'openvue/select'
import InputGroup from 'openvue/inputgroup'
import InputNumber from 'openvue/inputnumber'
import InputText from 'openvue/inputtext'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import { S } from '../app/state.js'
import { openPicker, tagTint } from '../tags/tags.js'
import AppIcon from '../shared/AppIcon.vue'
import AppChip from '../shared/AppChip.vue'
import { t } from '../shared/i18n.js'

const props = defineProps({ model: { type: Object, default: null } })
const emit = defineEmits(['save', 'close'])

const FIELDS = [['name', 'text'], ['filename', 'text'], ['ext', 'text'], ['relpath', 'text'], ['fullpath', 'text'], ['size', 'num'], ['width', 'num'], ['height', 'num'], ['ageDays', 'num']]
const TEXT_OPS = [['contains'], ['notcontains'], ['is'], ['isnot'], ['startswith'], ['endswith'], ['regex'], ['notregex']]
const NUM_OPS = [['gt'], ['gte'], ['lt'], ['lte'], ['eq']]
const STARS = [[0], [1, '★'], [2, '★★'], [3, '★★★'], [4, '★★★★'], [5, '★★★★★']]
const ACTION_KEYS = ['folder', 'tags', 'rating', 'note']

const MATCHING = computed(() => ['all', 'any'].map((v) => ({ v, l: t(`settings.autoImport.rule.matching.${v}`) })))
const sizeUnits = computed(() => ['KB', 'MB', 'GB'].map((value) => ({ value, label: t(`filters.units.${value}`) })))
const fieldName = (o) => t(`settings.autoImport.fields.${o[0]}`)
const opName = (o) => t(`settings.autoImport.ops.${o[0]}`)
const starsName = (o) => o[1] ?? t('settings.autoImport.rule.noRating')
const actionLabel = (k) => t(`settings.autoImport.rule.actions.${k}`)
const fieldType = (id) => FIELDS.find((f) => f[0] === id)?.[1] || 'text'
const opsFor = (id) => (fieldType(id) === 'text' ? TEXT_OPS : NUM_OPS)
const folderById = (id) => S.sidebar.folders.find((f) => f.id === id)

function parseSizeValue(raw) {
  const s = String(raw || '').trim()
  if (!s) return { num: null, unit: 'MB' }
  const m = s.match(/^(\d+(?:\.\d+)?)\s*(b|kb?|mb?|gb?)?$/i)
  if (!m) return { num: null, unit: 'MB' }
  const n = Number(m[1])
  if (!Number.isFinite(n)) return { num: null, unit: 'MB' }
  const u = (m[2] || '').toLowerCase()
  if (u === 'k' || u === 'kb') return { num: n, unit: 'KB' }
  if (u === 'm' || u === 'mb') return { num: n, unit: 'MB' }
  if (u === 'g' || u === 'gb') return { num: n, unit: 'GB' }
  if (n >= 1073741824) return { num: +(n / 1073741824).toFixed(2), unit: 'GB' }
  if (n >= 1048576) return { num: +(n / 1048576).toFixed(2), unit: 'MB' }
  return { num: +(n / 1024).toFixed(2), unit: 'KB' }
}

function hydrateCondition(c) {
  const out = { ...c, value: c.value ?? '' }
  if (out.field === 'size') {
    const p = parseSizeValue(out.value)
    out._sizeNum = p.num
    out._sizeUnit = p.unit
    out._num = null
  } else if (fieldType(out.field) === 'num') {
    const n = out.value === '' ? null : Number(out.value)
    out._num = n != null && Number.isFinite(n) ? n : null
    out._sizeNum = null
    out._sizeUnit = 'MB'
  } else {
    out._num = null
    out._sizeNum = null
    out._sizeUnit = 'MB'
  }
  return out
}

function setSizeNum(c, v) {
  c._sizeNum = v ?? null
  c.value = c._sizeNum == null ? '' : `${c._sizeNum}${c._sizeUnit}`
}
function setSizeUnit(c, u) {
  c._sizeUnit = u
  c.value = c._sizeNum == null ? '' : `${c._sizeNum}${c._sizeUnit}`
}
function setNum(c, v) {
  c._num = v ?? null
  c.value = c._num == null ? '' : String(c._num)
}

const draft = ref(null)
const actionKeys = ref([])

watch(() => props.model, (m) => {
  if (!m) {
    draft.value = null
    actionKeys.value = []
    return
  }
  const r = JSON.parse(JSON.stringify(m.rule))
  r.tags ||= []
  r.conditions = (r.conditions?.length ? r.conditions : [{ field: 'name', op: 'contains', value: '' }]).map(hydrateCondition)
  draft.value = r
  const keys = []
  if (r.folder != null) keys.push('folder')
  if (r.tags.length) keys.push('tags')
  if (r.rating > 0) keys.push('rating')
  if (r.note) keys.push('note')
  actionKeys.value = keys
}, { immediate: true })

function fieldChanged(c) {
  const ops = opsFor(c.field)
  if (!ops.some((o) => o[0] === c.op)) c.op = ops[0][0]
  if (c.field === 'size') {
    const p = parseSizeValue(c.value)
    c._sizeNum = p.num
    c._sizeUnit = p.unit
    c.value = p.num == null ? '' : `${p.num}${p.unit}`
  } else if (fieldType(c.field) === 'num') {
    const n = c.value === '' ? null : Number(c.value)
    c._num = n != null && Number.isFinite(n) ? n : null
    c.value = c._num == null ? '' : String(c._num)
  } else {
    c._num = null
    c._sizeNum = null
  }
}
function regexBad(c) {
  if (c.op !== 'regex' && c.op !== 'notregex') return false
  const m = c.value.match(/^\/(.*)\/([a-z]*)$/)
  try {
    new RegExp(m ? m[1] : c.value)
    return false
  } catch {
    return true
  }
}
const hasBadRegex = computed(() => !!draft.value?.conditions.some(regexBad))

function resetAction(k) {
  if (!draft.value) return
  if (k === 'folder') draft.value.folder = null
  else if (k === 'tags') draft.value.tags = []
  else if (k === 'rating') draft.value.rating = 0
  else if (k === 'note') draft.value.note = ''
}
const unusedActions = computed(() => ACTION_KEYS.filter((k) => !actionKeys.value.includes(k)))
const availableActions = (cur) => ACTION_KEYS.filter((k) => k === cur || !actionKeys.value.includes(k)).map((v) => ({ v, l: actionLabel(v) }))
function addAction(afterIdx = null) {
  const next = unusedActions.value[0]
  if (!next) return
  if (afterIdx == null) actionKeys.value.push(next)
  else actionKeys.value.splice(afterIdx + 1, 0, next)
}
function removeAction(idx) {
  const [k] = actionKeys.value.splice(idx, 1)
  resetAction(k)
}
function changeAction(idx, nextKey) {
  const prev = actionKeys.value[idx]
  if (prev === nextKey) return
  resetAction(prev)
  actionKeys.value[idx] = nextKey
}
function chooseFolder(e) {
  openPicker('folders', e, { ids: [], canCreate: true, onPick: (r) => (draft.value.folder = r.id) })
}
function chooseTags(e) {
  draft.value.tags ||= []
  openPicker('tags', e, {
    value: [...draft.value.tags],
    canCreate: true,
    onToggle: (name) => {
      const i = draft.value.tags.indexOf(name)
      if (i >= 0) draft.value.tags.splice(i, 1)
      else draft.value.tags.push(name)
    },
  })
}
function save() {
  if (!draft.value || hasBadRegex.value) return
  const out = JSON.parse(JSON.stringify(draft.value))
  out.conditions = out.conditions.map(({ _sizeNum, _sizeUnit, _num, ...c }) => c)
  emit('save', out)
}
</script>

<template>
  <Dialog :visible="!!model" modal :header="model?.index >= 0 ? $t('settings.autoImport.rule.editTitle') : $t('settings.autoImport.rule.createTitle')" :style="{ width: 'min(44rem, 94vw)' }" @update:visible="(v) => !v && emit('close')">
    <div v-if="draft" class="rd">
      <div class="s-field">
        <label class="s-field-label">{{ $t('settings.autoImport.rule.nameLabel') }}</label>
        <InputText v-model="draft.name" :placeholder="$t('settings.autoImport.rule.name')" class="full" />
      </div>

      <div class="rd-block">
        <div class="rd-block-head">
          <i18n-t keypath="settings.autoImport.rule.when" tag="div" class="rd-match"><template #choice><Select v-model="draft.matching" :options="MATCHING" optionLabel="l" optionValue="v" class="match-sel" /></template></i18n-t>
        </div>
        <div class="rd-rows">
          <div v-for="(c, k) in draft.conditions" :key="k" class="rd-row">
            <Select v-model="c.field" :options="FIELDS" :optionLabel="fieldName" :optionValue="(o) => o[0]" class="col-field" @change="fieldChanged(c)" />
            <Select v-model="c.op" :options="opsFor(c.field)" :optionLabel="opName" :optionValue="(o) => o[0]" class="col-op" />
            <InputGroup v-if="c.field === 'size'" class="grow size-unit-group">
              <InputNumber :model-value="c._sizeNum" :min="0" :max-fraction-digits="2" :use-grouping="false" :aria-label="$t('settings.autoImport.fields.size')" @input="(e) => setSizeNum(c, e.value)" @update:model-value="(v) => setSizeNum(c, v)" />
              <Select :model-value="c._sizeUnit" :options="sizeUnits" option-label="label" option-value="value" class="unit-select" :aria-label="$t('settings.autoImport.rule.sizeUnit')" @update:model-value="(u) => setSizeUnit(c, u)" />
            </InputGroup>
            <InputNumber v-else-if="fieldType(c.field) === 'num'" :model-value="c._num" :min="0" :max-fraction-digits="c.field === 'ageDays' ? 2 : 0" :use-grouping="false" class="grow num-val" :aria-label="fieldName([c.field])" @input="(e) => setNum(c, e.value)" @update:model-value="(v) => setNum(c, v)" />
            <InputText v-else v-model="c.value" class="grow" :invalid="regexBad(c)" />
            <Button severity="secondary" size="small" class="step-btn" :disabled="draft.conditions.length < 2" :aria-label="$t('settings.autoImport.rule.removeCondition')" @click="draft.conditions.splice(k, 1)"><template #icon><AppIcon name="minus" :size="15" /></template></Button>
            <Button severity="secondary" size="small" class="step-btn" :aria-label="$t('settings.autoImport.rule.addCondition')" @click="draft.conditions.splice(k + 1, 0, hydrateCondition({ field: c.field, op: c.op, value: '' }))"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
          </div>
        </div>
      </div>

      <div class="rd-block">
        <div class="rd-block-head">
          <span class="rd-head-title">{{ $t('settings.autoImport.rule.then') }}</span>
          <label class="opt"><Checkbox v-model="draft.skip" binary /> {{ $t('settings.autoImport.rule.skip') }}</label>
        </div>
        <div v-if="!draft.skip" class="rd-rows">
          <div v-for="(ak, idx) in actionKeys" :key="ak" class="rd-row">
            <Select :modelValue="ak" :options="availableActions(ak)" optionLabel="l" optionValue="v" class="col-action" @update:modelValue="(v) => changeAction(idx, v)" />
            <div class="grow act-val">
              <div v-if="ak === 'folder'" class="pickbox" tabindex="0" role="button" @click="chooseFolder($event)" @keydown.enter.space.prevent="chooseFolder($event)">
                <AppChip v-if="draft.folder" :label="folderById(draft.folder)?.name || '?'" removable @click.stop @remove="draft.folder = null" />
                <span v-else class="faint">{{ $t('settings.autoImport.rule.unchanged') }}</span>
              </div>
              <div v-else-if="ak === 'tags'" class="pickbox" tabindex="0" role="button" @click="chooseTags($event)" @keydown.enter.space.prevent="chooseTags($event)">
                <AppChip v-for="tag in draft.tags" :key="tag" :label="tag" :style="tagTint(tag)" removable @click.stop @remove="draft.tags.splice(draft.tags.indexOf(tag), 1)" />
                <span v-if="!draft.tags?.length" class="faint">{{ $t('actions.dialog.chooseTags') }}</span>
              </div>
              <Select v-else-if="ak === 'rating'" v-model="draft.rating" :options="STARS" :optionLabel="starsName" :optionValue="(o) => o[0]" class="full" />
              <InputText v-else-if="ak === 'note'" v-model="draft.note" :placeholder="$t('settings.autoImport.rule.note')" class="full" />
            </div>
            <Button severity="secondary" size="small" class="step-btn" :aria-label="$t('settings.autoImport.rule.removeAction')" @click="removeAction(idx)"><template #icon><AppIcon name="minus" :size="15" /></template></Button>
            <Button severity="secondary" size="small" class="step-btn" :disabled="!unusedActions.length" :aria-label="$t('settings.autoImport.rule.addAction')" @click="addAction(idx)"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
          </div>
          <div v-if="!actionKeys.length" class="rd-empty">
            <span class="s-desc">{{ $t('settings.autoImport.rule.noActions') }}</span>
            <Button :label="$t('settings.autoImport.rule.addAction')" severity="secondary" size="small" @click="addAction()"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
          </div>
        </div>
      </div>

      <label class="opt"><Checkbox v-model="draft.stop" binary /> {{ $t('settings.autoImport.rule.stop') }}</label>
    </div>

    <template #footer>
      <Button :label="$t('settings.autoImport.rule.save')" :disabled="hasBadRegex" @click="save" />
      <Button :label="$t('common.cancel')" severity="secondary" @click="emit('close')" />
    </template>
  </Dialog>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.rd { display: flex; flex-direction: column; gap: calc(0.91rem * var(--g)); }
.full { width: 100%; }
.rd-block { background: var(--surface-2); border-radius: calc(8px * var(--r)); overflow: hidden; }
.rd-block-head { display: flex; align-items: center; justify-content: space-between; gap: calc(0.56rem * var(--g)); padding: calc(0.56rem * var(--g)) calc(0.84rem * var(--g)); background: var(--surface-3); }
.rd-head-title { font-weight: 500; font-size: 0.92rem; }
.rd-match { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); font-size: 0.92rem; }
.match-sel { width: round(5.2rem, 1px); }
.rd-rows { display: flex; flex-direction: column; gap: calc(0.49rem * var(--g)); padding: calc(0.77rem * var(--g)) calc(0.84rem * var(--g)); }
.rd-row { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); }
.col-field { width: round(10.5rem, 1px); flex: none; }
.col-op { width: round(9.4rem, 1px); flex: none; }
.col-action { width: round(10.5rem, 1px); flex: none; }
.size-unit-group { min-width: 0; }
.size-unit-group :deep(.p-inputnumber-input), .num-val :deep(.p-inputnumber-input) { width: 100%; min-width: 0; }
.size-unit-group .unit-select { flex: none; min-width: round(5.8rem, 1px); width: auto; }
.act-val { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); min-width: 0; }
.pickbox { flex: 1; min-width: 0; display: flex; flex-wrap: wrap; align-items: center; gap: calc(0.35rem * var(--g)); min-height: var(--control-h); padding: 0.14rem calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); background: var(--input); border: 1px solid var(--input-border); cursor: pointer; }
.pickbox:focus { border-color: var(--accent); outline: 0; }
.step-btn { width: var(--control-h); min-width: var(--control-h); height: var(--control-h); padding: 0; flex: none; }
.rd-empty { display: flex; align-items: center; justify-content: space-between; gap: calc(0.56rem * var(--g)); }
</style>
