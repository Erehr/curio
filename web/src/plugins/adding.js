// Adding and removing plugins: a folder is used where it is and only unlinked, and those from a ZIP file, which may have several to choose from (plugins/PluginChoice.vue), are Curio's own copies.
import { S } from '../app/state.js'
import { run, toast } from '../app/notify.js'
import { t } from '../shared/i18n.js'

/** Has the person pick a `folder` or a `zip`. Answers the plugins added, as `{ id, name, updated }`, none when they didn't. */
export async function addPlugins(from) {
  let got = await run('plugin_add', { from, ids: null }).catch(() => null)
  if (got?.choose) {
    const ids = await new Promise((done) => (S.dialogs.pluginChoice = { plugins: got.choose, done }))
    S.dialogs.pluginChoice = null
    // asked without any too, which lets go of the file
    got = await run('plugin_add', { from, ids }).catch(() => null)
  }
  const added = got?.added || []
  if (added.length === 1) toast(added[0].updated ? t('plugins.add.updated', { name: added[0].name }) : t('plugins.add.added', { name: added[0].name }))
  else if (added.length) toast(t('plugins.add.addedMany', { count: added.length }))
  return added
}

/** What **Add plugin** offers on a computer, as a menu; `add` gets `folder` or `zip`. A phone has only ZIP files. */
export const addingMenu = (add) => [
  { label: t('plugins.add.fromFolder'), icon: 'folder-plus', command: () => add('folder') },
  { label: t('plugins.add.fromZip'), icon: 'file-zip', command: () => add('zip') },
]

/** Calls `remove` for the plugin `p`, once the person agrees when its files go too. */
export function askRemove(p, remove) {
  if (!p.unpacked) return remove()
  S.dialogs.confirm = { title: t('plugins.remove.title', { name: p.name }), body: t('plugins.remove.body'), okLabel: t('plugins.remove.ok'), ok: remove }
}
