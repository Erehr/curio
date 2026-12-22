// How large the cards of the view on show can be: past one card to a row nothing gets larger, however far a slider goes.
import { reactive } from 'vue'
import { S } from '../app/state.js'

export const SIZE_MIN = 60
export const SIZE_MAX = 640
// one card to a row holds on for a while, so a pinch doesn't flip between one and two
const ALONE = 1.2
const IN_COLUMNS = new Set(['grid', 'masonry'])

/** The width the cards are laid out in and the gap between them, as the view on show has them. */
export const cardRoom = reactive({ width: 0, gap: 0 })

const largestIn = (columns) => (cardRoom.width + cardRoom.gap) / columns - cardRoom.gap
const columnsOf = (size) => Math.max(1, Math.floor((cardRoom.width + cardRoom.gap) / (size + cardRoom.gap)))

export function largestSize(layout) {
  if (!cardRoom.width || layout === 'list') return SIZE_MAX
  return Math.round(Math.max(SIZE_MIN, Math.min(SIZE_MAX, IN_COLUMNS.has(layout) ? largestIn(2) * ALONE : cardRoom.width)))
}
export const clampSize = (px, layout) => Math.round(Math.max(SIZE_MIN, Math.min(largestSize(layout), px)))

/** On a phone only a few columns fit and a size between two changes nothing: the middle size of each number of columns, smallest first, or null where any size counts. */
export function columnSizes(layout) {
  if (!S.phone || !cardRoom.width || !IN_COLUMNS.has(layout)) return null
  const sizes = []
  for (let n = columnsOf(SIZE_MIN); n > 0; n--) sizes.push(Math.round(Math.sqrt(Math.max(SIZE_MIN, largestIn(n + 1)) * Math.min(largestSize(layout), largestIn(n)))))
  return sizes
}
/** Which of columnSizes a size falls to. */
export const columnStep = (size) => columnsOf(SIZE_MIN) - columnsOf(size)
