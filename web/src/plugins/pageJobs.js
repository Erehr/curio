// Work plugin pages do for the library in hidden frames: thumbnails (`formats[].thumbnail_page`) and fields read from files (`extractors[].page`). The main window runs each such page and hands it the items the library left for it, a few at a time.
import { nextTick, reactive } from 'vue'
import { call, invoke } from '../platform/ipc.js'
import { onPhone } from '../platform/webBridge.js'
import { S } from '../app/state.js'
import { drawFontThumb } from '../formats/fontThumb.js'
import { drawModelThumb } from '../models/modelThumb.js'

/** The pages working now, for PageJobFrames.vue. */
export const PJ = reactive({ frames: [] })
const refs = new Map()
const waiting = new Map()
let request = 0

const IDLE_MS = 1500
// a file read or a thumbnail stays queued until the library applies the answer: it isn't handed out again meanwhile
const ANSWERED_MS = 15000
const JOB_LIMIT_MS = 60000
// a page left without work is closed, freeing what it holds (a WebGL context, a PDF engine)
const CLOSE_AFTER_MS = 30000
// files each loop works on at once: one at a time leaves the computer mostly waiting on each answer; a few more would hold that many book or PDF engines in a page
const AT_ONCE = 3
// jobs asked for at once: one query of the library's queue for many files, not one each
const BATCH = 32

export const setFrameRef = (key, c) => (c ? refs.set(key, c) : refs.delete(key))
export const frameRef = (key) => refs.get(key) || null

const libraryNow = () => S.startup?.current ?? null
/** What a hidden frame goes by. Each library has its own, so work begun just after a switch isn't closed with the frames of the one before. */
export const frameKey = (role, plugin, page) => `${role}|${plugin}|${page}|${libraryNow()}`

/** Ensures a hidden plugin frame is mounted and pinned active until `releaseFrame(key)` is called. */
export async function acquireFrame(role, plugin, page) {
  const key = frameKey(role, plugin, page)
  let f = PJ.frames.find((x) => x.key === key)
  if (!f) PJ.frames.push((f = { key, role, plugin, page, lib: libraryNow(), used: Date.now(), active: 0 }))
  f.used = Date.now()
  f.active++
  for (let i = 0; i < 20 && !refs.get(key); i++) await nextTick()
  return { key, frame: refs.get(key) || null }
}

/** Releases one active lease on a hidden plugin frame so idle cleanup can close it later. */
export function releaseFrame(key) {
  const f = PJ.frames.find((x) => x.key === key)
  if (!f) return
  f.active = Math.max(0, f.active - 1)
  f.used = Date.now()
}

/** An answer of the page in the frame `key`, from the bridge; only the page asked can give it. */
export function pageAnswered(key, a) {
  const entry = waiting.get(a?.request)
  if (!entry || entry.key !== key) return
  clearTimeout(entry.timer)
  waiting.delete(a.request)
  entry.resolve(a)
}

async function withFrame(role, plugin, page, fn) {
  const { key, frame } = await acquireFrame(role, plugin, page)
  try {
    return await fn(frame, key)
  } finally {
    releaseFrame(key)
  }
}

const fileUrl = (plugin, uid) => invoke('plugin_api', { plugin, op: 'item.fileUrl', args: { id: uid } }).then((r) => r.ok?.url ?? null)

/** Tells the page `name` and waits for its answer: null when it gives none in time. */
function ask(frame, key, name, data) {
  const id = ++request
  return new Promise((resolve) => {
    const timer = setTimeout(() => {
      if (waiting.delete(id)) resolve(null)
    }, JOB_LIMIT_MS)
    waiting.set(id, { key, resolve, timer })
    frame.tell(name, { request: id, ...data })
  })
}

async function thumbnail(job) {
  let answer = null
  try {
    // the Fonts and 3D models entries' thumbnails are drawn here, by no page
    if (job.plugin === 'builtin.format.font') answer = { data: await drawFontThumb(job.id, job.size) }
    else if (job.plugin === 'builtin.format.model') answer = { data: await drawModelThumb(job.id, job.ext, job.size, job.ver ?? 0) }
    else {
      answer = await withFrame('thumbnail', job.plugin, job.page, async (frame, key) => {
        const url = await fileUrl(job.plugin, job.uid)
        return frame && url ? ask(frame, key, 'plugin.thumbnail', { item: job.uid, ext: job.ext, size: job.size, fileUrl: url }) : null
      })
    }
  } catch {
    /* reported as no picture: the system's thumbnailer then gets a try */
  }
  await call('page_job_done', { id: job.id, uid: job.uid, ver: job.ver ?? null, image: answer?.data ?? null, width: answer?.width ?? null, height: answer?.height ?? null })
}

// a frame or an address that can't be had leaves the file queued, for this window's next start
async function read(job) {
  const answer = await withFrame('extractor', job.plugin, job.page, async (frame, key) => {
    const url = await fileUrl(job.plugin, job.uid)
    if (!frame || !url) throw new Error('no page')
    const parts = await Promise.all(job.parts.map(async (p) => ({ role: p.role, name: p.name, item: p.uid, size: p.size, fileUrl: await fileUrl(job.plugin, p.uid).catch(() => null) })))
    return ask(frame, key, 'plugin.extract', { reader: job.reader, item: job.uid, ext: job.ext, name: job.name, size: job.size, fileUrl: url, parts })
  })
  await call('page_read_done', { id: job.id, uid: job.uid, reader: job.reader, mode: job.mode, values: answer?.values ?? null, error: answer?.error ?? null, timedOut: !answer })
}

/** Runs `work` on the jobs `next(under)` hands out, `AT_ONCE` at a time, starting the next as each ends, so a slow file holds up only its own place; `under` are the jobs under way. Jobs are asked for `BATCH` at a time, again once those are started. Answers whether there was any. */
async function drain(next, keyOf, work) {
  const running = new Map()
  let waiting = []
  let any = false
  for (;;) {
    if (running.size < AT_ONCE) {
      if (!waiting.length) waiting = (await next([...running.values()].map((r) => r.job))).filter((j) => !running.has(keyOf(j)))
      const job = waiting.shift()
      if (job) {
        any = true
        const key = keyOf(job)
        running.set(key, { job, done: work(job).finally(() => running.delete(key)) })
        continue
      }
    }
    if (!running.size) return any
    await Promise.race([...running.values()].map((r) => r.done))
  }
}

/** Works through the items waiting for a plugin page, in the main window only: thumbnails and file reads in loops of their own, so a page slow to make a picture never holds up the reading. */
export function startPageJobs() {
  const gaveUpThumbs = new Set()
  const gaveUpReads = new Map()
  const answered = new Map()
  const madeThumbs = new Map()
  let lib = libraryNow()
  let contrib = S.contrib
  // another library, or other plugins, start over
  const follow = () => {
    const curLib = libraryNow()
    if (curLib !== lib) {
      lib = curLib
      gaveUpThumbs.clear()
      gaveUpReads.clear()
      answered.clear()
      madeThumbs.clear()
      PJ.frames = PJ.frames.filter((f) => f.lib === lib)
    }
    if (S.contrib !== contrib) {
      contrib = S.contrib
      gaveUpThumbs.clear()
      gaveUpReads.clear()
    }
  }
  const loop = (work) => {
    const tick = async () => {
      let busy = false
      try {
        follow()
        // out of sight a phone rests, and what is left waits until the app is back
        if (S.libOpen && !(onPhone && document.hidden)) busy = await work()
      } catch {
        /* the library closed meanwhile */
      }
      if (PJ.frames.length) {
        const now = Date.now()
        const next = PJ.frames.filter((f) => f.active > 0 || now - f.used < CLOSE_AFTER_MS)
        if (next.length !== PJ.frames.length) PJ.frames = next
      }
      setTimeout(tick, busy ? 0 : IDLE_MS)
    }
    tick()
  }
  const thumbKey = (j) => `${j.id}:${j.ver ?? 0}`
  loop(() =>
    drain(
      async (under) => {
        const now = Date.now()
        for (const [k, at] of madeThumbs) if (now - at > ANSWERED_MS) madeThumbs.delete(k)
        // pass only active and failed ids to skip so an item whose thumb_ver moved on is picked up right away
        const skip = [...under.map((j) => j.id), ...gaveUpThumbs]
        return (await call('page_jobs', { limit: BATCH, skip })).filter((j) => !gaveUpThumbs.has(j.id) && !madeThumbs.has(thumbKey(j)))
      },
      (j) => j.id,
      (j) => thumbnail(j).then(() => madeThumbs.set(thumbKey(j), Date.now()), () => gaveUpThumbs.add(j.id)),
    ),
  )
  const readKey = (j) => `${j.id}|${j.reader}`
  loop(() =>
    drain(
      async (under) => {
        const now = Date.now()
        for (const [key, entry] of answered) if (now - entry.at > ANSWERED_MS) answered.delete(key)
        const skip = [...under.map((j) => [j.id, j.reader]), ...[...answered.values()].reverse().map((e) => [e.id, e.reader]), ...gaveUpReads.values()]
        return (await call('page_reads', { limit: BATCH, skip })).filter((j) => !gaveUpReads.has(readKey(j)) && !answered.has(readKey(j)))
      },
      readKey,
      (j) => read(j).then(() => answered.set(readKey(j), { id: j.id, reader: j.reader, at: Date.now() }), () => gaveUpReads.set(readKey(j), [j.id, j.reader])),
    ),
  )
}
