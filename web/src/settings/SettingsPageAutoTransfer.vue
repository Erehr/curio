<script setup>
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'
import Button from 'openvue/button'
import Tag from 'openvue/tag'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { flushWith } from '../app/preferences.js'
import { errorText, saidText } from '../platform/ipc.js'
import { fmtDate } from '../display/listColumns.js'
import { addAutoTransfer, autoTransferOp, transferable } from '../library/autoTransfer.js'
import { fieldName } from '../library/transfers.js'
import AppIcon from '../shared/AppIcon.vue'
import { t } from '../shared/i18n.js'
import SettingsPageAutoTransferEntry from './SettingsPageAutoTransferEntry.vue'
import { useSettingsData } from './settingsData.js'

// Each entry says in a line what goes where, and below it how it stands: what goes now, what waits and why, and what only the person can decide. Opened, it shows its settings.
const { shown } = useSettingsData()
const entries = ref(null)
const open = reactive({})
const failed = (e) => toast(errorText(e), 'error')
function take(now) {
  // one never switched on is still being set up
  for (const e of now) open[e.id] ??= !e.since
  entries.value = now
}

// what was chosen and isn't kept yet, by the entry's id
const edits = reactive({})
const list = computed(() => entries.value?.map((e) => (edits[e.id] ? { ...e, ...edits[e.id] } : e)))
const SAVE_DELAY_MS = 450
const timers = {}
const turns = {}
let latest = 0
let running = 0
/** Asks one thing after another of an entry. Answers what came of the last one of all alone, as each tells of every entry. */
function op(name, args, id = args.id) {
  const mine = ++latest
  const ask = async () => {
    running++
    try {
      const now = await autoTransferOp(name, args)
      if (mine === latest) take(now)
      return true
    } catch (e) {
      failed(e)
      return false
    } finally {
      running--
    }
  }
  return (turns[id] = (turns[id] || Promise.resolve()).then(ask))
}
function change(id, patch) {
  edits[id] = { ...edits[id], ...patch }
  clearTimeout(timers[id])
  timers[id] = setTimeout(() => save(id), SAVE_DELAY_MS)
}
async function save(id) {
  clearTimeout(timers[id])
  const edited = edits[id]
  const was = list.value.find((e) => e.id === id)
  if (!edited || !was) return true
  const { status: _, ...entry } = was
  const ok = await op('save', { entry }, id)
  if (edits[id] === edited) delete edits[id]
  return ok
}
const saveAll = () => Promise.all(Object.keys(edits).map(save))
const unflush = flushWith(saveAll)
const turnOn = async (e, on) => (await save(e.id)) && op('switch', { id: e.id, on })
const start = async (e) => (await save(e.id)) && op('run', { id: e.id })
const complete = (e) => !!e.from.library && !!e.to.library && (e.what.kind === 'all' || !!e.what.uid)

// whichever of Curio's windows runs the entries, how they stand is read from what it notes
const EVERY_MS = 2000
let timer = null
const visible = () => (S.dialogs.prefs || S.prefsWindow) && shown('autotransfer')
function read() {
  if (document.hidden || running) return
  const mine = latest
  autoTransferOp('list').then((now) => mine === latest && take(now), () => {})
}
watch(visible, (on) => {
  clearInterval(timer)
  if (!on) return
  read()
  timer = setInterval(read, EVERY_MS)
}, { immediate: true })
onBeforeUnmount(() => {
  clearInterval(timer)
  unflush()
  saveAll()
})

const enough = computed(() => transferable().length > 1)
const add = () => addAutoTransfer().then(take, failed)
function remove(e) {
  S.dialogs.confirm = {
    title: t('settings.autoTransfer.remove.title'),
    body: t('settings.autoTransfer.remove.body', { from: placeOf(e.from, e.what.name), to: placeOf(e.to, e.into?.name) }),
    okLabel: t('settings.autoTransfer.delete'),
    ok: () => {
      clearTimeout(timers[e.id])
      delete edits[e.id]
      op('remove', { id: e.id })
    },
  }
}

const number = (n) => n.toLocaleString()
const placeOf = (library, inside) => (library.library ? [S.libraries.find((l) => l.path === library.path)?.computer?.name, library.name, inside].filter(Boolean).join(' › ') : t('settings.autoTransfer.chooseLibrary'))
const ICONS = { all: 'books', folder: 'folder', location: 'folder-share', smart: 'layout-grid' }
const does = (e) => [
  e.moving ? t('settings.autoTransfer.move') : t('settings.autoTransfer.copy'),
  e.old ? t('settings.autoTransfer.does.old') : t('settings.autoTransfer.does.new'),
  e.folders && t('settings.autoTransfer.does.folders'),
  e.tags.length && t('settings.autoImport.summary.tags', { count: e.tags.length }, e.tags.length),
  e.interval && e.interval !== 'live' && t(`settings.autoImport.interval.${e.interval}`),
  e.delay && e.delay !== 'off' && t('settings.autoImport.summary.delay', { delay: t(`settings.autoImport.delay.${e.delay}`) }),
].filter(Boolean).join(' · ')

const why = ({ on, status: s }) => (on && s.why ? saidText(s.why.said, s.why.message) : '')
const trouble = (e) => e.on && !!e.status.why && !e.status.passes
function stands({ on, status: s }) {
  if (s.total) return t('settings.autoTransfer.going', { done: number(s.done), total: number(s.total) })
  if (on && s.waiting) return [t('settings.autoTransfer.waiting', { count: number(s.waiting) }, s.waiting), s.next && t('settings.autoTransfer.next', { date: fmtDate(s.next) })].filter(Boolean).join(' ')
  if (s.at) return t('settings.autoTransfer.last', { date: fmtDate(s.at), count: number(s.count) }, s.count)
  return on ? t('settings.autoTransfer.never') : ''
}

const HELD = {
  fields: (h, e) => t('settings.autoTransfer.held.fields', { count: number(h.count), name: e.to.name, fields: h.fields.map(fieldName).join(', ') }, h.count),
  exists: (h, e) => t('settings.autoTransfer.held.exists', { count: number(h.count), name: e.to.name }, h.count),
  changed: (h, e) => t('settings.autoTransfer.held.changed', { count: number(h.count), name: e.to.name }, h.count),
  failed: (h) => t('settings.autoTransfer.held.failed', { count: number(h.count), error: h.error ? saidText(h.error.said, h.error.message) : '' }, h.count),
}
const heldText = (h, e) => (HELD[h.reason] || HELD.failed)(h, e)
const names = (h) => h.names.join(', ') + (h.count > h.names.length ? ` ${t('settings.autoTransfer.held.more', { count: number(h.count - h.names.length) })}` : '')
const answer = (e, h, goes, dropFields = []) => op('answer', { id: e.id, asks: h.asks, goes, dropFields })
function go(e, h) {
  if (h.reason !== 'fields') return answer(e, h, true)
  S.dialogs.confirm = {
    title: t('library.transfer.fieldsTitle'),
    body: t('library.transfer.fieldsBody', { count: h.count, name: e.to.name, fields: h.fields.map(fieldName).join(', ') }),
    okLabel: t('library.transfer.fieldsOk'),
    ok: () => answer(e, h, true, h.fields),
  }
}
</script>

<template>
  <section v-if="list" class="s-section">
    <div class="s-section-head">
      <span class="s-section-title">{{ $t('settings.autoTransfer.title') }} <Tag v-if="list.length" severity="secondary" :value="String(list.length)" /></span>
      <div class="s-section-actions">
        <Button v-if="enough" :label="$t('settings.autoTransfer.add')" size="small" severity="secondary" @click="add"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
        <Button v-else :label="$t('library.network.add')" size="small" severity="secondary" @click="S.dialogs.network = true"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
      </div>
    </div>
    <div v-if="!list.length" class="s-card s-empty">{{ enough ? $t('settings.autoTransfer.empty') : $t('settings.autoTransfer.oneLibrary') }}</div>
    <div v-else class="s-exp-list">
      <div v-for="e in list" :key="e.id" class="s-exp-item" :class="{ open: open[e.id], off: !e.on }" :data-entry="e.id">
        <div class="s-exp-head" tabindex="0" role="button" :aria-expanded="!!open[e.id]" @click="open[e.id] = !open[e.id]" @keydown.enter.space.self.prevent="open[e.id] = !open[e.id]">
          <AppIcon name="chevron-right" :size="15" class="s-exp-chev" />
          <AppIcon :name="ICONS[e.what.kind]" :size="18" class="ico-what" />
          <div class="s-meta">
            <span class="s-label"><span>{{ placeOf(e.from, e.what.name) }}</span><AppIcon name="arrow-right" :size="15" class="faint" /><span>{{ placeOf(e.to, e.into?.name) }}</span></span>
            <span class="s-desc">{{ does(e) }}</span>
            <span v-if="stands(e) || why(e)" class="s-desc" aria-live="polite">{{ stands(e) }} <span :class="{ problem: trouble(e) }">{{ why(e) }}</span></span>
          </div>
          <Tag v-if="trouble(e)" severity="danger" :value="$t('settings.autoTransfer.problem')" />
          <div class="s-actions" @click.stop>
            <Button severity="secondary" text size="small" :disabled="!e.on || !!e.status.total" v-tooltip.bottom="$t('settings.autoTransfer.run')" :aria-label="$t('settings.autoTransfer.run')" @click="start(e)"><template #icon><AppIcon name="player-play" :size="15" /></template></Button>
            <ToggleSwitch :modelValue="e.on" :disabled="!e.on && !complete(e)" :aria-label="$t('settings.autoTransfer.on', { from: placeOf(e.from, e.what.name), to: placeOf(e.to, e.into?.name) })" @update:modelValue="(on) => turnOn(e, on)" />
          </div>
        </div>
        <div v-for="h in e.status.held" :key="h.reason" class="held" :data-held="h.reason">
          <span class="s-desc">{{ heldText(h, e) }}</span>
          <span class="s-desc faint">{{ names(h) }}</span>
          <div class="s-actions">
            <Button :label="h.reason === 'fields' ? $t('library.transfer.fieldsOk') : $t('settings.autoTransfer.held.again')" size="small" severity="secondary" @click="go(e, h)" />
            <Button :label="$t('settings.autoTransfer.held.leave')" size="small" severity="secondary" text @click="answer(e, h, false)" />
          </div>
        </div>
        <SettingsPageAutoTransferEntry v-if="open[e.id]" :entry="e" @change="(patch) => change(e.id, patch)" @remove="remove(e)" />
      </div>
    </div>
  </section>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.s-exp-item.off > .s-exp-head .s-meta { opacity: 0.55; }
.s-exp-head > .s-actions { flex: none; flex-wrap: nowrap; }
.ico-what { flex: none; color: var(--text-muted); }
.problem { color: var(--danger); }
.held { display: flex; flex-direction: column; gap: calc(0.35rem * var(--g)); margin: 0 var(--pane-pad) calc(0.7rem * var(--g)); padding: calc(0.63rem * var(--g)) calc(0.77rem * var(--g)); border-radius: calc(7px * var(--r)); background: var(--hover); overflow-wrap: anywhere; }
</style>
