<script setup>
import { computed, nextTick, onMounted, onBeforeUnmount, provide, ref, watch } from 'vue'
import { filtersPage } from './filters/query.js'
import { listInView, shownView } from './library/navigation.js'
import { S } from './app/state.js'
import { windowed } from './platform/webBridge.js'
import { L, shownL, activeZone, dockSide, currentAspect, inspectorNarrow, libraryNarrow, liveScreen, railWidth } from './layout/arrangement.js'
import { cardFieldsFor } from './display/listColumns.js'
import { saveUi } from './app/preferences.js'
import { requestSearch } from './library/results.js'
import { fileDropText } from './app/drops.js'
import { installDrops } from './app/dropHandler.js'
import { installKeyboard } from './app/keyboard.js'
import SelectButton from 'openvue/selectbutton'
import LayoutZone from './layout/LayoutZone.vue'
import LayoutDrawer from './layout/LayoutDrawer.vue'
import DisplayGrid from './display/DisplayGrid.vue'
import DisplaySpectrum from './display/DisplaySpectrum.vue'
import ItemViewer from './viewer/ItemViewer.vue'
import ItemMenu from './library/ItemMenu.vue'
import { itemMenu } from './app/windowRequests.js'
import TagsView from './tags/TagsView.vue'
import { startDownloads } from './tools/downloads.js'
import WelcomeScreen from './library/WelcomeScreen.vue'
import SelectionBar from './library/SelectionBar.vue'
import RemoteStart from './library/RemoteStart.vue'
import SettingsWindow from './settings/SettingsWindow.vue'
import TheDialogs from './app/TheDialogs.vue'
import TagFolderPicker from './tags/TagFolderPicker.vue'
import LayoutEditor from './layout/LayoutEditor.vue'
import WindowControls from './app/WindowControls.vue'
import MacWindowButtons from './app/MacWindowButtons.vue'
import PageOverlay from './plugins/PageOverlay.vue'
import TheToasts from './app/TheToasts.vue'
import { reportCodecs } from './formats/mediaEngine.js'
import ActionDialog from './actions/ActionDialog.vue'
import ApiAsk from './app/ApiAsk.vue'
import AppIcon from './shared/AppIcon.vue'
import PluginWindow from './plugins/PluginWindow.vue'
import ToolWindow from './tools/ToolWindow.vue'
import ToolPopup from './tools/ToolPopup.vue'
import PluginFrame from './plugins/PluginFrame.vue'
import PageJobFrames from './plugins/PageJobFrames.vue'
import { startPageJobs } from './plugins/pageJobs.js'
import { PIN_TOP, baseOf, viewKey } from './layout/widgets.js'

const lay = computed(() => L())
const shownLay = computed(() => shownL())
const gridRef = ref(null)
// View plugins opened so far; a view whose plugin went away returns the view to the grid
const visitedViews = ref([])
const viewsNow = computed(() => (S.contrib.views || []).map((v) => ({ ...v, key: viewKey(v) })))
const openViews = computed(() => viewsNow.value.filter((v) => visitedViews.value.includes(v.key)))
watch(() => S.view, (v) => v.startsWith('view:') && !visitedViews.value.includes(v) && visitedViews.value.push(v), { immediate: true })
// each library starts with none of them loaded
watch(() => S.startup.current, () => (visitedViews.value = visitedViews.value.filter((v) => v === S.view)))
watch(viewsNow, (list) => {
  const gone = (key) => !list.some((v) => v.key === key)
  for (const key of Object.keys(S.viewLists).filter(gone)) listInView(key, null)
  if (!S.view.startsWith('view:') || !gone(S.view)) return
  if (S.scope.view) S.scope = { kind: 'all', id: 0 }
  S.view = 'grid'
  requestSearch()
})
// an action or an address opened a view for something: a view already loaded hears plugin.run again, one loading gets it as it starts
const viewFrames = {}
const setViewMenu = (menu) => (itemMenu.show = menu ? (e) => menu.show(e) : null)
const viewRunOf = (v) => (S.viewRun?.key === v.key ? S.viewRun.data : { view: v.id })
watch(() => S.viewRun?.seq, async () => {
  const frame = S.viewRun && viewFrames[S.viewRun.key]
  if (!frame) return
  // after the page hears that its search was cleared
  await nextTick()
  frame.run(S.viewRun.data)
})
const mergedTab = ref('library')
const SPLIT_MIN = 0.15

const showLibrary = computed(() => lay.value.library || (lay.value.merged && lay.value.inspector) || S.customize)
onBeforeUnmount(() => {
  clearTimeout(revealTimer)
  resizeOff?.()
})
const compact = computed(() => (lay.value.libraryCompact || libraryNarrow.value) && !lay.value.merged && !S.customize)
// compact as icons, each opening its list or widget beside it
const rail = computed(() => compact.value)
// a hidden sidebar shows over the window while the pointer is at the window's edge on its side, with Settings › Layout
const REVEAL_OPEN_MS = 150
const REVEAL_CLOSE_MS = 280
const revealed = ref(null)
const revealEl = ref(null)
let revealTimer = null
let revealInside = false
const libraryHidden = computed(() => S.ui.edgeReveal && !S.phone && S.libOpen && !showLibrary.value && !S.customize)
const inspectorHidden = computed(() => S.ui.edgeReveal && !S.phone && S.libOpen && !lay.value.inspector && inspectorParts.value && !lay.value.merged && side.value !== 'bottom' && !S.customize)
function revealEnter(which) {
  revealInside = true
  clearTimeout(revealTimer)
  if (revealed.value !== which) revealTimer = setTimeout(() => (revealed.value = which), revealed.value ? 0 : REVEAL_OPEN_MS)
}
// it stays while something opened from it is in use: a menu, a popover, a picker, a field being typed in, or its scrollbar, which floats outside it
function revealBusy() {
  const el = document.activeElement
  return !!document.querySelector('.app-menu:not(.p-anchored-overlay-leave-active), .p-popover:not(.p-anchored-overlay-leave-active), .picker:not(.p-anchored-overlay-leave-active), .p-dialog-mask:not(.p-overlay-mask-leave-active), .ov-thumb:hover, .ov-thumb.drag') || (!!revealEl.value?.contains(el) && /^(INPUT|TEXTAREA)$/.test(el.tagName))
}
function revealLeave() {
  revealInside = false
  clearTimeout(revealTimer)
  const later = () => (revealTimer = setTimeout(() => (revealInside ? null : revealBusy() ? later() : (revealed.value = null)), REVEAL_CLOSE_MS))
  later()
}
const revealSide = (which) => (which === 'library' ? lay.value.libraryDock || 'left' : side.value)
// the window's own layer is cut away under a revealed sidebar, so it lies on the window's material as a docked one does
const revealClip = computed(() => {
  if (!revealed.value) return null
  const w = revealed.value === 'library' ? lay.value.libraryWidth : lay.value.inspectorWidth
  return { clipPath: revealSide(revealed.value) === 'right' ? `inset(0 ${w}px 0 0)` : `inset(0 0 0 ${w}px)` }
})
const inspectorParts = computed(() => activeZone('inspector').length > 0)
const side = computed(() => dockSide())
// the width of the panes on the right, past which the window's controls end the toolbar
const rightPaneWidth = computed(() => {
  let w = 0
  if (showInspector.value && side.value === 'right') w += inspectorRail.value ? railWidth() : lay.value.inspectorWidth
  if (showLibrary.value && lay.value.libraryDock === 'right') w += compact.value ? railWidth() : lay.value.libraryWidth
  return w
})
// The window's controls sit in a strip above the pane at the window's right edge when it is full width; down to its icons, or with no pane there, they end the toolbar and the icons start at the top.
const controlsOver = computed(() => {
  if (S.ui.windowButtons === false || !windowed) return false
  if (showLibrary.value && lay.value.libraryDock === 'right') return !compact.value
  if (showInspector.value && side.value === 'right') return !inspectorRail.value
  return false
})
// the sidebar at the window's top left at its full width
const leftPane = computed(() => {
  if (showLibrary.value && lay.value.libraryDock !== 'right') return compact.value ? null : 'library'
  if (showInspector.value && side.value === 'left') return inspectorRail.value ? null : 'inspector'
  return null
})
// a sidebar's row that opens its pinned top, so it never scrolls away
const firstRow = (zone) => {
  const list = activeZone(zone)
  return list.length && baseOf(list[0]) === 'row' && list.includes(PIN_TOP) ? list[0] : null
}
// A Mac's window buttons lead the sidebar at the top left as a Mac app's own sidebar has them: in its first row, which the layout may move or remove, else in a strip of their own above it.
// With no sidebar there, or one down to its icons, they lead the toolbar.
const lightsAt = computed(() => {
  const at = new Set()
  if (!S.lights) return at
  const pane = S.itemWindow ? null : leftPane.value
  if (!pane) at.add('toolbar')
  else at.add((!(pane === 'library' && tabsOn.value) && firstRow(pane)) || 'strip:' + pane)
  if (revealed.value && revealSide(revealed.value) === 'left') at.add(firstRow(revealed.value) || 'strip:reveal')
  return at
})
provide('lightsAt', lightsAt)
// the Inspector as its widgets' icons, each opening its widget beside it
const inspectorRail = computed(() => (!!lay.value.inspectorCompact || inspectorNarrow.value) && side.value !== 'bottom' && !S.customize)
const showInspector = computed(() => (S.customize && !splitOn.value) || (lay.value.inspector && inspectorParts.value && !lay.value.merged && S.libOpen))
watch([libraryHidden, inspectorHidden], ([l, i]) => {
  if ((revealed.value === 'library' && !l) || (revealed.value === 'inspector' && !i)) revealed.value = null
})
// the right panel as the lower half of the left one
const splitOn = computed(() => !!lay.value.merged && lay.value.mergeMode === 'split' && (S.customize || (lay.value.inspector && inspectorParts.value && S.libOpen)))
const tabsOn = computed(() => !!lay.value.merged && lay.value.mergeMode !== 'split' && lay.value.inspector && inspectorParts.value)
const showFilter = computed(() => S.customize || (lay.value.filterbar && S.libOpen && !S.viewer && (S.view === 'grid' || filtersPage()) && activeZone('filterbar').length > 0))

// ---------------------------------------------------------------- panel resizing
let resizeOff = null
function resize(e, which) {
  resizeOff?.()
  const sash = e.currentTarget
  sash?.classList.add('resizing')
  const start = e.clientX
  const startY = e.clientY
  const l = L()
  const w0 = which === 'library' ? l.libraryWidth : which === 'inspector' ? l.inspectorWidth : l.inspectorHeight
  const pane = which === 'split' ? sash.parentElement.getBoundingClientRect() : null
  const move = (ev) => {
    if (which === 'split') {
      l.splitRatio = Math.max(SPLIT_MIN, Math.min(1 - SPLIT_MIN, (ev.clientY - pane.top) / pane.height))
      return
    }
    if (which === 'inspector-h') {
      l.inspectorHeight = Math.max(140, Math.min(900, w0 - (ev.clientY - startY)))
      return
    }
    let d = ev.clientX - start
    if ((which === 'library' && l.libraryDock === 'right') || (which === 'inspector' && dockSide() !== 'left')) d = -d
    const v = Math.max(which === 'library' ? 180 : 200, Math.min(620, w0 + d))
    if (which === 'library') l.libraryWidth = v
    else l.inspectorWidth = v
  }
  const up = () => {
    resizeOff?.()
    saveUi()
  }
  resizeOff = () => {
    sash?.classList.remove('resizing')
    window.removeEventListener('pointermove', move)
    window.removeEventListener('pointerup', up)
    window.removeEventListener('pointercancel', up)
    resizeOff = null
  }
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', up)
  window.addEventListener('pointercancel', up)
}

installDrops()

// The web view's own menu (Back, Refresh, Print) would reload or leave the app. Text fields and selected text keep it for copy and paste, and one Curio sends for a finger held down (shared/touch.js) tells by this whether anything took it.
window.addEventListener('contextmenu', (e) => {
  if (!e.isTrusted) return
  const text = e.target.closest?.('input, textarea, [contenteditable]') || String(window.getSelection?.() || '').trim()
  if (!e.defaultPrevented && !text) e.preventDefault()
})

// the main window tells FFmpeg what its player reads, and makes plugin pages' thumbnails
const stopWaiting = watch(() => S.ready, (ready) => {
  if (!ready) return
  if (!S.prefsWindow && !S.itemWindow && !S.pluginWindow && !S.toolWindow) {
    reportCodecs()
    startPageJobs()
    startDownloads()
  }
  queueMicrotask(() => stopWaiting())
}, { immediate: true })

// Something dropped on the window never makes it leave the app. Text boxes still take dropped text; files arrive through the program itself.
function keepPageOnDrop(e) {
  if (!e.target?.closest?.('input, textarea')) e.preventDefault()
}

let removeKeyboard
onMounted(() => {
  window.addEventListener('dragover', keepPageOnDrop)
  window.addEventListener('drop', keepPageOnDrop)
  removeKeyboard = installKeyboard({ grid: () => gridRef.value })
})
onBeforeUnmount(() => removeKeyboard())
// as text, so it searches only for a changed setting: each reading makes an array of its own, and Random would be dealt again
watch(
  () => JSON.stringify([
    lay.value.sort.key,
    lay.value.sort.field,
    lay.value.sort.desc,
    lay.value.layout === 'spectrum' ? 'none' : lay.value.group?.key || 'none',
    lay.value.layout === 'spectrum' ? '' : lay.value.group?.field || '',
    lay.value.layout === 'spectrum' ? false : !!lay.value.group?.desc,
    !!lay.value.subfolders,
    cardFieldsFor(lay.value).join(','),
  ]),
  () => requestSearch(),
)
watch(() => S.customize, (on) => {
  if (on) S.editScreen = liveScreen()
  else {
    S.editAspect = null
    S.editScreen = null
  }
})
void currentAspect
</script>

<template>
  <!-- on a library of another computer, or in the app for Android, while there is none to show -->
  <RemoteStart v-if="S.remoteStart" />

  <!-- "Open in New Window": just the item -->
  <div v-else-if="S.ready && S.itemWindow" class="app"><main class="center viewing" style="--controls-pad: var(--wc-width, 0px)"><LayoutZone name="toolbar" mode="bar" class="top-zone" data-no-scrollbar data-window-drag /><div class="content"><ItemViewer v-if="S.viewer" /></div></main><TheDialogs /><PageOverlay /><WindowControls /><ToolPopup /><TagFolderPicker /><ApiAsk v-if="S.tool" /><TheToasts /></div>

  <!-- a Window plugin's page -->
  <PluginWindow v-else-if="S.ready && S.pluginWindow" />

  <!-- one of Curio's tools -->
  <ToolWindow v-else-if="S.ready && S.toolWindow" />

  <!-- Settings, in its own window -->
  <div v-else-if="S.ready && S.prefsWindow" class="shell"><SettingsWindow /><TheDialogs /><TagFolderPicker /><ApiAsk /><PageOverlay /><WindowControls edges-only /><TheToasts /></div>

  <div v-else-if="S.ready" class="shell">
    <LayoutEditor v-if="S.customize" />
    <div class="app" :class="{ 'side-right': lay.libraryDock === 'right', editing: S.customize }" :style="revealClip">
      <template v-if="showLibrary">
        <aside class="pane side" :class="{ 'rail-pane': rail, 'on-right': lay.libraryDock === 'right' }" :style="{ width: (compact ? railWidth() : lay.libraryWidth) + 'px', order: lay.libraryDock === 'right' ? 8 : 0 }">
          <!-- the window's controls over a full pane at the right edge, a Mac's window buttons over one on the left that no row there takes them in -->
          <div v-if="lay.libraryDock === 'right' && controlsOver" class="win-head" data-window-drag />
          <div v-else-if="lightsAt.has('strip:library')" class="win-head" data-window-drag><MacWindowButtons /></div>
          <template v-if="splitOn">
            <div class="split-part" :style="{ flex: `0 0 ${(lay.splitRatio || 0.5) * 100}%` }"><LayoutZone name="library" mode="panel" class="grow" /></div>
            <div class="resizer-h split-line" @pointerdown.prevent="resize($event, 'split')" />
            <div class="split-part grow"><LayoutZone name="inspector" class="grow" /></div>
          </template>
          <template v-else>
            <SelectButton v-if="tabsOn" v-model="mergedTab" class="panel-tabs" :options="[{ v: 'library', l: $t('layout.zones.library') }, { v: 'inspector', l: $t('layout.zones.inspector') }]" optionLabel="l" optionValue="v" :allowEmpty="false" />
            <LayoutZone v-if="tabsOn && mergedTab === 'inspector'" name="inspector" class="grow" />
            <LayoutZone v-else name="library" :mode="rail ? 'rail' : 'panel'" class="grow" />
          </template>
        </aside>
        <div v-if="!compact" class="resizer" :style="{ order: lay.libraryDock === 'right' ? 7 : 1 }" @pointerdown.prevent="resize($event, 'library')" />
      </template>
      <main class="center" :class="{ viewing: S.viewer }" :style="{ order: 4, '--controls-pad': controlsOver ? `max(0px, calc(var(--wc-width, 0px) - ${rightPaneWidth}px))` : 'var(--wc-width, 0px)' }">
        <LayoutZone name="toolbar" mode="bar" class="top-zone" data-no-scrollbar data-window-drag />
        <LayoutZone v-if="showFilter" name="filterbar" mode="bar" class="filter-zone" />
        <div class="content" @pointerdown="S.sideFocus = false">
          <WelcomeScreen v-if="!S.libOpen" />
          <template v-else>
            <TagsView v-if="!S.viewer && S.view === 'tags'" />
            <DisplaySpectrum v-else-if="!S.view.startsWith('view:') && S.view !== 'tags' && shownLay.layout === 'spectrum'" ref="gridRef" :class="{ behind: !!S.viewer }" :inert="!!S.viewer" />
            <DisplayGrid v-else-if="!S.view.startsWith('view:') && S.view !== 'tags'" ref="gridRef" :class="{ behind: !!S.viewer }" :inert="!!S.viewer" />
            <ItemViewer v-if="S.viewer" />
          </template>
          <!-- a View plugin's page stays loaded once opened, so going back to it finds it as it was; behind the items it listed it is only made invisible, as a frame that isn't laid out has its timers held back to one a second -->
          <div v-for="v in openViews" v-show="S.libOpen && !S.viewer && shownView() === v.key" :key="v.key" class="view-page" :class="{ unseen: S.view !== v.key }"><PluginFrame :ref="(el) => (viewFrames[v.key] = el)" :plugin="v.plugin" :page="v.page" role="view" :visible="!S.viewer && S.view === v.key" :run="viewRunOf(v)" :search="v.search == null ? null : S.viewSearch[v.key] || ''" /></div>
          <ItemMenu v-if="S.view.startsWith('view:')" :ref="setViewMenu" />
          <div v-if="S.fileDrag?.at" class="drag-ghost" :style="{ left: `${S.fileDrag.at.x + 14}px`, top: `${S.fileDrag.at.y + 12}px` }">{{ fileDropText(S.fileDrag) }}</div>
          <div v-else-if="S.fileDrag" class="file-drop"><div class="file-drop-label"><AppIcon name="download" :size="22" />{{ fileDropText(S.fileDrag) }}</div></div>
        </div>
        <SelectionBar v-if="S.picking && !S.viewer" />
        <template v-if="showInspector && side === 'bottom'">
          <div class="resizer-h" @pointerdown.prevent="resize($event, 'inspector-h')" />
          <LayoutZone name="inspector" class="bottom-inspector" :style="{ height: lay.inspectorHeight + 'px' }" />
        </template>
      </main>
      <template v-if="showInspector && side !== 'bottom'">
        <div v-if="!inspectorRail" class="resizer" :style="{ order: side === 'left' ? 3 : 5 }" @pointerdown.prevent="resize($event, 'inspector')" />
        <aside class="pane side" :class="{ 'rail-pane': inspectorRail, 'on-right': inspectorRail && side === 'right' }" :style="{ width: (inspectorRail ? railWidth() : lay.inspectorWidth) + 'px', order: side === 'left' ? 2 : 6 }">
          <div v-if="side === 'right' && controlsOver && !inspectorRail" class="win-head" data-window-drag />
          <div v-else-if="lightsAt.has('strip:inspector')" class="win-head" data-window-drag><MacWindowButtons /></div>
          <LayoutZone name="inspector" :mode="inspectorRail ? 'rail' : 'panel'" class="grow" />
        </aside>
      </template>
    </div>
    <!-- the edges a hidden sidebar comes out of, and the sidebar itself, over the window -->
    <template v-for="which in ['library', 'inspector']" :key="which">
      <div v-if="which === 'library' ? libraryHidden : inspectorHidden" class="reveal-edge" :class="revealSide(which)" @pointerenter="revealEnter(which)" @pointerleave="revealLeave" />
    </template>
    <aside v-if="revealed" ref="revealEl" class="reveal side" :class="revealSide(revealed)" :style="{ width: (revealed === 'library' ? lay.libraryWidth : lay.inspectorWidth) + 'px' }" @pointerenter="revealEnter(revealed)" @pointerleave="revealLeave">
      <div v-if="revealSide(revealed) === 'right' && S.ui.windowButtons !== false" class="win-head" data-window-drag />
      <div v-else-if="lightsAt.has('strip:reveal')" class="win-head" data-window-drag><MacWindowButtons /></div>
      <LayoutZone :name="revealed" mode="panel" class="grow" />
    </aside>
    <LayoutDrawer v-if="S.phone" />
    <TheDialogs />
    <ToolPopup />
    <TagFolderPicker />
    <ApiAsk />
    <PageOverlay />
    <PageJobFrames />
    <ActionDialog />
    <WindowControls main :right="controlsOver ? 0 : rightPaneWidth" />
    <!-- a tool shows its own progress -->
    <TheToasts :progress="!S.tool" />
  </div>
</template>

<style scoped>
.view-page { position: absolute; inset: 0; }
.view-page.unseen { visibility: hidden; }
.shell { display: flex; flex-direction: column; height: 100dvh; width: 100vw; }
.app { flex: 1; min-height: 0; display: flex; height: 100%; width: 100%; background: var(--bg); }
.pane { flex: none; height: 100%; }
.side { display: flex; flex-direction: column; background: var(--panel); min-width: 0; }
.panel-tabs { display: flex; flex: none; margin: calc(0.56rem * var(--g)) var(--pane-pad) calc(0.42rem * var(--g)); }
.panel-tabs :deep(.p-togglebutton) { flex: 1; }
.center { flex: 1; min-width: 0; display: flex; flex-direction: column; background: var(--bg); }
.top-zone { min-height: round(3.36rem * var(--row), 1px); flex: none; padding: 0.49rem calc(var(--pane-pad) + var(--controls-pad, 0px)) 0.49rem var(--pane-pad); }
.top-zone :deep(.icon-btn:not(.mini):not(.small)) { height: var(--control-h); min-width: var(--control-h); }
.win-head { display: flex; align-items: center; height: round(3.36rem, 1px); flex: none; padding-left: var(--pane-pad); }
/* A sidebar of icons that doesn't start with a row of buttons (which has its own room above) starts level with the toolbar's buttons (34px each with a 1px margin), or under the window's buttons where an open sidebar's first widget does. */
.side:not(:has(> .win-head)) > :deep(.zone.rail > .zone-sec.top:not(:has(> .slot:first-child.part-row))) { padding-top: calc(1.68rem * var(--row) - 1.26rem); }
.win-head + :deep(.zone.rail > .zone-sec.top:not(:has(> .slot:first-child.part-row))) { padding-top: calc(0.7rem * var(--g) - 1px); }
.rail-pane { border-right: 1px solid var(--border); }
.rail-pane.on-right { border-right: 0; border-left: 1px solid var(--border); }
/* a hidden sidebar, out over the window from its edge; the strip it comes out of reaches a little inside, so a window that isn't maximised needn't be met at its very last pixel */
.reveal-edge { position: fixed; top: 0; bottom: 0; z-index: 60; width: round(0.7rem, 1px); }
.reveal-edge.left { left: 0; }
.reveal-edge.right { right: 0; top: 3.36rem; }
.reveal { position: fixed; top: 0; bottom: 0; z-index: 70; height: auto; }
.reveal.left { left: 0; border-right: 1px solid var(--border); }
.reveal.right { right: 0; border-left: 1px solid var(--border); }
.filter-zone { flex: none; padding: 0.14rem var(--pane-pad) calc(0.56rem * var(--g)); min-height: round(2.1rem, 1px); }
.content { flex: 1; min-height: 0; position: relative; }
.behind { visibility: hidden; pointer-events: none; }
.resizer { flex: none; width: 0.28rem; margin: 0 -0.14rem; z-index: 5; cursor: col-resize; background: transparent; position: relative; }
.resizer::after { content: ''; position: absolute; left: 50%; top: 0; bottom: 0; width: 1px; transform: translateX(-50%); background: var(--border); transition: background-color var(--anim), width var(--anim); }
.resizer:hover::after { background: var(--accent); width: 0.14rem; transition-delay: var(--anim); }
.resizer.resizing::after { background: var(--accent); width: 0.14rem; transition-delay: 0s; }
.resizer-h { height: 0.28rem; margin: -0.14rem 0; cursor: row-resize; z-index: 5; position: relative; }
.resizer-h::after { content: ''; position: absolute; top: 50%; left: 0; right: 0; height: 1px; transform: translateY(-50%); background: var(--border); transition: background-color var(--anim), height var(--anim); }
.resizer-h:hover::after { background: var(--accent); height: 0.14rem; transition-delay: var(--anim); }
.resizer-h.resizing::after { background: var(--accent); height: 0.14rem; transition-delay: 0s; }
.bottom-inspector { flex: none; border-top: 1px solid var(--border); background: var(--panel); }
/* the edit mode frames the spaces itself */
.app.editing :is(.resizer, .resizer-h):not(:hover, .resizing)::after { background: transparent; }
.app.editing .bottom-inspector { border-top-color: transparent; }
.file-drop { position: absolute; inset: 0.56rem; z-index: 30; border-radius: calc(10px * var(--r)); background: color-mix(in srgb, var(--accent) 16%, transparent); display: flex; align-items: center; justify-content: center; pointer-events: none; }
.file-drop-label { border: 1px solid var(--border); display: inline-flex; align-items: center; gap: calc(0.7rem * var(--g)); padding: calc(0.7rem * var(--g)) calc(1.26rem * var(--g)); border-radius: calc(10px * var(--r)); background: var(--surface); color: var(--text); font-size: 1.15rem; }
.split-part { display: flex; flex-direction: column; min-height: 0; min-width: 0; }
.split-line { flex: none; }
</style>
