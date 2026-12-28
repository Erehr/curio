<script setup>
import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import Toast from 'openvue/toast'
import { useToast } from 'openvue/usetoast'
import Button from 'openvue/button'
import { S } from './state.js'
import { closeToast, run } from './notify.js'
import { errorText, saidText } from '../platform/ipc.js'
import AppIcon from '../shared/AppIcon.vue'
import { fmtTime } from '../formats/index.js'
import { englishText, t } from '../shared/i18n.js'
import { awayText, copying, hideCopying } from '../library/offline.js'
import { cancelUploads, onTheWay, queued } from '../library/uploads.js'
import { closed, moving } from '../library/phoneStorage.js'
import { againFailed, allowNetwork, forgetFailed } from '../library/shares.js'
import { fmtSize } from '../library/itemSelectors.js'
import { carried, stopCarrying } from '../library/transfers.js'
import { cancelDownloads, isDownloadChildJob, isDownloadJob, openDownloads } from '../tools/downloads.js'

// The notices and live import/job progress bars at the bottom right, and the thumbnails and reads still under way after files are added; progress toasts stay until finished or cancelled.
const NOTICE_MS = 5000
const ERROR_MS = 8000
const IMPORT_ID = 'curio-import'
const DOWNLOADS_ID = 'curio-downloads'
const UPLOADS_ID = 'curio-uploads'
const FAILED_ID = 'curio-failed'
const JOB_PREFIX = 'curio-job-'
// the progress of imports, jobs and background work shows in the main window alone; Settings and other windows, which follow the same status, keep only their own notices
const props = defineProps({ progress: { type: Boolean, default: false } })
const toast = useToast()
const shown = new Map()
const ours = (m) => S.toasts.find((x) => 'curio-' + x.id === m.id)

const importJob = computed(() => (props.progress ? S.status.import : null))
const dlStatus = computed(() => (props.progress ? S.status.downloads || null : null))
const dlOpen = computed(() => (dlStatus.value?.active || 0) + (dlStatus.value?.waiting || 0))
const dlBatch = reactive({ done: 0, left: 0, since: 0 })
// Remember download job ids while still present in S.status.jobs so a finishing download never flashes an individual toast between state and job completion.
const knownDlJobs = new Set()
const knownDlChildJobs = new Set()
watch(() => S.status, () => {
  const s = dlStatus.value
  for (const id of s?.jobs || []) knownDlJobs.add(id)
  for (const id of s?.childJobs || []) knownDlChildJobs.add(id)
  const live = new Set((S.status.jobs || []).map((j) => j.id))
  for (const id of knownDlJobs) if (!live.has(id)) knownDlJobs.delete(id)
  for (const id of knownDlChildJobs) if (!live.has(id)) knownDlChildJobs.delete(id)
}, { immediate: true })
watch(() => dlOpen.value, (left) => {
  if (!left) {
    Object.assign(dlBatch, { done: 0, left: 0, since: 0 })
    return
  }
  if (left < dlBatch.left) dlBatch.done += dlBatch.left - left
  dlBatch.left = left
  if (!dlBatch.since) dlBatch.since = Date.now()
}, { immediate: true })
const dlGroup = computed(() => {
  const left = dlOpen.value
  const total = dlBatch.done + left
  if (!left || total <= 1) return null
  const s = dlStatus.value
  const probing = (s?.probing || 0) >= left
  const sum = s?.progressSum || 0
  return {
    done: dlBatch.done,
    total,
    fraction: Math.min(1, (dlBatch.done + sum) / total),
    indeterminate: dlBatch.done === 0 && sum === 0,
    title: t(probing ? 'downloads.state.probing' : 'downloads.state.running'),
    started: dlBatch.since || Date.now(),
  }
})
const isDlJob = (id) => knownDlJobs.has(id) || !!dlStatus.value?.jobs?.includes(id) || isDownloadJob(id)
const jobs = computed(() => {
  if (!props.progress) return []
  const grouped = !!dlGroup.value
  const s = dlStatus.value
  const dlJobs = new Set(s?.jobs || [])
  const dlChildren = new Set(s?.childJobs || [])
  return (S.status.jobs || []).filter((j) => {
    if (dlChildren.has(j.id) || knownDlChildJobs.has(j.id) || isDownloadChildJob(j.id)) return false
    if (grouped && (dlJobs.has(j.id) || knownDlJobs.has(j.id) || isDownloadJob(j.id))) return false
    return true
  })
})
const jobOf = (m) => (typeof m.id === 'string' && m.id.startsWith(JOB_PREFIX) ? jobs.value.find((j) => JOB_PREFIX + j.id === m.id) : null)
const fraction = (done, total) => (total ? Math.min(1, done / total) : 0)

const clock = ref(Date.now())
let timer = null
// the elapsed time ticks only while an import or job is running
watch(() => !!(importJob.value || dlGroup.value || jobs.value.length || onTheWay.value.files || carried.value.length || copying.value), (busy) => {
  clearInterval(timer)
  timer = busy ? setInterval(() => (clock.value = Date.now()), 500) : null
  clock.value = Date.now()
}, { immediate: true })
onBeforeUnmount(() => clearInterval(timer))
const since = (started) => Math.max(0, (clock.value - started) / 1000)

// Rust titles Curio's own jobs in English (src/core/library/mod.rs, the duplicate finder's in src/core/api/operations/mod.rs)
const OWN_JOBS = ['metadata', 'duplicates']
const titleOf = (j) => {
  const own = OWN_JOBS.find((id) => englishText(`library.jobs.titles.${id}`) === j.title)
  return own ? t(`library.jobs.titles.${own}`) : j.title
}
const count = (j) => (j.total ? `${j.done.toLocaleString()}/${j.total.toLocaleString()}` : '')
function importLabel(j) {
  if (j.watch_id) {
    if (j.phase === 'checking') return j.name ? t('library.jobs.autoImportCheckingNamed', { name: j.name }) : t('library.jobs.autoImportChecking')
    return t('library.jobs.autoImport', { n: j.done.toLocaleString() + (j.total ? '/' + j.total.toLocaleString() : '') })
  }
  if (j.phase === 'checking') return t('library.jobs.checking')
  return t('library.jobs.adding', { n: j.done.toLocaleString() + (j.total ? '/' + j.total.toLocaleString() : '') })
}

// from when the notices are there, as some come while the page still starts
onMounted(() => watch(() => S.toasts.map((x) => x.id), (ids) => {
  for (const x of S.toasts) {
    const key = 'curio-' + x.id
    if (shown.has(key)) continue
    const m = { id: key, group: 'curio', severity: x.kind === 'error' || x.kind === 'warn' ? x.kind : 'info', styleClass: `toast ${x.kind}`, life: x.ms ?? (x.kind === 'error' ? ERROR_MS : NOTICE_MS), closable: true }
    shown.set(key, m)
    toast.add(m)
  }
  const active = new Set(ids.map((id) => 'curio-' + id))
  for (const [key, m] of shown) {
    if (key === IMPORT_ID || key === DOWNLOADS_ID || key === UPLOADS_ID || key === FAILED_ID || key === LINK_ID || key === COPYING_ID || key.startsWith(JOB_PREFIX) || key.startsWith(BACKGROUND_PREFIX) || key.startsWith(CARRIED_PREFIX) || active.has(key)) continue
    shown.delete(key)
    toast.remove(m)
  }
}, { immediate: true }))

watch(() => !!importJob.value, (active) => {
  if (active && !shown.has(IMPORT_ID)) {
    const m = { id: IMPORT_ID, group: 'curio', severity: 'info', styleClass: 'toast progress', closable: false }
    shown.set(IMPORT_ID, m)
    toast.add(m)
  } else if (!active && shown.has(IMPORT_ID)) {
    const m = shown.get(IMPORT_ID)
    shown.delete(IMPORT_ID)
    toast.remove(m)
  }
}, { immediate: true })

watch(() => !!dlGroup.value, (active) => {
  if (active && !shown.has(DOWNLOADS_ID)) {
    const m = { id: DOWNLOADS_ID, group: 'curio', severity: 'info', styleClass: 'toast progress', closable: false }
    shown.set(DOWNLOADS_ID, m)
    toast.add(m)
  } else if (!active && shown.has(DOWNLOADS_ID)) {
    const m = shown.get(DOWNLOADS_ID)
    shown.delete(DOWNLOADS_ID)
    toast.remove(m)
  }
}, { immediate: true })

// files on their way from this device
const upCount = ({ files, done, bytes, sent }) => (files === 1 ? `${fmtSize(sent)}/${fmtSize(bytes)}` : `${done.toLocaleString()}/${files.toLocaleString()}`)
const WAITS = { unreachable: () => t('library.uploads.waiting'), local_network: () => t('library.uploads.notAllowed'), storage: () => t('library.uploads.phoneFull') }
const upLabel = (u) => WAITS[u.waiting]?.() ?? t('library.uploads.sending', { count: u.files, name: u.name })
watch(() => !!onTheWay.value.files, (active) => {
  if (active === shown.has(UPLOADS_ID)) return
  if (active) {
    const m = { id: UPLOADS_ID, group: 'curio', severity: 'info', styleClass: 'toast progress', closable: false }
    shown.set(UPLOADS_ID, m)
    toast.add(m)
  } else {
    toast.remove(shown.get(UPLOADS_ID))
    shown.delete(UPLOADS_ID)
  }
}, { immediate: true })

// those the app for Android couldn't add stay until the person has decided
const failedText = () => t('library.uploads.failed', { count: queued.failed.length, name: queued.failed[0]?.name, error: saidText(queued.failed[0]?.error?.said, errorText(queued.failed[0]?.error)) })
watch(() => !!queued.failed.length, (some) => {
  if (some === shown.has(FAILED_ID)) return
  if (some) {
    const m = { id: FAILED_ID, group: 'curio', severity: 'error', styleClass: 'toast error', closable: false }
    shown.set(FAILED_ID, m)
    toast.add(m)
  } else {
    toast.remove(shown.get(FAILED_ID))
    shown.delete(FAILED_ID)
  }
}, { immediate: true })

watch(() => jobs.value.map((j) => j.id), (ids) => {
  for (const id of ids) {
    const key = JOB_PREFIX + id
    if (shown.has(key)) continue
    const m = { id: key, group: 'curio', severity: 'info', styleClass: 'toast progress', closable: false }
    shown.set(key, m)
    toast.add(m)
  }
  const active = new Set(ids.map((id) => JOB_PREFIX + id))
  for (const [key, m] of shown) {
    if (!key.startsWith(JOB_PREFIX) || active.has(key)) continue
    shown.delete(key)
    toast.remove(m)
  }
}, { immediate: true })

// assets on their way between libraries of which one is on another computer
const CARRIED_PREFIX = 'curio-carried-'
const carriedOf = (m) => (typeof m.id === 'string' && m.id.startsWith(CARRIED_PREFIX) ? carried.value.find((x) => CARRIED_PREFIX + x.id === m.id) : null)
const carriedTitle = (x) => (x.moving ? t('library.transfer.moving', { name: x.toName }) : t('library.transfer.copying', { name: x.toName }))
const carriedNow = (x) => (x.stopping ? t('library.transfer.stopping') : x.waiting ? (WAITS[x.waiting.code]?.() ?? saidText(x.waiting.said, x.waiting.message)) : x.name)
onMounted(() => watch(() => (props.progress ? carried.value.map((x) => CARRIED_PREFIX + x.id) : []), (keys) => {
  for (const key of keys) showBackground(key, true)
  for (const key of [...shown.keys()]) if (key.startsWith(CARRIED_PREFIX) && !keys.includes(key)) showBackground(key, false)
}, { immediate: true }))

// files of a network library on their way to this device, for its copy
const COPYING_ID = 'curio-copying'
const copyCount = ({ done, total, counted }) => (counted ? `${done.toLocaleString()}/${total.toLocaleString()}` : `${fmtSize(done)}/${fmtSize(total)}`)
onMounted(() => watch(() => props.progress && !!copying.value?.shown, (on) => showBackground(COPYING_ID, on), { immediate: true }))

// the computer with the library can't be reached, said once each time it goes: the library switcher keeps an icon until it is back
const LINK_ID = 'curio-link'
// a computer slow to answer as a window opens is often there a moment later
const LINK_AFTER_MS = 4000
let telling = null
function tellLink(gone) {
  clearTimeout(telling)
  // one that asks for something waits to be closed
  if (gone) telling = setTimeout(() => stand(LINK_ID, true, S.copyFrom ? 'info' : 'warn', { closable: true, life: S.linkBarred ? undefined : ERROR_MS }), LINK_AFTER_MS)
  else stand(LINK_ID, false)
}
onBeforeUnmount(() => clearTimeout(telling))
// from when the notices are there, as a window may open on a copy
onMounted(() => watch(() => !!awayText.value, tellLink, { immediate: true }))

// a library of the phone: Android no longer lets the app see the photos of its locations, or it is on its way to another place
const CLOSED_ID = 'curio-closed'
const MOVING_ID = 'curio-moving'
onMounted(() => watch(closed, (on) => stand(CLOSED_ID, on, 'warn', { closable: true }), { immediate: true }))
watch(moving, (on) => stand(MOVING_ID, on, 'info'))

/** Shows a notice for as long as what it says is so. */
function stand(id, on, severity = 'warn', more = { closable: false }) {
  if (on && !shown.has(id)) {
    const m = { id, group: 'curio', severity, styleClass: `toast ${severity}`, ...more }
    shown.set(id, m)
    toast.add(m)
  } else if (!on && shown.has(id)) {
    toast.remove(shown.get(id))
    shown.delete(id)
  }
}

// what is still made after files are added, which has no job of its own: thumbnails, and files read by plugin pages (a comic's pages)
// shown once it has gone on a while, as how much is done of all that has waited since it began; hidden by the user until it next ends
const BACKGROUND_PREFIX = 'curio-background-'
const BACKGROUND_AFTER_MS = 5000
const background = reactive({ thumbs: { done: 0, left: 0, since: 0, hidden: false }, reads: { done: 0, left: 0, since: 0, hidden: false } })
const leftOf = (kind) => (!props.progress ? 0 : kind === 'thumbs' ? (S.status.thumbs || 0) + (S.status.pageThumbs || 0) : S.status.reads || 0)
// a rescan's "Reading metadata" job already shows the reading
const readingJob = () => jobs.value.some((j) => j.title === englishText('library.jobs.titles.metadata'))
const backgroundKind = (m) => (typeof m.id === 'string' && m.id.startsWith(BACKGROUND_PREFIX) ? m.id.slice(BACKGROUND_PREFIX.length) : null)
const backgroundTitle = (kind) => (kind === 'thumbs' ? t('library.jobs.thumbnails') : t('library.jobs.titles.metadata'))
const backgroundCount = (b) => `${b.done.toLocaleString()}/${(b.done + b.left).toLocaleString()}`
function showBackground(key, on) {
  if (on && !shown.has(key)) {
    const m = { id: key, group: 'curio', severity: 'info', styleClass: 'toast progress', closable: false }
    shown.set(key, m)
    toast.add(m)
  } else if (!on && shown.has(key)) {
    toast.remove(shown.get(key))
    shown.delete(key)
  }
}
// the status is asked for every second, each answer a new object
watch(() => S.status, () => {
  const now = Date.now()
  for (const kind of Object.keys(background)) {
    const b = background[kind]
    const left = leftOf(kind)
    if (left < b.left) b.done += b.left - left
    b.left = left
    if (!left) Object.assign(b, { done: 0, since: 0, hidden: false })
    else if (!b.since) b.since = now
    // while files are still being added, their bar says enough
    showBackground(BACKGROUND_PREFIX + kind, left > 0 && !b.hidden && !importJob.value && now - b.since >= BACKGROUND_AFTER_MS && !(kind === 'reads' && readingJob()))
  }
}, { immediate: true })
function hideBackground(kind) {
  background[kind].hidden = true
  showBackground(BACKGROUND_PREFIX + kind, false)
}

function done({ message }) {
  const x = ours(message)
  if (x) closeToast(x.id)
}
function undo(message) {
  const x = ours(message)
  if (!x) return
  closeToast(x.id)
  x.undo()
}
</script>

<template>
  <!-- without the attribute the first notice would take the keyboard focus -->
  <Toast class="app-toasts" group="curio" position="bottom-right" :baseZIndex="2000" :closeButtonProps="{ autofocus: null }" @close="done" @lifeEnd="done">
    <template #message="{ message }">
      <template v-if="message.id === IMPORT_ID && importJob">
        <div class="toast-fill" :class="{ endless: !importJob.total }" :style="{ width: fraction(importJob.done, importJob.total) * 100 + '%' }" />
        <span class="toast-progress-text">
          <span class="ellipsis">{{ importLabel(importJob) }}</span>
          <span class="mono toast-time">({{ fmtTime(since(importJob.started)) }})</span>
        </span>
        <button v-if="S.can.manage" class="toast-action" v-tooltip.top="$t('library.jobs.stop')" :aria-label="$t('library.jobs.stop')" @click="run('cancel_import')"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="message.id === UPLOADS_ID">
        <div class="toast-fill" :style="{ width: fraction(onTheWay.sent, onTheWay.bytes) * 100 + '%' }" />
        <span class="toast-progress-text">
          <span class="ellipsis">{{ upLabel(onTheWay) }}</span>
          <span class="mono toast-time">{{ upCount(onTheWay) }}<template v-if="!onTheWay.waiting"> ({{ fmtTime(since(onTheWay.since)) }})</template></span>
        </span>
        <Button v-if="onTheWay.waiting === 'local_network'" class="toast-button" :label="$t('library.network.access.allow')" severity="secondary" size="small" @click="allowNetwork" />
        <button class="toast-action" v-tooltip.top="$t('library.uploads.stop')" :aria-label="$t('library.uploads.stop')" @click="cancelUploads"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="message.id === FAILED_ID">
        <AppIcon name="alert-circle-filled" :size="18" class="toast-state" />
        <span class="text">{{ queued.failed.length ? failedText() : '' }}</span>
        <button class="toast-action" v-tooltip.top="$t('library.remote.retry')" :aria-label="$t('library.remote.retry')" @click="againFailed"><AppIcon name="refresh" :size="15" /></button>
        <button class="toast-action" v-tooltip.top="$t('library.uploads.forget')" :aria-label="$t('library.uploads.forget')" @click="forgetFailed"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="message.id === DOWNLOADS_ID && dlGroup">
        <div class="toast-fill" :class="{ endless: dlGroup.indeterminate }" :style="{ width: dlGroup.fraction * 100 + '%' }" />
        <span class="toast-progress-text toast-clickable" data-downloads="group" @click="openDownloads()">
          <span class="toast-job-title">{{ dlGroup.title }}</span>
          <span class="mono toast-time">{{ dlGroup.done.toLocaleString() }}/{{ dlGroup.total.toLocaleString() }} ({{ fmtTime(since(dlGroup.started)) }})</span>
        </span>
        <button class="toast-action" v-tooltip.top="$t('downloads.cancelAll')" :aria-label="$t('downloads.cancelAll')" @click="cancelDownloads(null, true)"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="jobOf(message)">
        <div class="toast-fill" :class="{ endless: !jobOf(message).total }" :style="{ width: fraction(jobOf(message).done, jobOf(message).total) * 100 + '%' }" />
        <span class="toast-progress-text" :class="{ 'toast-clickable': isDlJob(jobOf(message).id) }" :data-job="jobOf(message).id" @click="isDlJob(jobOf(message).id) && openDownloads()">
          <span class="toast-job-title">{{ titleOf(jobOf(message)) }}</span>
          <span v-if="jobOf(message).text" class="toast-job-sub">{{ jobOf(message).text }}</span>
          <span class="mono toast-time">{{ count(jobOf(message)) }} ({{ fmtTime(since(jobOf(message).started)) }})</span>
        </span>
        <button class="toast-action" v-tooltip.top="$t('library.jobs.cancel')" :aria-label="$t('library.jobs.cancelNamed', { name: titleOf(jobOf(message)) })" @click="run('job.cancel', { job: jobOf(message).id })"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="backgroundKind(message)">
        <div class="toast-fill" :style="{ width: fraction(background[backgroundKind(message)].done, background[backgroundKind(message)].done + background[backgroundKind(message)].left) * 100 + '%' }" />
        <span class="toast-progress-text" :data-background="backgroundKind(message)">
          <span class="toast-job-title">{{ backgroundTitle(backgroundKind(message)) }}</span>
          <span class="mono toast-time">{{ backgroundCount(background[backgroundKind(message)]) }}</span>
        </span>
        <button class="toast-action" v-tooltip.top="$t('library.jobs.hide')" :aria-label="$t('library.jobs.hide')" @click="hideBackground(backgroundKind(message))"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="carriedOf(message)">
        <div class="toast-fill" :style="{ width: (carriedOf(message).bytes ? fraction(carriedOf(message).sent, carriedOf(message).bytes) : fraction(carriedOf(message).done, carriedOf(message).total)) * 100 + '%' }" />
        <span class="toast-progress-text" :data-carried="carriedOf(message).id">
          <span class="toast-job-title">{{ carriedTitle(carriedOf(message)) }}</span>
          <span class="toast-job-sub">{{ carriedNow(carriedOf(message)) }}</span>
          <span class="mono toast-time">{{ carriedOf(message).done.toLocaleString() }}/{{ carriedOf(message).total.toLocaleString() }}<template v-if="!carriedOf(message).waiting"> ({{ fmtTime(since(carriedOf(message).at)) }})</template></span>
        </span>
        <button v-if="!carriedOf(message).stopping" class="toast-action" v-tooltip.top="$t('library.transfer.stop')" :aria-label="$t('library.transfer.stop')" @click="stopCarrying(carriedOf(message))"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="message.id === COPYING_ID && copying">
        <div class="toast-fill" :class="{ endless: !copying.total }" :style="{ width: fraction(copying.done, copying.total) * 100 + '%' }" />
        <span class="toast-progress-text">
          <span class="ellipsis">{{ $t('library.kept.copying') }}</span>
          <span class="mono toast-time">{{ copying.total ? `${copyCount(copying)} ` : '' }}({{ fmtTime(since(copying.since)) }})</span>
        </span>
        <button class="toast-action" v-tooltip.top="$t('library.jobs.hide')" :aria-label="$t('library.jobs.hide')" @click="hideCopying"><AppIcon name="x" :size="15" /></button>
      </template>
      <template v-else-if="message.id === LINK_ID">
        <AppIcon name="plug-connected-x" :size="18" class="toast-state" :class="{ quiet: S.copyFrom }" />
        <span class="text">{{ awayText }}</span>
        <Button v-if="S.linkBarred" class="toast-button" :label="$t('library.network.access.allow')" severity="secondary" size="small" @click="allowNetwork" />
      </template>
      <template v-else-if="message.id === MOVING_ID">
        <AppIcon name="loader-2" :size="18" class="toast-state spinning" />
        <span class="text">{{ $t('library.phone.keep.moving') }}</span>
      </template>
      <template v-else-if="message.id === CLOSED_ID">
        <AppIcon name="plug-connected-x" :size="18" class="toast-state" />
        <span class="text">{{ $t('library.phone.storage.closed') }}</span>
        <Button class="toast-button" :label="$t('library.network.access.allow')" severity="secondary" size="small" @click="S.dialogs.phoneFolders = { access: true }" />
      </template>
      <template v-else>
        <AppIcon v-if="ours(message)?.kind === 'doing'" name="loader-2" :size="18" class="toast-state spinning" />
        <AppIcon v-else :name="message.severity === 'error' ? 'alert-circle-filled' : message.severity === 'warn' ? 'alert-triangle-filled' : 'circle-check-filled'" :size="18" class="toast-state" />
        <span class="text">{{ ours(message)?.text }}</span>
        <button v-if="ours(message)?.undo" class="toast-action" v-tooltip.top="$t('app.toasts.undo')" :aria-label="$t('app.toasts.undo')" @click="undo(message)"><AppIcon name="arrow-back-up" :size="15" /></button>
      </template>
    </template>
  </Toast>
</template>

<style>
.app-toasts.p-toast-bottom-right { right: calc(1.4rem * var(--g)); bottom: calc(1.4rem * var(--g)); width: auto; max-width: min(36.36rem, calc(100vw - 2.8rem)); }
.p-toast .p-toast-message.toast { margin: calc(0.42rem * var(--g)) 0 0; border-radius: calc(8px * var(--r)); background: var(--surface); color: var(--text); border: 1px solid var(--float-border); }
.p-toast .p-toast-message.toast.progress { position: relative; overflow: hidden; min-width: min(24rem, calc(100vw - 2.8rem)); }
.p-toast .p-toast-message.toast.error { border-color: var(--danger); }
.p-toast .toast .p-toast-message-content { position: relative; display: flex; align-items: center; gap: calc(0.56rem * var(--g)); min-height: round(2.52rem, 1px); padding: calc(0.42rem * var(--g)) calc(0.56rem * var(--g)) calc(0.42rem * var(--g)) calc(0.84rem * var(--g)); border: 0; }
.p-toast .toast .toast-state { flex: none; color: var(--success); }
.p-toast .toast.error .toast-state { color: var(--danger); }
.p-toast .p-toast-message.toast.warn { border-color: var(--warning); }
.p-toast .toast.warn .toast-state { color: var(--warning); }
.p-toast .toast .toast-state.quiet { color: var(--text-muted); }
.p-toast .toast .text { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.p-toast .toast .toast-fill { position: absolute; left: 0; top: 0; bottom: 0; background: color-mix(in srgb, var(--accent) 34%, transparent); transition: width 0.2s linear; pointer-events: none; }
/* work of unknown length: a band passing along the bar */
.p-toast .toast .toast-fill.endless { width: 30% !important; animation: toast-pass 1.6s ease-in-out infinite; }
@keyframes toast-pass { from { left: -30%; } to { left: 100%; } }
.p-toast .toast .toast-progress-text { position: relative; z-index: 1; flex: 1; min-width: 0; display: flex; align-items: center; gap: calc(0.56rem * var(--g)); white-space: nowrap; }
.p-toast .toast .toast-progress-text.toast-clickable { cursor: pointer; }
.p-toast .toast .toast-job-title { flex: none; max-width: 50%; overflow: hidden; text-overflow: ellipsis; }
.p-toast .toast .toast-job-sub { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; color: var(--text-muted); }
.p-toast .toast .toast-time { color: var(--text-muted); font-size: 0.92rem; margin-left: auto; }
.p-toast .toast .toast-action { position: relative; z-index: 1; flex: none; width: round(1.54rem, 1px); height: round(1.54rem, 1px); display: flex; align-items: center; justify-content: center; border: 0; padding: 0; border-radius: calc(4px * var(--r)); background: transparent; color: var(--text-muted); cursor: pointer; transition: background-color var(--anim), color var(--anim); }
.p-toast .toast .toast-button { position: relative; z-index: 1; flex: none; }
.p-toast .toast .toast-action:hover { background: var(--hover); color: var(--text); }
.p-toast .toast .p-toast-close-button { width: round(1.54rem, 1px); height: round(1.54rem, 1px); margin: 0; border-radius: calc(4px * var(--r)); color: var(--text-muted); }
.p-toast .toast .p-toast-close-button:hover { background: var(--hover); color: var(--text); }
@media (prefers-reduced-motion: reduce) { .p-toast .toast .toast-fill.endless { animation: none; left: 0; } }
</style>
