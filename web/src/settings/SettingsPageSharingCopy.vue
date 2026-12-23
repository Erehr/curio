<script setup>
import { computed, ref, watch } from 'vue'
import Button from 'openvue/button'
import Select from 'openvue/select'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { errorText, saidText } from '../platform/ipc.js'
import { fmtDate } from '../display/listColumns.js'
import { openLibrary } from '../library/lifecycle.js'
import { copyOp, letGo } from '../library/offline.js'
import { sizeText } from '../shared/numbers.js'
import AppIcon from '../shared/AppIcon.vue'
import { t } from '../shared/i18n.js'

// The copy of one network library on this device: how much is kept, how far it is, and what was chosen with Keep offline.
const props = defineProps({ library: { type: Object, required: true }, copy: { type: Object, required: true } })
const emit = defineEmits(['changed'])
const failed = (e) => toast(errorText(e), 'error')
const path = computed(() => props.copy.path)
const modes = computed(() => [{ id: 'off', label: t('settings.sharing.copy.off') }, { id: 'catalog', label: t('settings.sharing.copy.catalog') }, { id: 'everything', label: t('settings.sharing.copy.everything') }])

const number = (n) => (n || 0).toLocaleString()
const state = computed(() => {
  const s = props.copy.status
  if (props.copy.mode === 'off') return ''
  if (s.phase === 'database') return s.bytesTotal ? t('settings.sharing.copy.database', { done: sizeText(s.bytes), total: sizeText(s.bytesTotal) }) : t('settings.sharing.copy.starting')
  if (s.phase === 'thumbs') return t('settings.sharing.copy.thumbs', { done: number(s.done), total: number(s.total) })
  if (s.phase === 'files') return t('settings.sharing.copy.files', { done: number(s.done), total: number(s.total) })
  if (!props.copy.current) return s.error ? '' : t('settings.sharing.copy.starting')
  const updated = t('settings.sharing.copy.updated', { date: fmtDate(props.copy.current), size: sizeText(s.size) })
  return s.waiting ? `${updated} ${t('settings.sharing.copy.waiting', { count: number(s.waiting) }, s.waiting)}` : updated
})
const problem = computed(() => (props.copy.mode !== 'off' && props.copy.status.error ? saidText(props.copy.status.error.said, props.copy.status.error.message) : ''))

function pick(mode) {
  if (mode === props.copy.mode) return
  if (mode !== 'off') {
    S.dialogs.offline = { mode, path: path.value, name: props.library.name, locations: props.copy.locations, then: (now) => emit('changed', now) }
    return
  }
  S.dialogs.confirm = {
    title: t('settings.sharing.copy.remove.title', { name: props.library.name }),
    body: t('settings.sharing.copy.remove.body'),
    okLabel: t('settings.sharing.copy.remove.ok'),
    ok: () => copyOp('set', { path: path.value, mode }).then((now) => emit('changed', now), failed),
  }
}
const update = () => copyOp('update', { path: path.value }).then((now) => emit('changed', now), failed)

function make() {
  const s = props.copy.status
  S.dialogs.confirm = {
    title: t('settings.sharing.copy.make.title', { name: props.library.name }),
    body: [t('settings.sharing.copy.make.body', { date: fmtDate(props.copy.current) }), s.waiting ? t('settings.sharing.copy.make.missing', { count: number(s.waiting) }, s.waiting) : ''].filter(Boolean).join(' '),
    okLabel: t('settings.sharing.copy.make.ok'),
    okSeverity: 'primary',
    ok: async () => {
      const made = await copyOp('make', { path: path.value }).catch(failed)
      if (made) await openLibrary(made.path)
    },
  }
}

// ------------------------------------------------------------------ what was chosen
const listed = ref(null)
const list = async () => (listed.value = await copyOp('chosen', { path: path.value }).catch(() => []))
const toggle = () => (listed.value ? (listed.value = null) : list())
watch(() => props.copy, () => listed.value && list())
const here = (c) => {
  const values = { here: number(c.here), files: number(c.files), size: sizeText(c.bytes || 0) }
  return c.form === 'preview' ? t('settings.sharing.copy.herePreview', values) : t('settings.sharing.copy.here', values)
}
const ICONS = { folder: 'folder', smart: 'folder-cog', item: 'file' }
async function release(c) {
  await letGo([c], path.value)
  emit('changed', await copyOp('list'))
  await list()
}
</script>

<template>
  <div class="s-row copy">
    <div class="s-meta">
      <span class="s-label">{{ $t('settings.sharing.copy.label') }}</span>
      <span v-if="state" class="s-desc" aria-live="polite">{{ state }}</span>
      <span v-if="problem" class="s-desc problem">{{ problem }}</span>
    </div>
    <div class="s-ctrl">
      <Button v-if="copy.mode !== 'off'" severity="secondary" text size="small" v-tooltip="$t('settings.sharing.copy.update')" :aria-label="$t('settings.sharing.copy.update')" @click="update"><template #icon><AppIcon name="refresh" :size="15" /></template></Button>
      <Select :modelValue="copy.mode" :options="modes" optionLabel="label" optionValue="id" size="small" :aria-label="$t('settings.sharing.copy.of', { name: library.name })" @update:modelValue="pick" />
    </div>
  </div>
  <div v-if="copy.chosen" class="s-row copy">
    <div class="s-meta"><span class="s-label">{{ $t('settings.sharing.copy.chosen', { count: number(copy.chosen) }) }}</span></div>
    <div class="s-ctrl"><Button :label="listed ? $t('settings.sharing.copy.hide') : $t('settings.sharing.copy.show')" size="small" severity="secondary" text @click="toggle" /></div>
  </div>
  <template v-if="listed && copy.chosen">
    <div v-for="c in listed" :key="c.kind + c.uid" class="s-row copy chosen">
      <AppIcon :name="ICONS[c.kind]" :size="15" class="faint" />
      <div class="s-meta">
        <span class="s-label ellipsis">{{ c.name || $t('settings.sharing.copy.gone') }}</span>
        <span class="s-desc">{{ here(c) }}</span>
      </div>
      <div class="s-ctrl"><Button severity="secondary" text size="small" v-tooltip="$t('library.kept.stop')" :aria-label="$t('library.kept.stop')" @click="release(c)"><template #icon><AppIcon name="x" :size="15" /></template></Button></div>
    </div>
  </template>
  <div v-if="copy.mode === 'everything' && copy.current" class="s-row copy">
    <div class="s-meta">
      <span class="s-label">{{ $t('settings.sharing.copy.make.label') }}</span>
      <span class="s-desc">{{ $t('settings.sharing.copy.make.hint') }}</span>
    </div>
    <div class="s-ctrl"><Button :label="$t('settings.sharing.copy.make.ok')" size="small" severity="secondary" @click="make" /></div>
  </div>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.copy { padding-left: calc(3.2rem * var(--g)); }
.chosen { padding-left: calc(4.2rem * var(--g)); }
.problem { color: var(--warning); }
</style>
