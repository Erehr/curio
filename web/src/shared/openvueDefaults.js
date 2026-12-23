import Select from 'openvue/select'
import MultiSelect from 'openvue/multiselect'
import Listbox from 'openvue/listbox'
import ColorPicker from 'openvue/colorpicker'
import Dialog from 'openvue/dialog'
import Popover from 'openvue/popover'
import { OverlayRegistry } from '@openvue/core/utils'
import { t } from './i18n.js'
import { hasKeyboard } from './keys.js'

/** Gives an OpenVue list component Curio's filter defaults (focused search box and localized placeholder). */
export function applyFilterDefaults(c, autoFocus = true) {
  if (autoFocus && hasKeyboard) c.extends.props.autoFilterFocus.default = true
  c.extends.props.filterPlaceholder = { type: String, default: () => t('shared.search') }
}

let colorPickerPatched = false
/** OpenVue's ColorPicker leaves `localHue` undefined for achromatic colours (#fff, #000, greys), turning hue into NaN and locking output to #000000 until the hue bar is dragged. */
function patchColorPicker() {
  if (colorPickerPatched) return
  colorPickerPatched = true
  const origToHSB = ColorPicker.methods.toHSB
  ColorPicker.methods.toHSB = function toHSB(value) {
    if (!Number.isFinite(this.localHue)) this.localHue = 0
    return origToHSB.call(this, value)
  }
  const origValidateHSB = ColorPicker.methods.validateHSB
  ColorPicker.methods.validateHSB = function validateHSB(hsb) {
    return origValidateHSB.call(this, { ...hsb, h: Number.isFinite(hsb?.h) ? hsb.h : 0 })
  }
}

let overlaysPatched = false
/** OpenVue's Popover, Select, MultiSelect and ColorPicker only listen to `click` for outside dismissal, so right-clicking to open a context menu, opening an AppMenu via hover/@click.stop, or clicking into a plugin/reader frame leaves them open. */
function patchOverlayDismiss() {
  if (overlaysPatched) return
  overlaysPatched = true
  const containsNode = (el, node) => !!(el && node && (el === node || el.contains(node)))
  const containsPoint = (el, x, y) => {
    if (!el || typeof x !== 'number' || typeof y !== 'number') return false
    const r = el.getBoundingClientRect()
    return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
  }
  const configs = [
    [Popover, (vm) => vm.visible, (vm) => vm.container, (vm) => vm.hide()],
    [Select, (vm) => vm.overlayVisible, (vm) => vm.overlay, (vm) => vm.hide()],
    [MultiSelect, (vm) => vm.overlayVisible, (vm) => vm.overlay, (vm) => vm.hide()],
    [ColorPicker, (vm) => vm.overlayVisible, (vm) => vm.picker, (vm) => (vm.overlayVisible = false)],
  ]
  for (const [comp, isVisible, getEl, close] of configs) {
    const origBind = comp.methods.bindOutsideClickListener
    const origUnbind = comp.methods.unbindOutsideClickListener
    comp.methods.bindOutsideClickListener = function bindOutsideClickListener() {
      origBind.call(this)
      if (this._curioDismiss) return
      const onContext = (e) => {
        if (!isVisible(this)) return
        const el = getEl(this)
        if (!el || containsNode(el, e.target) || e.composedPath?.().includes(el) || OverlayRegistry.isInside(e, el)) return
        close(this)
      }
      const onMenuOpen = (e) => {
        if (!isVisible(this)) return
        const el = getEl(this)
        const d = e.detail || {}
        if (!el) return
        if (d.target && (containsNode(el, d.target) || OverlayRegistry.isInside({ target: d.target }, el))) return
        if (!d.target && containsPoint(el, d.x, d.y)) return
        close(this)
      }
      const onFrameDown = (e) => {
        if (!isVisible(this)) return
        const el = getEl(this)
        if (el && containsNode(el, e.detail)) return
        close(this)
      }
      this._curioDismiss = { onContext, onMenuOpen, onFrameDown }
      document.addEventListener('contextmenu', onContext, true)
      window.addEventListener('curio-menu-open', onMenuOpen)
      window.addEventListener('curio-frame-down', onFrameDown)
    }
    comp.methods.unbindOutsideClickListener = function unbindOutsideClickListener() {
      origUnbind.call(this)
      const h = this._curioDismiss
      if (!h) return
      document.removeEventListener('contextmenu', h.onContext, true)
      window.removeEventListener('curio-menu-open', h.onMenuOpen)
      window.removeEventListener('curio-frame-down', h.onFrameDown)
      this._curioDismiss = null
    }
  }
}

/** OpenVue's Dialog gives the keyboard to its Close button when nothing in it asks for it, ring and all. The dialog itself takes it here, and Tab goes on from there. */
function patchDialogFocus() {
  const orig = Dialog.methods.focus
  Dialog.methods.focus = function focus() {
    const el = this.container
    if (!el || el.contains(document.activeElement)) return
    if (el.querySelector('[autofocus]')) return orig.call(this)
    el.tabIndex = -1
    el.focus({ preventScroll: true })
  }
}

/** Defaults Curio gives OpenVue's components: a list with a search has it focused as it opens, so typing searches at once, and says what it is. */
export function openvueDefaults() {
  for (const c of [Select, MultiSelect]) applyFilterDefaults(c, true)
  applyFilterDefaults(Listbox, false)
  patchColorPicker()
  patchOverlayDismiss()
  patchDialogFocus()
}
