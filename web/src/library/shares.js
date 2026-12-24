// The app for Android: files and links other apps give it until they have a place (library/ShareAdd.vue), those on their way, and what its shell tells this page.
import { watch } from 'vue'
import { call, errorText, on } from '../platform/ipc.js'
import { openedAs, pageOps } from '../platform/webBridge.js'
import { S } from '../app/state.js'
import { closeToast, run, toast } from '../app/notify.js'
import { t } from '../shared/i18n.js'
import { folderShown, openLibrary, refreshLibraries, saveLinks } from './lifecycle.js'
import { remember } from './edits.js'
import { pickUpPlace } from './navigation.js'
import { askClash, queued, takeQueued } from './uploads.js'

/** The web addresses in a text; apps put a page's title before its address. */
export const linksIn = (text) => text?.match(/https?:\/\/[^\s<>"]+/gi) || []

// closed without an answer: asked about again when the app next starts, not on each page until then
const LATER = 'curio.sharesLater'
const later = () => JSON.parse(sessionStorage.getItem(LATER) || '[]')
// closed while no library was open: asked about again once one is
const waiting = []

/** Asks about the oldest of what other apps gave. */
export async function readShares() {
  const list = await call('shared_list').catch(() => [])
  if (S.dialogs.share && list.some((x) => x.id === S.dialogs.share.id)) return
  const useful = list.filter((x) => x.files.length || linksIn(x.text).length)
  for (const x of list) {
    if (useful.includes(x)) continue
    toast(t('library.share.nothing'), 'warn')
    call('shared_drop', { id: x.id }).catch(() => {})
  }
  const put = S.libOpen ? later() : [...later(), ...waiting]
  const next = useful.find((x) => !put.includes(x.id))
  S.dialogs.share = next ? { ...next, library: null, folder: S.libOpen ? folderShown() : null } : null
}

function goOn() {
  S.dialogs.share = null
  readShares()
}
export function shareLater() {
  if (S.libOpen) sessionStorage.setItem(LATER, JSON.stringify([...later(), S.dialogs.share.id]))
  else waiting.push(S.dialogs.share.id)
  goOn()
}
export const dropShare = () => run('shared_drop', { id: S.dialogs.share.id }).then(goOn, () => {})

export async function saveShared({ text, folder }) {
  if (await saveLinks(linksIn(text), folder)) await dropShare()
}

// a computer that sleeps isn't waited for; the shell then goes by the library's settings
const PLAN_MS = 3000
/** Hands the files over to the app's shell, which sends them on its own; `library` is one of S.libraries. */
export async function sendShared({ id, files, folder }, library) {
  const into = library.current && S.libOpen ? folder : null
  const send = (onClash) => run('shared_send', { id, library: library.path, folder: into, opened: into == null ? null : openedAs(), onClash }).then(() => {
    if (into != null) remember('folders', into)
    goOn()
  }, () => {})
  // nobody can be asked once the files are on their way
  const plan = library.current && S.libOpen ? await Promise.race([call('upload_plan', { files: files.map(({ name, size }) => ({ name, size, path: [] })), folder: into }).catch(() => null), new Promise((ok) => setTimeout(ok, PLAN_MS))]) : null
  if (plan?.policy !== 'ask' || !plan.taken.length) return send(null)
  await new Promise((ok) => askClash(plan.taken.length, plan.taken.map(([i]) => files[i].name), into, (v) => send(v).then(ok), ok))
}

const eachFailed = (op) => Promise.all(queued.failed.map(({ id }) => call('sending_op', { op, id }))).catch((e) => toast(errorText(e), 'error'))
export const againFailed = () => eachFailed('retry')
export const forgetFailed = () => eachFailed('forget')

/** Android's question about the local network, or its settings where it no longer asks. */
export async function allowNetwork() {
  if ((await run('local_network', { ask: true })) === 'refused') run('app_settings')
}

// ------------------------------------------------------------------ the page

const NOTICE = 'curio.leaving'
/** Goes to the page without a library, which shows `notice`. */
export function leave(notice) {
  if (notice) sessionStorage.setItem(NOTICE, notice)
  location.replace('index.html')
}

const invited = (given) => given && (S.dialogs.network = { given })

// how long the files of another computer may take before the window says what it waits for
const SLOW_MS = 700
const WAITING_MS = 600_000
/** Opens Android's list of apps to give items' files to, or the address of a web link. */
export async function shareItems(ids) {
  const one = ids.length === 1 && S.items.get(ids[0])
  let notice = null
  const slow = setTimeout(() => (notice = toast(t('library.share.getting'), 'info', WAITING_MS, null, 'none')), SLOW_MS)
  try {
    const text = one && ['url', 'webloc'].includes(one.ext) ? (await call('asset_detail', { id: one.id })).asset.source_url : null
    await call('share', { ids, text })
  } catch (e) {
    toast(errorText(e), 'error')
  } finally {
    clearTimeout(slow)
    if (notice) closeToast(notice)
  }
}

/** Selects assets of a library of another computer that a notification told of. */
async function reveal(ids) {
  if (!S.libOpen) await new Promise((ok) => watch(() => S.libOpen, ok, { once: true }))
  await pageOps['view.show']({ what: 'all' })
  await pageOps['selection.set']({ ids })
}

/** Listens to the app's shell, then takes what came before this page did. */
export async function followPhone() {
  await Promise.all([on('invited', invited), on('open', openLibrary), on('reveal', reveal), on('shared', readShares), on('sending', takeQueued), on('event', (e) => e.name === 'library.listChanged' && refreshLibraries())])
  S.startup = await call('startup')
  // both are told once, so the page asks for them whether or not a library opens
  invited(S.startup.invited)
  pickUpPlace(S.startup.back)
  call('sending_state').then(takeQueued).catch(() => {})
  readShares()
  watch(() => S.libOpen, readShares)
  const notice = sessionStorage.getItem(NOTICE)
  sessionStorage.removeItem(NOTICE)
  if (notice) toast(notice, 'warn')
}
