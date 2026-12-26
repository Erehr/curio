// What a key does in the window; which key runs which action, and the defaults, are in shortcuts.js.
import { getCurrentWindow } from '../platform/windowFrame.js'
import { t } from '../shared/i18n.js'
import { S } from './state.js'
import { L, cycleLibrary, cycleInspector, togglePanels } from '../layout/arrangement.js'
import { saveUi, openPrefs } from './preferences.js'
import { selectAll, clearSelection, selectOnly, selectRange } from '../library/selection.js'
import { setScope, goBack, goForward, resetFilters, shownView } from '../library/navigation.js'
import { requestSearch } from '../library/results.js'
import { edit, addToLastFolder } from '../library/edits.js'
import { toast } from './notify.js'
import { openViewer, stepViewer, stepFile } from '../viewer/session.js'
import { openItem, pasteClipboard } from '../library/lifecycle.js'
import { openPicker } from '../tags/tags.js'
import { startNewFolder, deleteSide, setAllFoldersOpen, stepSidebar, jumpSidebar } from '../sidebar/sidebar.js'
import { actionFor, typingAllowed, comboOf, normalise, FROM_PAGE, fromWriter } from './shortcuts.js'
import { runUserAction } from '../actions/actions.js'
import { pluginActionFor, runPluginAction, viewerKeyFor } from '../plugins/pluginActions.js'
import { AUDIO_SPEEDS, VIDEO_SPEEDS, VOLUME_STEP, copyFrame, saveFrame, skipSeconds, stepVolume } from '../formats/playerState.js'
import { fit, flip, nextTextMode, rotate, scrollText, toggleText, viewerMounted, zoomStep } from '../viewer/viewerControls.js'
import { openViewerSearch, viewerSearch } from '../viewer/viewerSearch.js'
import { clampSize } from '../display/cardSize.js'
import { neighbor } from '../shared/gridLayout.js'
import { call, errorText } from '../platform/ipc.js'
import { copyText } from '../platform/clipboard.js'
import { viewerKeyPressed, viewerPlugin } from '../plugins/bridge.js'
import { openTool } from '../tools/tools.js'
import { openDownloads } from '../tools/downloads.js'
import { copyTags, pasteTags, customThumb, clipboardThumb, copyFiles, duplicate, exportFiles, refreshThumbs, inNewWindow } from '../library/itemActions.js'

const RATED_NOTICE_MS = 1000
// the item grid's component, null while another view shows
let grid = () => null

// What the player's shortcuts do.
const openMedia = () => document.querySelector('.viewer video, .viewer audio')
function runPlayerAction(id, m) {
  const speeds = m.tagName === 'AUDIO' ? AUDIO_SPEEDS : VIDEO_SPEEDS
  const step = skipSeconds(m.duration)
  const speed = (d) => {
    // a song plays at 1x where the speed kept is one only a video has, as the player's bar shows
    const kept = speeds.indexOf(S.ui.playerSpeed || 1)
    const next = speeds[(kept < 0 ? speeds.indexOf(1) : kept) + d]
    if (next) {
      S.ui.playerSpeed = next
      saveUi()
    }
  }
  const frames = (n) => {
    m.pause()
    m.currentTime += n * S.startup.frameSeconds
  }
  switch (id) {
    case 'player.copyFrame': return m.tagName === 'VIDEO' ? copyFrame() : undefined
    case 'player.saveFrame': return m.tagName === 'VIDEO' ? saveFrame() : undefined
    case 'player.louder': return stepVolume(VOLUME_STEP)
    case 'player.quieter': return stepVolume(-VOLUME_STEP)
    case 'player.seekAhead': m.currentTime += step; return
    case 'player.seekBack': m.currentTime -= step; return
    case 'player.faster': return speed(1)
    case 'player.slower': return speed(-1)
    case 'player.frameBack': return frames(-1)
    case 'player.frameAhead': return frames(1)
    case 'player.tenBack': return frames(-10)
    case 'player.tenAhead': return frames(10)
  }
}

// what changes the library's view or needs its panels: a window of one item has none, and would be left empty
const LIBRARY_ONLY = new Set(['go.tags', 'nav.back', 'nav.forward', 'filters.toggle', 'filters.clear', 'sidebar.filter', 'folders.openAll', 'folder.new', 'folder.newInside', 'folder.defaultTags', 'smart.new', 'library.choose', 'item.selectAll', 'item.paste', 'look.gray'])

function runAction(id, key) {
  const l = L()
  const sel = () => [...S.selected]
  const last = () => S.selected[S.selected.length - 1]
  const layoutOf = { 'layout.masonry': 'masonry', 'layout.justified': 'justified', 'layout.grid': 'grid', 'layout.list': 'list', 'layout.spectrum': 'spectrum' }
  const scopes = { 'go.all': 'all', 'go.uncategorized': 'uncategorized', 'go.untagged': 'untagged', 'go.recent': 'recent', 'go.random': 'random', 'go.trash': 'trash' }
  if (S.itemWindow && (layoutOf[id] || scopes[id] || LIBRARY_ONLY.has(id))) return
  if (layoutOf[id]) {
    if (layoutOf[id] === 'spectrum' && shownView()) return
    l.layout = layoutOf[id]
    return saveUi()
  }
  if (scopes[id]) return setScope(scopes[id])
  if (id === 'rating.favorite' || id === 'rating.explicit') {
    if (S.selected.length) {
      const ids = sel()
      const key = id === 'rating.favorite' ? 'favorite' : 'explicit'
      const allOn = ids.every((x) => (S.items.get(x) || (S.detail?.asset?.id === x ? S.detail.asset : null))?.[key])
      edit[key](ids, !allOn)
    }
    return
  }
  if (id.startsWith('rating.')) {
    if (S.selected.length) {
      const stars = Number(id.slice(-1))
      // a refusal says so itself
      edit.rating(sel(), stars).then(() => toast(t('app.rated', { count: stars }), 'info', RATED_NOTICE_MS), () => {})
    }
    return
  }
  switch (id) {
    case 'item.actions': return document.querySelector('[data-action-btn]')?.click()
    case 'thumb.fromFile': if (S.selected.length) customThumb(); return
    case 'thumb.fromClipboard': if (S.selected.length) clipboardThumb(); return
    case 'folder.defaultTags': {
      if (S.scope.kind === 'folder') {
        const f = S.sidebar.folders.find((x) => x.id === S.scope.id)
        if (f) S.dialogs.autoTag = { kind: 'folder', id: f.id, name: f.name, tags: [...(f.auto_tags || [])] }
      } else if (S.scope.kind === 'smart') {
        const sf = S.sidebar.smart.find((x) => x.id === S.scope.id)
        if (sf) S.dialogs.autoTag = { kind: 'smart', id: sf.id, name: sf.name, tags: [...(sf.auto_tags || [])] }
      } else if (S.scope.kind === 'root') {
        const r = S.sidebar.roots.find((x) => x.id === S.scope.id)
        if (r) S.dialogs.autoTag = { kind: 'root', id: r.id, name: r.label, tags: [...(r.auto_tags || [])] }
      }
      return
    }
    case 'viewer.rotate': return viewerMounted() ? rotate() : undefined
    case 'viewer.flip': return viewerMounted() ? flip() : undefined
    case 'viewer.fileBack': return stepFile(-1)
    case 'viewer.fileAhead': return stepFile(1)
    case 'panel.left': return S.itemWindow ? undefined : cycleLibrary()
    case 'panel.right': return S.itemWindow ? undefined : cycleInspector()
    case 'panel.both': return S.itemWindow ? undefined : togglePanels()
    case 'go.tags': S.view = 'tags'; S.viewer = null; return
    case 'cards.larger': if (S.viewer) return zoomStep(1); l.size = clampSize(clampSize(l.size, l.layout) * 1.15, l.layout); return saveUi()
    case 'cards.smaller': if (S.viewer) return zoomStep(-1); l.size = clampSize(clampSize(l.size, l.layout) / 1.15, l.layout); return saveUi()
    case 'viewer.zoomReset': return S.viewer ? fit() : undefined
    case 'text.mode': return nextTextMode()
    case 'text.wrap': return toggleText('wrap')
    case 'text.lines': return toggleText('lines')
    case 'text.colors': return toggleText('colors')
    case 'scroll.top': if (S.viewer) return void scrollText('top'); if (S.sideFocus && jumpSidebar(-1)) return; S.scrollTo = 0; return
    case 'scroll.bottom': if (S.viewer) return void scrollText('bottom'); if (S.sideFocus && jumpSidebar(1)) return; S.scrollTo = 1e12; return
    case 'look.gray': l.grayscale = !l.grayscale; return saveUi()
    case 'nav.back': return goBack()
    case 'nav.forward': return goForward()
    case 'search.focus': return S.viewer && viewerSearch.available ? openViewerSearch() : document.getElementById('search-box')?.focus()
    case 'filters.toggle': l.filterbar = !l.filterbar; return saveUi()
    case 'filters.clear': resetFilters(); requestSearch(); return
    case 'sidebar.filter': {
      const box = document.getElementById('side-filter')
      if (box) box.focus()
      else document.getElementById('side-filter-btn')?.click()
      return
    }
    case 'item.toFolders': return S.selected.length ? openPicker('folders', null) : undefined
    case 'item.open':
      if (S.viewer) {
        const media = openMedia()
        if (media) {
          if (media.paused) media.play()
          else media.pause()
          return
        }
        if (S.ui.spaceAction === 'scroll') return void scrollText(1)
        if (S.ui.spaceAction === 'toggle' && !S.itemWindow) {
          heldKey = null
          S.viewer = null
        }
        return
      }
      if (S.ui.spaceAction === 'scroll') return grid()?.pageDown?.(1)
      if (!S.sideFocus && S.selected.length && S.focus != null) {
        if (openViewer(S.focus, last()) && S.ui.spaceAction === 'hold') heldKey = key ?? ' '
      }
      return
    case 'item.openExternal': if (last() != null) openItem(last(), 'open'); return
    case 'item.reveal': if (last() != null) openItem(last(), 'reveal'); return
    case 'item.newWindow': if (last() != null) inNewWindow(); return
    case 'item.rename': {
      const s = S.sideSel
      const canRename = (id) => { const x = S.items.get(id); return !x || x.managed || x.organize }
      if (S.view === 'tags') S.renameSide = { kind: 'tagGroup' }
      else if (S.sideFocus && s.kind && s.ids.length === 1 && s.kind !== 'root') S.renameSide = { kind: s.kind, id: s.ids[0] }
      else if (S.selected.length === 1) { if (canRename(S.selected[0])) document.getElementById('item-name')?.focus() }
      else if (S.selected.length > 1 && S.selected.some(canRename)) openTool('rename', [...S.selected])
      return
    }
    case 'tags.pick': return S.selected.length ? openPicker('tags', null) : undefined
    case 'folders.pick': return S.selected.length ? openPicker('folders', null) : undefined
    case 'folders.openAll': return setAllFoldersOpen()
    case 'item.copyPath':
      if (S.selected.length) call('paths_of', { ids: sel() }).then((p) => copyText(p.join('\n')).then(() => toast(t('app.copiedPaths', { count: p.length })))).catch((e) => toast(errorText(e), 'error'))
      return
    case 'item.copy': if (S.selected.length) copyFiles(); return
    case 'item.duplicate': if (S.selected.length) duplicate(); return
    case 'item.selectAll': return selectAll()
    case 'item.paste': return pasteClipboard()
    case 'item.trash': {
      // Delete applies to whichever side was used last
      const s = S.sideSel
      if (S.sideFocus && s.kind && s.ids.length) return deleteSide(s.kind, [...s.ids])
      if (S.scope.kind !== 'trash') return edit.trash(sel(), true)
      return S.can.manage ? edit.purge(sel()) : undefined
    }
    case 'thumb.refresh': if (S.selected.length) refreshThumbs(); return
    case 'tags.add': return S.selected.length ? openPicker('tags', null) : undefined
    case 'tags.copy': if (S.selected.length) copyTags(); return
    case 'tags.paste': if (S.selected.length) pasteTags(); return
    case 'item.toLastFolder': if (S.selected.length) addToLastFolder(sel()); return
    case 'folder.new': return startNewFolder()
    case 'folder.newInside': return startNewFolder(S.scope.kind === 'folder' ? S.scope.id : null)
    case 'smart.new': S.dialogs.smart = { id: null, name: t('filters.smart.newName'), query: '' }; return
    case 'links.add': openDownloads(); return
    case 'item.export': if (S.selected.length) exportFiles(); return
    case 'library.choose': return document.getElementById('lib-switch')?.click()
    case 'app.settings': return openPrefs()
    case 'app.quit': call('quit_app').catch((e) => toast(errorText(e), 'error')); return
  }
}

const isTyping = (t) => !!(t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.isContentEditable || t.closest?.('[role=combobox], [role=listbox], .p-select, .p-listbox')))
// Unmodified keys (such as Tab or a letter rebound to a panel shortcut) belong to the focused field while typing.
const hasTypingMod = (e) => e.ctrlKey || e.metaKey || e.altKey || /^F\d+$/.test(e.key)

// Settings → Controls: "open only while Space is held"
let heldKey = null
function onKeyUp(e) {
  if (!heldKey || e.key !== heldKey) return
  heldKey = null
  if (S.ui.spaceAction === 'hold' && S.viewer && !isTyping(e.target)) S.viewer = null
}
function onBlur() {
  heldKey = null
}

const FILE_STEPS = { 'viewer.fileBack': -1, 'viewer.fileAhead': 1 }
const textSelected = () => {
  const sel = window.getSelection()
  return !!sel && !sel.isCollapsed && !!sel.anchorNode?.parentElement?.closest('.text-view')
}
// A modal or floating overlay (popover, context menu, select dropdown) owns keys while open, including the Escape that closes it.
// OpenVue closes them from a document listener before window onKey hears Escape, so we detect them on capture as the key goes down.
// A closing one has let the keys go: its leaving class stays until its transition ends, which waits for an animation frame a background window never gets.
const OPEN_OVERLAY = '.p-overlay-mask:not(.p-overlay-mask-leave-active), .p-popover:not(.p-anchored-overlay-leave-active), .p-contextmenu:not(.p-anchored-overlay-leave-active), .p-select-overlay:not(.p-anchored-overlay-leave-active)'
let modalKey = null
const noteModal = (e) => (modalKey = document.querySelector(OPEN_OVERLAY) ? e : null)

function onKey(e) {
  if (e === modalKey || S.recordingKey || S.picker || S.dialogs.action || S.prefsWindow || S.pluginWindow || S.toolWindow) return
  const t = e.target
  // a focused select or list takes letters and digits as type-ahead
  const typing = isTyping(t)
  const fromPage = e.fromPage === true
  // a viewer page's own keys, over every other while it shows
  if (!typing && S.viewer) {
    const k = viewerKeyFor(e, viewerPlugin())
    if (k) {
      e.preventDefault()
      return viewerKeyPressed(k.id)
    }
    if (S.viewerTools?.onRawKey?.(e)) {
      e.preventDefault()
      return
    }
  }
  // an Action's own shortcut
  if (!typing && !fromPage && S.actions.length) {
    const c = comboOf(e)
    const a = c && S.actions.find((x) => x.shortcut && normalise(x.shortcut) === c)
    if (a) {
      e.preventDefault()
      return runUserAction(a)
    }
  }
  // a plugin action's key, while the selected items have the focus, over Curio's own
  if (!typing && !fromPage && !S.sideFocus && S.view === 'grid' && S.contrib.actions?.length) {
    const a = pluginActionFor(e, S.selected)
    if (a) {
      e.preventDefault()
      runPluginAction(a, [...S.selected]).catch(() => {})
      return
    }
  }
  const id = actionFor(e, S.ui.keys || {})
  if (fromPage && id && !FROM_PAGE.has(id) && !(fromWriter(id) && (S.contrib.writers || []).includes(e.fromPlugin))) return
  // text selected in the viewer copies as text, not as files
  if (id === 'item.copy' && S.viewer && !typing && textSelected()) return
  if (FILE_STEPS[id]) {
    // these keys page the grid unless the viewer shows an item holding several files
    if (!typing && S.viewer && stepFile(FILE_STEPS[id])) {
      e.preventDefault()
      return
    }
  } else if (id?.startsWith('player.')) {
    // these keys mean something else unless a video or song is open
    const m = openMedia()
    if (m && !typing) {
      e.preventDefault()
      runPlayerAction(id, m)
      return
    }
  } else if (id && (!typing || (typingAllowed(id) && hasTypingMod(e)))) {
    e.preventDefault()
    if (e.repeat && (id === 'item.open' || id === 'panel.both')) return
    runAction(id, e.key)
    return
  }
  if (typing) return
  const k = e.key
  if (k === 'Escape') {
    if (S.drawer) S.drawer = null
    else if (S.customize) {
      S.customize = false
      S.editAspect = null
    }
    else if (S.fullscreen) S.fullscreen = false
    else if (S.itemWindow) getCurrentWindow().close().catch(() => {})
    else if (S.viewer) {
      heldKey = null
      S.viewer = null
    }
    else if (S.sideSel.ids.length > 1) {
      S.sideSel = { kind: null, ids: [], anchor: null }
      setScope('all')
    } else clearSelection()
  } else if (k === 'Enter' && !e.shiftKey && !e.ctrlKey && !S.viewer) {
    if (S.sideFocus) {
      S.sideFocus = false
      if (S.view === 'grid' && S.results.ids.length && !S.selected.length) {
        selectOnly(S.results.ids[0], 0)
        grid()?.reveal?.(0)
      }
    } else if (S.selected.length && S.focus != null) {
      openViewer(S.focus, S.selected[S.selected.length - 1])
    }
    e.preventDefault()
  } else if (k === 'PageDown' || k === 'PageUp') {
    if (S.viewer) scrollText(k === 'PageDown' ? 1 : -1)
    else grid()?.pageDown?.(k === 'PageDown' ? 1 : -1)
    e.preventDefault()
  } else if (k.startsWith('Arrow') && !e.altKey) {
    const dx = k === 'ArrowRight' ? 1 : k === 'ArrowLeft' ? -1 : 0
    const dy = k === 'ArrowDown' ? 1 : k === 'ArrowUp' ? -1 : 0
    if (S.viewer) {
      stepViewer(dx || dy)
      grid()?.reveal?.(S.viewer?.index)
    } else if (S.sideFocus && stepSidebar(dx, dy, e.shiftKey)) {
      // handled by sidebar navigation
    } else {
      const next = neighbor(grid()?.layout?.(), S.focus, dx, dy)
      if (next != null) {
        const nid = S.results.ids[next]
        if (e.shiftKey) selectRange(next, grid()?.layout?.())
        else selectOnly(nid, next)
        grid()?.reveal?.(next)
      }
    }
    e.preventDefault()
  }
}

// a mouse's side buttons go back and forward or step through items, as Settings › Controls says, rather than moving the web view through its own history
function onSideButton(e) {
  if (e.button !== 3 && e.button !== 4) return
  e.preventDefault()
  if (e.type !== 'mouseup' || S.recordingKey || S.picker || S.pluginWindow || S.toolWindow || S.itemWindow || S.prefsWindow || document.querySelector('.p-overlay-mask')) return
  const mode = S.ui.sideButtons || 'history'
  if (mode === 'none') return
  if (mode === 'navigate') {
    const d = e.button === 3 ? -1 : 1
    if (S.viewer) {
      stepViewer(d)
      grid()?.reveal?.(S.viewer?.index)
    } else if (S.results.ids.length) {
      const cur = S.focus ?? (d > 0 ? -1 : S.results.ids.length)
      const next = Math.max(0, Math.min(S.results.ids.length - 1, cur + d))
      if (next !== cur) {
        selectOnly(S.results.ids[next], next)
        grid()?.reveal?.(next)
      }
    }
    return
  }
  if (e.button === 3) goBack()
  else goForward()
}

export function installKeyboard(inputs) {
  grid = inputs.grid
  window.addEventListener('keydown', noteModal, true)
  window.addEventListener('keydown', onKey)
  window.addEventListener('keyup', onKeyUp)
  window.addEventListener('blur', onBlur)
  window.addEventListener('mousedown', onSideButton)
  window.addEventListener('mouseup', onSideButton)
  return () => {
    window.removeEventListener('keydown', noteModal, true)
    window.removeEventListener('keydown', onKey)
    window.removeEventListener('keyup', onKeyUp)
    window.removeEventListener('blur', onBlur)
    window.removeEventListener('mousedown', onSideButton)
    window.removeEventListener('mouseup', onSideButton)
  }
}
