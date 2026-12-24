<script setup>
import { onBeforeUnmount, ref, watch } from 'vue'
import Button from 'openvue/button'
import Tag from 'openvue/tag'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { errorText, saidText } from '../platform/ipc.js'
import { fmtDate } from '../display/listColumns.js'
import { autoTransferOp, newAutoTransfer } from '../library/autoTransfer.js'
import { fieldName } from '../library/transfers.js'
import AppIcon from '../shared/AppIcon.vue'
import { t } from '../shared/i18n.js'
import { useSettingsData } from './settingsData.js'

// Each entry says in a line what goes where, and below it how it stands: what goes now, what waits and why, and what only the person can decide.
const { shown } = useSettingsData()
const entries = ref(null)
const failed = (e) => toast(errorText(e), 'error')
const take = (now) => (entries.value = now)
const op = (name, args) => autoTransferOp(name, args).then(take, failed)

// whichever of Curio's windows runs the entries, how they stand is read from what it notes
const EVERY_MS = 2000
let timer = null
const open = () => (S.dialogs.prefs || S.prefsWindow) && shown('autotransfer')
const read = () => document.hidden || autoTransferOp('list').then(take, () => {})
watch(open, (on) => {
  clearInterval(timer)
  if (!on) return
  read()
  timer = setInterval(read, EVERY_MS)
}, { immediate: true })
onBeforeUnmount(() => clearInterval(timer))

const add = () => (S.dialogs.autoTransfer = { ...newAutoTransfer(), then: take })
const edit = (e) => (S.dialogs.autoTransfer = { ...e, then: take })
function remove(e) {
  S.dialogs.confirm = {
    title: t('settings.autoTransfer.remove.title'),
    body: t('settings.autoTransfer.remove.body', { from: placeOf(e.from, e.what.name), to: placeOf(e.to, e.into?.name) }),
    okLabel: t('settings.autoTransfer.delete'),
    ok: () => op('remove', { id: e.id }),
  }
}

const number = (n) => n.toLocaleString()
const placeOf = (library, inside) => [S.libraries.find((l) => l.path === library.path)?.computer?.name, library.name, inside].filter(Boolean).join(' › ')
const ICONS = { all: 'books', folder: 'folder', location: 'folder-share', smart: 'layout-grid' }
const does = (e) => [
  e.moving ? t('settings.autoTransfer.move') : t('settings.autoTransfer.copy'),
  e.old ? t('settings.autoTransfer.does.old') : t('settings.autoTransfer.does.new'),
  e.folders && t('settings.autoTransfer.does.folders'),
  e.tags.length && t('settings.autoImport.summary.tags', { count: e.tags.length }, e.tags.length),
].filter(Boolean).join(' · ')

const why = ({ on, status: s }) => (on && s.why ? saidText(s.why.said, s.why.message) : '')
const trouble = (e) => e.on && !!e.status.why && !e.status.passes
function stands({ on, status: s }) {
  const last = s.at ? t('settings.autoTransfer.last', { date: fmtDate(s.at), count: number(s.count) }, s.count) : t('settings.autoTransfer.never')
  if (s.total) return t('settings.autoTransfer.going', { done: number(s.done), total: number(s.total) })
  return on && s.waiting ? t('settings.autoTransfer.waiting', { count: number(s.waiting) }, s.waiting) : last
}

const HELD = {
  fields: (h, e) => t('settings.autoTransfer.held.fields', { count: number(h.count), name: e.to.name, fields: h.fields.map(fieldName).join(', ') }, h.count),
  exists: (h, e) => t('settings.autoTransfer.held.exists', { count: number(h.count), name: e.to.name }, h.count),
  changed: (h, e) => t('settings.autoTransfer.held.changed', { count: number(h.count), name: e.to.name }, h.count),
  failed: (h) => t('settings.autoTransfer.held.failed', { count: number(h.count), error: h.error ? saidText(h.error.said, h.error.message) : '' }, h.count),
}
const heldText = (h, e) => (HELD[h.reason] || HELD.failed)(h, e)
const names = (h) => h.names.join(', ') + (h.count > h.names.length ? ` ${t('settings.autoTransfer.held.more', { count: number(h.count - h.names.length) })}` : '')
const answer = (e, h, goes, dropFields = []) => op('answer', { id: e.id, reason: h.reason, goes, dropFields })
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
  <section v-if="entries" class="s-section">
    <div class="s-section-head">
      <span class="s-section-title">{{ $t('settings.autoTransfer.title') }}</span>
      <div class="s-section-actions"><Button :label="$t('settings.autoTransfer.add')" size="small" severity="secondary" @click="add"><template #icon><AppIcon name="plus" :size="15" /></template></Button></div>
    </div>
    <div v-if="!entries.length" class="s-card s-empty">{{ $t('settings.autoTransfer.empty') }}</div>
    <div v-for="e in entries" :key="e.id" class="s-card" :data-entry="e.id">
      <div class="entry">
        <div class="head">
          <AppIcon :name="ICONS[e.what.kind]" :size="18" class="ico-what" :class="{ off: !e.on }" />
          <div class="s-meta" :class="{ off: !e.on }">
            <span class="s-label"><span>{{ placeOf(e.from, e.what.name) }}</span><AppIcon name="arrow-right" :size="15" class="faint" /><span>{{ placeOf(e.to, e.into?.name) }}</span><Tag v-if="trouble(e)" severity="danger" :value="$t('settings.autoTransfer.problem')" /></span>
            <span class="s-desc">{{ does(e) }}</span>
          </div>
          <ToggleSwitch :modelValue="e.on" :aria-label="$t('settings.autoTransfer.on', { from: placeOf(e.from, e.what.name), to: placeOf(e.to, e.into?.name) })" @update:modelValue="(on) => op('switch', { id: e.id, on })" />
        </div>
        <div class="foot">
          <span class="s-desc grow" aria-live="polite">{{ stands(e) }} <span :class="{ problem: trouble(e) }">{{ why(e) }}</span></span>
          <div class="s-actions">
            <Button severity="secondary" text size="small" :disabled="!e.on || !!e.status.total" v-tooltip="$t('settings.autoTransfer.run')" :aria-label="$t('settings.autoTransfer.run')" @click="op('run', { id: e.id })"><template #icon><AppIcon name="player-play" :size="15" /></template></Button>
            <Button severity="secondary" text size="small" v-tooltip="$t('common.edit')" :aria-label="$t('common.edit')" @click="edit(e)"><template #icon><AppIcon name="pencil" :size="15" /></template></Button>
            <Button severity="secondary" text size="small" v-tooltip="$t('settings.autoTransfer.delete')" :aria-label="$t('settings.autoTransfer.delete')" @click="remove(e)"><template #icon><AppIcon name="trash" :size="15" /></template></Button>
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
      </div>
    </div>
  </section>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.entry { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); padding: calc(0.7rem * var(--g)) var(--pane-pad); }
.head, .foot { display: flex; align-items: center; gap: calc(0.7rem * var(--g)); }
.ico-what { flex: none; color: var(--text-muted); }
.off { opacity: 0.55; }
.foot .s-actions { flex: none; flex-wrap: nowrap; }
.problem { color: var(--danger); }
.held { display: flex; flex-direction: column; gap: calc(0.35rem * var(--g)); padding: calc(0.63rem * var(--g)) calc(0.77rem * var(--g)); border-radius: calc(7px * var(--r)); background: var(--surface-3); overflow-wrap: anywhere; }
</style>
