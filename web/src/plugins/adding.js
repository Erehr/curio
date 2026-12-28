// Adding plugins: a folder on a computer, a ZIP file in the app for Android, which may have several to choose from (plugins/PluginChoice.vue).
import { S } from '../app/state.js'
import { run, toast } from '../app/notify.js'
import { t } from '../shared/i18n.js'

/** Has the person pick what to add. Answers the plugins added, as `{ id, name, updated }`, none when they didn't. */
export async function addPlugins() {
  let got = await run('plugin_add', { ids: null }).catch(() => null)
  if (got?.choose) {
    const ids = await new Promise((done) => (S.dialogs.pluginChoice = { plugins: got.choose, done }))
    S.dialogs.pluginChoice = null
    // asked without any too, which lets go of the file
    got = await run('plugin_add', { ids }).catch(() => null)
  }
  const added = got?.added || []
  if (added.length === 1) toast(added[0].updated ? t('plugins.add.updated', { name: added[0].name }) : t('plugins.add.added', { name: added[0].name }))
  else if (added.length) toast(t('plugins.add.addedMany', { count: added.length }))
  return added
}
