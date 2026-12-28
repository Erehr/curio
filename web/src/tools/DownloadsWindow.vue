<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, toRefs, watch } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import Column from 'openvue/column'
import DataTable from 'openvue/datatable'
import InputText from 'openvue/inputtext'
import Message from 'openvue/message'
import Password from 'openvue/password'
import ProgressBar from 'openvue/progressbar'
import Select from 'openvue/select'
import SelectButton from 'openvue/selectbutton'
import Tag from 'openvue/tag'
import Textarea from 'openvue/textarea'
import ToggleSwitch from 'openvue/toggleswitch'
import { S } from '../app/state.js'
import { openPrefs } from '../app/preferences.js'
import { askHere } from '../app/windowRequests.js'
import { run, toast } from '../app/notify.js'
import { call, errorText } from '../platform/ipc.js'
import { thumbUrl } from '../platform/fileUrls.js'
import { canReadClipboard, letGoOf, readClipboard } from '../platform/pageFiles.js'
import { refreshSidebar } from '../sidebar/sidebar.js'
import AppIcon from '../shared/AppIcon.vue'
import AppChip from '../shared/AppChip.vue'
import PluginFrame from '../plugins/PluginFrame.vue'
import ToolPage from './ToolPage.vue'
import { percentText, sizeText } from '../shared/numbers.js'
import { t } from '../shared/i18n.js'
import { hasKeyboard } from '../shared/keys.js'
import { DL, cancelDownloads, clearDownloads, downloadLog, draft, enqueueLinks, extractUrls, matchDownloader, refreshDownloads, removeDownload, retryDownloads, revealDownloadedItem, setConcurrency, startReadyDownloads, takeUpDraft, toggleDownloader } from './downloads.js'

const CURRENT_OS = /Windows/i.test(navigator.userAgent) ? 'windows' : /Mac/i.test(navigator.userAgent) ? 'macos' : 'linux'
const CONCURRENCY_OPTIONS = [1, 2, 3, 4, 5, 6].map((value) => ({ value, label: value.toLocaleString() }))

takeUpDraft()
const { text: urlText, folder, tags, mode, modeChosen } = toRefs(draft)
const filter = ref('all')
const sending = ref(false)
const openHandler = ref(null)
const settingsHeight = reactive({})
const pluginSettings = reactive({})
const openLogs = reactive({})
const toolVersions = reactive({})
const inputWrap = ref(null)
const page = ref(null)
const saveTimers = new Map()
const pendingSaves = new Map()

const urls = computed(() => extractUrls(urlText.value))
const downloaders = computed(() => S.contrib.downloaders || [])
const hasEnabledPlugin = computed(() => downloaders.value.some((d) => d.enabled))
const folderName = computed(() => (folder.value != null ? S.sidebar.folders.find((f) => f.id === folder.value)?.name || null : null))
const folderById = computed(() => new Map(S.sidebar.folders.map((f) => [f.id, f.name])))

const modeOptions = computed(() => [
  { value: 'auto', label: t('downloads.mode.plugin'), disabled: !hasEnabledPlugin.value },
  { value: 'direct', label: t('downloads.mode.direct') },
  { value: 'link', label: t('downloads.mode.link') },
])

function setMode(v) {
  mode.value = v
  modeChosen.value = true
}

watch(downloaders, (list) => {
  loadAllPluginSettings(list)
  loadToolVersions(list)
}, { immediate: true })

const versionKey = (d, tool) => (tool.own ? `${d.plugin}/${tool.name}` : tool.name)
async function loadToolVersions(list) {
  if (!S.can.files) return
  const need = (list || []).some((d) => (d.tools || []).some((x) => x.found && !x.version && !(versionKey(d, x) in toolVersions)))
  if (!need) return
  const tools = await call('tool_op', { op: 'list' }).catch(() => [])
  for (const x of tools || []) {
    toolVersions[x.name] = x.version || ''
    for (const c of x.copies) toolVersions[`${c.plugin}/${x.name}`] = c.version || ''
  }
}

watch(hasEnabledPlugin, (has) => {
  if (!has && mode.value === 'auto') mode.value = 'direct'
  else if (has && !modeChosen.value && mode.value === 'direct') mode.value = 'auto'
}, { immediate: true })

async function loadAllPluginSettings(list) {
  if (!S.can.manage) return loadOptions(list)
  const plugins = [...new Set((list || []).filter((d) => d.options?.length).map((d) => d.plugin))]
  for (const plugin of plugins) {
    if (pluginSettings[plugin]) continue
    const data = await call('plugin_settings_get', { plugin }).catch(() => ({}))
    pluginSettings[plugin] = data && typeof data === 'object' ? data : {}
  }
}

const sectionKey = (d) => d.settingsKey || d.id
// another device gets the choices and switches alone
async function loadOptions(list) {
  if (!(list || []).some((d) => d.options.length && !pluginSettings[d.plugin]?.[sectionKey(d)])) return
  const saved = await call('downloader_options').catch(() => ({}))
  for (const d of list) if (saved[d.key]) pluginSettings[d.plugin] = { ...pluginSettings[d.plugin], [sectionKey(d)]: saved[d.key] }
}

function sectionOf(d) {
  const bag = pluginSettings[d.plugin] || {}
  const key = sectionKey(d)
  return bag[key] && typeof bag[key] === 'object' ? bag[key] : {}
}

function optVal(d, opt) {
  const sec = sectionOf(d)
  if (opt.key in sec && sec[opt.key] !== undefined) {
    const cur = sec[opt.key]
    if (opt.kind === 'select' && cur === '' && opt.default && !opt.options?.some((o) => o.value === '')) return opt.default
    return cur
  }
  if (opt.default !== undefined) return opt.default
  return opt.kind === 'boolean' ? false : ''
}

const saveChains = new Map()
function flushSave(timerKey) {
  const timer = saveTimers.get(timerKey)
  if (timer) {
    clearTimeout(timer)
    saveTimers.delete(timerKey)
  }
  const job = pendingSaves.get(timerKey)
  if (!job) return
  pendingSaves.delete(timerKey)
  // serialize per plugin so rapid toggles cannot race on get/set and clobber each other
  const prev = saveChains.get(job.plugin) || Promise.resolve()
  const next = prev.then(() => saveOptions(job)).catch((e) => toast(errorText(e), 'error'))
  saveChains.set(job.plugin, next)
  next.finally(() => {
    if (saveChains.get(job.plugin) === next) saveChains.delete(job.plugin)
  })
}

// only the options changed here, over the section as it is saved now: the plugin's own page may have changed others
async function saveOptions({ plugin, secKey, changes }) {
  const saved = await call('plugin_settings_get', { plugin })
  await call('plugin_settings_set', { plugin, values: { [secKey]: { ...(saved?.[secKey] || {}), ...changes } } })
}

function setOpt(d, opt, val) {
  const plugin = d.plugin
  const secKey = sectionKey(d)
  if (!pluginSettings[plugin] || typeof pluginSettings[plugin] !== 'object') pluginSettings[plugin] = {}
  const nextSec = { ...sectionOf(d), [opt.key]: val }
  pluginSettings[plugin] = { ...pluginSettings[plugin], [secKey]: nextSec }
  if (!S.can.manage) return call('downloader_option_set', { key: d.key, option: opt.key, value: val }).catch((e) => toast(errorText(e), 'error'))
  const timerKey = `${plugin}:${secKey}`
  pendingSaves.set(timerKey, { plugin, secKey, changes: { ...pendingSaves.get(timerKey)?.changes, [opt.key]: val } })
  if (opt.kind === 'select' || opt.kind === 'boolean') {
    flushSave(timerKey)
    return
  }
  clearTimeout(saveTimers.get(timerKey))
  saveTimers.set(timerKey, setTimeout(() => flushSave(timerKey), 150))
}

function optWarning(d, opt) {
  if (!opt.warn_text || !opt.warn_on?.length) return ''
  // the system of a computer elsewhere isn't known here
  if (opt.warn_os && S.can.manage && opt.warn_os.toLowerCase() !== CURRENT_OS) return ''
  return opt.warn_on.includes(String(optVal(d, opt) ?? '')) ? opt.warn_text : ''
}

const routeSummary = computed(() => {
  if (!urls.value.length) return ''
  const n = urls.value.length
  if (mode.value === 'link') return t('downloads.route.asLinks', { count: n.toLocaleString() }, n)
  if (mode.value === 'direct') return t('downloads.route.direct', { count: n.toLocaleString() }, n)
  const counts = new Map()
  let direct = 0
  for (const u of urls.value) {
    const d = matchDownloader(u, downloaders.value)
    if (d) counts.set(d.title, (counts.get(d.title) || 0) + 1)
    else direct++
  }
  const parts = [...counts].map(([title, count]) => t('downloads.route.via', { count: count.toLocaleString(), name: title }, count))
  if (direct) parts.push(t('downloads.route.direct', { count: direct.toLocaleString() }, direct))
  return parts.join(' · ')
})

const counts = computed(() => {
  let active = 0
  let ready = 0
  let done = 0
  let failed = 0
  let readyBytes = 0
  for (const r of DL.records) {
    if (r.state === 'running' || r.state === 'waiting' || r.state === 'importing') active++
    else if (r.state === 'ready') {
      ready++
      if (r.total > 0) readyBytes += r.total
    } else if (r.state === 'done') done++
    else if (r.state === 'failed' || r.state === 'cancelled') failed++
  }
  return { all: DL.records.length, active, ready, done, failed, readyBytes }
})

const failedIds = computed(() => DL.records.filter((r) => r.state === 'failed').map((r) => r.id))

const filterOptions = computed(() => {
  const c = counts.value
  return [
    { value: 'all', label: c.all ? `${t('downloads.filter.all')} (${c.all.toLocaleString()})` : t('downloads.filter.all') },
    { value: 'active', label: c.active ? `${t('downloads.filter.active')} (${c.active.toLocaleString()})` : t('downloads.filter.active') },
    { value: 'ready', label: c.ready ? `${t('downloads.filter.ready')} (${c.ready.toLocaleString()})` : t('downloads.filter.ready') },
    { value: 'done', label: c.done ? `${t('downloads.filter.done')} (${c.done.toLocaleString()})` : t('downloads.filter.done') },
    { value: 'failed', label: c.failed ? `${t('downloads.filter.failed')} (${c.failed.toLocaleString()})` : t('downloads.filter.failed') },
  ]
})

const shownRecords = computed(() => {
  if (filter.value === 'active') return DL.records.filter((r) => r.state === 'running' || r.state === 'waiting' || r.state === 'importing')
  if (filter.value === 'ready') return DL.records.filter((r) => r.state === 'ready')
  if (filter.value === 'done') return DL.records.filter((r) => r.state === 'done')
  if (filter.value === 'failed') return DL.records.filter((r) => r.state === 'failed' || r.state === 'cancelled')
  return DL.records
})

const footSummary = computed(() => {
  const c = counts.value
  const parts = []
  if (c.ready) parts.push(c.readyBytes ? `${t('downloads.foot.readyCount', { count: c.ready.toLocaleString() })} · ${sizeText(c.readyBytes)}` : t('downloads.foot.readyCount', { count: c.ready.toLocaleString() }))
  if (c.active) parts.push(t('downloads.foot.activeCount', { count: c.active.toLocaleString() }))
  if (c.done) parts.push(t('downloads.foot.doneCount', { count: c.done.toLocaleString() }))
  if (c.failed) parts.push(t('downloads.foot.failedCount', { count: c.failed.toLocaleString() }))
  return parts.join(' · ')
})

const tool = S.tool
function focusBox() {
  if (!hasKeyboard) return
  nextTick(() => inputWrap.value?.querySelector('textarea')?.focus())
}

watch(() => tool.seq, () => {
  // links left here last time stay with the folder chosen for them
  if (tool.run.folder != null || !urlText.value.trim()) folder.value = tool.run.folder ?? null
  refreshDownloads()
  focusBox()
}, { immediate: true })

watch(() => tool.drop?.seq, () => {
  const dropped = tool.drop?.urls || []
  if (!dropped.length) return
  urlText.value = urlText.value.trim() ? `${urlText.value.trim()}\n${dropped.join('\n')}` : dropped.join('\n')
  focusBox()
})

onMounted(() => {
  focusBox()
})

onBeforeUnmount(() => {
  for (const key of [...pendingSaves.keys()]) flushSave(key)
  saveTimers.clear()
  // the list is followed only while it is shown
  if (!S.toolWindow) DL.loaded = false
})

const canPaste = S.can.files || canReadClipboard
async function pasteUrls() {
  const text = S.can.files ? await call('clipboard.readText').catch(() => null) : await readClipboard().then(({ files, urls }) => (letGoOf(files), urls.join('\n')), () => null)
  const raw = typeof text === 'string' ? text : text?.text || ''
  if (!raw.trim()) return
  urlText.value = urlText.value.trim() ? `${urlText.value.trim()}\n${raw.trim()}` : raw.trim()
  focusBox()
}

async function pickFolder() {
  const picked = await askHere({ kind: 'folders', title: t('downloads.pickFolder'), selected: folder.value != null ? [folder.value] : [], single: true }).catch(() => null)
  if (picked) folder.value = picked[0] ?? null
}

async function pickTags() {
  const picked = await askHere({ kind: 'tags', title: t('downloads.pickTags'), selected: [...tags.value] }).catch(() => null)
  if (Array.isArray(picked)) tags.value = picked
}

async function submit(probe = false) {
  if (!urls.value.length || sending.value) return
  sending.value = true
  try {
    const text = urlText.value
    const sent = await enqueueLinks({ urls: [...urls.value], folder: folder.value, tags: tags.value, mode: mode.value, probe: probe && mode.value !== 'link' })
    // what couldn't be added, or was typed meanwhile, stays
    if (sent && urlText.value === text) urlText.value = (sent.refused || []).join('\n')
    if (sent && !urlText.value) page.value?.closeSide()
  } finally {
    sending.value = false
  }
}

// the plugin's own copy, as from its settings
const downloadTool = (d, tool) => run('tool_op', { op: 'download', name: tool.name, path: null, plugin: d.plugin }).catch(() => {})

async function chooseTool(tool) {
  const [path] = (await call('pick', { kind: 'file', title: t('settings.plugins.tools.locate', { name: tool.title }) })) || []
  if (!path) return
  delete toolVersions[tool.name]
  await run('tool_op', { op: 'set', name: tool.name, path }).catch(() => {})
  await refreshSidebar()
}

function toggleExpand(d) {
  openHandler.value = openHandler.value === d.key ? null : d.key
}

function supportedSites(d) {
  const seen = new Set()
  const out = []
  for (const raw of [...(d.domains || []), ...(d.patterns || [])]) {
    const clean = String(raw || '').replace(/^https?:\/\//i, '').replace(/\/\*+$/, '')
    if (clean && !seen.has(clean)) {
      seen.add(clean)
      out.push(clean)
    }
  }
  return out.join(', ')
}

function missingTools(d) {
  return (d.tools || []).filter((x) => !x.found)
}

function foundToolsSummary(d) {
  const parts = (d.tools || []).filter((x) => x.found).map((x) => {
    const v = x.version || toolVersions[versionKey(d, x)]
    return v ? `${x.title} ${v}` : x.title
  })
  return parts.join(' · ')
}

const ANSI_RE = new RegExp('\\x1b\\[[0-9;?]*[ -/]*[@-~]', 'g')
function stripAnsi(text) {
  return String(text || '').replace(ANSI_RE, '')
}

async function toggleLog(id) {
  openLogs[id] = openLogs[id] ? null : stripAnsi(await downloadLog(id))
}
// a retried download has another log
watch(() => DL.records, (list) => {
  for (const id of Object.keys(openLogs)) if (!list.some((r) => r.id === id && r.hasLog)) delete openLogs[id]
})

function recordFolderName(r) {
  const id = r.folder
  return id != null ? folderById.value.get(id) || null : null
}

function recordThumbs(r) {
  return r.items.map((uid) => DL.items.get(uid)).filter((it) => it && it.thumb_state === 1)
}

function progressLabel(r) {
  if (r.state === 'importing') return t('downloads.state.importing')
  const parts = []
  if (r.progress != null) parts.push(percentText(r.progress))
  if (r.statusText) parts.push(r.statusText)
  else if (!r.downloader && r.done > 0) parts.push(r.total ? `${sizeText(r.done)} / ${sizeText(r.total)}` : sizeText(r.done))
  return parts.join(' · ') || t('downloads.state.running')
}

function readyMeta(r) {
  if (r.statusText) return r.statusText
  if (r.total > 0) return sizeText(r.total)
  return ''
}

function stateSeverity(r) {
  if (r.state === 'done') return 'success'
  if (r.state === 'failed') return 'danger'
  if (r.state === 'running' || r.state === 'importing') return 'info'
  if (r.state === 'ready') return 'warn'
  return 'secondary'
}

function stateLabel(r) {
  if (r.probe && (r.state === 'running' || r.state === 'waiting')) return t('downloads.state.probing')
  return t(`downloads.state.${r.state}`)
}

function errorLabel(r) {
  const raw = stripAnsi(r.error).trim()
  if (!raw) return ''
  const prefix = `${r.url}: `
  return raw.startsWith(prefix) ? raw.slice(prefix.length) : raw
}

const canClear = computed(() => {
  const c = counts.value
  if (filter.value === 'active') return false
  if (filter.value === 'ready') return c.ready > 0
  if (filter.value === 'done') return c.done > 0
  if (filter.value === 'failed') return c.failed > 0
  return c.ready > 0 || c.done > 0 || c.failed > 0
})

const clearLabel = computed(() => {
  if (filter.value === 'done') return t('downloads.foot.clearDone')
  if (filter.value === 'failed') return t('downloads.foot.clearFailed')
  if (filter.value === 'ready') return t('downloads.foot.clearReady')
  return t('downloads.foot.clear')
})

const primaryLabel = computed(() => {
  if (mode.value === 'link') {
    const n = urls.value.length
    return n ? t('downloads.saveLinksCount', { count: n.toLocaleString() }, n) : t('downloads.saveLinks')
  }
  return t('downloads.foot.downloadAll')
})

const primaryDisabled = computed(() => {
  if (mode.value === 'link') return !urls.value.length || sending.value
  if (mode.value === 'direct') return (!urls.value.length && !counts.value.ready) || sending.value
  return !counts.value.ready
})

async function clearList() {
  if (!canClear.value) return
  if (filter.value === 'done') return clearDownloads('finished')
  if (filter.value === 'failed') return clearDownloads('failed')
  if (filter.value === 'ready') return clearDownloads('ready')
  if (counts.value.done || counts.value.failed) await clearDownloads('all')
  if (counts.value.ready) await clearDownloads('ready')
}

async function runPrimaryAction() {
  if (mode.value === 'link') return submit(false)
  if (mode.value === 'direct') {
    const hadReady = counts.value.ready > 0
    if (urls.value.length) await submit(false)
    if (hadReady) await startReadyDownloads()
    return
  }
  return startReadyDownloads()
}

function openExternal(url) {
  if (url) call('open_url', { url }).catch(() => {})
}
</script>

<template>
  <ToolPage ref="page" class="downloads-tool" :side-first="!DL.records.length">
    <template #side>
      <div class="dl-top">
        <div class="dl-head">
          <span class="side-label">{{ $t('downloads.addTitle') }}</span>
          <div class="dl-head-actions">
            <Button v-if="canPaste" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.paste')" :aria-label="$t('downloads.paste')" @click="pasteUrls"><template #icon><AppIcon name="clipboard" :size="15" /></template></Button>
            <Button v-if="urlText" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.clearInput')" :aria-label="$t('downloads.clearInput')" @click="urlText = ''"><template #icon><AppIcon name="x" :size="15" /></template></Button>
          </div>
        </div>

        <div ref="inputWrap" class="dl-input-wrap">
          <Textarea v-model="urlText" :placeholder="$t('downloads.placeholder')" rows="3" :autofocus="hasKeyboard" class="dl-textarea" @keydown.ctrl.enter.prevent="submit(mode === 'auto')" @keydown.meta.enter.prevent="submit(mode === 'auto')" />
        </div>
        <p class="hint">{{ routeSummary || $t('downloads.hint') }}</p>

        <div class="opt">
          <span class="side-label">{{ $t('downloads.downloadWith') }}</span>
          <SelectButton :model-value="mode" :options="modeOptions" option-label="label" option-value="value" option-disabled="disabled" :allow-empty="false" class="dl-mode" @update:model-value="setMode" />
        </div>

        <div class="dl-dest">
          <div class="dl-dest-row">
            <Button severity="secondary" size="small" class="dl-dest-btn" @click="pickFolder">
              <AppIcon name="folder" :size="15" />
              <span class="ellipsis">{{ folderName || $t('downloads.topLevel') }}</span>
            </Button>
            <Button v-if="folder != null" severity="secondary" text size="small" :aria-label="$t('downloads.clearFolder')" @click="folder = null"><template #icon><AppIcon name="x" :size="14" /></template></Button>
            <Button severity="secondary" size="small" class="dl-tags-btn" @click="pickTags">
              <AppIcon name="tag" :size="15" />
              <span>{{ tags.length ? $t('downloads.tagsCount', { count: tags.length.toLocaleString() }, tags.length) : $t('downloads.tags') }}</span>
            </Button>
          </div>
          <div v-if="tags.length" class="dl-tags">
            <AppChip v-for="tag in tags" :key="tag" :label="tag" removable @remove="tags.splice(tags.indexOf(tag), 1)" />
          </div>
        </div>
      </div>

      <div v-if="downloaders.length" class="methods dl-methods">
        <div v-for="d in downloaders" :key="d.key" class="method" :class="{ on: d.enabled, open: openHandler === d.key }">
          <div class="method-head" role="button" tabindex="0" :aria-expanded="openHandler === d.key" @click="toggleExpand(d)" @keydown.enter.space.prevent="toggleExpand(d)">
            <AppIcon :name="d.icon || 'world-download'" :size="16" class="method-icon" />
            <span class="method-name ellipsis">{{ d.title }}</span>
            <span class="method-sum" />
            <span v-if="supportedSites(d)" v-tooltip.right="supportedSites(d)" class="dl-help" @click.stop><AppIcon name="help-circle" :size="15" /></span>
            <span v-if="S.can.manage" class="method-toggle" @click.stop><ToggleSwitch :model-value="d.enabled" :aria-label="d.title" @update:model-value="(v) => toggleDownloader(d.key, v)" /></span>
          </div>

          <div v-if="openHandler === d.key" class="method-body">
            <Message v-for="tool in missingTools(d)" :key="tool.name" severity="warn" :closable="false" class="dl-tool-warn">
              <div class="dl-warn-row">
                <span>{{ $t('downloads.missingTools', { tools: tool.title }) }}</span>
                <div v-if="S.can.files" class="dl-warn-btns">
                  <Button v-if="tool.downloadable" :label="$t('settings.plugins.tools.download')" severity="secondary" size="small" text :loading="!!tool.job" @click="downloadTool(d, tool)" />
                  <Button v-else-if="tool.homepage" :label="$t('settings.plugins.tools.download')" severity="secondary" size="small" text @click="openExternal(tool.homepage)" />
                  <Button :label="$t('settings.plugins.tools.choose')" severity="secondary" size="small" text @click="chooseTool(tool)" />
                </div>
              </div>
            </Message>

            <template v-if="d.options?.length">
              <div v-for="opt in d.options" :key="opt.key" class="dl-opt-row">
                <label v-if="opt.kind === 'boolean'" class="tool-check">
                  <Checkbox :model-value="!!optVal(d, opt)" binary @update:model-value="(v) => setOpt(d, opt, !!v)" />
                  <span>{{ opt.label }}</span>
                </label>
                <div v-else class="opt">
                  <span class="side-label">{{ opt.label }}</span>
                  <Select v-if="opt.kind === 'select'" :model-value="optVal(d, opt)" :options="opt.options" option-label="label" option-value="value" @update:model-value="(v) => setOpt(d, opt, v)" />
                  <Password v-else-if="opt.kind === 'password'" :model-value="String(optVal(d, opt) ?? '')" :feedback="false" toggle-mask fluid :placeholder="opt.placeholder" :input-props="{ autocomplete: 'off', spellcheck: false }" @update:model-value="(v) => setOpt(d, opt, v ?? '')" />
                  <InputText v-else :model-value="String(optVal(d, opt) ?? '')" :placeholder="opt.placeholder" :spellcheck="false" @update:model-value="(v) => setOpt(d, opt, v ?? '')" />
                </div>
                <p v-if="optWarning(d, opt)" class="hint dl-warn-text">{{ optWarning(d, opt) }}</p>
                <p v-else-if="opt.hint" class="hint">{{ opt.hint }}</p>
                <p v-else-if="opt.kind === 'password'" class="hint">{{ $t('downloads.storedPlain') }}</p>
              </div>
              <p v-if="foundToolsSummary(d)" class="hint">{{ foundToolsSummary(d) }}</p>
            </template>

            <div v-else-if="d.settings" class="dl-plugin-frame" :style="{ height: (settingsHeight[d.key] || 48) + 'px' }">
              <PluginFrame :plugin="d.plugin" :page="d.settings" role="settings" @height="(h) => (settingsHeight[d.key] = h)" />
            </div>

            <p v-else-if="!d.more" class="hint">{{ $t('downloads.noSettings') }}</p>
            <p v-if="d.more" class="hint">{{ $t('downloads.moreOptions') }}</p>
          </div>
        </div>
      </div>

      <div v-if="mode === 'auto'" class="side-foot dl-side-foot">
        <Button :label="$t('downloads.fetch')" :loading="sending" :disabled="!urls.length || sending" v-tooltip.top="$t('downloads.fetchTip')" class="dl-fetch-btn" @click="submit(true)" />
      </div>
    </template>

    <div class="dl-bar">
      <SelectButton v-model="filter" :options="filterOptions" option-label="label" option-value="value" :allow-empty="false" size="small" />
      <span class="grow" />
      <div v-if="S.can.manage" class="dl-conc">
        <span class="faint small">{{ $t('downloads.concurrent') }}</span>
        <Select :model-value="DL.maxConcurrent" :options="CONCURRENCY_OPTIONS" option-label="label" option-value="value" size="small" class="dl-conc-sel" @update:model-value="setConcurrency" />
      </div>
      <Button v-if="failedIds.length" :label="$t('downloads.retryFailed')" severity="secondary" size="small" @click="retryDownloads(failedIds)"><template #icon><AppIcon name="refresh" :size="14" /></template></Button>
    </div>

    <div v-if="shownRecords.length" class="dl-table-wrap">
      <DataTable :value="shownRecords" data-key="id" size="small" striped-rows scrollable scroll-height="flex" class="tool-table dl-table" :table-style="{ tableLayout: 'fixed', width: '100%' }">
        <Column header="" :style="{ width: '4.5rem' }" :header-style="{ width: '4.5rem' }">
          <template #body="{ data: r }">
            <div class="dl-thumb" :class="{ clickable: r.state === 'done' && r.items?.length }" @click="r.state === 'done' && r.items?.length && revealDownloadedItem(r.items[0], r.folder)">
              <template v-if="recordThumbs(r).length">
                <img :src="thumbUrl(recordThumbs(r)[0].uid, recordThumbs(r)[0].thumb_ver)" :alt="r.displayTitle" />
                <span v-if="r.itemCount > 1" class="dl-thumb-count">+{{ (r.itemCount - 1).toLocaleString() }}</span>
              </template>
              <img v-else-if="DL.previews.get(r.id)" :src="DL.previews.get(r.id).url" :alt="r.displayTitle" />
              <AppIcon v-else :name="r.state === 'failed' ? 'alert-circle' : r.state === 'cancelled' ? 'ban' : r.state === 'done' ? (r.saveAs === 'link' && !r.downloader ? 'link' : 'check') : r.downloader ? 'world-download' : 'download'" :size="18" class="faint" />
            </div>
          </template>
        </Column>

        <Column :header="$t('downloads.columns.item')">
          <template #body="{ data: r }">
            <div class="dl-cell-item">
              <span class="dl-title ellipsis" :title="r.displayTitle">{{ r.displayTitle }}</span>
              <span class="dl-url faint small ellipsis" :title="r.url" @click="openExternal(r.url)">{{ r.url }}</span>
              <div v-if="r.state === 'running' || r.state === 'importing'" class="dl-progress">
                <ProgressBar :value="Math.round((r.progress || 0) * 100)" :mode="r.progress == null || r.state === 'importing' || r.probe ? 'indeterminate' : 'determinate'" :show-value="false" class="dl-pbar" />
                <span class="faint small">{{ progressLabel(r) }}</span>
              </div>
              <span v-else-if="r.state === 'ready' && readyMeta(r)" class="faint small">{{ readyMeta(r) }}</span>
              <div v-else-if="r.state === 'done' && r.itemCount > 1" class="dl-multi">
                <button v-for="it in recordThumbs(r).slice(1)" :key="it.uid" type="button" class="dl-mini-thumb" :title="it.title" @click="revealDownloadedItem(it.uid, r.folder)">
                  <img :src="thumbUrl(it.uid, it.thumb_ver)" :alt="it.title" />
                </button>
                <span class="faint small">{{ $t('downloads.savedCount', { count: r.itemCount.toLocaleString() }, r.itemCount) }}</span>
              </div>
              <div v-else-if="r.error" class="dl-error small">
                <span>{{ errorLabel(r) }}</span>
                <Button v-if="r.hasLog" :label="openLogs[r.id] ? $t('downloads.hideLog') : $t('downloads.showLog')" severity="secondary" text size="small" @click="toggleLog(r.id)" />
              </div>
              <pre v-if="r.hasLog && openLogs[r.id]" class="dl-log">{{ openLogs[r.id] }}</pre>
            </div>
          </template>
        </Column>

        <Column :header="$t('downloads.columns.source')" class="dl-col-wide" :style="{ width: '10.5rem' }" :header-style="{ width: '10.5rem' }">
          <template #body="{ data: r }">
            <div class="dl-cell-tags">
              <Tag severity="secondary" :value="r.downloader ? r.downloader.title : r.saveAs === 'link' ? $t('downloads.kindLink') : $t('downloads.kindDirect')" />
              <Tag v-if="recordFolderName(r)" severity="secondary" :value="recordFolderName(r)" />
            </div>
          </template>
        </Column>

        <Column :header="$t('downloads.columns.status')" :style="{ width: '7.5rem' }" :header-style="{ width: '7.5rem' }">
          <template #body="{ data: r }">
            <Tag :severity="stateSeverity(r)" :value="stateLabel(r)" />
          </template>
        </Column>

        <Column header="" :style="{ width: '6.3rem' }" :header-style="{ width: '6.3rem' }">
          <template #body="{ data: r }">
            <div class="dl-actions">
              <Button v-if="r.state === 'ready'" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.startOne')" :aria-label="$t('downloads.startOne')" @click="startReadyDownloads([r.id])"><template #icon><AppIcon name="player-play" :size="16" /></template></Button>
              <Button v-if="r.state === 'running' || r.state === 'waiting'" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.cancel')" :aria-label="$t('downloads.cancel')" @click="cancelDownloads([r.id])"><template #icon><AppIcon name="x" :size="16" /></template></Button>
              <Button v-if="r.state === 'done' && r.items?.length" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.reveal')" :aria-label="$t('downloads.reveal')" @click="revealDownloadedItem(r.items[0], r.folder)"><template #icon><AppIcon name="folder-open" :size="16" /></template></Button>
              <Button v-if="r.state === 'failed' || r.state === 'cancelled'" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.retry')" :aria-label="$t('downloads.retry')" @click="retryDownloads([r.id])"><template #icon><AppIcon name="refresh" :size="16" /></template></Button>
              <Button v-if="r.state !== 'running' && r.state !== 'waiting' && r.state !== 'importing'" severity="secondary" text size="small" v-tooltip.bottom="$t('downloads.remove')" :aria-label="$t('downloads.remove')" @click="removeDownload(r.id)"><template #icon><AppIcon name="trash" :size="15" /></template></Button>
            </div>
          </template>
        </Column>
      </DataTable>
    </div>

    <div v-else class="dl-empty">
      <AppIcon name="world-download" :size="36" class="faint" />
      <div class="dl-empty-title">{{ DL.records.length ? $t('downloads.emptyFiltered') : $t('downloads.emptyTitle') }}</div>
      <div class="faint small">{{ DL.records.length ? $t('downloads.emptyFilteredHint') : $t('downloads.emptyHint') }}</div>
      <Button v-if="!downloaders.length && S.can.manage" :label="$t('downloads.openPlugins')" severity="secondary" size="small" class="dl-empty-btn" @click="openPrefs('plugins')" />
    </div>

    <template #foot>
      <span class="grow faint">{{ footSummary }}</span>
      <Button v-if="counts.active" :label="$t('downloads.cancelAll')" severity="secondary" @click="cancelDownloads(null, true)" />
      <Button :label="clearLabel" severity="secondary" :disabled="!canClear" @click="clearList" />
      <Button :label="primaryLabel" :loading="mode !== 'auto' && sending" :disabled="primaryDisabled" @click="runPrimaryAction" />
    </template>
  </ToolPage>
</template>

<style>
.downloads-tool .tool-page-side { width: round(22.5rem, 1px); overflow: hidden; }
.downloads-tool .dl-top { display: flex; flex-direction: column; gap: calc(0.56rem * var(--g)); padding: calc(0.84rem * var(--g)) var(--pane-pad); border-bottom: 1px solid var(--border); flex: none; }
.downloads-tool .dl-head { display: flex; align-items: center; justify-content: space-between; gap: calc(0.42rem * var(--g)); }
.downloads-tool .dl-head-actions { display: flex; align-items: center; gap: calc(0.14rem * var(--g)); }
.downloads-tool .dl-input-wrap { display: flex; }
.downloads-tool .dl-textarea { width: 100%; resize: vertical; field-sizing: content; min-height: round(5.2rem, 1px); max-height: round(14rem, 1px); font-size: 0.92rem; }
.downloads-tool .dl-mode { display: flex; width: 100%; }
.downloads-tool .dl-mode .p-togglebutton { flex: 1; }
.downloads-tool .dl-dest { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); }
.downloads-tool .dl-dest-row { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); }
.downloads-tool .dl-dest-btn { flex: 1; min-width: 0; justify-content: flex-start; gap: calc(0.42rem * var(--g)); }
.downloads-tool .dl-tags-btn { flex: none; gap: calc(0.35rem * var(--g)); }
.downloads-tool .dl-tags { display: flex; flex-wrap: wrap; gap: calc(0.35rem * var(--g)); }

.downloads-tool .dl-methods { flex: 1; min-height: 0; overflow-y: auto; }
.downloads-tool .dl-help { flex: none; display: inline-flex; align-items: center; color: var(--text-faint); cursor: default; }
.downloads-tool .dl-help:hover { color: var(--text-muted); }
.downloads-tool .dl-opt-row { display: flex; flex-direction: column; gap: calc(0.28rem * var(--g)); }
.downloads-tool .method-body .p-select, .downloads-tool .method-body .p-inputtext, .downloads-tool .method-body .p-password { width: 100%; }
.downloads-tool .dl-warn-text { color: var(--warning); }
.downloads-tool .dl-plugin-frame { width: 100%; max-height: round(32rem, 1px); overflow: hidden; }
.downloads-tool .dl-warn-row { display: flex; align-items: center; justify-content: space-between; gap: calc(0.42rem * var(--g)); font-size: 0.85rem; flex-wrap: wrap; }
.downloads-tool .dl-warn-btns { display: flex; align-items: center; gap: calc(0.14rem * var(--g)); }

.downloads-tool .dl-side-foot { display: flex; align-items: center; gap: calc(0.49rem * var(--g)); padding: calc(0.7rem * var(--g)) var(--pane-pad) calc(0.98rem * var(--g)); border-top: 1px solid var(--border); flex: none; }
.downloads-tool .dl-fetch-btn { flex: 1; }

.downloads-tool .dl-bar { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); padding: calc(0.56rem * var(--g)) var(--pane-pad); border-bottom: 1px solid var(--border); flex: none; flex-wrap: wrap; }
.downloads-tool .dl-conc { display: inline-flex; align-items: center; gap: calc(0.35rem * var(--g)); }
.downloads-tool .dl-conc-sel { min-width: round(5.2rem, 1px); }

.downloads-tool .dl-table-wrap { flex: 1; min-height: 0; display: flex; flex-direction: column; }
.downloads-tool .dl-table { flex: 1; min-height: 0; }
.downloads-tool .dl-table td { vertical-align: middle; }
.downloads-tool .dl-thumb { position: relative; width: round(2.9rem, 1px); height: round(2.9rem, 1px); border-radius: calc(6px * var(--r)); background: var(--surface-3); display: flex; align-items: center; justify-content: center; overflow: hidden; }
.downloads-tool .dl-thumb.clickable { cursor: pointer; }
.downloads-tool .dl-thumb img { width: 100%; height: 100%; object-fit: cover; display: block; }
.downloads-tool .dl-thumb-count { position: absolute; right: 0.14rem; bottom: 0.14rem; padding: 0 calc(0.24rem * var(--g)); border-radius: calc(4px * var(--r)); background: color-mix(in srgb, var(--surface) 85%, transparent); font-size: 0.78rem; font-weight: 600; }
.downloads-tool .dl-cell-item { display: flex; flex-direction: column; gap: calc(0.18rem * var(--g)); min-width: 0; padding: calc(0.14rem * var(--g)) 0; }
.downloads-tool .dl-title { font-weight: 500; min-width: 0; max-width: 100%; }
.downloads-tool .dl-url { cursor: pointer; max-width: 100%; }
.downloads-tool .dl-url:hover { color: var(--text); text-decoration: underline; }
.downloads-tool .dl-progress { display: flex; align-items: center; gap: calc(0.56rem * var(--g)); margin-top: calc(0.14rem * var(--g)); }
.downloads-tool .dl-pbar { flex: 1; height: round(0.42rem, 1px); max-width: round(18rem, 1px); }
.downloads-tool .dl-multi { display: flex; align-items: center; gap: calc(0.35rem * var(--g)); margin-top: calc(0.14rem * var(--g)); }
.downloads-tool .dl-mini-thumb { width: round(1.82rem, 1px); height: round(1.82rem, 1px); padding: 0; border: 0; border-radius: calc(4px * var(--r)); overflow: hidden; background: var(--surface-3); cursor: pointer; }
.downloads-tool .dl-mini-thumb img { width: 100%; height: 100%; object-fit: cover; display: block; }
.downloads-tool .dl-error { display: flex; align-items: center; gap: calc(0.42rem * var(--g)); color: var(--danger); flex-wrap: wrap; }
.downloads-tool .dl-error span { user-select: text; cursor: text; }
.downloads-tool .dl-log { margin: calc(0.21rem * var(--g)) 0 0; padding: calc(0.42rem * var(--g)); border-radius: calc(6px * var(--r)); background: var(--surface); font-family: var(--mono-font); font-size: 0.85rem; max-height: round(10rem, 1px); overflow: auto; white-space: pre-wrap; word-break: break-word; color: var(--text-muted); user-select: text; cursor: text; }
.downloads-tool .dl-cell-tags { display: flex; flex-wrap: wrap; gap: calc(0.28rem * var(--g)); }
.downloads-tool .dl-actions { display: flex; align-items: center; justify-content: flex-end; gap: calc(0.14rem * var(--g)); }
.downloads-tool .dl-empty { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: calc(0.42rem * var(--g)); text-align: center; padding: calc(2rem * var(--g)); }
.downloads-tool .dl-empty-title { font-weight: 600; font-size: 1.08rem; }
@container tool (max-width: 44rem) {
  .downloads-tool .dl-textarea { min-height: round(4.6rem, 1px); }
  .downloads-tool .dl-col-wide { display: none; }
}
.downloads-tool .dl-empty-btn { margin-top: calc(0.42rem * var(--g)); }
</style>
