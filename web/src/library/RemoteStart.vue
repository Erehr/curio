<script setup>
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import Button from 'openvue/button'
import InputText from 'openvue/inputtext'
import Message from 'openvue/message'
import logo from '../../icons/logo.svg'
import { S } from '../app/state.js'
import { android, arrive, browser, enterLibrary, signIn, signOut, windowed } from '../platform/webBridge.js'
import { call, errorText, saidText } from '../platform/ipc.js'
import { t } from '../shared/i18n.js'
import AppIcon from '../shared/AppIcon.vue'
import { openPrefs } from '../app/preferences.js'
import MacWindowButtons from '../app/MacWindowButtons.vue'
import TheDialogs from '../app/TheDialogs.vue'
import TheToasts from '../app/TheToasts.vue'
import WindowControls from '../app/WindowControls.vue'
import TagFolderPicker from '../tags/TagFolderPicker.vue'
import { openLibrary, openLibraryFolder } from './lifecycle.js'
import NetworkAccess from './NetworkAccess.vue'

// What shows before a library on another computer does: in a browser signing this device in and the libraries it may open, in the app for Android the libraries of the phone and of the computers added there while none is chosen, in both Curio's logo while the computer is awaited, and in all why there is nothing to show.
const at = computed(() => S.remoteStart)
const code = ref('')
const name = ref(deviceName())
const problem = ref('')
const busy = ref(false)
// an invitation is good for one use, so on Android the person first says whether the browser or the app is to have it
const onAndroid = /Android/.test(navigator.userAgent)
const invited = ref(null)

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
  invited.value = null
  busy.value = false
}
async function retry() {
  busy.value = true
  await look()
  busy.value = false
}
// a computer that was off or asleep may be back
const AGAIN_MS = 10000
const again = setInterval(() => at.value.step === 'problem' && at.value.error.code === 'unreachable' && !busy.value && !document.hidden && retry(), AGAIN_MS)
onBeforeUnmount(() => clearInterval(again))

// a window of Curio's can go on with another library
const others = computed(() => (browser ? [] : S.libraries.filter((l) => !l.current && l.exists && !l.openElsewhere)))

// the app shows its own first, then those of other computers, and which of these share nothing now
const computers = ref(null)
const groups = computed(() => [
  { id: 'local', name: t('library.phone.local'), libraries: S.libraries.filter((l) => !l.computer), bare: [] },
  { id: 'network', name: t('library.phone.network'), libraries: S.libraries.filter((l) => l.computer), bare: (computers.value || []).filter((c) => !c.libraries.length) },
].filter((g) => g.libraries.length || g.bare.length))
async function readComputers(ask) {
  const now = await call('network_libraries', { ask }).catch(() => null)
  if (now) computers.value = now.computers
}
/** Leaves the library that can't be opened for the list of them all. */
function choose() {
  S.remoteStart = { step: 'choose' }
  readComputers(true)
}
const barred = computed(() => android && at.value.step === 'problem' && at.value.error.code === 'local_network')
// allowed, and still nothing: it is tried again as any other problem
const allowed = ref(false)
function goOn() {
  allowed.value = true
  retry()
}
// a phone taken out of the pocket
const back = () => !document.hidden && at.value.step === 'problem' && ['unreachable', 'local_network'].includes(at.value.error.code) && !busy.value && (!barred.value || allowed.value) && retry()
if (android) {
  watch(() => S.libraries, () => readComputers(false))
  onMounted(async () => {
    document.addEventListener('visibilitychange', back)
    await readComputers(false)
    if (at.value.step === 'choose' && computers.value?.length) readComputers(true)
  })
  onBeforeUnmount(() => document.removeEventListener('visibilitychange', back))
}

/** Takes the invitation a link from Settings › Sharing carries after the #, good for one use, and then what only Curio itself asks for. */
function takeInvitation() {
  const given = location.hash
  const secret = given.slice(1).split('.')[0]
  if (secret) history.replaceState(null, '', location.pathname + location.search)
  if (at.value.step === 'signIn' && secret && onAndroid) invited.value = { secret, app: `curio:${location.origin}/${given}` }
  else if (at.value.step === 'signIn' && secret) enter(secret)
  else enterOnly()
}
onMounted(() => {
  if (!browser) return
  document.title = 'Curio'
  takeInvitation()
  // a link opened in a tab that is here already changes only what is after the #
  window.addEventListener('hashchange', takeInvitation)
})
onBeforeUnmount(() => window.removeEventListener('hashchange', takeInvitation))
</script>

<template>
  <div v-if="windowed" class="start-bar" data-window-drag><MacWindowButtons v-if="S.lights" /></div>
  <main class="start" :data-window-drag="windowed ? '' : null">
    <img :src="logo" class="start-logo" :class="{ waiting: at.step === 'wait' }" alt="" />

    <div v-if="invited" class="start-part">
      <h1>{{ at.computer }}</h1>
      <Button :label="$t('library.remote.inBrowser')" :disabled="busy" @click="enter(invited.secret)" />
      <Button as="a" class="to-app" :href="invited.app" :label="$t('library.remote.inApp')" severity="secondary" />
    </div>

    <form v-else-if="at.step === 'signIn'" class="start-part" @submit.prevent="enter(code)">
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

    <div v-else-if="at.step === 'problem'" class="start-part">
      <h1>{{ $t('library.remote.cantOpen') }}</h1>
      <NetworkAccess v-if="barred && !allowed" class="access" @allowed="goOn" />
      <template v-else>
      <p class="muted">{{ at.error.code === 'not_shared' ? $t('library.network.notShared') : saidText(at.error.said, errorText(at.error)) }}</p>
      <Button :label="$t('library.remote.retry')" :disabled="busy" @click="retry" />
      </template>
      <template v-if="windowed && others.length">
        <p class="muted">{{ $t('library.network.others') }}</p>
        <button v-for="l in others" :key="l.path" class="start-library" @click="openLibrary(l.path)">
          <AppIcon :name="l.icon || 'books'" :size="20" :style="{ color: l.color || undefined }" />
          <span class="grow ellipsis">{{ l.name }}</span>
          <AppIcon v-if="l.computer" name="network" :size="16" class="faint" />
        </button>
      </template>
      <Button v-if="windowed" :label="$t('sidebar.menu.settings')" severity="secondary" text size="small" @click="openPrefs('sharing')" />
      <Button v-if="android" :label="$t('library.remote.choose')" severity="secondary" text @click="choose" />
    </div>

    <div v-else-if="at.step === 'choose'" class="start-part">
      <p v-if="computers && !groups.length" class="muted">{{ $t('library.phone.about') }}</p>
      <section v-for="g in groups" :key="g.id" class="start-group">
        <h2>{{ g.name }}</h2>
        <button v-for="l in g.libraries" :key="l.path" class="start-library" @click="openLibrary(l.path)">
          <AppIcon :name="l.icon || 'books'" :size="20" :style="{ color: l.color || undefined }" />
          <span class="grow ellipsis">{{ l.name }}</span>
          <span v-if="l.computer" class="start-computer faint ellipsis">{{ l.computer.name }}</span>
        </button>
        <button v-for="c in g.bare" :key="c.id" class="start-library" disabled>
          <span class="grow ellipsis">{{ $t('settings.sharing.others.noLibraries') }}</span>
          <span class="start-computer faint ellipsis">{{ c.name }}</span>
        </button>
      </section>
      <template v-if="computers">
        <Button :label="$t('sidebar.menu.newLibrary')" :severity="groups.length ? 'secondary' : undefined" @click="S.dialogs.libName = { mode: 'new', name: $t('sidebar.newLibraryName') }" />
        <Button :label="$t('library.network.add')" severity="secondary" @click="S.dialogs.network = true" />
        <Button :label="$t('sidebar.menu.openLibraryFolder')" severity="secondary" @click="openLibraryFolder" />
        <Button :label="$t('sidebar.menu.settings')" severity="secondary" text size="small" @click="openPrefs(computers.length ? 'sharing' : null)" />
      </template>
    </div>
  </main>
  <template v-if="!browser"><WindowControls main /><TheToasts /></template>
  <!-- not while waiting: they are the library's too, and would start again as it opens -->
  <template v-if="android && at.step !== 'wait'"><TheDialogs /><TagFolderPicker /></template>
</template>

<style scoped>
.start { position: fixed; inset: 0; overflow-y: auto; display: flex; flex-direction: column; align-items: center; justify-content: safe center; padding: calc(1.4rem * var(--g)); background: var(--bg); }
.start-bar { position: fixed; z-index: 1; top: 0; left: 0; right: 0; display: flex; align-items: center; height: round(3.36rem, 1px); padding-left: var(--pane-pad); }
.start-logo { width: round(5.03rem, 1px); height: round(5.03rem, 1px); margin-bottom: calc(1.12rem * var(--g)); }
/* said by the logo alone, once the wait is one */
.waiting { margin-bottom: 0; animation: waiting 2s ease-in-out 1s infinite; }
@keyframes waiting { 50% { opacity: 0.4; } }
@media (prefers-reduced-motion: reduce) { .waiting { animation: none; } }
.start-part { display: flex; flex-direction: column; gap: calc(0.84rem * var(--g)); width: min(24rem, 100%); }
.to-app { text-decoration: none; }
h1 { margin: 0; font-size: 1.3rem; font-weight: 600; text-align: center; overflow-wrap: anywhere; }
p { margin: 0; text-align: center; }
.start-field { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); }
.start-label { font-size: 0.92rem; color: var(--text-muted); }
.start-code { font-size: 1.3rem; letter-spacing: 0.3em; text-align: center; font-variant-numeric: tabular-nums; }
.start-library { display: flex; align-items: center; gap: calc(0.7rem * var(--g)); min-height: round(3.08rem, 1px); padding: 0 calc(0.91rem * var(--g)); border: 1px solid var(--border); border-radius: calc(8px * var(--r)); background: var(--surface-2); color: var(--text); font: inherit; text-align: left; cursor: pointer; }
.start-library:hover:not(:disabled) { background: var(--hover); }
.start-library:disabled { opacity: 0.6; cursor: default; }
.start-computer { flex: none; max-width: 45%; }
.start-group { display: flex; flex-direction: column; gap: calc(0.56rem * var(--g)); }
h2 { margin: calc(0.56rem * var(--g)) 0 0; font-size: 1rem; font-weight: 600; color: var(--text-muted); overflow-wrap: anywhere; }
.start-foot { display: flex; justify-content: space-between; }
</style>
