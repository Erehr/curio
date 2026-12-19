import Select from 'openvue/select'
import MultiSelect from 'openvue/multiselect'
import Listbox from 'openvue/listbox'
import ColorPicker from 'openvue/colorpicker'
import { t } from './i18n.js'

/** Gives an OpenVue list component Curio's filter defaults (focused search box and localized placeholder). */
export function applyFilterDefaults(c, autoFocus = true) {
  if (autoFocus) c.extends.props.autoFilterFocus.default = true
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

/** Defaults Curio gives OpenVue's components: a list with a search has it focused as it opens, so typing searches at once, and says what it is. */
export function openvueDefaults() {
  for (const c of [Select, MultiSelect]) applyFilterDefaults(c, true)
  applyFilterDefaults(Listbox, false)
  patchColorPicker()
}
