<script setup>
import { computed, ref, watch } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import Dialog from 'openvue/dialog'
import Message from 'openvue/message'
import Select from 'openvue/select'
import SelectButton from 'openvue/selectbutton'
import { S } from '../app/state.js'
import { errorText } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import { listedRoot } from '../sidebar/sidebar.js'
import { openPicker, tagTint } from '../tags/tags.js'
import AppChip from '../shared/AppChip.vue'
import AppGroupedSelect from '../shared/AppGroupedSelect.vue'
import AppIcon from '../shared/AppIcon.vue'
import { t } from '../shared/i18n.js'
import { autoTransferOp, transferable } from './autoTransfer.js'

// One Auto-Transfer, a new one or one of the list; `saved` in it hears the list as it is then.
const asked = S.dialogs.autoTransfer
const e = ref(JSON.parse(JSON.stringify(asked)))
const problem = ref('')
const busy = ref(false)
const libraries = computed(transferable)
const at = (path) => libraries.value.find((l) => l.path === path)
// one no longer in the list is still named; the list shows a label that equals this as if nothing were chosen
const missing = (side) => (at(side.path) ? '' : side.name || t('settings.autoTransfer.chooseLibrary'))
const targets = computed(() => libraries.value.filter((l) => l.path !== e.value.from.path))

// what can be chosen of each library: the open one's is here, others are asked
const lists = ref({})
async function read(path) {
  const library = at(path)
  if (!library || lists.value[path]) return
  problem.value = ''
  try {
    lists.value[path] = S.libOpen && library.current && library.id ? S.sidebar : await autoTransferOp('sidebar', { library: path })
  } catch (x) {
    problem.value = errorText(x)
  }
}
watch(() => e.value.from.path, read, { immediate: true })
watch(() => e.value.to.path, read, { immediate: true })

const source = computed(() => lists.value[e.value.from.path])
const target = computed(() => lists.value[e.value.to.path])

// on a phone it is about the camera's photos, unless the person says otherwise
const CAMERA = /(^|[\\/])DCIM[\\/]Camera[\\/]?$/i
if (android && !asked.id && asked.what.kind === 'all') {
  watch(source, (s) => {
    const camera = s?.roots.find((r) => listedRoot(r) && CAMERA.test(r.path))
    if (camera) e.value.what = { kind: 'location', uid: camera.uid, name: camera.label }
  }, { immediate: true })
}

const pathOf = (all, x) => {
  const names = []
  for (let f = x; f && names.length < 64; f = all.get(f.parent_id)) names.unshift(f.name)
  return names.join(' / ')
}
const named = (list, kind, icon) => {
  const all = new Map(list.map((f) => [f.id, f]))
  return list.map((f) => ({ id: `${kind}:${f.uid}`, label: pathOf(all, f), icon: f.icon || icon }))
}
const ALL = 'all:'
const everything = computed(() => [{ id: ALL, label: t('settings.autoTransfer.what.all'), icon: 'books' }])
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
  get: () => `${e.value.what.kind}:${e.value.what.uid || ''}`,
  set: (id) => {
    const [kind, uid] = id.split(':')
    const name = kind === 'folder' ? source.value.folders.find((f) => f.uid === uid)?.name : groups.value.find((g) => g.id === kind)?.items.find((x) => x.id === id)?.label
    e.value.what = { kind, uid: uid || null, name: name || '' }
  },
})
// one that is gone, or whose library can't be asked, is still named
const placeholder = computed(() => e.value.what.name || t('settings.autoTransfer.what.choose'))

function chooseFrom(path) {
  e.value.from = { path }
  e.value.what = { kind: 'all', uid: null, name: '' }
  if (e.value.to.path === path) chooseTo(undefined)
}
function chooseTo(path) {
  e.value.to = { path }
  e.value.into = null
}

// a press beside the picker puts only the picker away
const PICKED_MS = 500
let picked = -PICKED_MS
const onClose = () => (picked = performance.now())
const close = () => performance.now() - picked > PICKED_MS && (S.dialogs.autoTransfer = null)
const folder = computed(() => target.value?.folders.find((f) => f.uid === e.value.into?.uid))
const pickFolder = (ev) => openPicker('folders', ev, { ids: [], byUid: true, lists: target.value, value: folder.value ? [folder.value.uid] : [], onPick: (r) => (e.value.into = { uid: r.uid, name: r.name }), onClose })
const pickTags = (ev) => openPicker('tags', ev, {
  value: [...e.value.tags], canCreate: true, lists: target.value, onClose,
  onToggle: (name) => (e.value.tags = e.value.tags.includes(name) ? e.value.tags.filter((x) => x !== name) : [...e.value.tags, name]),
})
const ways = computed(() => [{ moving: false, label: t('settings.autoTransfer.copy') }, { moving: true, label: t('settings.autoTransfer.move') }])

const side = (path) => {
  const l = at(path)
  return { computer: l?.computer?.id ?? null, library: l?.id || lists.value[path]?.id || '', name: l?.name || '' }
}
const complete = computed(() => !!at(e.value.from.path) && !!at(e.value.to.path) && (e.value.what.kind === 'all' || !!e.value.what.uid))
async function save() {
  busy.value = true
  problem.value = ''
  try {
    const { status: _, then: __, ...entry } = e.value
    const now = await autoTransferOp('save', { entry: { ...entry, from: side(entry.from.path), to: side(entry.to.path) } })
    asked.then?.(now)
    S.dialogs.autoTransfer = null
  } catch (x) {
    problem.value = errorText(x)
  }
  busy.value = false
}
</script>

<template>
  <Dialog visible modal :header="e.id ? $t('settings.autoTransfer.edit') : $t('settings.autoTransfer.new')" :style="{ width: '33.57rem' }" @update:visible="(v) => v || close()">
    <template v-if="libraries.length > 1">
      <Message v-if="problem" severity="error" class="note">{{ problem }}</Message>
      <div class="label first">{{ $t('settings.autoTransfer.from') }}</div>
      <Select :modelValue="at(e.from.path)?.path" :options="libraries" optionLabel="name" optionValue="path" fluid :placeholder="missing(e.from)" :aria-label="$t('settings.autoTransfer.from')" @update:modelValue="chooseFrom">
        <template #option="{ option }"><span class="row choice"><AppIcon :name="option.icon || 'books'" :size="17" :style="{ color: option.color || undefined }" /><span class="grow ellipsis">{{ option.name }}</span><span class="faint ellipsis">{{ option.computer?.name }}</span></span></template>
      </Select>
      <AppGroupedSelect v-model="what" :items="everything" :groups="groups" :placeholder="placeholder" :disabled="!source" :showGroupHint="false" fluid class="under" :ariaLabel="$t('settings.autoTransfer.what.label')" />

      <div class="label">{{ $t('settings.autoTransfer.to') }}</div>
      <Select :modelValue="at(e.to.path)?.path" :options="targets" optionLabel="name" optionValue="path" fluid :placeholder="missing(e.to)" :aria-label="$t('settings.autoTransfer.to')" @update:modelValue="chooseTo">
        <template #option="{ option }"><span class="row choice"><AppIcon :name="option.icon || 'books'" :size="17" :style="{ color: option.color || undefined }" /><span class="grow ellipsis">{{ option.name }}</span><span class="faint ellipsis">{{ option.computer?.name }}</span></span></template>
      </Select>
      <div class="row under">
        <Button class="grow pick" severity="secondary" outlined :disabled="!target" @click="pickFolder"><AppIcon :name="e.into ? folder?.icon || 'folder' : 'inbox'" :size="17" :style="{ color: folder?.color || undefined }" /><span class="ellipsis">{{ e.into ? folder?.name || e.into.name : $t('library.share.noFolder') }}</span></Button>
        <Button v-if="e.into" severity="secondary" text :aria-label="$t('library.share.clearFolder')" @click="e.into = null"><template #icon><AppIcon name="x" :size="17" /></template></Button>
      </div>

      <div class="label">{{ $t('settings.autoTransfer.how') }}</div>
      <SelectButton v-model="e.moving" :options="ways" optionLabel="label" optionValue="moving" :allowEmpty="false" :aria-label="$t('settings.autoTransfer.how')" />
      <p v-if="e.moving" class="hint">{{ at(e.from.path)?.computer ? $t('settings.autoTransfer.moveHintNetwork') : android ? $t('settings.autoTransfer.moveHintPhone') : $t('settings.autoTransfer.moveHint') }}</p>

      <div class="label">{{ $t('settings.autoTransfer.tags') }}</div>
      <div class="pickbox" :class="{ off: !target }" tabindex="0" role="button" :aria-label="$t('settings.autoTransfer.tags')" @click="target && pickTags($event)" @keydown.enter.space.prevent="target && pickTags($event)">
        <AppChip v-for="tag in e.tags" :key="tag" :label="tag" :style="tagTint(tag)" removable @remove="e.tags = e.tags.filter((x) => x !== tag)" />
        <span v-if="!e.tags.length" class="faint">{{ $t('actions.dialog.chooseTags') }}</span>
      </div>

      <label class="check"><Checkbox v-model="e.folders" binary /><span><span>{{ $t('settings.autoTransfer.folders') }}</span><span class="hint">{{ $t('settings.autoTransfer.foldersHint') }}</span></span></label>
      <label class="check"><Checkbox v-model="e.old" binary /><span><span>{{ $t('settings.autoTransfer.old') }}</span><span class="hint">{{ $t('settings.autoTransfer.oldHint') }}</span></span></label>
    </template>
    <p v-else class="about">{{ $t('settings.autoTransfer.oneLibrary') }}</p>

    <div class="row foot">
      <span class="grow" />
      <Button v-if="libraries.length > 1" :label="$t('common.save')" :loading="busy" :disabled="busy || !complete" @click="save" />
      <Button v-else :label="$t('library.network.add')" @click="S.dialogs.network = true" />
      <Button :label="$t('common.cancel')" severity="secondary" @click="close" />
    </div>
  </Dialog>
</template>

<style scoped>
.note { margin-bottom: calc(0.84rem * var(--g)); }
.about { margin: 0; color: var(--text-muted); }
.row { gap: calc(0.7rem * var(--g)); }
.choice { min-width: 0; width: 100%; }
.label { margin: calc(1.12rem * var(--g)) 0 calc(0.35rem * var(--g)); }
.label.first { margin-top: 0; }
.under { margin-top: calc(0.49rem * var(--g)); }
.pick { min-width: 0; justify-content: flex-start; color: var(--text); }
.pickbox { display: flex; flex-wrap: wrap; align-items: center; gap: calc(0.35rem * var(--g)); min-height: var(--control-h); padding: 0.14rem calc(0.56rem * var(--g)); border-radius: calc(6px * var(--r)); background: var(--input); border: 1px solid var(--input-border); cursor: pointer; }
.pickbox:focus { border-color: var(--accent); outline: 0; }
.pickbox.off { opacity: 0.55; }
.check { display: flex; align-items: flex-start; gap: calc(0.7rem * var(--g)); margin-top: calc(1.12rem * var(--g)); cursor: pointer; }
.check > span { display: flex; flex-direction: column; }
.hint { color: var(--text-muted); font-size: 0.92rem; }
p.hint { margin: calc(0.35rem * var(--g)) 0 0; }
.foot { margin-top: calc(1.4rem * var(--g)); }
</style>
