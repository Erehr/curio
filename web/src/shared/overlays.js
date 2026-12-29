// What popups hold in common.
const NESTED_OVERLAY = ['p-contextmenu', 'p-select-overlay', 'p-datepicker-panel']
const inNestedOverlay = (e) => !!e?.composedPath?.().some((n) => n?.classList && NESTED_OVERLAY.some((c) => n.classList.contains(c)))

/** Keeps a Popover open while a menu or list opened from it is clicked. */
export function keepUnderMenus(pop) {
  if (!pop) return
  const own = pop.isTargetClicked
  pop.isTargetClicked = (e) => own.call(pop, e) || inNestedOverlay(e)
}
