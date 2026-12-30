// In a browser and the app for Android the Back button (a gesture on a phone) closes what is on top, then goes back through what was looked at, and only then leaves the page.
// The page holds as many entries of the browser's history as there are steps to go back, each marked with its depth.
import { ref, watch } from 'vue'
import { S } from './state.js'
import { answerAsked } from './windowRequests.js'
import { goBack } from '../library/navigation.js'
import { stopPicking } from '../library/selection.js'
import { closeTool } from '../tools/tools.js'
import { byTouch, FLOATING } from '../shared/touch.js'

// S.dialogs also keeps which page of Settings is open
const openDialogs = () => Object.keys(S.dialogs).filter((k) => k !== 'prefsTab' && S.dialogs[k])
const escape = () => (document.activeElement || document.body).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }))

const floating = () => [...document.querySelectorAll(FLOATING)]
// the menus and lists opened by a finger, which a phone shows as sheets over everything; those opened by a mouse come and go too lightly to be steps
const sheets = ref(0)
const countSheets = () => (sheets.value = byTouch() ? floating().length : 0)
/** Closes the menu or list on top, leaving the one it was opened from. */
function closeFloating() {
  window.dispatchEvent(new CustomEvent('curio-frame-down', { detail: floating().at(-2) }))
  if (sheets.value) sheets.value--
}

/** Every step back there is, the first to be taken last. */
function steps() {
  const out = S.itemWindow ? [] : S.back.map(() => goBack)
  const home = S.scope.view || 'grid'
  if (S.view !== home) out.push(() => (S.view = home))
  if (S.picking) out.push(stopPicking)
  if (S.viewer && !S.itemWindow) out.push(() => (S.fullscreen ? (S.fullscreen = false) : (S.viewer = null)))
  if (S.drawer) out.push(() => (S.drawer = null))
  if (S.tool) out.push(closeTool)
  if (S.tool && S.toolSide) out.push(() => (S.toolSide = false))
  for (const k of openDialogs()) out.push(() => (['prefs', 'scan'].includes(k) ? (S.dialogs[k] = false) : escape()))
  // asked for by a tool or a plugin's page, and over it; its menus and pickers are steps of their own
  if (S.apiAsk && !['menu', 'tags', 'folders'].includes(S.apiAsk.kind)) out.push(() => answerAsked(null))
  if (S.picker) out.push(() => (S.picker = null))
  for (let i = 0; i < sheets.value; i++) out.push(closeFloating)
  return out
}

/** Takes steps back until this many are left, or one isn't taken, such as a question that wants an answer. */
function stepBack(to) {
  for (let left = steps(); left.length > to; ) {
    left.at(-1)()
    const now = steps()
    if (now.length >= left.length) return
    left = now
  }
}

export function installBackButton() {
  // a page loaded again starts from where it is
  history.replaceState({ ...history.state, depth: 0 }, '')
  let depth = 0
  // moves asked for here, which are no press of the button
  let own = false
  function follow() {
    if (own) return
    const wanted = steps().length
    while (depth < wanted) history.pushState({ depth: ++depth }, '')
    if (depth > wanted) {
      own = true
      history.go(wanted - depth)
    }
  }
  window.addEventListener('popstate', (e) => {
    const to = e.state?.depth ?? 0
    const pressed = !own && to < depth
    own = false
    depth = to
    if (pressed && floating().length) closeFloating()
    else if (pressed) stepBack(to)
    follow()
  })
  // full screen left by the browser's own key or gesture, which says so nowhere else
  document.addEventListener('fullscreenchange', () => document.fullscreenElement || (S.fullscreen = S.wholeScreen = false))
  new MutationObserver(countSheets).observe(document.body, { childList: true })
  watch(() => steps().length, follow, { flush: 'post', immediate: true })
}
