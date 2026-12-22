// Downloads queue state, client-side URL route preview, IPC actions, and hidden Page downloader host (main window).
import { reactive } from 'vue'
import { call, errorText } from '../platform/ipc.js'
import { remote } from '../platform/webBridge.js'
import { S } from '../app/state.js'
import { toast, run } from '../app/notify.js'
import { acquireFrame, frameKey, frameRef, releaseFrame } from '../plugins/pageJobs.js'
import { closeTool, openTool } from './tools.js'
import { t } from '../shared/i18n.js'

export const DL = reactive({
  records: [],
  summary: { active: 0, waiting: 0, failed: 0, progress: null },
  maxConcurrent: 3,
  items: new Map(),
  // whether the library is open without a window, where plugins' pages have nowhere to run
  windowless: false,
  // download id -> { number, url } of its cover (Downloads itself only)
  previews: new Map(),
  loaded: false,
})

const emptyDraft = () => ({ text: '', folder: null, tags: [], mode: 'auto', modeChosen: false })
/** The links typed in Downloads and not sent yet, with what was chosen for them (`modeChosen`: by the person). Over a page a gesture closes the tool, so they stay until it is opened again. */
export const draft = reactive(emptyDraft())
/** Downloads opens: without links left from before it starts anew. */
export const takeUpDraft = () => draft.text.trim() || Object.assign(draft, emptyDraft())

// active `Page`-backed download id -> hidden frame key (main window only)
const activePageFrames = new Map()
let refreshing = null
let refreshAgain = false
let claiming = false
let claimAgain = false
// whether this load of the window has claimed yet: what ran before it lost its frames
let claimed = false
let started = false
let ticking = null
// items asked for and gone from the library
const goneItems = new Set()
let goneLib = null

/** Deduplicated `http(s)://` addresses found anywhere in `text`. */
export function extractUrls(text) {
  return [...new Set((String(text || '').match(/https?:\/\/[^\s,;"'<>]+/g) || []).map((u) => u.replace(/[),.;]+$/, '')))]
}

/** Whole-URL `*` glob match mirroring `core::plugins::contributions::url_matches`. */
export function urlMatches(pattern, url) {
  const p = String(pattern || '').toLowerCase()
  const u = String(url || '').toLowerCase()
  let pi = 0
  let ui = 0
  let star = -1
  let mark = 0
  while (ui < u.length) {
    if (pi < p.length && p[pi] === '*') {
      star = pi++
      mark = ui
    } else if (pi < p.length && p[pi] === u[ui]) {
      pi++
      ui++
    } else if (star >= 0) {
      pi = star + 1
      ui = ++mark
    } else return false
  }
  while (pi < p.length && p[pi] === '*') pi++
  return pi === p.length
}

/** Host suffix match mirroring `core::plugins::contributions::domain_matches`. */
export function domainMatches(domain, url) {
  const clean = String(domain || '').trim().replace(/^\.+/, '').toLowerCase()
  if (!clean) return false
  try {
    const parsed = new URL(url)
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return false
    const host = parsed.hostname.toLowerCase()
    return host === clean || host.endsWith('.' + clean)
  } catch {
    return false
  }
}

function matchScore(d, url) {
  let best = null
  const better = (a, b) => !b || a[0] > b[0] || (a[0] === b[0] && a[1] > b[1])
  for (const pat of d.patterns || []) {
    if (!urlMatches(pat, url)) continue
    const lit = pat.replace(/\*/g, '').length
    const s = [lit <= 8 ? 0 : 2, lit]
    if (better(s, best)) best = s
  }
  for (const dom of d.domains || []) {
    if (!domainMatches(dom, url)) continue
    const s = [1, dom.trim().replace(/^\.+/, '').length]
    if (better(s, best)) best = s
  }
  return best
}

/** Best enabled downloader matching `url`, mirroring Rust specificity + priority ordering. */
export function matchDownloader(url, downloaders = S.contrib.downloaders || []) {
  let best = null
  let bestRank = null
  for (const d of downloaders) {
    if (!d.enabled) continue
    const s = matchScore(d, url)
    if (!s) continue
    const rank = [s[0], s[1], d.priority || 0]
    if (!bestRank || rank[0] > bestRank[0] || (rank[0] === bestRank[0] && (rank[1] > bestRank[1] || (rank[1] === bestRank[1] && rank[2] > bestRank[2])))) {
      bestRank = rank
      best = d
    }
  }
  return best
}

/** Opens or raises Downloads, starting at Top level unless a folder is explicitly given. */
export function openDownloads(folderId = null) {
  return openTool('downloads', [], folderId != null ? { folder: folderId } : {})
}

/** Whether a running background job is the outer job of an entry in the Downloads queue. */
export function isDownloadJob(jobId) {
  if (!jobId) return false
  return DL.records.some((r) => r.jobId === jobId || r.childJobId === jobId)
}

/** Whether a running job is a child `process.run` job already represented by its parent download toast. */
export function isDownloadChildJob(jobId) {
  if (!jobId) return false
  return DL.records.some((r) => r.childJobId === jobId)
}

async function hydrateItems(uids) {
  const lib = S.startup.current
  const missing = [...new Set(uids)].filter((u) => u && !DL.items.has(u) && !goneItems.has(u))
  if (!missing.length) return
  const asked = missing.slice(0, 200)
  const rows = await call('item_summaries_by_uid', { uids: asked }).catch(() => null)
  if (!rows || !S.libOpen || S.startup.current !== lib) return
  for (const r of rows) DL.items.set(r.uid, r)
  for (const u of asked) if (!DL.items.has(u)) goneItems.add(u)
  const want = rows.filter((r) => r.thumb_state === 0 || r.thumb_state === 3).map((r) => r.id)
  if (want.length) call('prioritize_thumbs', { ids: want }).catch(() => {})
}

export function refreshDownloadThumbs(ids) {
  const set = ids?.length ? new Set(ids) : null
  const uids = []
  for (const r of DL.records) {
    for (const u of r.items || []) {
      const row = DL.items.get(u)
      if (!row || (set ? set.has(row.id) : row.thumb_state !== 1)) {
        DL.items.delete(u)
        uids.push(u)
      }
    }
  }
  if (uids.length) hydrateItems(uids)
}

export function refreshDownloads() {
  if (goneLib !== S.startup.current || !S.libOpen) {
    goneItems.clear()
    goneLib = S.libOpen ? S.startup.current : null
  }
  if (!S.libOpen) {
    DL.records = []
    DL.summary = { active: 0, waiting: 0, failed: 0, progress: null }
    for (const key of activePageFrames.values()) releaseFrame(key)
    activePageFrames.clear()
    refreshAgain = false
    return Promise.resolve()
  }
  if (refreshing) {
    refreshAgain = true
    return refreshing
  }
  refreshAgain = false
  // the main window only needs to know what runs
  const brief = S.tool?.tool !== 'downloads'
  const have = brief ? null : Object.fromEntries([...DL.previews].map(([id, p]) => [id, p.number]))
  refreshing = call('downloads_list', { brief, have })
    .then((res) => {
      if (!res) return
      DL.records = res.records || []
      DL.summary = res.summary || { active: 0, waiting: 0, failed: 0, progress: null }
      if (res.maxConcurrent) DL.maxConcurrent = res.maxConcurrent
      DL.windowless = res.windowless
      S.status = { ...S.status, downloads: DL.summary }
      DL.loaded = true
      const openIds = new Set(DL.records.filter((r) => r.state === 'running' || r.state === 'waiting' || r.state === 'importing').map((r) => r.id))
      for (const [id, key] of [...activePageFrames]) {
        if (!openIds.has(id)) {
          releaseFrame(key)
          activePageFrames.delete(id)
        }
      }
      keepTicking()
      if (brief) return
      const uids = new Set()
      const ids = new Set()
      for (const r of DL.records) {
        ids.add(r.id)
        for (const u of r.items) uids.add(u)
        if (r.preview) DL.previews.set(r.id, { number: r.previewNumber, url: r.preview })
      }
      for (const id of [...DL.previews.keys()]) if (!ids.has(id)) DL.previews.delete(id)
      for (const u of [...DL.items.keys()]) if (!uids.has(u)) DL.items.delete(u)
      if (uids.size) hydrateItems(uids)
    })
    .catch(() => {})
    .finally(() => {
      refreshing = null
      if (refreshAgain) {
        refreshAgain = false
        refreshDownloads()
      }
    })
  return refreshing
}

/** Claims waiting `Page`-backed downloads and dispatches each to its plugin's hidden runner frame (main window only). */
export async function claimPageDownloads() {
  if (!S.libOpen || remote || S.prefsWindow || S.itemWindow || S.pluginWindow || S.toolWindow) return
  if (claiming) {
    claimAgain = true
    return
  }
  claiming = true
  claimAgain = false
  try {
    const list = await call('downloads_page_claim', { fresh: !claimed }).catch(() => null)
    if (list) claimed = true
    for (const job of list || []) {
      if (!job?.page || !job?.plugin) continue
      const { key, frame } = await acquireFrame('downloader', job.plugin, job.page)
      if (!frame) {
        releaseFrame(key)
        call('downloads_page_unopened', { id: job.id }).catch(() => {})
        continue
      }
      // one claimed again, as after a retry, holds its page once
      const before = activePageFrames.get(job.id)
      if (before) releaseFrame(before)
      activePageFrames.set(job.id, key)
      keepTicking()
      frame.tell('plugin.download', { id: job.id, handler: job.handler, url: job.url, referer: job.referer ?? null, name: job.name ?? null, hasCookies: !!job.hasCookies, expanded: !!job.expanded, probe: !!job.probe, place: job.place || {} })
    }
  } finally {
    claiming = false
    if (claimAgain) {
      claimAgain = false
      claimPageDownloads()
    }
  }
}

/** Forwards a cancellation from Rust to any running hidden runner frame (main window only). */
export function notifyPageCancel(items) {
  for (const item of items || []) {
    const key = activePageFrames.get(item.id) || frameKey('downloader', item.plugin, item.page)
    frameRef(key)?.tell('plugin.downloadCancel', { id: item.id })
    if (activePageFrames.delete(item.id)) releaseFrame(key)
  }
}

export function startDownloads() {
  if (started || remote) return
  started = true
  refreshDownloads().then(claimPageDownloads)
}

// while downloads wait or a plugin's page runs one, a page that went silent is ended and the next one claimed
function keepTicking() {
  if (!started || ticking || !(DL.summary.waiting > 0 || activePageFrames.size)) return
  ticking = setTimeout(async () => {
    ticking = null
    if (!S.libOpen) return
    await claimPageDownloads()
    keepTicking()
  }, 1500)
}

export async function enqueueLinks({ urls, folder = null, tags = [], mode = 'auto', probe = false }) {
  if (!urls?.length) return null
  const params = { urls, folders: folder != null ? [folder] : [], tags: tags.length ? tags : [], wait: false }
  if (probe && mode !== 'link') params.probe = true
  if (mode === 'link') {
    params.as = 'link'
    params.handlers = false
  } else if (mode === 'direct') {
    params.as = 'file'
    params.handlers = false
  } else if (mode && mode !== 'auto') {
    params.downloader = mode
  }
  try {
    const r = await call('item.add.fromUrls', params)
    if (r?.handed?.length) toast(t('library.handed', { count: r.handed.length }), 'info', undefined, null, 'import')
    for (const e of r?.errors || []) toast(errorText(e), 'error')
    await refreshDownloads()
    await claimPageDownloads()
    return r
  } catch (e) {
    toast(errorText(e), 'error')
    return null
  }
}

export async function startReadyDownloads(ids = null) {
  await run('downloads_start', { ids: ids || null }).catch(() => {})
  await refreshDownloads()
  await claimPageDownloads()
}

export async function cancelDownloads(ids = null, all = false) {
  await run('downloads_cancel', { ids: ids || null, all }).catch(() => {})
  await refreshDownloads()
}

export async function retryDownloads(ids = null) {
  await run('downloads_retry', { ids: ids || null }).catch(() => {})
  await refreshDownloads()
  await claimPageDownloads()
}

export async function removeDownload(id) {
  await run('downloads_remove', { ids: [id] }).catch(() => {})
  await refreshDownloads()
}

/** A download's log, for its window. */
export const downloadLog = (id) => call('downloads_log', { id }).catch(() => null)

export async function clearDownloads(scope = 'finished') {
  await run('downloads_clear', { scope }).catch(() => {})
  await refreshDownloads()
}

export async function toggleDownloader(key, enabled) {
  await run('downloader_toggle', { key, enabled }).catch(() => {})
  const entry = (S.contrib.downloaders || []).find((d) => d.key === key)
  if (entry) entry.enabled = enabled
}

export async function setConcurrency(limit) {
  const n = await run('downloads_concurrency_set', { limit }).catch(() => null)
  if (n) DL.maxConcurrent = n
}

export async function revealDownloadedItem(uid, folderId = null) {
  let row = DL.items.get(uid)
  if (!row) {
    const got = await call('item_summaries_by_uid', { uids: [uid] }).catch(() => [])
    row = got?.[0] || null
    if (row) DL.items.set(row.uid, row)
  }
  if (!row) return toast(t('downloads.itemMissing'), 'warn')
  if (!S.toolWindow) closeTool()
  const folder = folderId != null && S.sidebar.folders.some((f) => f.id === folderId) ? folderId : null
  await call('view.show', folder != null ? { what: 'folder', id: folder } : { what: 'all' }).catch(() => {})
  await call('selection.set', { ids: [uid] }).catch(() => {})
}
