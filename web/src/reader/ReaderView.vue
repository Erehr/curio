<script>
let legacyReaderChecked = false
</script>

<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { flushWith, saveUi } from '../app/preferences.js'
import { call, errorText } from '../platform/ipc.js'
import { language } from '../shared/i18n.js'
import { pluginKeys } from '../plugins/pluginActions.js'
import AppMenu from '../shared/AppMenu.vue'
import { Comic } from './comic.js'
import { BOOK_EXTS, openBook } from './bookfile.js'
import { isAway, ReadState } from './readstate.js'
import { current } from './defaults.js'
import { createReaderHost } from './readerHost.js'
import { keyText, t } from './readerText.js'
import { clearViewerSearch, closeViewerSearch, openViewerSearch, setViewerSearch } from '../viewer/viewerSearch.js'
import { clearViewerNav, closeViewerNav, loadViewerNav, openViewerBookmarks, openViewerContents, setViewerMarks, setViewerNav, setViewerPlace } from '../viewer/viewerNav.js'
import { clearViewerZoom, setViewerZoom } from '../viewer/viewerControls.js'

const PLUGIN = 'builtin.format.book'
// said only when opening takes long enough to wonder: most are open before the words could be read
const OPENING_MS = 400
const props = defineProps({ item: { type: Object, required: true } })

const rootEl = ref()
const mainEl = ref()
const noteEl = ref()
const ctxMenu = ref()
const menuModel = ref([])

let lastPointer = { clientX: 200, clientY: 200 }
let pendingMenu = null

function showMenu(items) {
  if (pendingMenu) {
    const prev = pendingMenu
    pendingMenu = null
    prev({ id: null })
  }
  return new Promise((resolve) => {
    pendingMenu = resolve
    const mapItem = (it) => {
      if (it.separator) return { separator: true }
      const out = {
        label: it.label,
        icon: it.icon || undefined,
        disabled: !!it.disabled,
        checked: !!it.checked,
        current: !!it.current,
        danger: !!it.danger,
        command: it.items?.length ? undefined : () => {
          const fn = pendingMenu
          pendingMenu = null
          // Defer past AppMenu's click event so actions opening an OpenVue Popover aren't dismissed by the menu click itself.
          setTimeout(() => fn?.({ id: it.id }), 0)
        },
      }
      if (it.items?.length) out.items = it.items.map(mapItem)
      return out
    }
    menuModel.value = (items || []).map(mapItem)
    ctxMenu.value?.show(lastPointer)
  })
}

function onMenuHide() {
  if (!pendingMenu) return
  const fn = pendingMenu
  pendingMenu = null
  fn({ id: null })
}

let settings = current(S.ui.reader)
let keys = pluginKeys(PLUGIN).viewer || {}
let reading = null
let openSeq = 0
let comic = null
let readState = null
let bookCode = null
const made = {}

function normalizePanel(p) {
  if (!Array.isArray(p) || !p.length) return null
  const tabs = p.some((x) => x && x.tab != null)
    ? p.map((x) => ({ label: String(x.tab ?? ''), icon: x.icon || null, controls: x.controls || [] }))
    : [{ label: '', icon: null, controls: p }]
  return tabs.filter((x) => x.controls.length)
}

function handleTool(id, menu = false, value = undefined) {
  if (id === 'side') {
    if (menu) reading?.placesMenu?.()
    else if (reading?.sideable) openViewerContents() || openViewerBookmarks()
  } else reading?.tool(id, menu, value)
}

function handleRawKey(e) {
  if (e.key === 'Escape' && !e.target?.closest?.('input, textarea, select') && closeSide()) {
    return true
  }
  return !!reading?.key(e)
}

function publishTools(args) {
  if (!args || (!args.buttons?.length && !args.labels?.length && !args.slider && !args.keys?.length)) {
    if (S.viewerTools?.frame === 'reader') S.viewerTools = null
    clearViewerZoom('reader')
    return
  }
  const buttons = (args.buttons || []).map((b) => ({ id: String(b.id), label: String(b.label ?? b.id), icon: b.icon || null, on: !!b.on, panel: normalizePanel(b.panel) }))
  const normSlider = (sl) => (sl && sl.id != null ? { id: String(sl.id), label: String(sl.label ?? ''), min: Number(sl.min ?? 0), max: Math.max(Number(sl.min ?? 0), Number(sl.max ?? 1)), step: Number(sl.step || 1), value: Number(sl.value ?? sl.min ?? 0), dir: sl.dir === 'rtl' ? 'rtl' : 'ltr' } : null)
  const slider = normSlider(args.slider)
  const labels = (args.labels || []).map((l) => ({ id: String(l.id), text: String(l.text ?? ''), tip: l.tip ? String(l.tip) : '', scrub: normSlider(l.scrub) })).filter((l) => l.text)
  const toolKeys = Array.isArray(args.keys) ? args.keys.map(String) : null
  S.viewerTools = {
    frame: 'reader',
    plugin: PLUGIN,
    labels,
    buttons,
    slider,
    keys: toolKeys,
    onTool: (id, ev) => {
      if (ev) lastPointer = ev
      handleTool(id, !!ev, undefined, false)
    },
    onChange: (id, value) => handleTool(id, false, value, false),
    onKey: (id) => handleTool(id, false, undefined, true),
    onRawKey: handleRawKey,
  }
  const zc = reading?.zoomControl?.() || null
  if (zc) setViewerZoom(zc)
  else clearViewerZoom('reader')
}

const curio = createReaderHost({ showMenu, setTools: publishTools })

let saveFailed = false
let unsaved = false
// said once until a save works again, since every page turned saves; a lost connection has a notice of its own
function notSaved(e) {
  if (isAway(e)) unsaved = true
  if (saveFailed || isAway(e)) return
  saveFailed = true
  curio.ui.notify({ text: t('reader.notSaved', { error: errorText(e) }), severity: 'error' })
}

// in a browser nothing waits for the computer but this page
watch(() => S.linkLost, (lost) => {
  if (lost || !unsaved) return
  unsaved = false
  reading?.saveSoon(true)
})

function say(what) {
  const note = noteEl.value
  const main = mainEl.value
  if (!note || !main) return
  if (what instanceof Node) {
    note.replaceChildren(what)
    main.hidden = true
  } else {
    note.textContent = what
    if (!what) main.hidden = false
  }
  note.hidden = !what
}

function closeSide() {
  return closeViewerSearch() || closeViewerNav()
}

function openPanel(tab) {
  if (!reading?.sideable) return
  if (tab === 'search') shell.find()
  else if (tab === 'bookmarks') openViewerBookmarks()
  else openViewerContents()
}

function toggleSide() {
  if (!reading?.sideable) return
  if (!closeViewerNav()) openViewerContents() || openViewerBookmarks()
}

let ownReaderSettings = null
function changeSettings(values) {
  const next = { ...(S.ui.reader || {}), ...values }
  for (const [k, v] of Object.entries(next)) if (v === null) delete next[k]
  ownReaderSettings = next
  S.ui.reader = next
  saveUi()
  settings = current(next)
  reading?.settingsChanged()
  return Promise.resolve(settings)
}

async function bookReading(fixed) {
  const [{ FixedBook }, { Books }] = await bookCode
  const key = fixed ? 'fixed' : 'books'
  return (made[key] ||= fixed ? new FixedBook(mainEl.value, shell) : new Books(mainEl.value, shell))
}

const sideBridge = {
  load: loadViewerNav,
  setMarks: setViewerMarks,
  setPlace: setViewerPlace,
}

const shell = {
  curio,
  side: sideBridge,
  get readState() {
    return readState
  },
  say,
  /** The page grid was opened or closed over the pages. */
  sideChanged() {
    if (sideFor == null) return
    offerSide()
    if (reading?.sideable) reading.fillSide()
  },
  toggleSide,
  openPanel,
  closeSide,
  changeSettings,
  settings: () => settings,
  remembered: (kind) => settings[`${kind}View`] || {},
  remember: (kind, change) => changeSettings({ [`${kind}View`]: { ...(settings[`${kind}View`] || {}), ...change } }),
  setTools: (tools) => publishTools(tools),
  keyOf: (id) => keyText(keys[id] || ''),
  rawKeyOf: (id) => keys[id] || '',
  saved: (id, value) => curio.plugin.itemState.set({ id, value }).then(() => (saveFailed = false), notSaved),
  passKey: (e) => !window.dispatchEvent(new KeyboardEvent('keydown', { key: e.key, code: e.code, ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, altKey: e.altKey, metaKey: e.metaKey, repeat: e.repeat, cancelable: true })),
  find: (text) => {
    if (!reading?.sideable || !reading?.search) return
    closeViewerNav()
    openViewerSearch(text)
  },
}

// the file whose contents, bookmarks and search the viewer has, once it is open
let sideFor = null
/** Gives the viewer the contents, bookmarks and search of what is read, or takes them away where every page shows as a grid. */
function offerSide() {
  if (!reading?.sideable) {
    clearViewerNav()
    clearViewerSearch('reader')
    return
  }
  setViewerNav({
    go: (key) => reading?.goTo(key),
    toggleMark: () => reading?.toggleMark(),
    removeMark: (key) => reading?.removeMark(key),
    renameMark: (key, label) => reading?.renameMark(key, label),
    keyOf: shell.keyOf,
  })
  if (!reading.search) return clearViewerSearch('reader')
  setViewerSearch({
    owner: 'reader',
    itemKey: `reader:${sideFor}`,
    live: false,
    placeholder: () => t('reader.search.placeholder'),
    search: (q) => reading?.search?.(q),
    go: (hit) => reading?.goTo?.(hit.key),
    stop: () => reading?.stopSearch?.(),
  })
}

async function openCurrent(itRow) {
  if (!itRow || !mainEl.value) return
  sideFor = null
  const seq = ++openSeq
  clearViewerSearch('reader')
  clearViewerNav()
  clearViewerZoom('reader')
  reading?.save?.(true)
  reading?.close()
  reading = null
  const id = itRow.id
  readState.stop()
  mainEl.value.hidden = false
  say('')
  const openNote = setTimeout(() => seq === openSeq && !reading && say(t('reader.opening')), OPENING_MS)
  const isBook = BOOK_EXTS.includes((itRow.ext || '').toLowerCase())
  let next = comic
  let opened = null
  let handed = false
  if (isBook) bookCode ||= Promise.all([import('./fixedbook.js'), import('./books.js')])
  try {
    // Run archive listing / book opening in parallel with reading state & metadata lookups instead of serially.
    const [kept, it, extra] = await Promise.all([
      curio.plugin.itemState.get({ id }).then((r) => r.value || {}, () => ({})),
      curio.item.get({ id }).catch(() => null),
      isBook ? openBook(curio, itRow, itRow) : curio.archive.list({ id }),
    ])
    clearTimeout(openNote)
    if (seq !== openSeq) {
      if (isBook) extra?.book?.destroy?.()
      return
    }
    readState.start(id, it?.fields)
    opened = isBook ? extra : null
    if (opened) next = await bookReading(opened.fixed)
    if (seq !== openSeq) return opened?.book?.destroy?.()
    reading = next
    handed = true
    await next.open(itRow, kept, it, isBook ? opened : extra)
    if (seq !== openSeq) return
    sideFor = id
    offerSide()
  } catch (e) {
    clearTimeout(openNote)
    if (!handed) opened?.book?.destroy?.()
    if (seq !== openSeq) return
    next?.close()
    reading = null
    say(isBook ? t('reader.cantOpenBook', { error: e.message || e }) : t('reader.cantOpenArchive', { error: e.message || e }))
    publishTools({})
  }
}

function trackPointer(e) {
  lastPointer = { clientX: e.clientX, clientY: e.clientY }
}

onMounted(async () => {
  readState = new ReadState(curio, () => settings.readState)
  comic = new Comic(mainEl.value, shell)
  // One-time migration of legacy curio-reader plugin settings into S.ui.reader
  if (!S.ui.reader && !legacyReaderChecked && S.can.files) {
    legacyReaderChecked = true
    const legacy = await call('plugin_settings_get', { plugin: 'curio.reader' }).catch(() => null)
    if (legacy && Object.keys(legacy).length) {
      S.ui.reader = legacy
      saveUi()
      settings = current(legacy)
    }
    // closed before the answer came
    if (!mainEl.value) return
  }
  openCurrent(props.item)
})

watch(() => `${props.item.id}:${props.item.mtime}:${props.item.size}`, () => {
  if (mainEl.value) openCurrent(props.item)
})

watch(() => S.ui.reader, (v) => {
  if (v === ownReaderSettings) return
  settings = current(v)
  reading?.settingsChanged()
}, { deep: true })

watch(() => S.themeVer, () => reading?.style?.())
watch(() => language(), () => {
  reading?.languageChanged?.()
})
watch(() => JSON.stringify([S.ui.keys, S.contrib.viewerKeys]), () => {
  keys = pluginKeys(PLUGIN).viewer || {}
})

// Sync manual reading-status changes from the Inspector's Reading widget while this item stays open.
watch(() => S.detail, (det) => {
  if (!readState || !det?.asset || det.asset.id !== props.item.id) return
  const byKey = (k) => {
    const f = S.sidebar.fields.find((x) => x.key === k)
    return f ? (det.values || []).filter((v) => v.field_id === f.id) : []
  }
  const st = byKey('read_state')[0]?.text || ''
  const progRow = byKey('read_progress')[0]
  const prog = progRow ? Number(progRow.num ?? progRow.text) : null
  const dates = byKey('read_date').map((v) => v.text || '')
  if (readState.sync(props.item.id, st, Number.isFinite(prog) ? prog : null, dates)) {
    reading?.onReadingChanged?.(st === 'reading')
  }
})

const saveBeforeHide = () => reading?.save?.(true)
const onFrameDown = () => closeSide()
const unflush = flushWith(saveBeforeHide)
window.addEventListener('pagehide', saveBeforeHide)
window.addEventListener('curio-frame-down', onFrameDown)

onBeforeUnmount(() => {
  openSeq++
  clearViewerSearch('reader')
  clearViewerNav()
  clearViewerZoom('reader')
  unflush()
  window.removeEventListener('pagehide', saveBeforeHide)
  window.removeEventListener('curio-frame-down', onFrameDown)
  reading?.save?.(true)
  reading?.close()
  comic?.destroy?.()
  made.fixed?.destroy?.()
  made.books?.destroy?.()
  reading = null
  if (S.viewerTools?.frame === 'reader') S.viewerTools = null
})
</script>

<template>
  <div ref="rootEl" class="reader-root fills-stage" @pointerdown.stop="trackPointer" @contextmenu.prevent.stop="trackPointer" @wheel.stop>
    <div ref="mainEl" class="reader-main" />
    <div ref="noteEl" class="reader-note faint" hidden />
    <AppMenu ref="ctxMenu" :model="() => menuModel" @hide="onMenuHide" />
  </div>
</template>

<style src="./reader.css"></style>
