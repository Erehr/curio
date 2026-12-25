// Copies and moves between libraries: what became of them, and those the shell carries whatever its windows show (src/core/remote/carrier.rs), which are all in the app for Android and elsewhere those with a library on another computer.
import { computed, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { call, errorText, on, saidText } from '../platform/ipc.js'
import { android } from '../platform/webBridge.js'
import { t } from '../shared/i18n.js'

/** Entries for the libraries the open one's assets can go to, on this computer and others. */
export const toLibraries = (send) => (S.can.transfer ? S.libraries.filter((l) => !l.current && l.exists) : []).map((l) => ({ label: l.name, icon: l.computer ? 'network' : 'books', count: l.computer?.name, command: () => send(l) }))

export const fieldName = (key) => S.sidebar.fields.find((f) => f.key === key)?.label || key

/** Says how a transfer to `lib` went; `left` counts what one that was stopped left out, `keptFolders` names those a move left here. Assets that `again`, when given, could move without some of their values are asked about, and only those are sent again, losing only the values named. */
export function transferDone(lib, { count, folders, kept, keptFolders = [], left = 0, error, said }, move, again) {
  const of = (reason) => kept.filter((k) => k.reason === reason)
  const [fields, exists, changed, failed] = ['fields', 'exists', 'changed', 'failed'].map(of)
  // the folders couldn't be made there, and there was nothing else
  if (error && !kept.length) return toast(saidText(said, error), 'error')
  if (left) toast(move ? t('library.transfer.stoppedMoving', { count, name: lib.name }) : t('library.transfer.stoppedCopying', { count, name: lib.name }), 'warn')
  else if (count || folders || !(kept.length || keptFolders.length)) toast(move ? t('library.movedToLibrary', { name: lib.name }) : t('library.copiedToLibrary', { name: lib.name }))
  if (exists.length) toast(t('library.transfer.exists', { count: exists.length, name: lib.name }), 'warn')
  if (changed.length) toast(t('library.transfer.changed', { count: changed.length, name: lib.name }), 'warn')
  if (failed.length) toast(t('library.transfer.failed', { count: failed.length, error: saidText(failed[0].said, failed[0].error) }), 'error')
  if (keptFolders.length && !error) toast(t('library.transfer.folders', { count: keptFolders.length.toLocaleString(), name: lib.name }, keptFolders.length), 'warn')
  if (!fields.length || !again) return
  S.dialogs.confirm = {
    title: t('library.transfer.fieldsTitle'),
    body: t('library.transfer.fieldsBody', { count: fields.length, name: lib.name, fields: [...new Set(fields.flatMap((k) => k.fields))].map(fieldName).join(', ') }),
    okLabel: t('library.transfer.fieldsOk'),
    ok: () => again({ ids: fields.map((k) => k.id), dropFields: [...new Set(fields.flatMap((k) => k.fields))] }),
  }
}

const transferOp = (op, args) => call('network_transfer', { op, ...args })
const begin = (what) => transferOp('start', { what }).catch((e) => toast(errorText(e), 'error'))

/** Whether the shell carries what goes: one of the two is on another computer, or both are on a phone, where one process has them all. */
export const isCarried = (lib) => android || !!(lib.computer || S.libraries.find((l) => l.current)?.computer)

/** Has assets of the open library, or with `folders` all in them, brought to `lib`. */
export async function carry(lib, { ids = null, folders = [], move }) {
  const from = S.libraries.find((l) => l.current)?.path
  try {
    // the ids of rows mean nothing outside this library as it is open now
    const items = ids && (await call('item_summaries', { ids })).map((r) => r.uid)
    await begin({ from, to: lib.path, items, folders: folders.map((id) => S.sidebar.folders.find((f) => f.id === id)?.uid).filter(Boolean), moving: move })
  } catch (e) {
    toast(errorText(e), 'error')
  }
}

/** Has assets of a library here, which its window handed over, brought into `folder` of the open one; `moving` takes them out of theirs. */
export function carryHere({ from, items }, folder, moving = false) {
  return begin({ from, to: S.libraries.find((l) => l.current)?.path, items, into: S.sidebar.folders.find((f) => f.id === folder)?.uid, moving })
}

const all = ref([])
// what went by itself in less time isn't shown on its way
const QUICK_MS = 2000
/** Those on their way; of Auto-Transfers only what moves, as Settings says why others wait. */
export const carried = computed(() => all.value.filter((x) => !x.result && (!x.entry || (!x.waiting && Date.now() - x.at > QUICK_MS))))
export function stopCarrying(x) {
  transferOp('stop', { id: x.id }).catch(() => {})
  if (x.entry) toast(t('library.transfer.turnedOff'))
}

/** Follows them for the main window, and says once how each ended to a person who can see it. */
export async function followTransfers() {
  if (!S.can.transfer) return
  const seen = ref(!document.hidden)
  const told = new Set()
  document.addEventListener('visibilitychange', () => (seen.value = !document.hidden))
  await on('transfers', (now) => (all.value = now))
  watch(() => seen.value && !S.dialogs.confirm && all.value.find((x) => x.result && !x.entry && !told.has(x.id)), (x) => {
    if (!x) return
    told.add(x.id)
    transferOp('seen', { id: x.id }).catch(() => {})
    transferDone({ name: x.toName }, x.result, x.moving, (left) => begin({ from: x.from, to: x.to, items: left.ids, folders: x.result.chosen, moving: x.moving, dropFields: left.dropFields }))
  }, { immediate: true })
  all.value = await transferOp('list').catch(() => [])
}
