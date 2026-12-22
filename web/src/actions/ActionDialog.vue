<script setup>
import { computed, ref, watch } from 'vue'
import { language, t } from '../shared/i18n.js'
import InputText from 'openvue/inputtext'
import Select from 'openvue/select'
import Dialog from 'openvue/dialog'
import Button from 'openvue/button'
import InputGroup from 'openvue/inputgroup'
import InputGroupAddon from 'openvue/inputgroupaddon'
import Message from 'openvue/message'
import { S } from '../app/state.js'
import { call } from '../platform/ipc.js'
import { openPicker, tagTint, folderLabel, folderPathTip } from '../tags/tags.js'
import { saveUi } from '../app/preferences.js'
import { STEP_TYPES, newStep, saveActions, stepValue } from './actions.js'
import { keyHolders, pluginActions } from '../plugins/pluginActions.js'
import { comboOf } from '../app/shortcuts.js'
import { keyText } from '../shared/keys.js'
import { beginDrag, finalIndex } from '../app/dragDrop.js'
import AppIcon from '../shared/AppIcon.vue'
import AppChip from '../shared/AppChip.vue'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import { groupFields, ownerName } from '../filters/query.js'

// Create or edit an Action: a name, a shortcut and its steps.
const form = ref(null)
const autoImportWatches = ref([])
const open = computed(() => S.dialogs.action)
watch(open, (a) => {
  if (!a) {
    form.value = null
    return
  }
  const copy = JSON.parse(JSON.stringify(a.id ? a : { id: null, name: '', shortcut: '', steps: [newStep()] }))
  copy.steps = (copy.steps || []).map((s) => ({ ...newStep(s.type), ...s }))
  form.value = copy
  call('auto_import_get').then((r) => (autoImportWatches.value = r?.config?.watches || [])).catch(() => (autoImportWatches.value = []))
})
const canSave = computed(() => form.value?.name.trim() && form.value.steps.length)
// what else has the key typed: saving takes it from them, as Settings › Shortcuts does
const holders = computed(() => (form.value?.shortcut ? keyHolders(form.value.shortcut, form.value.id ? `action:${form.value.id}` : null) : []))
const holderNames = computed(() => {
  return new Intl.ListFormat(language(), { type: 'conjunction' }).format(holders.value.map((h) => h.label))
})
function close() {
  S.dialogs.action = null
  S.recordingKey = false
}
function save() {
  if (!canSave.value) return
  const f = form.value
  f.name = f.name.trim()
  for (const h of holders.value) {
    const other = S.actions.find((a) => `action:${a.id}` === h.id)
    if (other) other.shortcut = ''
    else if (!h.id.startsWith('action:')) S.ui.keys[h.id] = ''
  }
  if (holders.value.length) saveUi()
  const at = f.id ? S.actions.findIndex((x) => x.id === f.id) : -1
  // one deleted in another window meanwhile is added again
  if (at >= 0) S.actions.splice(at, 1, f)
  else S.actions.push({ ...f, id: f.id || 'a' + Date.now().toString(36) })
  saveActions()
  close()
}
// shortcut: press the keys in the box
function recordKey(e) {
  if (e.key === 'Tab') return
  e.preventDefault()
  e.stopPropagation()
  // Escape is what closes and clears everywhere, so it can't be an action's
  if (e.key === 'Escape') return e.target.blur()
  if (e.key === 'Backspace' || e.key === 'Delete') {
    form.value.shortcut = ''
    return
  }
  const c = comboOf(e)
  if (c) form.value.shortcut = c
}
function pickTags(e, step) {
  openPicker('tags', e, {
    value: [...step.tags],
    canCreate: true,
    onToggle: (name) => {
      const i = step.tags.indexOf(name)
      if (i >= 0) step.tags.splice(i, 1)
      else step.tags.push(name)
    },
  })
}
function pickFolders(e, step) {
  openPicker('folders', e, {
    byId: true,
    value: [...step.folders],
    onToggle: (id) => {
      const i = step.folders.indexOf(id)
      if (i >= 0) step.folders.splice(i, 1)
      else step.folders.push(id)
    },
  })
}
const folderName = (id) => folderLabel(id)
function dragStep(e, i) {
  beginDrag(e, {
    drop: (t, zone) => {
      const [x] = form.value.steps.splice(i, 1)
      form.value.steps.splice(finalIndex(i, t, zone), 0, x)
    },
  }, stepTypes.value.find((s) => s[0] === form.value.steps[i].type)?.[1] || '', { sort: true, lift: e.currentTarget.closest('.step'), accept: (t) => t.startsWith('astep:') })
}
const fields = computed(() => S.sidebar.fields.filter((f) => f.owner === 'user' || f.visible))
const fieldGroups = computed(() => groupFields(fields.value))
const ratingKinds = computed(() => [
  { value: 'stars', label: t('actions.dialog.stars'), icon: 'star' },
  { value: 'favorite', label: t('inspector.favorite'), icon: 'heart' },
  { value: 'explicit', label: t('inspector.explicit'), icon: 'shield-exclamation' },
])
const ratingKindOf = (v) => ratingKinds.value.find((x) => x.value === (v || 'stars')) || ratingKinds.value[0]
// objects rather than bare numbers: OpenVue's Select skips function optionLabel on primitives
const starOptions = computed(() => [5, 4, 3, 2, 1, 0].map((value) => ({ value, label: value ? '★'.repeat(value) : t('actions.dialog.noRating') })))
const flagOptions = computed(() => [
  { value: 'on', label: t('actions.dialog.flagOn') },
  { value: 'off', label: t('actions.dialog.flagOff') },
  { value: 'toggle', label: t('actions.dialog.flagToggle') },
])
const BUILTIN_WINDOWS = [
  ['duplicates', 'copy-check'],
  ['downloads', 'world-download'],
  ['rename', 'cursor-text'],
  ['compare', 'layout-columns'],
]
const windowGroups = computed(() => {
  const builtin = BUILTIN_WINDOWS.map(([id, icon]) => ({ value: `tool:${id}`, label: t(`tools.titles.${id}`), icon }))
  const plugins = (S.contrib.windows || []).map((w) => {
    const plugin = ownerName(w.plugin)
    return { value: `plugin:${w.plugin}/${w.id}`, label: w.title, hint: plugin && plugin.toLowerCase() !== w.title.toLowerCase() ? plugin : '', icon: w.icon || 'app-window' }
  })
  const groups = [{ label: t('actions.dialog.builtinWindows'), items: builtin }]
  if (plugins.length) groups.push({ label: t('actions.dialog.pluginWindows'), items: plugins })
  return groups
})
const windowOf = (v) => {
  for (const g of windowGroups.value) {
    const hit = g.items.find((x) => x.value === v)
    if (hit) return hit
  }
  return null
}
const watchOptions = computed(() => [
  { value: '', label: t('actions.dialog.allAutoImportFolders'), hint: '', icon: 'folder-down' },
  ...autoImportWatches.value.map((w) => ({ value: w.id, label: w.name || w.path || t('settings.autoImport.watch.untitled'), hint: w.name && w.path ? w.path : '', icon: 'folder-open' })),
])
const watchOf = (v) => watchOptions.value.find((x) => x.value === (v || '')) || (v ? { value: v, label: t('actions.dialog.missingWatch'), hint: '', icon: 'alert-triangle' } : watchOptions.value[0])
// plugins' programs offered as steps, after Curio's own
const stepTypes = computed(() => [...STEP_TYPES.map(([id, value]) => [id, t(`actions.steps.${id}`), value]), ...pluginActions('step').map((a) => [`plugin:${a.plugin}::${a.id}`, a.title, null])])
</script>

<template>
  <Dialog :visible="!!form" modal dismissableMask :header="form?.id ? $t('actions.dialog.editTitle') : $t('actions.dialog.createTitle')" :style="{ width: 'min(51rem, 94vw)' }" class="action-dialog" @update:visible="(v) => !v && close()">
    <div v-if="form" class="ad-body">
      <div class="head-row">
        <div class="ad-field grow">
          <label class="lbl">{{ $t('actions.dialog.name') }} <i>*</i></label>
          <InputGroup>
            <InputGroupAddon><button class="addon-btn" type="button" :aria-label="$t('actions.dialog.icon')" v-tooltip="$t('actions.dialog.icon')" @click="S.dialogs.icon = { kind: 'action', form, current: form.icon }"><AppIcon :name="form.icon || 'bolt'" :size="18" /></button></InputGroupAddon>
            <InputText v-model="form.name" v-focus :placeholder="$t('actions.dialog.namePlaceholder')" spellcheck="false" />
          </InputGroup>
        </div>
        <div class="ad-field keys">
          <label class="lbl">{{ $t('actions.dialog.shortcut') }}</label>
          <InputGroup>
            <InputText class="s-mono" :modelValue="keyText(form.shortcut, '+')" :placeholder="$t('actions.dialog.pressKeys')" readonly @keydown="recordKey" @focus="S.recordingKey = true" @blur="S.recordingKey = false" />
            <Button v-if="form.shortcut" severity="secondary" size="small" :aria-label="$t('settings.shortcuts.remove')" @click="form.shortcut = ''"><template #icon><AppIcon name="x" :size="14" /></template></Button>
          </InputGroup>
        </div>
      </div>

      <Message v-if="holders.length" severity="warn" :closable="false">{{ $t('actions.dialog.keyTaken', { key: keyText(form.shortcut, '+'), names: holderNames }) }}</Message>

      <div class="steps-card">
        <div class="steps-head">
          <span class="lbl">{{ $t('actions.dialog.steps') }} <i>*</i></span>
          <span class="grow" />
          <Button :label="$t('actions.dialog.addStep')" severity="secondary" size="small" @click="form.steps.push(newStep())"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
        </div>
        <div class="steps-list">
          <div v-for="(s, i) in form.steps" :key="i" class="step" :data-drop="'astep:' + i">
            <span class="grip" @pointerdown="dragStep($event, i)"><AppIcon name="grip-vertical" :size="16" class="faint" /></span>
            <Select v-model="s.type" :options="stepTypes" :optionLabel="(o) => o[1]" :optionValue="(o) => o[0]" :class="stepValue(s.type) ? 'step-type' : 'grow'" />
            <div v-if="stepValue(s.type) === 'tags'" class="pickbox" tabindex="0" role="button" @click="pickTags($event, s)" @keydown.enter.space.prevent="pickTags($event, s)">
              <AppChip v-for="tag in s.tags" :key="tag" :label="tag" :style="tagTint(tag)" removable @remove="s.tags.splice(s.tags.indexOf(tag), 1)" />
              <span v-if="!s.tags.length" class="faint">{{ $t('actions.dialog.chooseTags') }}</span>
            </div>
            <div v-else-if="stepValue(s.type) === 'folders'" class="pickbox" tabindex="0" role="button" @click="pickFolders($event, s)" @keydown.enter.space.prevent="pickFolders($event, s)">
              <AppChip v-for="f in s.folders" :key="f" :label="folderName(f)" v-tooltip="folderPathTip(f)" removable @remove="s.folders.splice(s.folders.indexOf(f), 1)" />
              <span v-if="!s.folders.length" class="faint">{{ $t('actions.dialog.chooseFolders') }}</span>
            </div>
            <template v-else-if="stepValue(s.type) === 'rating'">
              <Select v-model="s.ratingKind" :options="ratingKinds" optionLabel="label" optionValue="value" class="step-field">
                <template #value="{ value }"><span class="row tight"><AppIcon :name="ratingKindOf(value).icon" :size="15" /> {{ ratingKindOf(value).label }}</span></template>
                <template #option="{ option }"><span class="row tight"><AppIcon :name="option.icon" :size="15" /> {{ option.label }}</span></template>
              </Select>
              <Select v-if="(s.ratingKind || 'stars') === 'stars'" v-model="s.rating" :options="starOptions" optionLabel="label" optionValue="value" class="grow" />
              <Select v-else v-model="s.flag" :options="flagOptions" optionLabel="label" optionValue="value" class="grow" />
            </template>
            <InputText v-else-if="stepValue(s.type) === 'text'" v-model="s.text" class="grow" spellcheck="false" />
            <template v-else-if="stepValue(s.type) === 'field'">
              <AppGroupedSelect v-model="s.field" :groups="fieldGroups" :placeholder="$t('actions.dialog.field')" :showGroupHint="false" class="step-field" />
              <InputText v-model="s.value" class="grow" :placeholder="$t('actions.dialog.value')" spellcheck="false" />
            </template>
            <Select v-else-if="stepValue(s.type) === 'window'" v-model="s.window" :options="windowGroups" optionGroupLabel="label" optionGroupChildren="items" optionLabel="label" optionValue="value" scrollHeight="22rem" :placeholder="$t('actions.dialog.chooseWindow')" class="grow">
              <template #value="{ value, placeholder }">
                <span v-if="windowOf(value)" class="row tight ellipsis"><AppIcon :name="windowOf(value).icon" :size="15" /> {{ windowOf(value).label }}<span v-if="windowOf(value).hint" class="faint"> · {{ windowOf(value).hint }}</span></span>
                <span v-else class="faint">{{ placeholder }}</span>
              </template>
              <template #option="{ option }">
                <span class="row tight"><AppIcon :name="option.icon" :size="15" /> {{ option.label }}<span v-if="option.hint" class="faint"> · {{ option.hint }}</span></span>
              </template>
            </Select>
            <Select v-else-if="stepValue(s.type) === 'watch'" v-model="s.watch" :options="watchOptions" optionLabel="label" optionValue="value" scrollHeight="22rem" class="grow">
              <template #value="{ value }">
                <span class="row tight ellipsis"><AppIcon :name="watchOf(value).icon" :size="15" /> {{ watchOf(value).label }}<span v-if="watchOf(value).hint" class="faint ellipsis"> · {{ watchOf(value).hint }}</span></span>
              </template>
              <template #option="{ option }">
                <span class="row tight"><AppIcon :name="option.icon" :size="15" /> {{ option.label }}<span v-if="option.hint" class="faint"> · {{ option.hint }}</span></span>
              </template>
            </Select>
            <Button severity="secondary" size="small" class="step-btn" :disabled="form.steps.length < 2" :aria-label="$t('actions.dialog.removeStep')" @click="form.steps.splice(i, 1)"><template #icon><AppIcon name="minus" :size="15" /></template></Button>
            <Button severity="secondary" size="small" class="step-btn" :aria-label="$t('actions.dialog.addBelow')" @click="form.steps.splice(i + 1, 0, newStep())"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
          </div>
        </div>
      </div>
    </div>

    <template #footer>
      <Button :label="form?.id ? $t('common.saveChanges') : $t('actions.dialog.createTitle')" :disabled="!canSave" @click="save" />
      <Button :label="$t('common.cancel')" severity="secondary" @click="close" />
    </template>
  </Dialog>
</template>

<style scoped>
/* laid out as the smart folder rules are: one row per step, its kind, then what it takes */
.ad-body { display: flex; flex-direction: column; gap: calc(0.84rem * var(--g)); }
.head-row { display: flex; gap: calc(0.84rem * var(--g)); align-items: flex-end; }
.ad-field { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); min-width: 0; }
.keys { width: round(14.2rem, 1px); flex: none; }
.s-mono { font-size: 0.85rem; }
.lbl { font-size: 0.82rem; font-weight: 500; color: var(--text-muted); }
.lbl i { font-style: normal; color: var(--text-faint); }
.steps-card { background: var(--surface-2); border-radius: calc(8px * var(--r)); overflow: hidden; }
.steps-head { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); padding: calc(0.49rem * var(--g)) calc(0.77rem * var(--g)); background: var(--surface-3); }
.steps-head .lbl { color: var(--text); font-size: 0.92rem; }
.steps-list { display: flex; flex-direction: column; gap: calc(0.49rem * var(--g)); padding: calc(0.77rem * var(--g)); }
.step { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); }
.step.drop-hover { outline: 1px solid var(--accent); outline-offset: 2px; }
.step > .grow { min-width: 0; }
.grip { display: inline-flex; flex: none; cursor: grab; }
.step-type { width: round(13.2rem, 1px); flex: none; }
.step-field { width: round(10.2rem, 1px); flex: none; }
.tight { gap: calc(0.35rem * var(--g)); }
.pickbox { flex: 1; min-width: 0; display: flex; flex-wrap: wrap; align-items: center; gap: calc(0.35rem * var(--g)); min-height: var(--control-h); padding: 0.14rem calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); background: var(--input); border: 1px solid var(--input-border); cursor: pointer; }
.pickbox:focus { border-color: var(--accent); outline: 0; }
.step-btn { width: var(--control-h); min-width: var(--control-h); height: var(--control-h); padding: 0; flex: none; }
</style>
