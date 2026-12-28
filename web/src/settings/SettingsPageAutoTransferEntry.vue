<script setup>
import { computed, ref, watch } from 'vue'
import Button from 'openvue/button'
import Message from 'openvue/message'
import Select from 'openvue/select'
import { S } from '../app/state.js'
import { errorText } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import { listedRoot } from '../sidebar/sidebar.js'
import { openPicker, tagTint } from '../tags/tags.js'
import { listsOf, NO_SIDE, sideOf, transferable } from '../library/autoTransfer.js'
import LibraryName from '../library/LibraryName.vue'
import AppChip from '../shared/AppChip.vue'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import AppIcon from '../shared/AppIcon.vue'
import { t } from '../shared/i18n.js'
import SettingsPageAutoOptions from './SettingsPageAutoOptions.vue'

// What an Auto-Transfer does, below its row in the list. Each choice is handed to the page at once, as there is nothing to apply.
const props = defineProps({ entry: { type: Object, required: true } })
const emit = defineEmits(['change', 'remove'])
const change = (patch) => emit('change', patch)
const problem = ref('')
const failed = (e) => (problem.value = errorText(e))

const libraries = computed(transferable)
const at = (path) => libraries.value.find((l) => l.path === path)
// one no longer in the list is still named; the list shows a label that equals this as if nothing were chosen
const missing = (side) => (at(side.path) ? '' : side.name || t('settings.autoTransfer.chooseLibrary'))
const targets = computed(() => libraries.value.filter((l) => l.path !== props.entry.from.path))

const lists = ref({})
async function read(path) {
  const library = at(path)
  if (!library || lists.value[path]) return
  problem.value = ''
  await listsOf(library).then((l) => (lists.value[path] = l), failed)
}
watch(() => props.entry.from.path, read, { immediate: true })
watch(() => props.entry.to.path, read, { immediate: true })
const source = computed(() => lists.value[props.entry.from.path])
const target = computed(() => lists.value[props.entry.to.path])

const pathOf = (all, x) => {
  const names = []
  for (let f = x; f && names.length < 64; f = all.get(f.parent_id)) names.unshift(f.name)
  return names.join(' / ')
}
const named = (list, kind, icon) => {
  const all = new Map(list.map((f) => [f.id, f]))
  return list.map((f) => ({ id: `${kind}:${f.uid}`, label: pathOf(all, f), icon: f.icon || icon }))
}
const everything = computed(() => [{ id: 'all:', label: t('settings.autoTransfer.what.all'), icon: 'books' }])
const groups = computed(() => {
  const s = source.value
  if (!s) return []
  return [
    { id: 'location', label: t('settings.autoTransfer.what.location'), icon: 'folder-share', items: s.roots.filter(listedRoot).map((r) => ({ id: `location:${r.uid}`, label: r.label, icon: r.icon || 'folder-share' })) },
    { id: 'folder', label: t('settings.autoTransfer.what.folder'), icon: 'folder', items: named(s.folders, 'folder', 'folder') },
    { id: 'smart', label: t('settings.autoTransfer.what.smart'), icon: 'layout-grid', items: named(s.smart, 'smart', 'layout-grid') },
  ].filter((g) => g.items.length)
})
const what = computed({
  get: () => `${props.entry.what.kind}:${props.entry.what.uid || ''}`,
  set: (id) => {
    const [kind, uid] = id.split(':')
    const name = kind === 'folder' ? source.value.folders.find((f) => f.uid === uid)?.name : groups.value.find((g) => g.id === kind)?.items.find((x) => x.id === id)?.label
    change({ what: { kind, uid: uid || null, name: name || '' } })
  },
})
// one that is gone, or whose library can't be asked, is still named
const placeholder = computed(() => props.entry.what.name || t('settings.autoTransfer.what.choose'))

const chooseFrom = (path) => sideOf(at(path)).then((from) => change({ from, what: { kind: 'all', uid: null, name: '' }, ...(props.entry.to.path === path && { to: NO_SIDE, into: null, on: false }) }), failed)
const chooseTo = (path) => sideOf(at(path)).then((to) => change({ to, into: null }), failed)
const ways = computed(() => [{ moving: false, label: t('settings.autoTransfer.copy') }, { moving: true, label: t('settings.autoTransfer.move') }])
const moveHint = computed(() => (at(props.entry.from.path)?.computer ? t('settings.autoTransfer.moveHintNetwork') : android ? t('settings.autoTransfer.moveHintPhone') : t('settings.autoTransfer.moveHint')))

// ------------------------------------------------------------------ options

const OPTIONS = ['folder', 'tags', 'folders', 'old', 'interval', 'delay']
const DEFAULTS = { folder: { into: null }, tags: { tags: [] }, folders: { folders: false }, old: { old: false }, interval: { interval: 'live' }, delay: { delay: 'off' } }
const isSet = (key, e) => ({ folder: !!e.into, tags: e.tags.length > 0, folders: e.folders, old: e.old, interval: !!e.interval && e.interval !== 'live', delay: !!e.delay && e.delay !== 'off' })[key]
const rows = ref([])
// another window may set one too
watch(() => props.entry, (e) => (rows.value = [...rows.value, ...OPTIONS.filter((k) => isSet(k, e) && !rows.value.includes(k))]), { immediate: true })
const optionName = (key) => t(`settings.autoTransfer.options.${key}`)
const reset = (key) => isSet(key, props.entry) && change(DEFAULTS[key])

const chosen = (values, name) => values.map((value) => ({ value, label: name(value) }))
const INTERVALS = ['live', '5m', '15m', '30m', '1h', '6h', '1d', 'manual']
const DELAYS = ['off', '1m', '5m', '15m', '30m', '1h', '1d']
const intervals = computed(() => chosen(INTERVALS, (v) => t(`settings.autoImport.interval.${v}`)))
const delays = computed(() => chosen(DELAYS, (v) => (v === 'off' ? t('settings.autoTransfer.noDelay') : t(`settings.autoImport.delay.${v}`))))
const keeps = computed(() => [{ value: false, label: t('settings.autoTransfer.folders.off') }, { value: true, label: t('settings.autoTransfer.folders.on') }])
const olds = computed(() => [{ value: false, label: t('settings.autoTransfer.old.off') }, { value: true, label: t('settings.autoTransfer.old.on') }])

const folder = computed(() => target.value?.folders.find((f) => f.uid === props.entry.into?.uid))
const pickFolder = (ev) => target.value && openPicker('folders', ev, { ids: [], byUid: true, lists: target.value, value: folder.value ? [folder.value.uid] : [], onPick: (r) => change({ into: { uid: r.uid, name: r.name } }) })
const without = (tag) => props.entry.tags.filter((x) => x !== tag)
const pickTags = (ev) => target.value && openPicker('tags', ev, { value: [...props.entry.tags], canCreate: true, lists: target.value, onToggle: (tag) => change({ tags: props.entry.tags.includes(tag) ? without(tag) : [...props.entry.tags, tag] }) })
</script>

<template>
  <div class="s-exp-body">
    <Message v-if="problem" severity="error" :closable="false">{{ problem }}</Message>
    <div class="s-form-grid">
      <div class="s-field">
        <span class="s-field-label">{{ $t('settings.autoTransfer.from') }}</span>
        <Select :modelValue="at(entry.from.path)?.path" :options="libraries" optionLabel="name" optionValue="path" fluid :placeholder="missing(entry.from)" :aria-label="$t('settings.autoTransfer.from')" @update:modelValue="chooseFrom">
          <template #value="{ value, placeholder: none }"><LibraryName v-if="value" :library="at(value)" /><template v-else>{{ none }}</template></template>
          <template #option="{ option }"><LibraryName :library="option" /></template>
        </Select>
      </div>
      <div class="s-field">
        <span class="s-field-label">{{ $t('settings.autoTransfer.what.label') }}</span>
        <AppGroupedSelect v-model="what" :items="everything" :groups="groups" :placeholder="placeholder" :disabled="!source" :showGroupHint="false" fluid :ariaLabel="$t('settings.autoTransfer.what.label')" />
      </div>
      <div class="s-field">
        <span class="s-field-label">{{ $t('settings.autoTransfer.to') }}</span>
        <Select :modelValue="at(entry.to.path)?.path" :options="targets" optionLabel="name" optionValue="path" fluid :placeholder="missing(entry.to)" :aria-label="$t('settings.autoTransfer.to')" @update:modelValue="chooseTo">
          <template #value="{ value, placeholder: none }"><LibraryName v-if="value" :library="at(value)" /><template v-else>{{ none }}</template></template>
          <template #option="{ option }"><LibraryName :library="option" /></template>
        </Select>
      </div>
      <div class="s-field">
        <span class="s-field-label">{{ $t('settings.autoImport.watch.action') }}</span>
        <Select :modelValue="entry.moving" :options="ways" optionLabel="label" optionValue="moving" fluid :aria-label="$t('settings.autoImport.watch.action')" @update:modelValue="(moving) => change({ moving })" />
      </div>
    </div>
    <span v-if="entry.moving" class="s-desc">{{ moveHint }}</span>

    <SettingsPageAutoOptions v-model="rows" :keys="OPTIONS" :label="optionName" :defaults="$t('settings.autoTransfer.optionsDefault')" @reset="reset">
      <template #default="{ option }">
        <div v-if="option === 'folder'" class="pickbox" :class="{ off: !target }" tabindex="0" role="button" :aria-label="optionName(option)" @click="pickFolder" @keydown.enter.space.prevent="pickFolder">
          <AppChip v-if="entry.into" :label="folder?.name || entry.into.name" removable @remove="change({ into: null })" />
          <span v-else class="faint">{{ $t('settings.autoImport.watch.chooseFolder') }}</span>
        </div>
        <div v-else-if="option === 'tags'" class="pickbox" :class="{ off: !target }" tabindex="0" role="button" :aria-label="optionName(option)" @click="pickTags" @keydown.enter.space.prevent="pickTags">
          <AppChip v-for="tag in entry.tags" :key="tag" :label="tag" :style="tagTint(tag)" removable @remove="change({ tags: without(tag) })" />
          <span v-if="!entry.tags.length" class="faint">{{ $t('actions.dialog.chooseTags') }}</span>
        </div>
        <Select v-else-if="option === 'folders'" :modelValue="entry.folders" :options="keeps" optionLabel="label" optionValue="value" fluid :aria-label="optionName(option)" @update:modelValue="(folders) => change({ folders })" />
        <Select v-else-if="option === 'old'" :modelValue="entry.old" :options="olds" optionLabel="label" optionValue="value" fluid :aria-label="optionName(option)" @update:modelValue="(old) => change({ old })" />
        <Select v-else-if="option === 'interval'" :modelValue="entry.interval || 'live'" :options="intervals" optionLabel="label" optionValue="value" fluid :aria-label="optionName(option)" @update:modelValue="(interval) => change({ interval })" />
        <Select v-else-if="option === 'delay'" :modelValue="entry.delay || 'off'" :options="delays" optionLabel="label" optionValue="value" fluid :aria-label="optionName(option)" @update:modelValue="(delay) => change({ delay })" />
      </template>
    </SettingsPageAutoOptions>

    <div class="s-actions end">
      <Button :label="$t('settings.autoTransfer.delete')" severity="danger" text size="small" @click="emit('remove')"><template #icon><AppIcon name="trash" :size="15" /></template></Button>
    </div>
  </div>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.pickbox.off { opacity: 0.55; }
.end { justify-content: flex-end; padding-top: calc(0.28rem * var(--g)); }
</style>
