// What a card says below its picture, for the grid and for a View plugin's page that draws items its own way (`view.cards`).
import { S } from '../app/state.js'
import { badgeShown, L } from '../layout/arrangement.js'
import { tagColor } from '../tags/tags.js'
import { activeCardFields } from './listColumns.js'

const bareTitle = (it) => (it.ext && it.title.toLowerCase().endsWith('.' + it.ext.toLowerCase()) ? it.title.slice(0, -it.ext.length - 1) : it.title)
export const titleOf = (it, lay) => (lay.showExt && it.ext ? `${bareTitle(it)}.${it.ext}` : bareTitle(it))

/** The text of a card field that is only text. */
export const cardLine = (c, item, cells) => (c.value ? c.value(item) : c.cardCell ? c.cardCell(cells) : c.cell ? c.cell(cells) : '')

function lineOf(f, item, cells) {
  if (f.id === 'note') return item.note && { text: item.note }
  if (f.render === 'tags') return cells?.tags?.length && { tags: cells.tags.map((t) => ({ name: t.name, color: tagColor(t.name) })) }
  if (f.render === 'chips') return f.chips?.(cells)?.length && { tags: f.chips(cells).map((name) => ({ name, color: null })) }
  if (f.render === 'rating') return item.rating > 0 && { rating: item.rating }
  if (f.render === 'colors') return cells?.asset?.palette?.length && { colors: cells.asset.palette.slice(0, 6).map((p) => `rgb(${p.color.join(',')})`) }
  const text = cardLine(f, item, cells)
  return text && { text }
}

/** What the card of an item whose row is here says, as set in Display. */
export function cardInfo(id) {
  const item = S.items.get(id)
  if (!item) return { name: null, badge: null, explicit: false, lines: [] }
  const lay = L()
  const cells = S.cells.get(id)
  const fields = activeCardFields(lay, S.sidebar.fields, S.contrib.columns)
  const ext = item.ext.toUpperCase()
  const alone = lay.showExt && !lay.showName && !fields.some((f) => f.id === 'ext') ? [{ text: ext }] : []
  return { name: lay.showName ? titleOf(item, lay) : null, badge: badgeShown(lay) && ext ? ext : null, explicit: !!item.explicit, lines: [...alone, ...fields.map((f) => lineOf(f, item, cells)).filter(Boolean)] }
}
