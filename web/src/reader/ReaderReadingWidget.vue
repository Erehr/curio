<script setup>
import { computed, ref, watch } from 'vue'
import Select from 'openvue/select'
import InputGroup from 'openvue/inputgroup'
import InputGroupAddon from 'openvue/inputgroupaddon'
import Button from 'openvue/button'
import DatePicker from 'openvue/datepicker'
import AppIcon from '../shared/AppIcon.vue'
import AppMenu from '../shared/AppMenu.vue'
import { S } from '../app/state.js'
import { call } from '../platform/ipc.js'
import { asset, fieldValues } from '../library/itemSelectors.js'
import { addDate, dateFieldValue, parseDates, today } from './readstate.js'
import { t } from './readerText.js'

const STATES = ['unread', 'want', 'reading', 'finished', 'dropped']
const kept = ref({})
const editing = ref(null)
const draftDate = ref(null)
const maxDate = ref(new Date())
const dateMenu = ref()
const dateMenuIdx = ref(-1)

const fieldVal = (key) => {
  const f = S.sidebar.fields.find((x) => x.key === key)
  return f ? fieldValues.value[f.id] || [] : []
}
const state = computed(() => fieldVal('read_state')[0]?.text || 'unread')
const progress = computed(() => {
  const v = fieldVal('read_progress')[0]
  return v ? Number(v.num ?? v.text) || 0 : 0
})
const dates = computed(() => parseDates(fieldVal('read_date').map((v) => v.text || '')))
const stateOptions = computed(() => STATES.map((value) => ({ value, label: t(`reader.states.${value}`) })))

const isReading = computed(() => state.value === 'reading')
const whereText = computed(() => {
  if (!isReading.value) return ''
  const k = kept.value || {}
  if (typeof k.page === 'number' && k.pages) return t('reader.reading.pageOf', { page: (k.page + 1).toLocaleString(), pages: k.pages.toLocaleString() })
  if (k.chapter) return k.chapter
  return ''
})

let loadSeq = 0
async function loadKept() {
  const id = asset.value?.id
  if (!id) return (kept.value = {})
  const seq = ++loadSeq
  const v = await call('reader_state_get', { id }).catch(() => null)
  if (seq === loadSeq) kept.value = v || {}
}
watch(() => [asset.value?.id, S.detail], () => {
  editing.value = null
  loadKept()
}, { immediate: true })

const toIso = (d) => {
  if (!(d instanceof Date) || Number.isNaN(d.getTime())) return ''
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`
}
const fromIso = (iso) => {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso || '')
  return m ? new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3])) : null
}
const formatDay = (iso) => iso.replaceAll('-', '/')

async function setState(next) {
  const id = asset.value?.id
  if (!id || next === state.value) return
  if (next !== 'reading') {
    const { page, pages, cfi, fraction, chapter, ...rest } = kept.value || {}
    void page; void pages; void cfi; void fraction; void chapter
    if (kept.value && (page != null || cfi != null || fraction != null || chapter != null)) {
      await call('reader_state_set', { id, value: Object.keys(rest).length ? rest : null }).catch(() => {})
      kept.value = rest
    }
  }
  const fields = { read_state: next === 'unread' ? null : next }
  if (next === 'unread' || next === 'want') fields.read_progress = null
  else if (next === 'finished') {
    fields.read_progress = 100
    fields.read_date = dateFieldValue(addDate(dates.value, today()))
  }
  await call('item.update', { ids: [id], fields }).catch(() => {})
}

async function saveDates(next) {
  const id = asset.value?.id
  if (!id) return
  editing.value = null
  draftDate.value = null
  await call('item.update', { ids: [id], fields: { read_date: dateFieldValue(parseDates(next)) } }).catch(() => {})
}

function startAddDate() {
  maxDate.value = new Date()
  editing.value = { kind: 'add' }
  draftDate.value = new Date()
}

function startEditDate(i) {
  maxDate.value = new Date()
  editing.value = { kind: 'edit', index: i }
  draftDate.value = fromIso(dates.value[i])
}

const canCommit = computed(() => {
  const iso = toIso(draftDate.value)
  return !!iso && iso <= today()
})

function commitDate(d = draftDate.value) {
  const iso = toIso(d)
  if (!iso || iso > today() || !editing.value) return
  if (editing.value.kind === 'add') saveDates(addDate(dates.value, iso))
  else saveDates(dates.value.map((x, j) => (j === editing.value.index ? iso : x)))
}

function cancelDate() {
  editing.value = null
  draftDate.value = null
}

const dateMenuItems = computed(() => [
  { label: t('reader.reading.editDate'), icon: 'pencil', command: () => startEditDate(dateMenuIdx.value) },
  { label: t('reader.reading.removeDate'), icon: 'trash', command: () => saveDates(dates.value.filter((_, j) => j !== dateMenuIdx.value)) },
])

function openDateMenu(e, i) {
  dateMenuIdx.value = i
  dateMenu.value?.show(e)
}
</script>

<template>
  <div class="reading-w">
    <InputGroup>
      <Select :modelValue="state" :options="stateOptions" optionLabel="label" optionValue="value" size="small" class="status-sel" :aria-label="$t('reader.reading.status')" @update:modelValue="setState" />
      <InputGroupAddon>
        <Button text severity="secondary" size="small" v-tooltip.bottom="$t('reader.reading.addDate')" :aria-label="$t('reader.reading.addDate')" @click="startAddDate">
          <template #icon><AppIcon name="plus" :size="15" /></template>
        </Button>
      </InputGroupAddon>
    </InputGroup>

    <div v-if="isReading && progress > 0" class="prog-bar" v-tooltip.bottom="$t('reader.reading.readPct', { pct: progress })">
      <span class="prog-fill" :style="{ width: Math.min(100, progress) + '%' }" />
    </div>
    <div v-if="whereText" class="where ellipsis">{{ whereText }}</div>

    <div v-if="dates.length || editing" class="props dates">
      <template v-for="(d, i) in dates" :key="d">
        <InputGroup v-if="editing?.kind === 'edit' && editing.index === i" class="date-edit" @contextmenu.prevent @keydown.enter.prevent="commitDate()" @keydown.esc.prevent.stop="cancelDate">
          <DatePicker v-model="draftDate" :maxDate="maxDate" dateFormat="yy/mm/dd" size="small" :aria-label="$t('reader.reading.dateRead')" @date-select="commitDate" />
          <InputGroupAddon>
            <Button text severity="secondary" size="small" :disabled="!canCommit" v-tooltip.bottom="$t('common.save')" :aria-label="$t('common.save')" @click="commitDate()">
              <template #icon><AppIcon name="check" :size="14" /></template>
            </Button>
          </InputGroupAddon>
          <InputGroupAddon>
            <Button text severity="secondary" size="small" v-tooltip.bottom="$t('reader.reading.cancel')" :aria-label="$t('reader.reading.cancel')" @click="cancelDate">
              <template #icon><AppIcon name="x" :size="14" /></template>
            </Button>
          </InputGroupAddon>
        </InputGroup>
        <div v-else class="date-kv" @dblclick="startEditDate(i)" @contextmenu.prevent="openDateMenu($event, i)">
          <span>{{ i === 0 ? $t('reader.reading.dateRead') : '' }}</span>
          <span class="mono">{{ formatDay(d) }}</span>
        </div>
      </template>
      <InputGroup v-if="editing?.kind === 'add'" class="date-edit" @contextmenu.prevent @keydown.enter.prevent="commitDate()" @keydown.esc.prevent.stop="cancelDate">
        <DatePicker v-model="draftDate" :maxDate="maxDate" dateFormat="yy/mm/dd" size="small" :aria-label="$t('reader.reading.dateRead')" @date-select="commitDate" />
        <InputGroupAddon>
          <Button text severity="secondary" size="small" :disabled="!canCommit" v-tooltip.bottom="$t('common.save')" :aria-label="$t('common.save')" @click="commitDate()">
            <template #icon><AppIcon name="check" :size="14" /></template>
          </Button>
        </InputGroupAddon>
        <InputGroupAddon>
          <Button text severity="secondary" size="small" v-tooltip.bottom="$t('reader.reading.cancel')" :aria-label="$t('reader.reading.cancel')" @click="cancelDate">
            <template #icon><AppIcon name="x" :size="14" /></template>
          </Button>
        </InputGroupAddon>
      </InputGroup>
    </div>
    <AppMenu ref="dateMenu" :model="dateMenuItems" />
  </div>
</template>

<style scoped>
.reading-w { display: flex; flex-direction: column; gap: calc(0.56rem * var(--g)); }
.status-sel { flex: 1; min-width: 0; }
.prog-bar { height: 0.28rem; border-radius: calc(4px * var(--r)); background: color-mix(in srgb, var(--text) 12%, transparent); overflow: hidden; }
.prog-fill { display: block; height: 100%; background: var(--accent); border-radius: inherit; }
.where { margin-top: calc(-0.21rem * var(--g)); color: var(--text-muted); font-size: 0.92rem; }
.dates { display: flex; flex-direction: column; gap: calc(0.14rem * var(--g)); }
.date-kv { display: flex; justify-content: space-between; align-items: center; gap: calc(0.84rem * var(--g)); min-height: round(2.1rem * var(--row), 1px); line-height: 1.3; font-size: 1rem; cursor: default; }
.date-kv > span:first-child { flex: none; color: var(--text); white-space: nowrap; }
.date-kv > .mono { flex: 0 1 auto; min-width: 0; text-align: right; color: var(--text-muted); font-size: 0.92rem; white-space: nowrap; }
.date-kv:hover > .mono { color: var(--text); }
.date-edit { margin-top: calc(0.14rem * var(--g)); }
</style>
