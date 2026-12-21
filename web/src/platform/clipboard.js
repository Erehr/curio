// Text for the clipboard. A browser gives a page the clipboard only over an encrypted connection; elsewhere a selection is copied, as Ctrl+C would.

/** Puts text on the clipboard; rejects when neither way works. */
export async function copyText(text) {
  if (navigator.clipboard) return navigator.clipboard.writeText(text)
  const box = document.createElement('textarea')
  box.value = text
  box.readOnly = true
  box.style.cssText = 'position: fixed; opacity: 0'
  // inside an open dialog, which keeps the focus to itself
  const back = document.activeElement
  const home = back?.closest?.('.p-dialog, .p-popover') || document.body
  home.append(box)
  box.select()
  const done = document.execCommand('copy')
  box.remove()
  back?.focus?.()
  if (!done) throw new Error("The browser didn't allow copying")
}
