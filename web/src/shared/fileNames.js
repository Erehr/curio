// An asset is named by its file, so a name holds only what a file name can: the field stops the other characters as they are typed.

import { t } from './i18n.js'

/** The characters Windows refuses in a file name, kept out everywhere so a library moves between systems. */
const REFUSED = /[<>:"/\\|?*\u0000-\u001f\u007f]/
// no-break spaces keep them on one line
const SHOWN = [...'\\/:*?"<>|'].join('\u00a0')
const TIP_MS = 4000

/** Text without the characters a file name can't have: a hyphen where one joined two words, nothing beside a space. */
export function fitFileName(text) {
  if (!REFUSED.test(text)) return text
  return text
    .replace(/[\s\u0000-\u001f\u007f]+/g, ' ')
    .replace(/([\p{L}\p{N}])\?+(?=[\p{L}\p{N}])/gu, '$1-')
    .replace(/["?]/g, '')
    .replace(/ ?[<>:/\\|*][ <>:/\\|*]*/g, (run, at, all) => {
      if (!at || at + run.length === all.length) return ''
      const before = run.startsWith(' ')
      const after = run.endsWith(' ')
      return before && after ? ' - ' : before || after ? ' ' : '-'
    })
}

let tip = null
let tipTimer = 0

function hideTip() {
  clearTimeout(tipTimer)
  tip?.remove()
  tip = null
}

function showTip(field) {
  hideTip()
  tip = document.createElement('div')
  tip.className = 'name-tip'
  tip.setAttribute('role', 'alert')
  tip.textContent = t('common.fileNameRefused', { characters: SHOWN })
  document.body.append(tip)
  const box = field.getBoundingClientRect()
  const { offsetWidth: width, offsetHeight: height } = tip
  const gap = 4
  tip.style.left = `${Math.max(gap, Math.min(box.left, innerWidth - width - gap))}px`
  tip.style.top = `${box.bottom + gap + height > innerHeight ? box.top - gap - height : box.bottom + gap}px`
  tipTimer = setTimeout(hideTip, TIP_MS)
}

function beforeInput(e) {
  const text = e.data ?? e.dataTransfer?.getData('text/plain')
  if (e.target.readOnly || !text || !REFUSED.test(text)) return hideTip()
  // text a keyboard is still composing can't be stopped, the characters are taken out once it is done
  if (!e.cancelable || e.isComposing) return
  e.preventDefault()
  const fit = text.length > 1 ? fitFileName(text) : ''
  // a command keeps the field's undo
  if (fit) document.execCommand('insertText', false, fit)
  showTip(e.target)
}

function input(e) {
  const field = e.target
  if (e.isComposing || !REFUSED.test(field.value)) return
  const strip = (s) => s.replace(new RegExp(REFUSED, 'g'), '')
  const caret = strip(field.value.slice(0, field.selectionStart)).length
  field.value = strip(field.value)
  field.setSelectionRange(caret, caret)
  showTip(field)
}

function composed(e) {
  if (REFUSED.test(e.target.value)) e.target.dispatchEvent(new Event('input', { bubbles: true }))
}

function guard(el, on) {
  if (on === !!el.fileNameGuard) return
  el.fileNameGuard = on
  const change = on ? 'addEventListener' : 'removeEventListener'
  el[change]('beforeinput', beforeInput)
  // before v-model reads the value
  el[change]('input', input, true)
  el[change]('compositionend', composed)
  el[change]('blur', hideTip)
}

/** On a text field that names a file or a folder on disk; not with `v-file-name="false"`. */
export const vFileName = {
  mounted: (el, { value }) => guard(el, value !== false),
  updated: (el, { value }) => guard(el, value !== false),
  beforeUnmount: hideTip,
}
