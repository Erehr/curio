// Auto-Transfer: new assets going from one library to another by themselves (src/core/remote/auto_transfer.rs). The shell keeps the entries, which belong to this device, whichever library a window shows.
import { S } from '../app/state.js'
import { call } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import { t } from '../shared/i18n.js'

export const autoTransferOp = (op, args = {}) => call('auto_transfer', { what: { op, ...args } })

/** The libraries that can be sent from or to. */
export const transferable = () => S.libraries.filter((l) => l.exists)

/** An entry to begin with: `what` of the open library to the one other there is, on a phone of the phone's library to a computer. */
export function newAutoTransfer(what = null) {
  const all = transferable()
  const from = all.find((l) => l.current && (what || !android || !l.computer)) || all.find((l) => !l.computer) || all[0]
  const others = all.filter((l) => l !== from)
  const to = (android && others.find((l) => l.computer)) || (others.length === 1 ? others[0] : null)
  return { id: '', on: true, from: { path: from?.path }, what: what || { kind: 'all', uid: null, name: '' }, to: { path: to?.path }, into: null, moving: false, tags: [], folders: false, old: false }
}

/** The menu entry of a folder, location or smart folder that has what is new in it go to another library. */
export const autoTransferEntry = (kind, place, many) => ({
  label: t('sidebar.menu.autoTransfer'), icon: 'transfer', visible: S.can.transfer && !many && !!place?.uid && transferable().length > 1,
  command: () => (S.dialogs.autoTransfer = newAutoTransfer({ kind, uid: place.uid, name: place.label ?? place.name })),
})
