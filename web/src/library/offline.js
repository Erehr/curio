// What of a library on another computer stays on this device: items, folders and smart folders chosen with Keep offline, and the library's copy (src/core/remote/copies.rs).
import { computed, markRaw, ref } from 'vue'
import { S } from '../app/state.js'
import { toast } from '../app/notify.js'
import { call, errorText, on, saidText } from '../platform/ipc.js'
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
function tellRefused(libraries) {
  const now = libraries.reduce((n, l) => n + l.refused, 0)
  if (now > refused) toast(t('library.kept.refused', { count: now }, now), 'warn')
  refused = now
}

const LOOK_MS = 1000
// what the copy gets by itself in less time isn't shown on its way
const QUICK_MS = 5000
/** What is on its way to this device of the open library, null while nothing is: `done` of `total`, bytes unless `counted`, and whether to show it. */
export const copying = ref(null)
// what was chosen in this window and isn't settled yet: `{ chosen, count }`
let wanted = null
let next = null

async function look() {
  clearTimeout(next)
  const libraries = (await copyOp('list').catch(() => null))?.libraries || []
  tellRefused(libraries)
  const path = S.libraries.find((l) => l.current)?.path
  const open = libraries.find((l) => l.path === path)
  if (!open || open.settled) {
    copying.value = null
    if (open && wanted) tellKept(open.status)
    return
  }
  copying.value = further(copying.value || { since: Date.now(), parts: {}, hidden: false }, open.status)
  clearTimeout(next)
  next = setTimeout(look, LOOK_MS)
}

/** Large copies go in rounds, which count only what is left, so the whole of each phase is kept here. */
function further({ since, parts, hidden }, { phase, done, total, bytes, bytesTotal }) {
  if (phase) {
    const [now, all] = phase === 'thumbs' ? [done, total] : [bytes, bytesTotal]
    const left = Math.max(0, all - now), was = parts[phase] || { left: 0, total: now }
    parts = { ...parts, [phase]: { left, total: was.total + Math.max(0, left - was.left) } }
  }
  const shown = ['files', 'thumbs', 'database'].find((p) => parts[p])
  const part = parts[shown] || { left: 0, total: 0 }
  return { since, parts, hidden, counted: shown === 'thumbs', done: part.total - part.left, total: part.total, shown: !hidden && !awayText.value && (!!wanted || Date.now() - since > QUICK_MS) }
}
export const hideCopying = () => (copying.value = { ...copying.value, hidden: true, shown: false })

async function tellKept({ error }) {
  const { chosen, count } = wanted
  wanted = null
  if (error) return toast(saidText(error.said, error.message), 'warn')
  const mine = (await copyOp('chosen').catch(() => [])).filter((c) => chosen.some((x) => x.kind === c.kind && x.uid === c.uid))
  if (!mine.length) return
  const left = mine.reduce((n, c) => n + c.files - c.here, 0)
  if (left) toast(t('settings.sharing.copy.waiting', { count: left.toLocaleString() }, left), 'warn')
  else toast(t('library.kept.done', { count: count.toLocaleString() }, count))
}

export function followKept() {
  if (!canKeep) return
  refreshKept()
  look()
  on('copies', () => {
    refreshKept()
    look()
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

/** Keeps these offline, `size` being what was measured of them. */
export async function startKeeping(chosen, size) {
  await copyOp('keep', { chosen: originals(chosen) })
  refreshKept()
  if (awayText.value) return toast(t('library.kept.later'), 'warn')
  wanted = { chosen: [...(wanted?.chosen || []), ...chosen], count: (wanted?.count || 0) + size.chosen.items }
  look()
}

/** The files stay as opened files until room is needed. */
export async function letGo(chosen, path = null) {
  await copyOp('release', { path, chosen: originals(chosen) }).catch((e) => toast(errorText(e), 'error'))
  await refreshKept()
}
