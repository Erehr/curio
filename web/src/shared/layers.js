/** The layer above every dialog that is open, `least` at the lowest. A dialog opened while a menu or popup is up stacks above that one's layer, so none has a fixed one. */
export const aboveDialogs = (least) => Math.max(least, ...[...document.querySelectorAll('.p-dialog-mask')].map((m) => (parseInt(m.style.zIndex, 10) || 0) + 1))
