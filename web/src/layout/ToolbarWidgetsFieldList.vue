<script setup>
import { computed, ref, watch } from 'vue'
import Popover from 'openvue/popover'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { L } from './arrangement.js'
import { saveUi } from '../app/preferences.js'
import { allColumns, cardColumns } from '../display/listColumns.js'
import { fieldOwners, ownerName, ownerIcon } from '../filters/query.js'
import { beginDrag, finalIndex } from '../app/dragDrop.js'
import { rem } from '../shared/rem.js'
import AppIcon from '../shared/AppIcon.vue'
import AppGroupedList from '../shared/AppGroupedList.vue'

// The Layout popover's field toggles: card captions in tile views, columns in List view.
// Rows stay in place when switched off until the popover closes; dragging sets their display order.
const props = defineProps({ mode: { type: String, required: true } })
const emit = defineEmits(['picker-open'])
const lay = computed(() => L())
const pickPop = ref()
const pickList = ref()
const pickMaxH = ref(null)

function openPicker(e) {
  // cap the list to the room on its opening side so expanding groups while searching never flips the popover
  const r = e.currentTarget.getBoundingClientRect()
  const below = window.innerHeight - r.bottom - 12
  const above = r.top - 12
  const room = below >= 220 ? below : Math.max(below, above)
  pickMaxH.value = Math.max(140, Math.floor(Math.min(room, window.innerHeight * 0.7) - rem(5)))
  pickPop.value.toggle(e)
}
function onPickHide() {
  setTimeout(() => emit('picker-open', false), 0)
}

const every = computed(() => (props.mode === 'list' ? allColumns(S.sidebar.fields, S.contrib.columns) : cardColumns(S.sidebar.fields, S.contrib.columns)))
const byId = computed(() => new Map(every.value.map((c) => [c.id, c])))
const activeList = computed(() => (props.mode === 'list' ? (lay.value.listCols || []).map((c) => c.id) : lay.value.cardFields || []).filter((id) => byId.value.has(id)))
const activeSet = computed(() => new Set(activeList.value))
const isOn = (id) => activeSet.value.has(id)
const isLocked = (id) => props.mode === 'list' && activeList.value.length <= 1 && isOn(id)

const sessionOrder = ref([...activeList.value])
watch(() => props.mode, () => { sessionOrder.value = [...activeList.value] })
watch(activeList, (ids) => {
  const seen = new Set(sessionOrder.value)
  for (const id of ids) if (!seen.has(id)) sessionOrder.value.push(id)
})

const rows = computed(() => {
  const out = []
  const seen = new Set()
  for (const id of sessionOrder.value) {
    const c = byId.value.get(id)
    if (!c || seen.has(id)) continue
    out.push({ ...c, locked: isLocked(id) })
    seen.add(id)
  }
  return out
})

const mainItems = computed(() => every.value.filter((c) => !c.field))
const customGroups = computed(() => {
  const m = new Map()
  for (const c of every.value) {
    if (!c.field) continue
    for (const owner of fieldOwners(c.field)) {
      if (!m.has(owner)) m.set(owner, { id: owner, label: ownerName(owner), icon: ownerIcon(owner), items: [] })
      m.get(owner).items.push(c)
    }
  }
  return [...m.values()]
})

function insertAtSessionPos(list, id, makeEntry) {
  const idx = sessionOrder.value.indexOf(id)
  const after = idx >= 0 ? new Set(sessionOrder.value.slice(idx + 1)) : null
  const at = after ? list.findIndex((x) => after.has(typeof x === 'string' ? x : x.id)) : -1
  list.splice(at >= 0 ? at : list.length, 0, makeEntry())
}

function toggle(id, removeIfOff = false) {
  if (isLocked(id)) return
  const wasOn = isOn(id)
  if (props.mode === 'list') {
    const list = (lay.value.listCols || []).map((x) => ({ ...x }))
    const i = list.findIndex((x) => x.id === id)
    if (i >= 0) list.splice(i, 1)
    else insertAtSessionPos(list, id, () => ({ id, w: byId.value.get(id)?.w || 120 }))
    lay.value.listCols = list
  } else {
    const list = [...(lay.value.cardFields || [])]
    const i = list.indexOf(id)
    if (i >= 0) list.splice(i, 1)
    else insertAtSessionPos(list, id, () => id)
    lay.value.cardFields = list
  }
  if (!wasOn && !sessionOrder.value.includes(id)) sessionOrder.value.push(id)
  if (wasOn && removeIfOff) sessionOrder.value = sessionOrder.value.filter((x) => x !== id)
  saveUi()
}

function dragRow(e, i, item) {
  if (e.button !== 0 || e.target?.closest?.('.p-toggleswitch, button, input')) return
  beginDrag(
    e,
    {
      drop: (t, zone) => {
        const order = [...sessionOrder.value]
        const from = order.indexOf(item.id)
        const toRow = rows.value[Number(t.split(':').at(-1))]
        if (from < 0 || !toRow) return
        const to = order.indexOf(toRow.id)
        if (to < 0) return
        const [x] = order.splice(from, 1)
        order.splice(finalIndex(from, 'lpfield:' + to, zone), 0, x)
        sessionOrder.value = order
        const rank = new Map(order.map((id, idx) => [id, idx]))
        if (props.mode === 'list') lay.value.listCols = (lay.value.listCols || []).map((x) => ({ ...x })).sort((a, b) => (rank.get(a.id) ?? 999) - (rank.get(b.id) ?? 999))
        else lay.value.cardFields = [...(lay.value.cardFields || [])].sort((a, b) => (rank.get(a) ?? 999) - (rank.get(b) ?? 999))
        saveUi()
      },
    },
    item.label,
    { sort: true, accept: (t) => t.startsWith('lpfield:') },
  )
}
</script>

<template>
  <div class="lp-fields">
    <div class="lp-head">
      <span class="section-title">{{ mode === 'list' ? $t('layout.pop.listColumns') : $t('layout.pop.cardFields') }}</span>
      <button class="icon-btn small" :aria-label="$t('layout.pop.moreFields')" v-tooltip.bottom="$t('layout.pop.moreFields')" @click="openPicker($event)"><AppIcon name="plus" :size="16" /></button>
    </div>
    <div v-if="rows.length" class="lp-field-list" data-drop-list>
      <div v-for="(item, i) in rows" :key="item.id" class="lp-frow" :data-drop="'lpfield:' + i" @pointerdown="dragRow($event, i, item)">
        <AppIcon :name="item.icon || 'forms'" :size="15" class="faint lp-fico" />
        <span class="ellipsis grow">{{ item.label }}</span>
        <span v-if="item.locked" v-tooltip.left="$t('layout.pop.keepOneColumn')"><ToggleSwitch :modelValue="true" disabled /></span>
        <ToggleSwitch v-else :modelValue="isOn(item.id)" @update:modelValue="toggle(item.id)" />
      </div>
    </div>
    <Popover ref="pickPop" class="list-pop" @show="emit('picker-open', true); pickList?.reset()" @hide="onPickHide">
      <AppGroupedList
        ref="pickList"
        class="lp-pick"
        mode="multi"
        :modelValue="activeList"
        :items="mainItems"
        :groups="customGroups"
        :maxHeight="pickMaxH ? pickMaxH + 'px' : ''"
        @toggle="(it) => toggle(it.id, true)"
        @keydown.esc.stop="pickPop.hide()"
      />
    </Popover>
  </div>
</template>

<style scoped>
.lp-fields { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); }
.lp-head { display: flex; align-items: center; justify-content: space-between; gap: calc(0.56rem * var(--g)); }
.lp-field-list { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); max-height: 15.38rem; overflow-y: auto; }
.lp-frow { display: flex; align-items: center; gap: calc(0.49rem * var(--g)); min-height: round(1.82rem, 1px); border-radius: calc(5px * var(--r)); cursor: grab; }
.lp-frow:active { cursor: grabbing; }
.lp-fico { flex: none; }
.icon-btn.small { min-width: round(1.54rem, 1px); height: round(1.68rem, 1px); padding: 0 calc(0.21rem * var(--g)); gap: 1px; }
.lp-pick { width: round(18.18rem, 1px); }
</style>
