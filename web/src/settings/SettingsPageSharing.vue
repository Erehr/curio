<script setup>
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'
import Button from 'openvue/button'
import InputGroup from 'openvue/inputgroup'
import InputText from 'openvue/inputtext'
import Message from 'openvue/message'
import Select from 'openvue/select'
import Tag from 'openvue/tag'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { call, errorText } from '../platform/ipc.js'
import { copyText } from '../platform/clipboard.js'
import { fmtDate, fmtDay } from '../display/listColumns.js'
import { ownLibraries } from '../library/lifecycle.js'
import AppIcon from '../shared/AppIcon.vue'
import SettingsPageSharingNetwork from './SettingsPageSharingNetwork.vue'
import { onSettingsRefresh, onSettingsReset, useSettingsData } from './settingsData.js'
import { t } from '../shared/i18n.js'

const { appCfg, setCfg, shown } = useSettingsData()
const WINDOWS = navigator.userAgent.includes('Windows')
const DEFAULT_PORT = 41735
const ADDRESS_START = 'https://'
const sharing = ref(null)
const failed = (e) => toast(errorText(e), 'error')

// counts the answers to each setting's changes: a field is made again with each, so it shows what is kept and not what was refused or put right
const answers = reactive({})
async function read(set = null) {
  try {
    sharing.value = await call('sharing_settings', { set })
  } catch (e) {
    failed(e)
    if (set) await read()
  }
  for (const k of Object.keys(set || {})) answers[k] = (answers[k] || 0) + 1
}
const set = (patch) => read(patch)
const open = () => (S.dialogs.prefs || S.prefsWindow) && shown('sharing')
watch(open, (on) => on && read(), { immediate: true })
onSettingsRefresh(() => open() && read())
onSettingsReset(() => set({ on: false }))

const STATUS = computed(() => ({ on: ['success', t('settings.sharing.status.on')], starting: ['secondary', t('settings.sharing.status.starting')], failed: ['danger', t('settings.sharing.status.failed')] })[sharing.value?.status])
const libraries = computed(() => ownLibraries().filter((l) => l.id))
const isShared = (l) => sharing.value.libraries.some((id) => id.toLowerCase() === l.id.toLowerCase())
const share = (l, on) => set({ libraries: [...sharing.value.libraries.filter((id) => id.toLowerCase() !== l.id.toLowerCase()), ...(on ? [l.id] : [])] })

// ------------------------------------------------------------------ adding a device
const invite = ref(null)
const link = ref('')
const left = ref(0)
const onlyHere = (address) => /^http:\/\/127\./.test(address)
const reachable = computed(() => sharing.value?.addresses.some((a) => !onlyHere(a)))
const links = computed(() => (invite.value?.links || []).map((l) => ({ ...l, address: l.link.split('/#')[0] })))
const chosen = computed(() => links.value.find((l) => l.link === link.value))
const codeShown = computed(() => invite.value?.code.replace(/(\d{3})(?=\d)/, '$1 '))
const minutes = computed(() => `${Math.floor(left.value / 60)}:${String(left.value % 60).padStart(2, '0')}`)

async function addDevice() {
  try {
    invite.value = await call('sharing_op', { op: 'invite', id: null })
    link.value = invite.value.links[0].link
    await read()
  } catch (e) {
    failed(e)
  }
}
async function stopAdding() {
  invite.value = null
  await call('sharing_op', { op: 'cancel', id: null }).catch(failed)
}
async function copyLink() {
  await copyText(link.value)
  toast(t('settings.sharing.add.copied'))
}

// the other device signs in on its own time, and the port may be taken over from another process of Curio's
const LOOK_MS = 1500
const looking = setInterval(async () => {
  if (!open()) return
  if (invite.value) left.value = Math.max(0, Math.round((invite.value.until - Date.now()) / 1000))
  if (!invite.value && sharing.value?.status !== 'starting') return
  const known = new Set(sharing.value.devices.map((d) => d.id))
  await read()
  if (!invite.value) return
  const added = sharing.value.devices.find((d) => !known.has(d.id))
  if (added) toast(t('settings.sharing.add.done', { name: added.name }))
  else if (!sharing.value.inviting) toast(t('settings.sharing.add.over'), 'warn')
  if (added || !sharing.value.inviting) invite.value = null
}, LOOK_MS)
watch(invite, (i) => (left.value = i ? Math.round((i.until - Date.now()) / 1000) : 0))
onBeforeUnmount(() => {
  clearInterval(looking)
  if (invite.value) stopAdding()
})

// ------------------------------------------------------------------ devices
const about = (d) => [t('settings.sharing.devices.seen', { date: fmtDate(d.seen) }), d.until ? t('settings.sharing.devices.until', { date: fmtDay(d.until) }) : ''].filter(Boolean).join(' · ')
const deviceIcon = (d) => (/iphone|android/i.test(d.name) ? 'device-mobile' : /ipad/i.test(d.name) ? 'device-tablet' : 'device-laptop')
function removeDevice(d) {
  S.dialogs.confirm = {
    title: t('settings.sharing.remove.title', { name: d.name }),
    body: t('settings.sharing.remove.body'),
    okLabel: t('common.remove'),
    ok: async () => {
      sharing.value = await call('sharing_op', { op: 'remove', id: d.id }).catch((e) => (failed(e), sharing.value))
    },
  }
}
</script>

<template>
  <template v-if="sharing">
    <section class="s-section">
      <div class="s-section-head"><span class="s-section-title">{{ $t('settings.sharing.title') }}</span></div>
      <Message v-if="sharing.status === 'failed'" severity="error" :closable="false">{{ $t('settings.sharing.portTaken', { port: String(sharing.port), problem: sharing.problem }) }}</Message>
      <div class="s-card">
        <div class="s-row">
          <div class="s-meta">
            <span class="s-label">{{ $t('settings.sharing.enable') }} <Tag v-if="STATUS" :severity="STATUS[0]" :value="STATUS[1]" /></span>
            <span class="s-desc">{{ $t('settings.sharing.about') }}</span>
          </div>
          <div class="s-ctrl"><ToggleSwitch :modelValue="sharing.on" :aria-label="$t('settings.sharing.enable')" @update:modelValue="(v) => set({ on: v })" /></div>
        </div>
        <template v-if="sharing.on">
          <div class="s-row">
            <div class="s-meta">
              <span class="s-label">{{ $t('settings.sharing.network') }}</span>
              <span class="s-desc">{{ $t('settings.sharing.networkHint') }} {{ WINDOWS && sharing.network ? $t('settings.sharing.firewall') : '' }}</span>
            </div>
            <div class="s-ctrl"><ToggleSwitch :modelValue="sharing.network" :aria-label="$t('settings.sharing.network')" @update:modelValue="(v) => set({ network: v })" /></div>
          </div>
          <div class="s-row">
            <div class="s-meta">
              <span class="s-label">{{ $t('settings.sharing.address') }}</span>
              <span class="s-desc">{{ $t('settings.sharing.addressHint', { port: String(sharing.port) }) }}</span>
            </div>
            <div class="s-ctrl w-md"><InputText :key="answers.address" :modelValue="sharing.address" class="s-mono" :placeholder="ADDRESS_START" :aria-label="$t('settings.sharing.address')" @change="(e) => set({ address: e.target.value })" /></div>
          </div>
          <div class="s-row">
            <div class="s-meta"><span class="s-label">{{ $t('settings.sharing.name') }}</span></div>
            <div class="s-ctrl w-md"><InputText :modelValue="sharing.name" :placeholder="sharing.shownName" :aria-label="$t('settings.sharing.name')" maxlength="80" @change="(e) => set({ name: e.target.value })" /></div>
          </div>
          <div class="s-row">
            <div class="s-meta"><span class="s-label">{{ $t('settings.api.service.port') }}</span></div>
            <div class="s-ctrl w-sm"><InputText :key="answers.port" :modelValue="String(sharing.port)" class="s-mono" :aria-label="$t('settings.api.service.port')" @change="(e) => set({ port: Number(e.target.value) || DEFAULT_PORT })" /></div>
          </div>
          <div v-if="appCfg" class="s-row">
            <div class="s-meta">
              <span class="s-label">{{ $t('settings.general.startup.autostart') }}</span>
              <span class="s-desc">{{ $t('settings.sharing.autostartHint') }}</span>
            </div>
            <div class="s-ctrl"><ToggleSwitch :modelValue="appCfg.autostart" :aria-label="$t('settings.general.startup.autostart')" @update:modelValue="(v) => setCfg({ autostart: v })" /></div>
          </div>
        </template>
      </div>
    </section>

    <template v-if="sharing.on">
      <section class="s-section">
        <div class="s-section-head"><span class="s-section-title">{{ $t('settings.sharing.libraries') }}</span></div>
        <div class="s-card">
          <div v-if="!libraries.length" class="s-empty">{{ $t('settings.sharing.noLibraries') }}</div>
          <div v-for="l in libraries" :key="l.id" class="s-row">
            <AppIcon :name="l.icon || 'books'" :size="17" :style="{ color: l.color || undefined }" class="row-ico" />
            <div class="s-meta"><span class="s-label">{{ l.name }}</span></div>
            <div class="s-ctrl"><ToggleSwitch :modelValue="isShared(l)" :aria-label="l.name" @update:modelValue="(v) => share(l, v)" /></div>
          </div>
        </div>
      </section>

      <section class="s-section">
        <div class="s-section-head">
          <span class="s-section-title">{{ $t('settings.sharing.devices.title') }} <Tag v-if="sharing.devices.length" severity="secondary" :value="String(sharing.devices.length)" /></span>
          <div class="s-section-actions">
            <Button :label="$t('settings.sharing.add.label')" size="small" severity="secondary" :disabled="!!invite || sharing.status !== 'on' || !sharing.libraries.length" @click="addDevice"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
          </div>
        </div>
        <Message v-if="!reachable" severity="warn" :closable="false">{{ $t('settings.sharing.onlyHere') }}</Message>

        <div v-if="invite" class="s-card">
          <div class="s-card-pad invite">
            <svg v-if="chosen?.qr && !onlyHere(chosen.link)" class="qr" :viewBox="`-3 -3 ${chosen.qr.size + 6} ${chosen.qr.size + 6}`" role="img" :aria-label="$t('settings.sharing.add.qr')"><path :d="chosen.qr.path" /></svg>
            <div class="invite-how">
              <p>{{ onlyHere(link) ? $t('settings.sharing.add.howHere') : $t('settings.sharing.add.how') }}</p>
              <InputGroup>
                <Select v-if="links.length > 1" v-model="link" :options="links" optionLabel="address" optionValue="link" class="s-mono" :aria-label="$t('settings.sharing.add.address')" />
                <InputText v-else class="s-mono" :modelValue="links[0].address" readonly :aria-label="$t('settings.sharing.add.address')" />
                <Button severity="secondary" size="small" v-tooltip="$t('settings.sharing.add.copy')" :aria-label="$t('settings.sharing.add.copy')" @click="copyLink"><template #icon><AppIcon name="copy" :size="15" /></template></Button>
              </InputGroup>
              <div v-if="!sharing.codeOver" class="invite-code">{{ codeShown }}</div>
              <Message v-else severity="warn" :closable="false">{{ $t('settings.sharing.add.codeOver') }}</Message>
              <span v-if="sharing.fingerprint" class="s-desc">{{ $t('settings.sharing.add.fingerprint') }} <span class="s-mono">{{ sharing.fingerprint }}</span></span>
              <span class="s-desc">{{ $t('settings.sharing.add.left', { time: minutes }) }}</span>
              <div class="s-actions"><Button :label="$t('common.cancel')" size="small" severity="secondary" @click="stopAdding" /></div>
            </div>
          </div>
        </div>

        <div class="s-card">
          <div v-if="!sharing.devices.length" class="s-empty">{{ $t('settings.sharing.devices.none') }}</div>
          <div v-for="d in sharing.devices" :key="d.id" class="s-row">
            <AppIcon :name="deviceIcon(d)" :size="17" class="faint row-ico" />
            <div class="s-meta">
              <span class="s-label">{{ d.name }}</span>
              <span class="s-desc">{{ about(d) }}</span>
            </div>
            <div class="s-ctrl"><Button severity="secondary" text size="small" v-tooltip="$t('common.remove')" :aria-label="$t('common.remove')" @click="removeDevice(d)"><template #icon><AppIcon name="trash" :size="15" /></template></Button></div>
          </div>
        </div>
      </section>
    </template>
    <SettingsPageSharingNetwork />
  </template>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.row-ico { flex: none; }
.invite { flex-direction: row; flex-wrap: wrap; align-items: center; gap: calc(1.4rem * var(--g)); }
.invite-how { flex: 1 1 18rem; min-width: 0; display: flex; flex-direction: column; gap: calc(0.77rem * var(--g)); }
.invite-code { font-size: 2rem; font-weight: 600; letter-spacing: 0.08em; font-variant-numeric: tabular-nums; }
/* black on white whatever the theme: some cameras read nothing else */
.qr { flex: none; width: round(12.6rem, 1px); height: round(12.6rem, 1px); background: #fff; fill: #000; border-radius: calc(6px * var(--r)); shape-rendering: crispEdges; }
</style>
