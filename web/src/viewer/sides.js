import { S } from '../app/state.js'
import { FLOATING } from '../shared/touch.js'

// a phone is narrow, and a thumb doesn't reach far across it
const SHARE = 0.25
const PHONE_SHARE = 1 / 3

/** Whether a press may end as a click on a side: one on a control is the control's, and one beside an open menu only closes that. */
export const forSides = (e) => !e.target.closest?.('button, input, a[href]') && !document.querySelector(FLOATING)

/** Which way a click or tap `x` px from the left of a view `width` px wide goes: -1 on its left side, 1 on its right, 0 between them. */
export function sideOf(x, width) {
  const side = width * (S.phone ? PHONE_SHARE : SHARE)
  return x < side ? -1 : x >= width - side ? 1 : 0
}
