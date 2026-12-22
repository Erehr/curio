<script setup>
import { computed, ref } from 'vue'
import Button from 'openvue/button'
import Dialog from 'openvue/dialog'
import InputText from 'openvue/inputtext'
import Message from 'openvue/message'
import { S } from '../app/state.js'
import { call, errorText } from '../platform/ipc.js'
import AppIcon from '../shared/AppIcon.vue'
import { openLibrary, refreshLibraries } from './lifecycle.js'

// Adds the libraries another computer shares: who is there, then signing in with its link or code, then what it has.
const given = ref('')
const code = ref('')
const problem = ref('')
const busy = ref(false)
// the computer found, and what it has once signed in there
const found = ref(null)
const added = ref(null)
const digits = computed(() => code.value.replace(/\D/g, ''))

const close = () => (S.dialogs.network = false)

async function step(work) {
  busy.value = true
  problem.value = ''
  await work().catch((e) => {
    problem.value = errorText(e)
    code.value = ''
  })
  busy.value = false
}
const add = async (more) => {
  added.value = await call('network_op', { op: 'add', given: given.value, ...more })
  refreshLibraries()
}
const look = () => step(async () => {
  const there = await call('network_op', { op: 'find', given: given.value })
  if (there.invited) await add({})
  else found.value = there
})
const signIn = () => step(() => add({ code: digits.value, fingerprint: found.value.fingerprint }))
function open(l) {
  close()
  openLibrary(l.path)
}
</script>

<template>
  <Dialog visible modal :header="$t('library.network.add')" :style="{ width: '32.17rem' }" @update:visible="(v) => v || close()">
    <Message v-if="problem" severity="error" class="note">{{ problem }}</Message>

    <template v-if="added">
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
      <p class="about">{{ $t('library.network.how') }}</p>
      <div class="label">{{ $t('library.network.address') }}</div>
      <InputText v-model="given" v-focus fluid spellcheck="false" />
      <div class="row foot"><span class="grow" /><Button type="submit" :label="$t('library.network.connect')" :loading="busy" :disabled="busy || !given.trim()" /><Button :label="$t('common.cancel')" severity="secondary" @click="close" /></div>
    </form>
  </Dialog>
</template>

<style scoped>
.note { margin-bottom: calc(0.84rem * var(--g)); }
.about { margin: 0 0 calc(0.84rem * var(--g)); color: var(--text-muted); }
.label { margin-bottom: calc(0.35rem * var(--g)); }
.code { margin-bottom: calc(0.98rem * var(--g)); font-size: 1.3rem; letter-spacing: 0.3em; text-align: center; font-variant-numeric: tabular-nums; }
.fingerprint { font-size: 1.1rem; font-weight: 600; text-align: center; letter-spacing: 0.06em; font-variant-numeric: tabular-nums; }
.library { gap: calc(0.7rem * var(--g)); min-height: round(2.66rem, 1px); }
.foot { margin-top: calc(1.12rem * var(--g)); }
</style>
