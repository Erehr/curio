// Files added from a browser. Each goes to the computer with the library a piece at a time, and goes on from where it was after a lost connection, a restart there, or the same file picked again.
import { computed, reactive, watch } from 'vue'
import { call, errorText } from '../platform/ipc.js'
import { letGoOf } from '../platform/pageFiles.js'
import { uploads } from '../platform/webBridge.js'
import { S } from '../app/state.js'
import { run, toast } from '../app/notify.js'
import { t } from '../shared/i18n.js'
import { crc32 } from './crc32.js'
import { remember } from './edits.js'

const AT_ONCE = 3
const PIECE_LEAST = 1 << 20
const PIECE_MOST = 16 << 20
/** How long a piece should take: a lost connection costs no more than that. */
const PIECE_MS = 5000
const RETRY_MS = 1000
const RETRY_MOST_MS = 30000
/** How much of a file is read at once to compare it. */
const COMPARED_AT_ONCE = 4 << 20

/** What is being sent: how many files and bytes, how many of them are through, and the only file's name. */
export const sending = reactive({ files: 0, done: 0, bytes: 0, sent: 0, since: 0, name: '' })

/** What the app for Android sends by itself, given to it by other apps (library/shares.js), as its shell tells of it. */
export const queued = reactive({ files: 0, done: 0, bytes: 0, sent: 0, since: 0, name: '', waiting: null, failed: [] })
export const takeQueued = (now) => Object.assign(queued, now, { since: now.files ? queued.since || Date.now() : 0 })

/** Both together; `waiting` says why nothing moves. */
export const onTheWay = computed(() => {
  const sum = (k) => sending[k] + queued[k]
  return { files: sum('files'), done: sum('done'), bytes: sum('bytes'), sent: sum('sent'), since: Math.min(...[sending.since, queued.since].filter(Boolean)), name: sending.name || queued.name, waiting: sending.files ? null : queued.waiting }
})

const waiting = []
const active = new Set()
let pieceSize = PIECE_LEAST

const CANCELLED = { code: 'cancelled' }
// the way there or the process holding the library is gone for now; the rest is an answer
const passes = (e) => e.code === 'unreachable' || [408, 421, 429, 502, 503, 504].includes(e.status)

const progress = (job, sent) => {
  sending.sent += sent - job.sent
  job.sent = sent
}

// tries that wait their turn, woken when the connection is back
const pauses = new Set()
const wake = () => pauses.forEach((f) => f())
addEventListener('online', wake)
watch(() => S.linkLost, (lost) => lost || wake())
const pause = (ms) => new Promise((ok) => {
  const go = () => {
    clearTimeout(timer)
    pauses.delete(go)
    ok()
  }
  const timer = setTimeout(go, ms)
  pauses.add(go)
})

// a file that was moved or changed since it was picked fails to go out as if the connection were gone
const readable = (file) => file.slice(0, 1).arrayBuffer().then(() => true, () => false)
const unreadable = (e) => (e?.code === 'changed' ? e : { code: 'unreadable', message: t('library.uploads.unreadable') })

const NOTHING = { offset: 0, sum: 0 }

/** Whether what the computer has is the beginning of this file. What this page saw arrive (`job.sure`) isn't read again. */
async function isBeginning(job, at) {
  let { offset, sum } = at.offset < job.sure.offset ? NOTHING : job.sure
  while (offset < at.offset) {
    const bytes = await job.file.slice(offset, Math.min(at.offset, offset + COMPARED_AT_ONCE)).arrayBuffer().catch((e) => { throw unreadable(e) })
    if (job.stop.signal.aborted) throw CANCELLED
    if (!bytes.byteLength) return false
    sum = crc32(bytes, sum)
    offset += bytes.byteLength
  }
  return sum === at.sum
}

async function send(job) {
  let tries = 0
  for (;;) {
    if (job.stop.signal.aborted) throw CANCELLED
    try {
      let at = job.id ? await uploads.state(job.id) : await uploads.begin(job.what)
      job.id = at.id
      // one that ended long ago is known by its item alone
      if (at.sum != null && !(await isBeginning(job, at))) {
        // another file with this one's name, size and date: it stays there for whoever sends it
        job.what.key += ` ${crypto.getRandomValues(new Uint32Array(1))[0]}`
        Object.assign(job, { id: null, sure: NOTHING })
        continue
      }
      if (at.sum != null) job.sure = at
      while (at.state === 'receiving' && !job.stop.signal.aborted) {
        const from = at.offset
        progress(job, from)
        // the browser reads it as it goes, several times faster than from memory
        const size = pieceSize
        const piece = job.file.slice(from, from + size)
        const began = performance.now()
        at = await uploads.piece(job.id, from, piece, (n) => progress(job, Math.min(job.file.size, from + n)), job.stop.signal)
        job.sure = at
        const took = Math.max(1, performance.now() - began)
        if (piece.size === size) pieceSize = Math.round(Math.min(PIECE_MOST, Math.max(PIECE_LEAST, Math.min(4 * size, (size * PIECE_MS) / took))))
        tries = 0
      }
      if (at.state === 'added') {
        progress(job, job.file.size)
        return at
      }
      if (at.state === 'cancelled') throw CANCELLED
      if (at.state === 'failed') throw { code: 'failed', message: at.error }
      if (at.state === 'adding') await pause(RETRY_MS)
    } catch (e) {
      if (job.stop.signal.aborted) throw CANCELLED
      if (e.code === 'changed') throw { ...e, message: t('library.uploads.changed') }
      if (e.code === 'unknown_upload') job.id = null
      // the same file is being sent from another tab as well
      else if (e.code !== 'offset' && !passes(e)) throw e
      else if (e.code === 'unreachable' && !(await readable(job.file))) throw unreadable()
      await pause(Math.min(RETRY_MOST_MS, RETRY_MS * 2 ** tries++) * (0.7 + Math.random() * 0.6))
    }
  }
}

const askBeforeLeaving = (e) => e.preventDefault()

function next() {
  while (active.size < AT_ONCE && waiting.length) {
    const job = waiting.shift()
    active.add(job)
    send(job)
      .catch((error) => {
        // a file that changed is another one from now on
        if ((error === CANCELLED || error.code === 'changed') && job.id) uploads.cancel(job.id).catch(() => {})
        return { error }
      })
      .then((end) => {
        active.delete(job)
        // what never got there no longer counts
        if (end.error) {
          sending.bytes -= job.file.size
          progress(job, 0)
        }
        sending.done++
        job.end(end)
        next()
      })
  }
  if (active.size) return
  removeEventListener('beforeunload', askBeforeLeaving)
  Object.assign(sending, { files: 0, done: 0, bytes: 0, sent: 0, since: 0, name: '' })
}

export function cancelUploads() {
  if (queued.files) run('sending_op', { op: 'cancel', id: null }).catch(() => {})
  for (const job of waiting.splice(0)) job.end({ error: CANCELLED })
  for (const job of active) job.stop.abort()
  wake()
}

/** This browser's own name, by which the computer finds an upload it had begun. */
function browser() {
  const have = localStorage.getItem('curio.browser')
  if (have) return have
  const made = [...crypto.getRandomValues(new Uint8Array(12))].map((b) => b.toString(16).padStart(2, '0')).join('')
  localStorage.setItem('curio.browser', made)
  return made
}

function enqueue(files, folder, onClash, skipIdentical) {
  const seen = new Map()
  const ends = files.map(({ file, path }) => {
    const what = { name: file.name, size: file.size, modified: file.lastModified, folder, path, onClash, skipIdentical }
    const same = JSON.stringify(what)
    seen.set(same, (seen.get(same) || 0) + 1)
    what.key = `${browser()} ${seen.get(same)} ${same}`
    sending.files++
    sending.bytes += file.size
    sending.since ||= Date.now()
    sending.name = file.name
    return new Promise((end) => waiting.push({ file, what, id: null, sure: NOTHING, sent: 0, stop: new AbortController(), end }))
  })
  addEventListener('beforeunload', askBeforeLeaving)
  next()
  return Promise.all(ends)
}

const folderName = (id) => S.sidebar.folders.find((f) => f.id === id)?.name

/** Says what came of the files, as an import on the computer itself does. */
function tell(ends, skipped, folder) {
  skipped += ends.filter((e) => e.outcome === 'skipped').length
  const count = ends.filter((e) => e.outcome && e.outcome !== 'skipped').length
  const name = folderName(folder)
  if (count) toast(t(`results.add.added${name ? 'To' : ''}${skipped ? 'Skipped' : ''}`, { count, folder: name, skipped }), 'info', undefined, null, 'import')
  else if (skipped) toast(t('results.add.skipped', { count: skipped }), 'info', undefined, null, 'import')
}

/** Asks what becomes of files whose names are taken; `go` hears `keep`, `replace` or `skip`, `cancel` that it was closed without an answer. */
export function askClash(count, names, folder, go, cancel) {
  const some = names.slice(0, 5).join(', ') + (count > 5 ? ', …' : '')
  S.dialogs.choice = {
    title: t('library.clash.title', { count }),
    body: folder != null ? t('library.clash.inFolder', { names: some, name: folderName(folder) || t('app.drops.theFolder') }) : t('library.clash.inLibrary', { names: some }),
    choices: [
      { label: t('library.clash.keep'), value: 'keep', severity: 'primary' },
      { label: t('library.clash.replace'), value: 'replace', severity: 'danger' },
      { label: t('library.clash.skip'), value: 'skip', severity: 'secondary' },
    ],
    pick: go,
    cancel,
  }
}

/** Adds files (`{ file, path }`) to `folder`, or the library's top level; the folders in `path` are made there. Names already taken follow the library's setting, as on the computer itself. */
export async function addFiles(files, folder = null) {
  if (!files.length) return
  let plan
  try {
    plan = await call('upload_plan', { files: files.map(({ file, path }) => ({ name: file.name, size: file.size, path })), folder })
  } catch (e) {
    letGoOf(files)
    return toast(errorText(e), 'error')
  }
  const ignored = new Set(plan.ignored)
  const taken = new Set(plan.taken.map(([i]) => i))
  const go = async (onClash, skipIdentical = false) => {
    const list = files.filter((_, i) => !ignored.has(i) && !(onClash === 'skip' && taken.has(i)))
    if (folder != null) remember('folders', folder)
    const ends = await enqueue(list, folder, onClash, skipIdentical)
    letGoOf(files)
    tell(ends, onClash === 'skip' ? taken.size : 0, folder)
    const failed = ends.map((e, i) => ({ error: e.error, name: list[i].file.name })).filter((e) => e.error && e.error !== CANCELLED)
    if (failed.length) toast(t('library.uploads.failed', { count: failed.length, name: failed[0].name, error: failed[0].error.code === 'no_space' ? t('library.uploads.noSpace') : errorText(failed[0].error) }), 'error')
  }
  if (plan.policy !== 'ask') return go(plan.policy)
  // one of the same size is taken for the same file, and compared once it is there
  const differs = plan.taken.filter(([, same]) => !same).map(([i]) => files[i].file.name)
  if (differs.length) askClash(differs.length, differs, folder, (v) => go(v, true), () => letGoOf(files))
  else go('keep', true)
}
