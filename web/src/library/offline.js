// What of a library on another computer stays on this device: items, folders and smart folders chosen with Keep offline, and the library's copy (src/core/remote/copies.rs).
import { computed, markRaw } from 'vue'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { call, errorText, on } from '../platform/ipc.js'
import { browser, onPhone, remote } from '../platform/webBridge.js'
import { t } from '../shared/i18n.js'

/** Whether this window can keep something: its library is elsewhere, and it is no browser, which can't for certain. */
export const canKeep = remote && !browser && !onPhone

export const copyOp = (op, args = {}) => call('network_copy', { op, ...args })

/** What is so while the computer with the library can't be reached, with what is shown instead; empty while it can. */
export const awayText = computed(() => (onPhone ? '' : S.copyFrom ? t('library.kept.shown') : S.linkLost ? t('library.remote.unreachable') : ''))

const none = { items: {}, chosen: [] }
let kept = none

export async function refreshKept() {
  kept = (await copyOp('marks').catch(() => null)) || none
  S.kept = markRaw(kept.items)
}

let refused = 0
/** Says once when changes made offline weren't applied. */
async function tellRefused() {
  const now = ((await copyOp('list').catch(() => null))?.libraries || []).reduce((n, l) => n + l.refused, 0)
  if (now > refused) toast(t('library.kept.refused', { count: now }, now), 'warn')
  refused = now
}

export function followKept() {
  if (!canKeep) return
  refreshKept()
  tellRefused()
  on('copies', () => {
    refreshKept()
    tellRefused()
  })
}

const isChosen = (c) => kept.chosen.some((x) => x.kind === c.kind && x.uid === c.uid)

/** Menu entry that keeps these offline or lets them go; `chosen` lists `{ kind, uid }`, and `name` is what the one folder is called. */
export function keepEntry(chosen, name = null) {
  const all = chosen.length > 0 && chosen.every(isChosen)
  return {
    label: all ? t('library.kept.stop') : t('library.kept.keep'), icon: all ? 'cloud-off' : 'cloud-down', visible: canKeep && chosen.length > 0,
    command: () => (all ? letGo(chosen) : keep(chosen, name)),
  }
}

const originals = (chosen) => chosen.map((c) => ({ kind: c.kind, uid: c.uid, form: 'original' }))

/** Starts right away; asks first only where the library's database and thumbnails would come along or there is no room. */
async function keep(chosen, name) {
  try {
    const size = await copyOp('size', { chosen: originals(chosen) })
    if (!size.on || (size.free != null && size.chosen.bytes > size.free)) S.dialogs.offline = { chosen, name, size }
    else await startKeeping(chosen, size)
  } catch (e) {
    toast(errorText(e), 'error')
  }
}

/** Keeps these offline, and says so. */
export async function startKeeping(chosen) {
  await copyOp('keep', { chosen: originals(chosen) })
  toast(t('library.kept.started'))
  refreshKept()
}

/** The files stay as opened files until room is needed. */
export async function letGo(chosen, path = null) {
  await copyOp('release', { path, chosen: originals(chosen) }).catch((e) => toast(errorText(e), 'error'))
  await refreshKept()
}
