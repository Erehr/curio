<script setup>
import { computed, onMounted, ref, watch } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import Dialog from 'openvue/dialog'
import Message from 'openvue/message'
import RadioButton from 'openvue/radiobutton'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { errorText } from '../platform/ipc.js'
import { sizeText } from '../shared/numbers.js'
import { t } from '../shared/i18n.js'
import { copyOp, refreshKept } from './offline.js'

// Says what keeping something of another computer's library on this device takes, before it is fetched: chosen items or a folder (`chosen`, `name`), or a copy of the library (`mode`, with its `path` and `name`; `then` hears what is kept afterwards).
const asked = S.dialogs.offline
const form = ref('original')
const locations = ref(!!asked.locations)
const size = ref(null)
const problem = ref('')
const busy = ref(false)
const close = () => (S.dialogs.offline = null)
const everything = asked.mode === 'everything'

async function measure() {
  problem.value = ''
  size.value = await copyOp('size', { path: asked.path ?? null, mode: asked.mode ?? null, locations: locations.value, chosen: chosen() }).catch((e) => {
    problem.value = errorText(e)
    return null
  })
}
const chosen = () => (asked.chosen || []).map((c) => ({ kind: c.kind, uid: c.uid, form: form.value }))
onMounted(measure)
watch(locations, measure)

const files = computed(() => size.value?.chosen || { items: 0, bytes: 0, missing: 0 })
// the first copy of a library brings its database and thumbnails with it
const catalog = computed(() => (size.value?.database || 0) + (size.value?.thumbBytes || 0))
const bytes = computed(() => catalog.value + (asked.mode ? (everything ? files.value.bytes : 0) : form.value === 'original' ? files.value.bytes : 0))
const full = computed(() => size.value?.free != null && bytes.value > size.value.free)
const header = computed(() => {
  if (asked.mode) return t('library.kept.copyTitle', { name: asked.name })
  if (asked.name) return t('library.kept.namedTitle', { name: asked.name })
  return t('library.kept.title', { count: asked.chosen.length.toLocaleString() }, asked.chosen.length)
})
const about = computed(() => {
  if (asked.mode === 'catalog') return t('library.kept.aboutCatalog', { size: sizeText(bytes.value) })
  if (everything) return t('library.kept.aboutEverything', { count: files.value.items.toLocaleString(), size: sizeText(bytes.value) }, files.value.items)
  return t('library.kept.size', { count: files.value.items.toLocaleString(), size: sizeText(files.value.bytes) }, files.value.items)
})

async function ok() {
  busy.value = true
  try {
    const now = asked.mode ? await copyOp('set', { path: asked.path, mode: asked.mode, locations: locations.value }) : await copyOp('keep', { chosen: chosen() })
    asked.then?.(now)
    close()
    if (!asked.mode) toast(t('library.kept.started'))
    refreshKept()
  } catch (e) {
    problem.value = errorText(e)
  }
  busy.value = false
}
</script>

<template>
  <Dialog visible modal :header="header" :style="{ width: '33.57rem' }" @update:visible="(v) => v || close()">
    <Message v-if="problem" severity="error" class="note">{{ problem }}</Message>
    <template v-if="!asked.mode">
      <label class="choice"><RadioButton v-model="form" value="original" /><span><span>{{ $t('library.kept.original') }}</span><span class="hint">{{ $t('library.kept.originalHint') }}</span></span></label>
      <label class="choice"><RadioButton v-model="form" value="preview" /><span><span>{{ $t('library.kept.preview') }}</span><span class="hint">{{ $t('library.kept.previewHint') }}</span></span></label>
    </template>
    <p class="about" :class="{ faint: !size }">{{ size ? about : $t('library.kept.measuring') }}</p>
    <label v-if="everything" class="choice"><Checkbox v-model="locations" binary /><span><span>{{ $t('library.kept.locations') }}</span><span class="hint">{{ $t('library.kept.locationsHint') }}</span></span></label>
    <template v-if="size">
      <p v-if="files.missing" class="hint">{{ $t('library.kept.missing', { count: files.missing.toLocaleString() }, files.missing) }}</p>
      <p v-if="asked.name && !asked.mode" class="hint">{{ $t('library.kept.followed') }}</p>
      <p v-if="!asked.mode && size.database" class="hint">{{ $t('library.kept.turnsOn', { size: sizeText(catalog) }) }}</p>
      <Message v-if="full" severity="warn" class="note">{{ $t('library.kept.noSpace', { size: sizeText(size.free) }) }}</Message>
    </template>
    <div class="row foot"><span class="grow" /><Button :label="asked.mode ? $t('library.kept.copyOk') : $t('library.kept.keep')" :loading="busy" :disabled="busy || !size || full" @click="ok" /><Button :label="$t('common.cancel')" severity="secondary" @click="close" /></div>
  </Dialog>
</template>

<style scoped>
.note { margin-bottom: calc(0.84rem * var(--g)); }
.choice { display: flex; align-items: flex-start; gap: calc(0.7rem * var(--g)); margin-bottom: calc(0.84rem * var(--g)); cursor: pointer; }
.choice > span { display: flex; flex-direction: column; }
.about { margin: 0 0 calc(0.84rem * var(--g)); }
.hint { margin: 0 0 calc(0.42rem * var(--g)); color: var(--text-muted); font-size: 0.92rem; }
.choice .hint { margin: 0; }
.foot { margin-top: calc(1.12rem * var(--g)); }
</style>
