<script setup>
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import Button from 'openvue/button'
import Checkbox from 'openvue/checkbox'
import ToggleSwitch from 'openvue/toggleswitch'
import Tag from 'openvue/tag'
import Message from 'openvue/message'
import AppSegments from '../shared/AppSegments.vue'
import { refreshSidebar } from '../sidebar/sidebar.js'
import { S } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import { run, toast } from '../app/notify.js'
import { addingMenu, addPlugins, askRemove } from '../plugins/adding.js'
import { localizePlugins } from '../plugins/pluginText.js'
import { call } from '../platform/ipc.js'
import { playerCodecs } from '../platform/player.js'
import AppIcon from '../shared/AppIcon.vue'
import AppMenu from '../shared/AppMenu.vue'
import PluginFrame from '../plugins/PluginFrame.vue'
import { useSettingsData } from './settingsData.js'
import { t, hasText } from '../shared/i18n.js'

const { plugins } = useSettingsData()
async function reloadPlugins() {
  plugins.value = await call('plugin_list').then(localizePlugins).catch(() => [])
  await refreshSidebar()
  // the main window's widgets follow
  saveUi()
}
const PLUGIN_TABS = [['format', 'file-code'], ['widget', 'layout-sidebar-right'], ['window', 'app-window'], ['view', 'layout-grid'], ['downloader', 'world-download']]
// a phone runs no programs for plugins
const tabs = computed(() => [...PLUGIN_TABS.map(([value, icon]) => ({ value, label: t(`settings.plugins.tabs.${value}`), icon, count: pluginsOf(value).length })), ...(S.can.files ? [{ value: 'tools', label: t('settings.plugins.tabs.tools'), icon: 'tool' }] : [])])
const pluginTab = ref('format')
const pluginOpen = ref(null)
// a plugin's settings page is as tall as it says it is
// what unfolds with it waits until then, to show all at once, but not long for a slow page
const settingsHeight = ref(0)
const unfolding = ref(false)
let unfoldTimer = null
const hasPage = (p) => !!p?.settings && p.enabled && !p.problem
watch([pluginOpen, pluginTab], () => {
  clearTimeout(unfoldTimer)
  settingsHeight.value = 0
  unfolding.value = hasPage(plugins.value.find((p) => p.id === pluginOpen.value))
  if (unfolding.value) unfoldTimer = setTimeout(() => (unfolding.value = false), 400)
})
onBeforeUnmount(() => clearTimeout(unfoldTimer))
function pageSized(height) {
  settingsHeight.value = height
  // the frame itself shows a moment after its first height (PluginFrame)
  if (height) requestAnimationFrame(() => (unfolding.value = false))
}
const codecs = (which) => playerCodecs()[which].map(([, shown]) => shown).join(', ')
const pluginsOf = (type) => plugins.value.filter((p) => (p.types || []).includes(type))
// programs plugins use, found by Curio; the list is read when the tab opens, as finding versions runs each program
const tools = ref([])
async function toolOp(op = 'list', extra = {}) {
  tools.value = await run('tool_op', { op, name: null, path: null, plugin: null, ...extra }).catch(() => tools.value)
}
// Rust describes each program in English for the API; the window names Curio's own from the catalog
const toolAbout = (tool) => (hasText(`settings.plugins.tools.about.${tool.name}`) ? t(`settings.plugins.tools.about.${tool.name}`) : tool.about)
const hasTool = (tool) => tool.found || tool.copies.length > 0
// a copy a plugin downloaded for itself is what it uses, whatever the computer has, unless a program was chosen here
function toolUse(tool) {
  const about = toolAbout(tool)
  if (tool.copies.length && !tool.chosen) return t('settings.plugins.tools.copies', { about, plugins: tool.copies.map((c) => (c.version ? `${c.name} (${c.version})` : c.name)).join(', ') })
  return tool.usedBy.length ? t('settings.plugins.tools.usedBy', { about, plugins: tool.usedBy.join(', ') }) : about
}
async function chooseTool(tool) {
  const [path] = (await call('pick', { kind: 'file', title: t('settings.plugins.tools.locate', { name: tool.title }) })) || []
  if (path) toolOp('set', { name: tool.name, path })
}
watch(pluginTab, (tab) => tab === 'tools' && toolOp())
async function pluginOp(op, extra = {}) {
  try {
    const msg = await run('plugin_op', { op, id: null, enabled: null, granted: null, ids: null, kind: null, ...extra })
    if (msg) toast(msg)
  } finally {
    await reloadPlugins()
  }
}
const addMenu = ref()
async function add(from) {
  const added = await addPlugins(from)
  if (!added.length) return
  await reloadPlugins()
  // what was just added is shown, under Formats only when it is nothing else, as Curio's own come first there
  const p = plugins.value.find((x) => x.id === added[0].id)
  if (!p) return
  pluginTab.value = p.types.find((type) => type !== 'format') || 'format'
  pluginOpen.value = p.id
  await nextTick()
  const show = () => document.querySelector('.s-exp-item.open')?.scrollIntoView({ block: 'nearest' })
  if (unfolding.value) watch(unfolding, show, { once: true, flush: 'post' })
  else show()
}
function readAllAgain(p) {
  S.dialogs.confirm = { title: t('settings.plugins.rescan.title', { name: p.name }), body: t('settings.plugins.rescan.body'), okLabel: t('settings.plugins.rescan.ok'), ok: () => pluginOp('read-again', { id: p.id, kind: 'all' }) }
}
// the permissions a plugin can ask for; what each allows is in the catalog under its id
const PERMS = ['metadata.read', 'metadata.write', 'organize', 'files.read', 'files.write', 'files.outside', 'ui', 'exec', 'network', 'cookies']
const overriddenText = (p) => p.overriddenBy.map((o) => t('settings.plugins.more.overriddenEach', { exts: o.exts.map((e) => '.' + e).join(', '), plugin: o.plugin })).join('; ')
const urlsText = (p) => p.urls.map((u) => u.title + ' (' + u.patterns.join(', ') + ')').join('; ')
const downloadersText = (p) => p.downloaders.map((d) => {
  const all = [...(d.domains || []), ...(d.patterns || [])]
  const shown = all.length > 4 ? `${all.slice(0, 4).join(', ')} +${(all.length - 4).toLocaleString()}` : all.join(', ')
  return `${d.title} (${shown})`
}).join('; ')
const countsText = (p) => [t('settings.plugins.more.version', { version: p.version }), ...['widgets', 'fields', 'actions', 'filters'].map((k) => t(`settings.plugins.more.counts.${k}`, { count: p[k] }, p[k])), t('settings.plugins.more.counts.formats', { count: p.formats.length }, p.formats.length)].join(' · ')
function togglePlugin(p, v) {
  const granted = v && !p.configured && !p.granted.length ? p.requested : p.granted
  pluginOp('set', { id: p.id, enabled: v, granted })
}
function togglePerm(p, perm, on) {
  const g = new Set(p.granted)
  on ? g.add(perm) : g.delete(perm)
  pluginOp('set', { id: p.id, enabled: p.enabled, granted: [...g] })
}
// what it asks for and doesn't have: added by an update, or unticked here
const refused = (p) => (p.enabled && !p.blocked && !p.waitingApproval ? PERMS.filter((x) => p.requested.includes(x) && !p.granted.includes(x)) : [])
</script>

<template>
  <div class="s-toolbar">
    <AppSegments v-model="pluginTab" :options="tabs" />
    <div class="s-actions">
      <Button v-if="S.can.files" :label="$t('settings.plugins.addFolder')" severity="secondary" size="small" aria-haspopup="menu" @click="addMenu.toggle($event)"><template #icon><AppIcon name="plus" :size="15" /></template></Button>
      <Button v-else :label="$t('settings.plugins.addZip')" severity="secondary" size="small" @click="add('zip')"><template #icon><AppIcon name="file-zip" :size="15" /></template></Button>
      <AppMenu ref="addMenu" :model="addingMenu(add)" />
      <Button v-if="S.can.files" severity="secondary" text size="small" v-tooltip.bottom="$t('settings.plugins.example')" :aria-label="$t('settings.plugins.example')" @click="S.dialogs.examplePlugin = { kind: 'window' }"><template #icon><AppIcon name="file-plus" :size="17" /></template></Button>
      <Button v-if="S.can.files" severity="secondary" text size="small" v-tooltip.bottom="$t('settings.plugins.reload')" :aria-label="$t('settings.plugins.reload')" @click="pluginOp('reload')"><template #icon><AppIcon name="refresh" :size="17" /></template></Button>
    </div>
  </div>

  <section v-if="pluginTab === 'tools'" class="s-section">
    <div class="s-card">
      <div v-for="tool in tools" :key="tool.name" class="s-row" :data-tool="tool.name">
        <span class="plug-icon"><AppIcon :name="hasTool(tool) ? 'circle-check' : 'circle-dashed'" :size="18" :class="{ ok: hasTool(tool) }" /></span>
        <div class="s-meta">
          <span class="s-label">
            <span>{{ tool.title }}</span>
            <Tag v-if="tool.version" severity="secondary" :value="tool.version" />
            <Tag v-if="!hasTool(tool)" severity="warn" :value="$t('settings.plugins.tools.notFound')" />
          </span>
          <span class="s-desc ellipsis" v-tooltip.bottom="tool.path || ''">{{ toolUse(tool) }}</span>
        </div>
        <div class="s-ctrl s-actions">
          <Button v-if="!hasTool(tool)" :label="$t('settings.plugins.tools.download')" severity="secondary" text size="small" @click="call('open_url', { url: tool.homepage })" />
          <Button :label="$t('settings.plugins.tools.choose')" severity="secondary" size="small" @click="chooseTool(tool)" />
          <Button v-if="tool.chosen" severity="secondary" text size="small" v-tooltip.bottom="$t('settings.plugins.tools.autoDetect')" :aria-label="$t('settings.plugins.tools.autoDetect')" @click="toolOp('set', { name: tool.name })"><template #icon><AppIcon name="restore" :size="15" /></template></Button>
        </div>
      </div>
      <div class="s-subblock"><span class="s-desc">{{ $t('settings.plugins.tools.note') }}</span></div>
    </div>
  </section>

  <section v-else class="s-section">
    <div v-if="!pluginsOf(pluginTab).length" class="s-card s-empty">{{ $t('settings.plugins.none') }}</div>
    <div v-else class="s-exp-list">
      <div v-for="p in pluginsOf(pluginTab)" :key="p.id + p.dir" class="s-exp-item" :class="{ open: pluginOpen === p.id, off: !p.enabled || p.blocked }">
        <div class="s-exp-head" @click="pluginOpen = pluginOpen === p.id ? null : p.id">
          <AppIcon name="chevron-right" :size="15" class="s-exp-chev" />
          <span class="plug-icon"><AppIcon :name="p.icon || 'puzzle'" :size="18" /></span>
          <div class="s-meta">
            <span class="s-label">
              <span class="ellipsis">{{ p.name }}</span>
              <Tag v-if="p.source === 'builtin'" :value="$t('settings.plugins.core')" severity="secondary" />
              <Tag v-if="p.problem" severity="warn" :value="$t('settings.plugins.issueTag')" v-tooltip.bottom="p.problem" />
              <Tag v-if="refused(p).length" severity="secondary" :value="$t('settings.plugins.refusedTag', { count: refused(p).length }, refused(p).length)" />
            </span>
            <span class="s-desc" :class="{ ellipsis: pluginOpen !== p.id || unfolding }">{{ p.description }}</span>
          </div>
          <div class="s-ctrl" @click.stop>
            <Button v-if="p.removable" severity="secondary" text size="small" v-tooltip.bottom="p.unpacked ? $t('plugins.menu.remove') : $t('settings.plugins.remove')" :aria-label="p.unpacked ? $t('plugins.menu.remove') : $t('settings.plugins.remove')" @click="askRemove(p, () => pluginOp('remove', { id: p.id, dir: p.dir }))"><template #icon><AppIcon :name="p.unpacked ? 'trash' : 'unlink'" :size="16" /></template></Button>
            <AppIcon v-if="p.locked" name="lock" :size="15" class="faint" v-tooltip.bottom="$t('settings.plugins.builtIn')" />
            <ToggleSwitch v-else :modelValue="p.enabled && !p.blocked" :disabled="p.blocked" :aria-label="p.name" @update:modelValue="(v) => togglePlugin(p, v)" />
          </div>
        </div>

        <div v-if="pluginOpen === p.id" class="s-exp-body" :class="{ unfolding }">
          <div v-if="p.detail" class="s-desc">{{ p.detail }}</div>
          <template v-if="p.id === 'builtin.format.video' || p.id === 'builtin.format.audio'">
            <div class="s-desc">{{ $t('settings.plugins.more.plays', { codecs: codecs('plays') }) }}</div>
            <div v-if="codecs('not')" class="s-desc">{{ $t('settings.plugins.more.notPlays', { codecs: codecs('not') }) }}</div>
          </template>
          <div v-if="p.id === 'builtin.format.video' && S.can.files" class="s-actions">
            <Button :label="$t('settings.plugins.more.ffmpegFolder')" severity="secondary" size="small" @click.stop="run('ffmpeg_folder')" />
            <Button :label="$t('settings.plugins.more.ffmpegDownload')" severity="secondary" text size="small" @click.stop="call('open_url', { url: 'https://ffmpeg.org/download.html' })" />
          </div>
          <Message v-if="p.problem" severity="warn" :closable="false">{{ p.problem }}</Message>
          <div v-if="p.overriddenBy?.length" class="s-desc">{{ $t('settings.plugins.more.overridden', { list: overriddenText(p) }) }}</div>
          <div v-if="p.requested.includes('network')" class="s-desc">{{ p.network?.length ? $t('settings.plugins.more.network', { sites: p.network.join(', ') }) : $t('settings.plugins.more.networkAny') }}</div>
          <div v-if="p.waitingApproval" class="s-actions">
            <Button :label="$t('settings.plugins.more.allow')" severity="secondary" size="small" @click.stop="pluginOp('set', { id: p.id, enabled: true, granted: p.granted.length ? p.granted : p.requested })" />
          </div>
          <div v-if="p.windows?.length && p.enabled && !p.problem && S.can.windows" class="s-actions">
            <Button v-for="w in p.windows" :key="w.id" :label="$t('settings.plugins.more.open', { title: w.title })" severity="secondary" size="small" @click.stop="run('plugin_window', { plugin: p.id, window: w.id, items: null, run: null })"><template v-if="w.icon" #icon><AppIcon :name="w.icon" :size="15" /></template></Button>
          </div>
          <div v-if="p.urls?.length" class="s-desc">{{ $t('settings.plugins.more.urls', { list: urlsText(p) }) }}</div>
          <div v-if="p.downloaders?.length" class="s-desc">{{ $t('settings.plugins.more.downloaders', { list: downloadersText(p) }) }}</div>
          <div v-if="p.formats.length" class="s-actions" @click.stop>
            <Button :label="$t('settings.plugins.more.rescanMissing')" severity="secondary" size="small" :disabled="!p.enabled || !!p.problem" @click="pluginOp('read-again', { id: p.id, kind: 'missing' })" />
            <Button :label="$t('settings.plugins.more.rescanAll')" severity="secondary" text size="small" :disabled="!p.enabled || !!p.problem" @click="readAllAgain(p)" />
          </div>
          <!-- the plugin's own settings page -->
          <div v-if="hasPage(p)" class="plug-settings" :class="{ ready: settingsHeight > 0 }" :style="{ height: (settingsHeight || 1) + 'px' }" @click.stop><PluginFrame :plugin="p.id" :page="p.settings" role="settings" @height="pageSized" /></div>
          <div class="s-desc">{{ countsText(p) }}</div>
          <div v-if="p.requested.length" class="perm-box">
            <span class="s-field-label">{{ $t('settings.plugins.more.permissions') }}</span>
            <div class="s-check-grid">
              <label v-for="perm in PERMS.filter((x) => p.requested.includes(x))" :key="perm" class="opt small" v-tooltip="$t(`settings.plugins.perms.${perm}`)"><Checkbox :modelValue="p.granted.includes(perm)" binary @update:modelValue="(v) => togglePerm(p, perm, v)" /> <span class="s-mono">{{ perm }}</span></label>
            </div>
            <div v-if="refused(p).length" class="s-actions">
              <span class="s-desc">{{ $t('settings.plugins.more.refused', { list: refused(p).join(', ') }, refused(p).length) }}</span>
              <Button :label="$t('settings.plugins.more.allowAll')" severity="secondary" size="small" @click.stop="pluginOp('set', { id: p.id, enabled: true, granted: [...new Set([...p.granted, ...p.requested])] })" />
            </div>
          </div>
        </div>
      </div>
    </div>
  </section>
</template>

<style scoped src="./settings.css"></style>
<style scoped>
.s-exp-item.off > .s-exp-head :is(.s-meta, .plug-icon) { opacity: 0.5; }
.plug-icon { flex: none; width: round(2.1rem, 1px); height: round(2.1rem, 1px); display: flex; align-items: center; justify-content: center; border-radius: calc(7px * var(--r)); background: var(--surface-3); color: var(--text-muted); }
.s-exp-item.open .plug-icon { background: var(--surface-2); }
.plug-settings { border-radius: calc(8px * var(--r)); overflow: hidden; background: var(--surface); }
.plug-settings:not(.ready) { background: transparent; }
/* room enough to lay itself out without a scrollbar, whose width would wrap its text and make it taller */
.plug-settings:not(.ready) > .plugin-frame { height: 40rem; }
.s-exp-item { position: relative; }
/* see-through rather than hidden, as a web view may stop drawing a hidden frame */
.s-exp-body.unfolding { position: absolute; inset: 0 0 auto; opacity: 0; pointer-events: none; }
.perm-box { display: flex; flex-direction: column; gap: calc(0.42rem * var(--g)); padding-top: calc(0.28rem * var(--g)); }
</style>
