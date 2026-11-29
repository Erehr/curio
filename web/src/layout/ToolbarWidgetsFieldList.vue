<script setup>
import { computed, ref } from 'vue'
import Popover from 'openvue/popover'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { L } from './arrangement.js'
import { saveUi } from '../app/preferences.js'
import { allColumns, cardColumns } from '../display/listColumns.js'
import { ownerName } from '../filters/query.js'
import { beginDrag, finalIndex } from '../app/dragDrop.js'
import { fuzzy } from '../shared/text.js'
import { rem } from '../shared/rem.js'
import AppIcon from '../shared/AppIcon.vue'
import AppListSearch from '../shared/AppListSearch.vue'
import AppHighlight from '../shared/AppHighlight.vue'

// The Layout popover's pinnable field toggles: card captions in tile views, columns in List view.
// Pinned entries stay as quick toggles (and drag to set their display order); active unpinned entries stay visible until switched off.
const props = defineProps({ mode: { type: String, required: true } })
const emit = defineEmits(['picker-open'])
const lay = computed(() => L())
const pickPop = ref()
const pickMaxH = ref(null)
const q = ref('')
const openGroup = ref(null)
const term = computed(() => q.value.trim())

function openPicker(e) {
  // cap the list to the room on its opening side so expanding groups while searching never flips the popover
  const r = e.currentTarget.getBoundingClientRect()
  const below = window.innerHeight - r.bottom - 12
  const above = r.top - 12
  const room = below >= 220 ? below : Math.max(below, above)
  pickMaxH.value = Math.max(140, Math.floor(Math.min(room, window.innerHeight * 0.7) - rem(5)))
  pickPop.value.toggle(e)
}

const every = computed(() => (props.mode === 'list' ? allColumns(S.sidebar.fields, S.contrib.columns) : cardColumns(S.sidebar.fields, S.contrib.columns)))
const byId = computed(() => new Map(every.value.map((c) => [c.id, c])))
const pinnedIds = computed(() => (props.mode === 'list' ? lay.value.pinnedListCols || [] : lay.value.pinnedCardFields || []))
const activeList = computed(() => (props.mode === 'list' ? (lay.value.listCols || []).map((c) => c.id) : lay.value.cardFields || []))
const activeSet = computed(() => new Set(activeList.value))
const isOn = (id) => activeSet.value.has(id)
const isPinned = (id) => pinnedIds.value.includes(id)
const isLocked = (id) => props.mode === 'list' && id === 'name'

const rows = computed(() => {
  const out = []
  const seen = new Set()
  for (const id of pinnedIds.value) {
    const c = byId.value.get(id)
    if (!c || seen.has(id)) continue
    out.push({ ...c, extra: false, locked: isLocked(id) })
    seen.add(id)
  }
  for (const id of activeList.value) {
    const c = byId.value.get(id)
    if (!c || seen.has(id)) continue
    out.push({ ...c, extra: true, locked: isLocked(id) })
    seen.add(id)
  }
  return out
})

const mainItems = computed(() => every.value.filter((c) => !c.field && !isLocked(c.id)))
const customGroups = computed(() => {
  const m = new Map()
  for (const c of every.value) {
    if (!c.field) continue
    const owner = c.field.owner
    if (!m.has(owner)) m.set(owner, { label: ownerName(owner), items: [] })
    m.get(owner).items.push(c)
  }
  return [...m.values()]
})
const mainShown = computed(() => mainItems.value.filter((a) => fuzzy(a.label, term.value)))
const groupShown = computed(() => customGroups.value.map((g) => ({ ...g, items: term.value && !fuzzy(g.label, term.value) ? g.items.filter((a) => fuzzy(a.label, term.value)) : g.items })).filter((g) => g.items.length))
const groupOpen = (g) => !!term.value || openGroup.value === g.label

function syncListOrder() {
  const rank = new Map((lay.value.pinnedListCols || []).map((id, i) => [id, i]))
  const active = [...(lay.value.listCols || [])]
  const pinned = active.filter((c) => rank.has(c.id)).sort((a, b) => rank.get(a.id) - rank.get(b.id))
  const rest = active.filter((c) => !rank.has(c.id))
  lay.value.listCols = [...pinned, ...rest]
}

function toggle(id) {
  if (isLocked(id)) return
  if (props.mode === 'list') {
    const list = [...(lay.value.listCols || [])]
    const i = list.findIndex((x) => x.id === id)
    if (i >= 0) list.splice(i, 1)
    else {
      const def = byId.value.get(id)
      const entry = { id, w: def?.w || 120 }
      const pIdx = pinnedIds.value.indexOf(id)
      let at = list.length
      if (pIdx >= 0) {
        const after = new Set(pinnedIds.value.slice(pIdx + 1))
        const next = list.findIndex((x) => after.has(x.id))
        if (next >= 0) at = next
      }
      list.splice(at, 0, entry)
    }
    lay.value.listCols = list
  } else {
    const list = [...(lay.value.cardFields || [])]
    const i = list.indexOf(id)
    if (i >= 0) list.splice(i, 1)
    else list.push(id)
    lay.value.cardFields = list
  }
  saveUi()
}

function togglePin(id) {
  if (isLocked(id)) return
  const key = props.mode === 'list' ? 'pinnedListCols' : 'pinnedCardFields'
  const list = [...(lay.value[key] || [])]
  const i = list.indexOf(id)
  if (i >= 0) list.splice(i, 1)
  else list.push(id)
  lay.value[key] = list
  saveUi()
}

function pickFirst() {
  const a = mainShown.value[0] || (term.value && groupShown.value[0]?.items[0])
  if (a) toggle(a.id)
}

function dragRow(e, i, item) {
  if (e.button !== 0 || item.extra || e.target?.closest?.('.p-toggleswitch, button, input')) return
  const key = props.mode === 'list' ? 'pinnedListCols' : 'pinnedCardFields'
  beginDrag(
    e,
    {
      drop: (t, zone) => {
        const list = [...(lay.value[key] || [])]
        const from = list.indexOf(item.id)
        const toRow = rows.value[Number(t.split(':').at(-1))]
        if (from < 0 || !toRow || toRow.extra) return
        const to = list.indexOf(toRow.id)
        if (to < 0) return
        const [x] = list.splice(from, 1)
        list.splice(finalIndex(from, 'lpfield:' + to, zone), 0, x)
        lay.value[key] = list
        if (props.mode === 'list') syncListOrder()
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
      <div v-for="(item, i) in rows" :key="item.id" class="lp-frow" :class="{ pinned: !item.extra }" :data-drop="item.extra ? undefined : 'lpfield:' + i" @pointerdown="dragRow($event, i, item)">
        <AppIcon :name="item.icon || 'forms'" :size="15" class="faint lp-fico" />
        <span class="ellipsis grow">{{ item.label }}</span>
        <span v-if="item.locked" v-tooltip.left="$t('layout.pop.alwaysShown')"><ToggleSwitch :modelValue="true" disabled /></span>
        <ToggleSwitch v-else :modelValue="isOn(item.id)" @update:modelValue="toggle(item.id)" />
      </div>
    </div>
    <Popover ref="pickPop" class="list-pop" @show="emit('picker-open', true)" @hide="emit('picker-open', false); q = ''">
      <AppListSearch v-focus v-model="q" @keydown.enter="pickFirst" />
      <div class="pins" :style="pickMaxH ? { maxHeight: pickMaxH + 'px' } : undefined">
        <div v-for="a in mainShown" :key="a.id" class="pin-row" :class="{ on: isOn(a.id) }" @click="toggle(a.id)">
          <AppIcon :name="a.icon || 'forms'" :size="16" class="pin-ico" />
          <span class="grow ellipsis"><AppHighlight :text="a.label" :q="term" /></span>
          <AppIcon v-if="isOn(a.id)" name="check" :size="15" class="pin-check" />
          <button class="icon-btn mini" :aria-label="isPinned(a.id) ? $t('layout.pop.unpinField') : $t('layout.pop.pinField')" v-tooltip="isPinned(a.id) ? $t('layout.pop.unpinField') : $t('layout.pop.pinField')" @click.stop="togglePin(a.id)">
            <AppIcon :name="isPinned(a.id) ? 'pin' : 'pinned-off'" />
          </button>
        </div>
        <hr v-if="mainShown.length && groupShown.length" class="menu-hr" />
        <template v-for="g in groupShown" :key="g.label">
          <div class="pin-row pin-group" @click="openGroup = openGroup === g.label ? null : g.label">
            <AppIcon :name="groupOpen(g) ? 'chevron-down' : 'chevron-right'" class="faint" />
            <AppIcon name="forms" :size="16" class="pin-ico" />
            <span class="grow ellipsis"><AppHighlight :text="g.label" :q="term" /></span>
            <span class="faint pin-count">{{ g.items.length }}</span>
          </div>
          <template v-if="groupOpen(g)">
            <div v-for="a in g.items" :key="a.id" class="pin-row pin-sub" :class="{ on: isOn(a.id) }" @click="toggle(a.id)">
              <AppIcon :name="a.icon || 'forms'" :size="16" class="pin-ico" />
              <span class="grow ellipsis"><AppHighlight :text="a.label" :q="term" /></span>
              <AppIcon v-if="isOn(a.id)" name="check" :size="15" class="pin-check" />
              <button class="icon-btn mini" :aria-label="isPinned(a.id) ? $t('layout.pop.unpinField') : $t('layout.pop.pinField')" v-tooltip="isPinned(a.id) ? $t('layout.pop.unpinField') : $t('layout.pop.pinField')" @click.stop="togglePin(a.id)">
                <AppIcon :name="isPinned(a.id) ? 'pin' : 'pinned-off'" />
              </button>
            </div>
          </template>
        </template>
        <div v-if="!mainShown.length && !groupShown.length" class="faint pins-none">{{ $t('filters.bar.nothingFound') }}</div>
      </div>
    </Popover>
  </div>
</template>

<style scoped>
.lp-fields { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); }
.lp-head { display: flex; align-items: center; justify-content: space-between; gap: calc(0.56rem * var(--g)); }
.lp-field-list { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); max-height: 15.38rem; overflow-y: auto; }
.lp-frow { display: flex; align-items: center; gap: calc(0.49rem * var(--g)); min-height: round(1.82rem, 1px); border-radius: calc(5px * var(--r)); }
.lp-frow.pinned { cursor: grab; }
.lp-frow.pinned:active { cursor: grabbing; }
.lp-fico { flex: none; }
.icon-btn.small { min-width: round(1.54rem, 1px); height: round(1.68rem, 1px); padding: 0 calc(0.21rem * var(--g)); gap: 1px; }
.pins { width: round(18.18rem, 1px); max-height: 70vh; overflow-y: auto; padding: calc(0.35rem * var(--g)); box-sizing: border-box; }
.pin-row { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); height: round(2.1rem, 1px); padding: 0 calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); cursor: pointer; }
.pin-row:hover { background: var(--hover); }
.pin-row .pin-ico { color: var(--text-muted); flex: none; }
.pin-row.on .pin-ico, .pin-check { color: var(--accent); flex: none; }
.pin-row .icon-btn.mini { min-width: round(1.68rem, 1px); height: round(1.68rem, 1px); padding: 0; }
.pin-group { font-weight: 500; }
.pin-sub { padding-left: calc(1.82rem * var(--g)); }
.pin-count { font-size: 0.85rem; }
.pins-none { padding: calc(0.56rem * var(--g)); text-align: center; font-size: 0.92rem; }
.menu-hr { width: 100%; border: 0; border-top: 1px solid var(--border); margin: calc(0.28rem * var(--g)) 0; }
</style>
