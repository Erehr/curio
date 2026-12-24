<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import Dialog from 'openvue/dialog'
import Message from 'openvue/message'
import { S } from '../app/state.js'
import { call, errorText } from '../platform/ipc.js'
import { listedRoot } from '../sidebar/sidebar.js'
import AppIcon from '../shared/AppIcon.vue'
import { pickFolder } from './lifecycle.js'
import { folderName, folderPlace, storageAccess } from './phoneStorage.js'

// Folders of the phone for the library to have as locations, those with photos first. Android has to let the app see them, and what the person allows is worked with; with `access` alone the dialog is over once that is settled. With `done` they are to import from, which asks for all files and answers the paths (`pickSources`).
const asked = S.dialogs.phoneFolders
const access = ref(null)
const refused = ref(false)
const folders = ref(null)
const chosen = ref([])
const problem = ref('')
const busy = ref(false)
const close = () => {
  asked.done?.([])
  S.dialogs.phoneFolders = null
}
const enough = computed(() => (asked.done ? access.value === 'all' : access.value !== 'nothing'))

async function look() {
  access.value = await storageAccess()
  if (enough.value) folders.value = await call('storage_folders', { files: !!asked.done })
}
const step = async (work) => {
  busy.value = true
  problem.value = ''
  await work().catch((e) => (problem.value = errorText(e)))
  busy.value = false
}
const allow = (what) => step(async () => {
  const now = await storageAccess(what)
  refused.value = now === 'nothing' || (what === 'all' && now !== 'all')
  if (asked.access && now !== 'nothing') return close()
  await look()
})
// back from Android's settings
const back = () => document.hidden || busy.value || step(look)
onMounted(() => {
  step(look)
  document.addEventListener('visibilitychange', back)
})
onBeforeUnmount(() => document.removeEventListener('visibilitychange', back))

const known = computed(() => asked.known ?? S.sidebar.roots.filter(listedRoot).map((r) => r.path))
const shown = computed(() => (folders.value || []).filter((f) => !known.value.some((k) => f.path === k || f.path.startsWith(k + '/'))))

watch(chosen, (all) => asked.one && all.length > 1 && (chosen.value = all.slice(-1)))

const add = (paths) => step(async () => {
  if (asked.done) asked.done(paths)
  else for (const path of paths) await call('location.add', { path, label: folderName(path), access: 'organize' })
  close()
})
const addOther = () => step(async () => {
  const path = await pickFolder()
  if (path) await add([path])
})
</script>

<template>
  <Dialog visible modal :header="asked.access ? $t('library.phone.storage.allowTitle') : asked.done ? $t('settings.autoImport.addFolder') : $t('sidebar.menu.addLocation')" :style="{ width: '33.57rem' }" @update:visible="(v) => v || close()">
    <Message v-if="problem" severity="error" class="note">{{ problem }}</Message>
    <template v-if="access && !enough">
      <p class="about">{{ asked.done ? $t('library.phone.storage.whyImport') : $t('library.phone.storage.why') }}</p>
      <Message v-if="refused" severity="warn" class="note">{{ $t('library.phone.storage.refused') }}</Message>
      <button class="way" :disabled="busy" @click="allow('all')">
        <AppIcon name="folders" :size="22" /><span><span>{{ $t('library.phone.storage.all') }}</span><span class="hint">{{ $t('library.phone.storage.allHint') }}</span></span>
      </button>
      <button v-if="!asked.done" class="way" :disabled="busy" @click="allow('pictures')">
        <AppIcon name="eye" :size="22" /><span><span>{{ $t('library.phone.storage.look') }}</span><span class="hint">{{ $t('library.phone.storage.lookHint') }}</span></span>
      </button>
      <div class="row foot"><Button v-if="refused" :label="$t('library.network.access.settings')" severity="secondary" text @click="call('app_settings').catch(() => {})" /><span class="grow" /><Button :label="$t('common.cancel')" severity="secondary" @click="close" /></div>
    </template>

    <template v-else-if="folders">
      <div v-if="access !== 'all'" class="row limited">
        <span class="grow">{{ access === 'chosen' ? $t('library.phone.storage.chosen') : $t('library.phone.storage.lookOnly') }}</span>
        <Button :label="$t('library.phone.storage.allowAll')" severity="secondary" size="small" :disabled="busy" @click="allow('all')" />
      </div>
      <Message v-if="refused" severity="warn" class="note">{{ $t('library.phone.storage.refused') }}</Message>
      <p v-if="!shown.length" class="about">{{ $t('library.phone.storage.none') }}</p>
      <label v-for="f in shown" :key="f.path" class="folder">
        <Checkbox v-model="chosen" :value="f.path" />
        <span class="grow ellipsis"><span class="ellipsis">{{ folderName(f.path) }}</span><span class="hint ellipsis">{{ folderPlace(f.path) }}</span></span>
        <span v-if="f.count" class="hint">{{ f.count.toLocaleString() }}</span>
      </label>
      <div class="row foot">
        <Button :label="$t('library.phone.storage.other')" severity="secondary" text :disabled="busy" @click="addOther" /><span class="grow" />
        <Button :label="$t('library.phone.storage.add')" :loading="busy" :disabled="busy || !chosen.length" @click="add(chosen)" /><Button :label="$t('common.cancel')" severity="secondary" @click="close" />
      </div>
    </template>
  </Dialog>
</template>

<style scoped>
.note { margin-bottom: calc(0.84rem * var(--g)); }
.about { margin: 0 0 calc(0.84rem * var(--g)); color: var(--text-muted); }
.hint { color: var(--text-muted); font-size: 0.92rem; }
.way { display: flex; align-items: center; gap: calc(0.98rem * var(--g)); width: 100%; margin-bottom: calc(0.7rem * var(--g)); padding: calc(0.84rem * var(--g)); border: 1px solid var(--border); border-radius: calc(8px * var(--r)); background: var(--surface-2); color: var(--text); text-align: start; cursor: pointer; }
.way:hover:not(:disabled) { background: var(--hover); }
.way > :first-child { flex: none; color: var(--text-muted); }
.way > span, .folder > .grow { display: flex; flex-direction: column; min-width: 0; }
.limited { gap: calc(0.7rem * var(--g)); margin-bottom: calc(0.7rem * var(--g)); }
.folder { display: flex; align-items: center; gap: calc(0.84rem * var(--g)); min-height: round(3.36rem, 1px); cursor: pointer; }
.foot { margin-top: calc(1.12rem * var(--g)); }
</style>
