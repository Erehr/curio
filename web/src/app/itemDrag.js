// Dragging items out of the view on show: from their cards and from the Inspector's preview.
import { S } from './state.js'
import { beginDrag, cancelDrag } from './dragDrop.js'
import { acceptItemDrop, itemDropText } from './drops.js'
import { call, errorText } from '../platform/ipc.js'
import { toast } from './notify.js'

/** Follows a press that may become a drag of the items `ids()` answers, read again as it goes on. Inside the window it drops them onto folders, tags and the like, outside it gives their files. `opts` as `beginDrag` has them. */
export function dragItems(e, ids, opts = {}) {
  const from = S.scope.kind === 'folder' ? S.scope.id : null
  const root = S.scope.kind === 'root' || S.scope.kind === 'rootdir' ? S.scope.id : null
  const trashed = S.scope.kind === 'trash'
  const uncategorized = S.scope.kind === 'uncategorized'
  beginDrag(e, { type: 'items', ids: ids(), from, root, trashed }, () => `${ids().length} item(s)`, {
    count: () => ids().length,
    accept: (target) => acceptItemDrop(target, { ids: ids(), from, root, trashed, uncategorized, sidebar: S.sidebar }),
    describe: (target, mods) => itemDropText(target, ids().length, S.sidebar, { how: mods?.how, from, root, trashed }),
    onLeaveWindow: S.can.files && (() => call('start_drag', { ids: ids() }).catch((err) => (cancelDrag(), toast(errorText(err), 'error')))),
    ...opts,
    onStart: () => {
      opts.onStart?.()
      S.drag = true
    },
    onEnd: () => (S.drag = null),
  })
}
