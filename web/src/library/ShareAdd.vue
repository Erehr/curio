<script setup>
import { computed, ref } from 'vue'
import Button from 'openvue/button'
import Dialog from 'openvue/dialog'
import Select from 'openvue/select'
import { S } from '../app/state.js'
import { openPicker } from '../tags/tags.js'
import AppIcon from '../shared/AppIcon.vue'
import { fmtSize } from './itemSelectors.js'
import { dropShare, linksIn, saveShared, sendShared, shareLater } from './shares.js'

// Where files or a link another app gave go. The files need no connection: the app's shell sends them once the computer is there.
const share = S.dialogs.share
const links = linksIn(share.text)
const files = share.files
const NAMED = 3
const more = files.length - NAMED
const libraries = computed(() => S.libraries.filter((l) => l.exists).sort((a, b) => b.current - a.current))
const library = computed(() => libraries.value.find((l) => l.path === share.library) || libraries.value[0])
// only the open library's folders are known here
const here = computed(() => S.libOpen && (!files.length || library.value?.current))
const folder = computed(() => (here.value ? S.sidebar.folders.find((f) => f.id === share.folder) : null))
const busy = ref(false)

// a press beside the picker puts only the picker away
const PICKED_MS = 500
let picked = -PICKED_MS
const close = () => performance.now() - picked > PICKED_MS && shareLater()
const pickFolder = (e) => openPicker('folders', e, { ids: [], byId: true, value: folder.value ? [folder.value.id] : [], canCreate: true, onPick: (r) => (share.folder = r.id), onClose: () => (picked = performance.now()) })

async function add() {
  busy.value = true
  const what = { ...share, folder: folder.value?.id ?? null }
  await (files.length ? sendShared(what, library.value) : saveShared(what))
  busy.value = false
}
</script>

<template>
  <Dialog visible modal dismissableMask :header="files.length ? $t('library.share.files', { count: files.length }) : $t('library.share.links', { count: links.length })" :style="{ width: '32.17rem' }" @update:visible="(v) => v || close()">
    <div class="what">
      <div v-for="(f, i) in files.slice(0, NAMED)" :key="i" class="row"><span class="grow ellipsis">{{ f.name }}</span><span class="faint">{{ fmtSize(f.size) }}</span></div>
      <div v-if="files.length > 1" class="row faint"><span class="grow">{{ more > 0 ? $t('library.share.more', { count: more }) : '' }}</span><span>{{ $t('library.share.total', { size: fmtSize(files.reduce((n, f) => n + f.size, 0)) }) }}</span></div>
      <div v-for="l in files.length ? [] : links.slice(0, NAMED)" :key="l" class="link">{{ l }}</div>
    </div>

    <template v-if="files.length && library">
      <div class="label">{{ $t('sidebar.library') }}</div>
      <Select v-if="libraries.length > 1" :modelValue="library.path" :options="libraries" optionLabel="name" optionValue="path" fluid :aria-label="$t('sidebar.library')" @update:modelValue="(v) => (share.library = v)">
        <template #option="{ option }"><span class="row choice"><AppIcon :name="option.icon || 'books'" :size="17" :style="{ color: option.color || undefined }" /><span class="grow ellipsis">{{ option.name }}</span><span class="faint ellipsis">{{ option.computer?.name }}</span></span></template>
      </Select>
      <div v-else class="row choice"><AppIcon :name="library.icon || 'books'" :size="17" :style="{ color: library.color || undefined }" /><span class="grow ellipsis">{{ library.name }}</span></div>
    </template>

    <template v-if="here">
      <div class="label">{{ $t('library.share.folder') }}</div>
      <div class="row">
        <Button class="grow folder" severity="secondary" outlined @click="pickFolder"><AppIcon :name="folder ? folder.icon || 'folder' : 'inbox'" :size="17" :style="{ color: folder?.color || undefined }" /><span class="ellipsis">{{ folder ? folder.name : $t('library.share.noFolder') }}</span></Button>
        <Button v-if="folder" severity="secondary" text :aria-label="$t('library.share.clearFolder')" @click="share.folder = null"><template #icon><AppIcon name="x" :size="17" /></template></Button>
      </div>
    </template>
    <p v-else class="faint about">{{ !files.length ? $t('library.share.openFirst') : library ? $t('library.share.topLevel') : $t('library.share.addFirst') }}</p>

    <div class="row foot">
      <span class="grow" />
      <Button v-if="files.length && !library" :label="$t('library.network.add')" @click="S.dialogs.network = true" />
      <Button v-else :label="files.length ? $t('library.share.add') : $t('common.save')" :disabled="busy || (!files.length && !S.libOpen)" @click="add" />
      <Button :label="files.length ? $t('library.share.dont') : $t('library.share.dontSave')" severity="secondary" :disabled="busy" @click="dropShare" />
    </div>
  </Dialog>
</template>

<style scoped>
.what { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); }
.link { overflow-wrap: anywhere; }
.row { gap: calc(0.7rem * var(--g)); }
.choice { min-width: 0; width: 100%; }
.label { margin: calc(1.12rem * var(--g)) 0 calc(0.35rem * var(--g)); }
.folder { min-width: 0; justify-content: flex-start; }
.about { margin: calc(1.12rem * var(--g)) 0 0; }
.foot { margin-top: calc(1.12rem * var(--g)); }
</style>
