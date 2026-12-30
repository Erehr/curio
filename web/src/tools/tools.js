// Curio's tools (Duplicates, Batch rename, Compare pictures, Downloads), in windows of their own or, where there are none, over the library: opening and closing them, what they share, and the files dropped on them.
// A tool works with items as the API gives them (`id` is the item's lasting id); its thumbnails and previews need the grid's row of each, by that id.
import { reactive } from 'vue'
import { call } from '../platform/ipc.js'
import { getCurrentWindow } from '../platform/windowFrame.js'
import { S } from '../app/state.js'
import { run } from '../app/notify.js'
import { t } from '../shared/i18n.js'

/** What a tool shown for the first time starts from (`S.tool`); its own script keeps this one object. */
export const newRun = (tool, run) => ({ tool, run: run || {}, seq: 1, drop: null, over: null })

/** The tool shown is opened again, for something else. */
export function runAgain(run) {
  S.tool.run = run || {}
  S.tool.seq++
}

/** A tool, opened or brought forward for these items (the window's own ids); `more` tells it more, as which entry opened it. */
export async function openTool(tool, rows = [], more = {}) {
  const items = rows.length ? await lastingIds(rows) : []
  if (S.can.windows) return run('tool_window', { tool, title: t(`tools.titles.${tool}`), items, run: more })
  if (S.tool?.tool === tool) runAgain({ ...more, items })
  else S.tool = newRun(tool, { ...more, items })
}

export function closeTool() {
  if (S.toolWindow) getCurrentWindow().close().catch(() => {})
  else S.tool = null
}

/** The lasting ids of items given by the window's own ids, in their order; those the window hasn't loaded are read, any number of them. */
export async function lastingIds(rows) {
  const uids = new Map(rows.map((id) => [id, S.items.get(id)?.uid]))
  const ids = [...uids.keys()].filter((id) => !uids.get(id))
  if (ids.length) for (const r of await run('item_summaries', { ids })) uids.set(r.id, r.uid)
  return rows.map((id) => uids.get(id)).filter(Boolean)
}

// ---------------------------------------------------------------- in a tool

/** Summary rows of the items a tool shows, by their lasting id, for thumbnails and previews. */
export const rows = reactive(new Map())

const ROWS_CHUNK = 1000

/** Reads the rows of these items that aren't here yet, or all of them `again`. */
export async function loadRows(ids, again = false) {
  const missing = [...new Set(ids)].filter((id) => again || !rows.has(id))
  for (let i = 0; i < missing.length; i += ROWS_CHUNK) for (const r of await call('item_summaries_by_uid', { uids: missing.slice(i, i + ROWS_CHUNK) }).catch(() => [])) rows.set(r.uid, r)
}

/** Items through the API, a thousand at a time; `each` hears how many have come. */
export async function itemsOf(ids, each = () => {}) {
  const got = []
  for (let i = 0; i < ids.length; i += ROWS_CHUNK) {
    got.push(...(await call('item.getMany', { ids: ids.slice(i, i + ROWS_CHUNK) })))
    each(got.length)
  }
  return got
}

/** Seconds until a job whose page is gone counts as interrupted, and how often this one is told of: a tab in the background gets to run once a minute. */
const JOB_TIMEOUT = 180
const JOB_ALIVE_MS = 30000

/** Work done in parts as a job, shown in Curio's status area where it can be cancelled between parts; answers how many were done. */
export async function asJob(title, list, size, part, each = () => {}) {
  const { job } = await call('job.start', { title, total: list.length, timeout: JOB_TIMEOUT })
  const alive = setInterval(() => call('job.update', { job }).catch(() => {}), JOB_ALIVE_MS)
  try {
    for (let i = 0; i < list.length; i += size) {
      // one that isn't known any more was interrupted long ago
      const { cancelled } = await call('job.update', { job, done: i }).catch((e) => (e.code === 'not_found' ? { cancelled: true } : Promise.reject(e)))
      if (cancelled) {
        await call('job.finish', { job }).catch(() => {})
        return i
      }
      await part(list.slice(i, i + size))
      each(Math.min(list.length, i + size))
    }
    await call('job.finish', { job, result: { done: list.length } })
    return list.length
  } catch (e) {
    await call('job.finish', { job, error: String(e?.message ?? e) }).catch(() => {})
    throw e
  } finally {
    clearInterval(alive)
  }
}

/** Files dropped on a tool's window: those already items go to it as they are, the rest are copied in first. */
export async function dropFilesOnTool(paths, position) {
  const known = await call('items_at_paths', { paths }).catch(() => ({ ids: [], rest: paths }))
  const added = known.rest.length ? await run('item.add.fromPaths', { paths: known.rest, copy: true, onClash: 'keep', wait: true }) : null
  const had = await lastingIds(known.ids).catch(() => [])
  const items = [...had, ...(added?.ids || [])]
  if (items.length) dropOnTool({ items, ...at(position) })
}

export function dropOnTool(what) {
  S.tool.drop = { ...what, seq: (S.tool.drop?.seq || 0) + 1 }
}

/** Files held over a tool's window: where, until they leave or land. */
export function dragOverTool(position) {
  S.tool.over = position ? at(position) : null
}

const at = (position) => {
  const k = window.devicePixelRatio || 1
  return Number.isFinite(position?.x) ? { x: position.x / k, y: position.y / k } : {}
}
