// The tags the Inspector's widgets are about: those selected in the Tags view or the group open there, or the tag or group whose items the grid shows.
import { computed } from 'vue'
import { S } from '../app/state.js'
import { t } from '../shared/i18n.js'
import { quote } from '../filters/smartRules.js'
import { tagTree } from './tagGroups.js'

const names = (tags) => (tags.length ? `tags IN (${tags.map((x) => quote(x.name)).join(', ')})` : null)
function ofGroup(id) {
  const g = tagTree.value.byId.get(id)
  const within = tagTree.value.within(id)
  return g ? { title: g.name, tags: S.sidebar.tags.filter((x) => x.group_ids?.some((y) => within.has(y))), query: `tag_group = ${quote(g.uid)}` } : null
}

/** The query for the rated items of the tags in focus. */
export const ratedOf = (focus) => `${focus.query} AND rating >= 1`

/** `{ title, tags, query, open }`, where `query` finds their items and `open` says that no tag or group was chosen; null where the window shows something else. */
export const tagFocus = computed(() => {
  const all = S.sidebar.tags
  if (S.view === 'tags' && S.tagFocus) {
    const { names: chosen, place } = S.tagFocus
    if (chosen.length) {
      const of = new Set(chosen)
      const tags = all.filter((x) => of.has(x.name))
      return { title: chosen.length === 1 ? chosen[0] : t('tags.best.count', { count: chosen.length }), tags, query: names(tags) }
    }
    if (typeof place === 'number') return ofGroup(place)
    const tags = place === 'starred' ? all.filter((x) => x.starred) : place === 'none' ? all.filter((x) => !x.group_ids?.length) : all
    if (place === 'starred') return { title: t('tags.best.starred'), tags, query: names(tags) }
    return { title: place === 'none' ? t('tags.view.uncategorized') : t('sidebar.quick.tags'), tags, query: place === 'none' ? names(tags) : 'tags IS NOT EMPTY', open: true }
  }
  if (S.view !== 'grid') return null
  if (S.scope.kind === 'tagGroup') return ofGroup(S.scope.id)
  const tag = S.scope.kind === 'tag' && all.find((x) => x.id === S.scope.id)
  return tag ? { title: tag.name, tags: [tag], query: names([tag]) } : null
})
