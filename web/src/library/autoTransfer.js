// Auto-Transfer: new assets going from one library to another by themselves (src/core/remote/auto_transfer.rs). The shell keeps the entries, which belong to this device, whichever library a window shows.
import { openPrefs } from '../app/preferences.js'
import { toast } from '../app/notify.js'
import { S } from '../app/state.js'
import { call, errorText } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import { t } from '../shared/i18n.js'
import { listedRoot } from '../sidebar/sidebar.js'

export const autoTransferOp = (op, args = {}) => call('auto_transfer', { what: { op, ...args } })

/** The libraries that can be sent from or to. */
export const transferable = () => S.libraries.filter((l) => l.exists)

/** What can be chosen of a library: the open one's is here, others are asked. */
export const listsOf = async (library) => (S.libOpen && library.current && library.id ? S.sidebar : autoTransferOp('sidebar', { library: library.path }))

/** A library as an entry has it. */
export const sideOf = async (library) => ({ computer: library.computer?.id ?? null, library: library.id || (await listsOf(library)).id, name: library.name, path: library.path })
export const NO_SIDE = { computer: null, library: '', name: '' }

const CAMERA = /(^|[\\/])DCIM[\\/]Camera[\\/]?$/i

/** Adds an entry, off until it is set up: `what` of the open library to the one other there is, on a phone its camera's photos to a computer. Answers the entries. */
export async function addAutoTransfer(what = null) {
  const all = transferable()
  const from = all.find((l) => l.current && (what || !android || !l.computer)) || all.find((l) => !l.computer) || all[0]
  const others = all.filter((l) => l !== from)
  const to = (android && others.find((l) => l.computer)) || (others.length === 1 ? others[0] : null)
  if (android && !what) {
    const camera = (await listsOf(from)).roots.find((r) => listedRoot(r) && CAMERA.test(r.path))
    if (camera) what = { kind: 'location', uid: camera.uid, name: camera.label }
  }
  return autoTransferOp('save', { entry: { on: false, from: await sideOf(from), what: what || { kind: 'all', uid: null, name: '' }, to: to ? await sideOf(to) : NO_SIDE } })
}

/** The menu entry of a folder, location or smart folder that has what is new in it go to another library. */
export const autoTransferEntry = (kind, place, many) => ({
  label: t('sidebar.menu.autoTransfer'), icon: 'transfer', visible: S.can.transfer && !many && !!place?.uid && transferable().length > 1,
  command: () => addAutoTransfer({ kind, uid: place.uid, name: place.label ?? place.name }).then(() => openPrefs('autotransfer'), (e) => toast(errorText(e), 'error')),
})
