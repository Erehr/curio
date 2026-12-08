<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { S, themeShown } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import { call } from '../platform/ipc.js'
import { language } from '../shared/i18n.js'
import { pluginKeys } from '../plugins/pluginActions.js'
import AppMenu from '../shared/AppMenu.vue'
import { Side, SIDE_MIN, SIDE_MAX } from './side.js'
import { Comic } from './comic.js'
import { BOOK_EXTS, openBook } from './bookfile.js'
import { ReadState } from './readstate.js'
import { DEFAULTS, current } from './defaults.js'
import { createReaderHost } from './readerHost.js'
import { keyText, t } from './readerText.js'

const PLUGIN = 'builtin.format.book'
const props = defineProps({ item: { type: Object, required: true } })

const rootEl = ref()
const sideEl = ref()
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
          fn?.({ id: it.id })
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
let side = null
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

function handleTool(id, menu = false, value = undefined, key = false) {
  if (id === 'side') openPanel('contents')
  else if (id === 'bookmark' && !menu && !key) openPanel('bookmarks')
  else if (id === 'search' && !key) openPanel('search')
  else reading?.tool(id, menu, value)
}

function handleRawKey(e) {
  if (e.key === 'Escape' && side?.open && !e.target?.closest?.('input, textarea, select')) {
    closeSide()
    return true
  }
  return !!reading?.key(e)
}

function publishTools(args) {
  if (!args || (!args.buttons?.length && !args.labels?.length && !args.slider && !args.keys?.length)) {
    if (S.viewerTools?.frame === 'reader') S.viewerTools = null
    return
  }
  const buttons = (args.buttons || []).map((b) => ({ id: String(b.id), label: String(b.label ?? b.id), icon: b.icon || null, on: !!b.on, panel: normalizePanel(b.panel) }))
  const sl = args.slider
  const slider = sl && sl.id != null ? { id: String(sl.id), label: String(sl.label ?? ''), min: Number(sl.min ?? 0), max: Math.max(Number(sl.min ?? 0), Number(sl.max ?? 1)), step: Number(sl.step || 1), value: Number(sl.value ?? sl.min ?? 0), dir: sl.dir === 'rtl' ? 'rtl' : 'ltr' } : null
  const labels = (args.labels || []).map((l) => ({ id: String(l.id), text: String(l.text ?? '') })).filter((l) => l.text)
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
}

const curio = createReaderHost({ showMenu, setTools: publishTools })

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

function layoutSide() {
  const root = rootEl.value
  if (!root || !side) return
  const v = reading?.view_() || {}
  const open = !!(reading?.sideable && v.side)
  root.classList.toggle('side-open', open)
  root.classList.toggle('side-right', !!v.rtl)
  root.style.setProperty('--side-w', `${Math.min(SIDE_MAX, Math.max(SIDE_MIN, settings.sideWidth || DEFAULTS.sideWidth))}px`)
  if (!open) return side.hide()
  side.show(v.sideTab || reading.firstTab())
  side.resized()
}

function panelOpen(tab) {
  const v = reading?.view_()
  if (!reading?.sideable || !v?.side) return false
  const at = v.sideTab || side?.tab || reading.firstTab()
  if (tab === 'contents') return at === 'contents' || at === 'pages'
  return at === tab
}

function closeSide() {
  if (!reading?.sideable || !reading.view_().side) return
  reading.setOwn({ side: false })
  layoutSide()
  reading.tools()
}

function openPanel(tab) {
  if (!reading?.sideable) return
  if (panelOpen(tab)) return closeSide()
  const target = tab === 'contents' ? reading.firstTab() : tab
  reading.setOwn({ side: true, sideTab: target })
  layoutSide()
  side?.focusQuery()
  reading.tools()
}

function toggleSide() {
  openPanel('contents')
}

function changeSettings(values) {
  const next = { ...(S.ui.reader || {}), ...values }
  for (const [k, v] of Object.entries(next)) if (v === null) delete next[k]
  S.ui.reader = next
  saveUi()
  settings = current(next)
  reading?.settingsChanged()
  layoutSide()
  return Promise.resolve(settings)
}

async function bookReading(fixed) {
  const [{ FixedBook }, { Books }] = await bookCode
  const key = fixed ? 'fixed' : 'books'
  return (made[key] ||= fixed ? new FixedBook(mainEl.value, shell) : new Books(mainEl.value, shell))
}

const shell = {
  curio,
  get side() {
    return side
  },
  get readState() {
    return readState
  },
  say,
  layoutSide,
  toggleSide,
  openPanel,
  closeSide,
  panelOpen,
  changeSettings,
  settings: () => settings,
  remembered: (kind) => settings[`${kind}View`] || {},
  remember: (kind, change) => changeSettings({ [`${kind}View`]: { ...(settings[`${kind}View`] || {}), ...change } }),
  setTools: (tools) => publishTools(tools),
  keyOf: (id) => keyText(keys[id] || ''),
  saved: (id, value) => curio.plugin.itemState.set({ id, value }).catch(() => {}),
  passKey: (e) => window.dispatchEvent(new KeyboardEvent('keydown', { key: e.key, code: e.code, ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, altKey: e.altKey, metaKey: e.metaKey, repeat: e.repeat, cancelable: true })),
  find: () => {
    if (!reading?.sideable) return
    reading.setOwn({ side: true, sideTab: 'search' })
    layoutSide()
    side?.find()
    reading.tools()
  },
}

async function openCurrent(itRow) {
  if (!itRow || !mainEl.value || !side) return
  const seq = ++openSeq
  reading?.save?.(true)
  reading?.close()
  reading = null
  const id = itRow.id
  side.load([], [])
  readState.stop()
  mainEl.value.hidden = false
  layoutSide()
  say('')
  const openNote = setTimeout(() => seq === openSeq && !reading && say(t('reader.opening')), 80)
  const isBook = BOOK_EXTS.includes((itRow.ext || '').toLowerCase())
  let next = comic
  let opened = null
  let handed = false
  if (isBook) bookCode ||= Promise.all([import('./fixedbook.js'), import('./books.js')])
  try {
    const [kept, it] = await Promise.all([
      curio.plugin.itemState.get({ id }).then((r) => r.value || {}, () => ({})),
      curio.item.get({ id }).catch(() => null),
    ])
    clearTimeout(openNote)
    if (seq !== openSeq) return
    readState.start(id, it?.fields)
    opened = isBook ? await openBook(curio, itRow, it) : null
    if (seq !== openSeq) return opened?.book.destroy?.()
    if (opened) next = await bookReading(opened.fixed)
    if (seq !== openSeq) return opened.book.destroy?.()
    reading = next
    handed = true
    await next.open(itRow, kept, it, opened)
    if (seq !== openSeq) return
    layoutSide()
  } catch (e) {
    clearTimeout(openNote)
    if (!handed) opened?.book?.destroy?.()
    if (seq !== openSeq) return
    next?.close()
    reading = null
    layoutSide()
    say(isBook ? t('reader.cantOpenBook', { error: e.message || e }) : t('reader.cantOpenArchive', { error: e.message || e }))
    publishTools({})
  }
}

function trackPointer(e) {
  lastPointer = { clientX: e.clientX, clientY: e.clientY }
}

onMounted(async () => {
  // One-time migration of legacy curio-reader plugin settings into S.ui.reader
  if (!S.ui.reader) {
    const legacy = await call('plugin_settings_get', { plugin: 'curio.reader' }).catch(() => null)
    if (legacy && Object.keys(legacy).length) {
      S.ui.reader = legacy
      saveUi()
      settings = current(legacy)
    }
  }
  readState = new ReadState(curio, () => settings.readState)
  side = new Side(sideEl.value, {
    pictures: null,
    on: {
      go: (key) => reading?.goTo(key),
      menu: (p, pages) => reading?.pageMenu(p, pages),
      toggle: () => reading?.toggleMark(),
      close: () => closeSide(),
      remove: (key) => reading?.removeMark(key),
      rename: (key, label) => reading?.renameMark(key, label),
      tab: (tab) => reading?.setOwn({ sideTab: tab }),
      resizing: (w) => rootEl.value?.style.setProperty('--side-w', `${w}px`),
      resized: (w) => changeSettings({ sideWidth: w }),
      search: (q) => reading.search(q),
      stopSearch: () => reading?.stopSearch?.(),
      keyOf: (id) => keyText(keys[id] || ''),
    },
  })
  comic = new Comic(mainEl.value, shell)
  globalThis.readerProbe = () => reading
  openCurrent(props.item)
})

watch(() => `${props.item.id}:${props.item.mtime}:${props.item.size}`, () => {
  if (side) openCurrent(props.item)
})

watch(() => S.ui.reader, (v) => {
  settings = current(v)
  reading?.settingsChanged()
  layoutSide()
}, { deep: true })

watch(() => themeShown.theme, () => reading?.style?.())
watch(() => language(), () => {
  side?.words()
  reading?.languageChanged?.()
})
watch(() => JSON.stringify([S.ui.keys, S.contrib.viewerKeys]), () => {
  keys = pluginKeys(PLUGIN).viewer || {}
  side?.drawMarks()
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
window.addEventListener('pagehide', saveBeforeHide)

onBeforeUnmount(() => {
  openSeq++
  window.removeEventListener('pagehide', saveBeforeHide)
  reading?.save?.(true)
  reading?.close()
  made.books?.destroy?.()
  reading = null
  if (globalThis.readerProbe) delete globalThis.readerProbe
  if (S.viewerTools?.frame === 'reader') S.viewerTools = null
})
</script>

<template>
  <div ref="rootEl" class="reader-root fills-stage" @pointerdown.stop="trackPointer" @contextmenu.stop="trackPointer" @wheel.stop>
    <aside ref="sideEl" class="reader-side" hidden />
    <div ref="mainEl" class="reader-main" />
    <div ref="noteEl" class="reader-note faint" hidden />
    <AppMenu ref="ctxMenu" :model="menuModel" @hide="onMenuHide" />
  </div>
</template>

<style src="./reader.css"></style>
