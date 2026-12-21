<script setup>
import { computed, onMounted, ref } from 'vue'
import Button from 'openvue/button'
import InputText from 'openvue/inputtext'
import Message from 'openvue/message'
import logo from '../../icons/logo.svg'
import { S } from '../app/state.js'
import { arrive, enterLibrary, signIn, signOut } from '../platform/webBridge.js'
import { errorText, saidText } from '../platform/ipc.js'
import { t } from '../shared/i18n.js'
import AppIcon from '../shared/AppIcon.vue'

// What a browser shows before a library: signing this device in, the libraries it may open, or why there is nothing to show.
const at = computed(() => S.remoteStart)
const code = ref('')
const name = ref(deviceName())
const problem = ref('')
const busy = ref(false)

function deviceName() {
  const ua = navigator.userAgent
  const find = (list) => list.find(([, re]) => re.test(ua))?.[0]
  const browser = find([['Edge', /Edg/], ['Opera', /OPR\//], ['Samsung Internet', /SamsungBrowser/], ['Firefox', /Firefox|FxiOS/], ['Chrome', /Chrome|CriOS/], ['Safari', /Safari/]])
  // an iPad says it is a Mac
  const system = /Macintosh/.test(ua) && navigator.maxTouchPoints > 1 ? 'iPad' : find([['iPhone', /iPhone/], ['iPad', /iPad/], ['Android', /Android/], ['Windows', /Windows/], ['Mac', /Macintosh/], ['Linux', /Linux/]])
  return browser && system ? t('library.remote.deviceName', { browser, system }) : browser || system || ''
}

/** Reads again what this page is to show; a single library opens by itself. */
async function look() {
  const next = await arrive()
  if (!next) return location.reload()
  S.remoteStart = next
  enterOnly()
}
function enterOnly() {
  const list = at.value.step === 'libraries' ? at.value.libraries : []
  if (list.length === 1 && list[0].available) enterLibrary(list[0].id)
}

const REFUSED = { wrong_code: (e) => t('library.remote.wrongCode', { count: e.left }, e.left), no_invite: () => t('library.remote.noInvite') }
async function enter(secret) {
  busy.value = true
  problem.value = ''
  try {
    await signIn(secret, name.value.trim() || deviceName())
    await look()
  } catch (e) {
    problem.value = REFUSED[e.code]?.(e) || saidText(e.said, errorText(e))
    code.value = ''
  }
  busy.value = false
}
async function retry() {
  busy.value = true
  await look()
  busy.value = false
}

onMounted(() => {
  document.title = 'Curio'
  // a link from Settings › Sharing carries the invitation after the #, good for one use
  const secret = location.hash.slice(1)
  if (secret) history.replaceState(null, '', location.pathname + location.search)
  if (at.value.step === 'signIn' && secret) enter(secret)
  else enterOnly()
})
</script>

<template>
  <main class="start">
    <img :src="logo" class="start-logo" alt="" />

    <form v-if="at.step === 'signIn'" class="start-part" @submit.prevent="enter(code)">
      <h1>{{ at.computer }}</h1>
      <p class="muted">{{ $t('library.remote.howTo') }}</p>
      <Message v-if="problem" severity="error">{{ problem }}</Message>
      <label class="start-field">
        <span class="start-label">{{ $t('library.remote.code') }}</span>
        <InputText v-model="code" v-focus class="start-code" inputmode="numeric" autocomplete="one-time-code" maxlength="7" />
      </label>
      <label class="start-field">
        <span class="start-label">{{ $t('library.remote.thisDevice') }}</span>
        <InputText v-model="name" maxlength="80" />
      </label>
      <Button type="submit" :label="$t('library.remote.signIn')" :disabled="busy || code.replace(/\D/g, '').length !== 6" />
    </form>

    <div v-else-if="at.step === 'libraries'" class="start-part">
      <h1>{{ at.computer }}</h1>
      <p v-if="!at.libraries.length" class="muted">{{ $t('library.remote.noLibraries') }}</p>
      <button v-for="l in at.libraries" :key="l.id" class="start-library" :disabled="!l.available" @click="enterLibrary(l.id)">
        <AppIcon :name="l.icon || 'books'" :size="20" :style="{ color: l.color || undefined }" />
        <span class="grow ellipsis">{{ l.name }}</span>
        <span v-if="!l.available" class="faint">{{ $t('library.remote.notThere') }}</span>
      </button>
      <div class="start-foot">
        <Button :label="$t('library.remote.refresh')" severity="secondary" text size="small" :disabled="busy" @click="retry" />
        <Button :label="$t('sidebar.menu.signOut')" severity="secondary" text size="small" @click="signOut" />
      </div>
    </div>

    <div v-else class="start-part">
      <h1>{{ $t('library.remote.cantOpen') }}</h1>
      <p class="muted">{{ saidText(at.error.said, errorText(at.error)) }}</p>
      <Button :label="$t('library.remote.retry')" :disabled="busy" @click="retry" />
    </div>
  </main>
</template>

<style scoped>
.start { position: fixed; inset: 0; overflow-y: auto; display: flex; flex-direction: column; align-items: center; justify-content: safe center; padding: calc(1.4rem * var(--g)); background: var(--bg); }
.start-logo { width: round(5.03rem, 1px); height: round(5.03rem, 1px); margin-bottom: calc(1.12rem * var(--g)); }
.start-part { display: flex; flex-direction: column; gap: calc(0.84rem * var(--g)); width: min(24rem, 100%); }
h1 { margin: 0; font-size: 1.3rem; font-weight: 600; text-align: center; overflow-wrap: anywhere; }
p { margin: 0; text-align: center; }
.start-field { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); }
.start-label { font-size: 0.92rem; color: var(--text-muted); }
.start-code { font-size: 1.3rem; letter-spacing: 0.3em; text-align: center; font-variant-numeric: tabular-nums; }
.start-library { display: flex; align-items: center; gap: calc(0.7rem * var(--g)); min-height: round(3.08rem, 1px); padding: 0 calc(0.91rem * var(--g)); border: 1px solid var(--border); border-radius: calc(8px * var(--r)); background: var(--surface-2); color: var(--text); font: inherit; text-align: left; cursor: pointer; }
.start-library:hover:not(:disabled) { background: var(--hover); }
.start-library:disabled { opacity: 0.6; cursor: default; }
.start-foot { display: flex; justify-content: space-between; }
</style>
