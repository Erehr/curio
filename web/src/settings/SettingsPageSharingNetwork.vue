<script setup>
import { onBeforeUnmount, ref, watch } from 'vue'
import Button from 'openvue/button'
import Tag from 'openvue/tag'
import Slider from 'openvue/slider'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { leave } from '../library/shares.js'
import { toast } from '../app/notify.js'
import { call, errorText, on, saidText } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import { copyOp } from '../library/offline.js'
import { sizeText } from '../shared/numbers.js'
import AppIcon from '../shared/AppIcon.vue'
import SettingsPageSharingCopy from './SettingsPageSharingCopy.vue'
import { onSettingsRefresh, useSettingsData } from './settingsData.js'
import { t } from '../shared/i18n.js'

// The other direction of Sharing: the computers whose libraries this one lists.
const { shown } = useSettingsData()
const computers = ref([])
const failed = (e) => toast(errorText(e), 'error')
const open = () => (S.dialogs.prefs || S.prefsWindow) && shown('sharing')

let turn = 0
/** What is known at once, then what the computers say themselves, which takes as long as the slowest. */
async function read() {
  const mine = ++turn
  for (const ask of [false, true]) {
    const now = await call('network_libraries', { ask }).catch(failed)
    if (mine !== turn || !now) return
    computers.value = now.computers
    if (!now.computers.length) return
  }
}
watch(open, (on) => on && read(), { immediate: true })
onSettingsRefresh(() => open() && read())

// ------------------------------------------------------------------ what is kept of them here
const GB = 2 ** 30
const LIMIT_MOST = android ? 32 : 200
const copies = ref(null)
const limit = ref(0)
function takeCopies(now) {
  copies.value = now
  if (!saving) limit.value = Math.round(now.cache.limit / GB)
}
const readCopies = () => copyOp('list').then(takeCopies, () => {})
const copyOf = (l) => copies.value?.libraries.find((x) => x.path === l.path)
let saving = null
/** A slider tells of the end of a drag only, not of a click on its track or of a key. */
function saveLimit() {
  clearTimeout(saving)
  saving = setTimeout(() => {
    saving = null
    copyOp('cache', { limit: limit.value * GB }).then(takeCopies, failed)
  }, 400)
}
watch(open, (shows) => shows && readCopies(), { immediate: true })
let unfollow = null
on('copies', () => open() && readCopies()).then((off) => (unfollow = off))
onBeforeUnmount(() => unfollow?.())
watch(() => S.dialogs.network, (adding) => adding || (open() && read()))
onBeforeUnmount(() => turn++)

async function op(args) {
  turn++
  try {
    const now = await call('network_op', args)
    computers.value = now.computers.map((c) => ({ ...computers.value.find((x) => x.id === c.id), libraries: c.libraries }))
    return now
  } catch (e) {
    failed(e)
  }
}
const show = (c, l, on) => op({ op: 'show', id: c.id, library: l.id, show: on })
function remove(c) {
  const kept = c.libraries.map(copyOf).filter(Boolean)
  const lost = kept.reduce((n, x) => n + x.unsent + x.refused, 0)
  S.dialogs.confirm = {
    title: t('settings.sharing.remove.title', { name: c.name }),
    body: [kept.some((x) => x.mode !== 'off') ? t('settings.sharing.others.removeCopies') : t('settings.sharing.others.removeBody'), lost ? t('settings.sharing.others.removeUnsent', { count: lost.toLocaleString() }, lost) : ''].filter(Boolean).join(' '),
    okLabel: t('common.remove'),
    ok: async () => {
      const now = await op({ op: 'remove', id: c.id })
      // the library on show was one of its
      if (now?.left) return leave(now.signedOut === false ? t('settings.sharing.others.notSignedOut', { name: c.name }) : '')
      readCopies()
      if (now?.signedOut === false) toast(t('settings.sharing.others.notSignedOut', { name: c.name }), 'warn')
    },
  }
}
</script>

<template>
  <section class="s-section">
    <div class="s-section-head">
      <span class="s-section-title">{{ $t('settings.sharing.others.title') }}</span>
      <div class="s-section-actions"><Button :label="$t('library.network.add')" size="small" severity="secondary" @click="S.dialogs.network = true"><template #icon><AppIcon name="plus" :size="15" /></template></Button></div>
    </div>
    <div v-if="!computers.length" class="s-card"><div class="s-empty">{{ $t('settings.sharing.others.none') }}</div></div>
    <div v-for="c in computers" :key="c.id" class="s-card">
      <div class="s-row">
        <AppIcon name="device-desktop" :size="17" class="faint row-ico" />
        <div class="s-meta">
          <span class="s-label">{{ c.name }} <Tag v-if="c.reached === false" severity="warn" :value="$t('settings.sharing.others.unreached')" /></span>
          <span class="s-desc">{{ c.problem ? saidText(c.problem.said, c.problem.message) : c.address }}</span>
        </div>
        <div class="s-ctrl"><Button severity="secondary" text size="small" v-tooltip="$t('common.remove')" :aria-label="$t('common.remove')" @click="remove(c)"><template #icon><AppIcon name="trash" :size="15" /></template></Button></div>
      </div>
      <template v-for="l in c.libraries" :key="l.id">
        <div class="s-row">
          <AppIcon :name="l.icon || 'books'" :size="17" :style="{ color: l.color || undefined }" class="row-ico" />
          <div class="s-meta"><span class="s-label">{{ l.name }}</span></div>
          <div class="s-ctrl"><ToggleSwitch :modelValue="l.shown" :aria-label="$t('settings.sharing.others.show', { name: l.name })" @update:modelValue="(v) => show(c, l, v)" /></div>
        </div>
        <SettingsPageSharingCopy v-if="copyOf(l)" :library="l" :copy="copyOf(l)" @changed="takeCopies" />
      </template>
      <div v-if="!c.libraries.length" class="s-empty">{{ $t('settings.sharing.others.noLibraries') }}</div>
    </div>
    <div v-if="computers.length && copies" class="s-card">
      <div class="s-row">
        <div class="s-meta">
          <span class="s-label">{{ $t('settings.sharing.cache.label') }}</span>
          <span class="s-desc">{{ $t('settings.sharing.cache.hint', { size: sizeText(copies.cache.used) }) }}</span>
        </div>
        <div class="s-ctrl">
          <div class="s-slider-wrap">
            <Slider v-model="limit" :min="0" :max="LIMIT_MOST" :aria-label="$t('settings.sharing.cache.label')" @change="saveLimit" />
            <span class="s-slider-val">{{ $t('settings.sharing.cache.gb', { size: limit }) }}</span>
          </div>
        </div>
      </div>
      <div v-if="android" class="s-row">
        <div class="s-meta">
          <span class="s-label">{{ $t('settings.sharing.mobile.label') }}</span>
          <span class="s-desc">{{ $t('settings.sharing.mobile.hint') }}</span>
        </div>
        <div class="s-ctrl"><ToggleSwitch :modelValue="copies.mobile" :aria-label="$t('settings.sharing.mobile.label')" @update:modelValue="(on) => copyOp('mobile', { on }).then(takeCopies, failed)" /></div>
      </div>
    </div>
  </section>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.row-ico { flex: none; }
</style>
