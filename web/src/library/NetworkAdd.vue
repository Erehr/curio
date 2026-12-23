<script setup>
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import Button from 'openvue/button'
import Dialog from 'openvue/dialog'
import InputText from 'openvue/inputtext'
import Message from 'openvue/message'
import { S } from '../app/state.js'
import { call, errorText } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import AppIcon from '../shared/AppIcon.vue'
import { openLibrary, refreshLibraries } from './lifecycle.js'
import NetworkAccess from './NetworkAccess.vue'
import NetworkScan from './NetworkScan.vue'

// Adds the libraries another computer shares: who is there, then signing in with its link or code, then what it has. A phone can scan the link, and may have to be allowed on the network first.
const given = ref('')
const code = ref('')
const problem = ref('')
const busy = ref(false)
// the computer found, and what it has once signed in there
const found = ref(null)
const added = ref(null)
// the app may not use the local network yet
const barred = ref(false)
const digits = computed(() => code.value.replace(/\D/g, ''))

const close = () => (S.dialogs.network = false)
onBeforeUnmount(() => (S.dialogs.scan = false))

async function step(work) {
  busy.value = true
  problem.value = ''
  await work().catch((e) => {
    code.value = ''
    if (e.code === 'local_network') barred.value = true
    else problem.value = errorText(e)
  })
  busy.value = false
}
const add = async (more) => {
  added.value = await call('network_op', { op: 'add', given: given.value, ...more })
  refreshLibraries()
}
const look = () => step(async () => {
  if (android && (await call('local_network', { ask: false })) !== 'allowed') return (barred.value = true)
  const there = await call('network_op', { op: 'find', given: given.value })
  if (there.invited) await add({})
  else found.value = there
})
function allowed() {
  barred.value = false
  if (!found.value) look()
}
function take(link) {
  S.dialogs.scan = false
  given.value = link
  found.value = added.value = null
  barred.value = false
}
function scanned(link) {
  take(link)
  look()
}
// a link that opened the app waits for a press, since any web page could have one
watch(() => S.dialogs.network?.given, (link) => link && take(link), { immediate: true })
const signIn = () => step(() => add({ code: digits.value, fingerprint: found.value.fingerprint }))
function open(l) {
  close()
  openLibrary(l.path)
}
</script>

<template>
  <Dialog visible modal :header="$t('library.network.add')" :style="{ width: '32.17rem' }" @update:visible="(v) => v || close()">
    <Message v-if="problem" severity="error" class="note">{{ problem }}</Message>

    <NetworkAccess v-if="barred" @allowed="allowed" />

    <template v-else-if="added">
      <p class="about">{{ added.libraries.length ? $t('library.network.added', { computer: added.name }) : $t('library.remote.noLibraries') }}</p>
      <div v-for="l in added.libraries" :key="l.path" class="row library">
        <AppIcon :name="l.icon || 'books'" :size="18" :style="{ color: l.color || undefined }" />
        <span class="grow ellipsis">{{ l.name }}</span>
        <Button :label="$t('library.network.open')" severity="secondary" size="small" @click="open(l)" />
      </div>
      <div class="row foot"><span class="grow" /><Button :label="$t('common.ok')" @click="close" /></div>
    </template>

    <form v-else-if="found" @submit.prevent="signIn">
      <p class="about">{{ $t('library.network.enterCode', { computer: found.name }) }}</p>
      <InputText v-model="code" v-focus fluid class="code" inputmode="numeric" autocomplete="off" maxlength="7" :aria-label="$t('library.remote.code')" />
      <template v-if="found.spoken">
        <p class="about">{{ $t('library.network.compare', { computer: found.name }) }}</p>
        <div class="fingerprint">{{ found.spoken }}</div>
      </template>
      <div class="row foot"><span class="grow" /><Button type="submit" :label="$t('library.remote.signIn')" :disabled="busy || digits.length !== 6" /><Button :label="$t('common.cancel')" severity="secondary" @click="close" /></div>
    </form>

    <form v-else @submit.prevent="look">
      <p class="about">{{ android ? $t('library.network.howPhone') : $t('library.network.how') }}</p>
      <Button v-if="android" type="button" :label="$t('library.network.scan.title')" fluid class="scan" :disabled="busy" @click="S.dialogs.scan = true"><template #icon><AppIcon name="qrcode" :size="18" /></template></Button>
      <div class="label">{{ $t('library.network.address') }}</div>
      <InputText v-model="given" v-focus="!android" fluid spellcheck="false" autocapitalize="off" :aria-label="$t('library.network.address')" />
      <div class="row foot"><span class="grow" /><Button type="submit" :label="$t('library.network.connect')" :severity="android ? 'secondary' : undefined" :loading="busy" :disabled="busy || !given.trim()" /><Button :label="$t('common.cancel')" severity="secondary" @click="close" /></div>
    </form>
  </Dialog>
  <NetworkScan v-if="S.dialogs.scan" @found="scanned" />
</template>

<style scoped>
.note { margin-bottom: calc(0.84rem * var(--g)); }
.about { margin: 0 0 calc(0.84rem * var(--g)); color: var(--text-muted); }
.scan { margin-bottom: calc(1.12rem * var(--g)); }
.label { margin-bottom: calc(0.35rem * var(--g)); }
.code { margin-bottom: calc(0.98rem * var(--g)); font-size: 1.3rem; letter-spacing: 0.3em; text-align: center; font-variant-numeric: tabular-nums; }
.fingerprint { font-size: 1.1rem; font-weight: 600; text-align: center; letter-spacing: 0.06em; font-variant-numeric: tabular-nums; }
.library { gap: calc(0.7rem * var(--g)); min-height: round(2.66rem, 1px); }
.foot { margin-top: calc(1.12rem * var(--g)); }
</style>
