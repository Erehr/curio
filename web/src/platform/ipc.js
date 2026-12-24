// Thin wrapper over the Tauri commands exposed by src/desktop/.
import { invoke as invokeShell } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { hasText, t } from '../shared/i18n.js'
import { invokeThere, listenThere } from './webBridge.js'

// for plugin pages' own calls (plugins/bridge.js, plugins/pageJobs.js): call() would send a dotted name through the trusted api command
export const invoke = invokeThere || invokeShell

/** A dotted name such as `item.update` is an operation of the API (src/core/api), shared with scripts and MCP; other names are the window's own commands. */
export const call = (cmd, args = {}) => (cmd.includes('.') ? invoke('api', { op: cmd, args }) : invoke(cmd, args)).catch((e) => { throw new Failure(e) })

/** `call` for what is about rows of the library that `opened` (`startup`) names, also when it is made late: it is refused once the window has another, whose rows have the same numbers. */
export const callFor = (opened) => (cmd, args = {}) => (cmd.includes('.') ? invoke('api', { op: cmd, args, opened }) : invoke(cmd, { ...args, opened })).catch((e) => { throw new Failure(e) })

/** What Rust said (`src/core/said.rs`) in the window's language: each sentence by its message id when the catalog has one, else as Rust wrote it. */
export function saidText(said, text = '') {
  if (!said?.length) return text
  return said.map((p) => (p.id && hasText(p.id) ? t(p.id, shownValues(p.args), typeof p.args?.count === 'number' ? p.args.count : undefined) : p.text)).join(' ')
}
// numbers as the system writes them
const shownValues = (args) => Object.fromEntries(Object.entries(args || {}).map(([k, v]) => [k, typeof v === 'number' ? v.toLocaleString() : v]))

/** A command's failure: `message` is Rust's English, as programs and plugins are told; shown (`String(e)`), it reads in the window's language. */
class Failure extends Error {
  constructor(e) {
    super(typeof e === 'string' ? e : (e?.message ?? String(e)))
    this.code = e?.code
    this.said = e?.said
  }

  toString() {
    return saidText(this.said, this.message)
  }
}

/** Any error as the window shows it. */
export const errorText = (e) => (e instanceof Failure ? String(e) : typeof e === 'string' ? e : (e?.message ?? String(e)))
export async function on(event, fn) {
  const there = listenThere(event, (e) => fn(e.payload))
  const off = await listen(event, (e) => fn(e.payload))
  return () => {
    there?.()
    off()
  }
}
export { emit } from '@tauri-apps/api/event'

/** The card-field bytes of these items, in their order, as `search` gives them. */
export async function cardFieldCounts(ids, fields) {
  return new Uint8Array(await invoke('card_field_counts', { ids, fields }))
}

/** item_histogram() returns 4100 little-endian bytes: four 256-entry u32 channels (luma, red, green, blue) plus a trailing u32 total weight; empty for non-images. */
export async function itemHistogram(id, rawMode = null) {
  const buf = await invoke('item_histogram', { id, rawMode })
  const ab = buf instanceof ArrayBuffer ? buf : new Uint8Array(buf).buffer
  if (ab.byteLength < 4100) return null
  const dv = new DataView(ab)
  const read = (off) => {
    const out = new Uint32Array(256)
    for (let i = 0; i < 256; i++) out[i] = dv.getUint32(off + i * 4, true)
    return out
  }
  return { luma: read(0), red: read(1024), green: read(2048), blue: read(3072), total: dv.getUint32(4096, true) }
}

/** search() returns an 8-byte header (u32 count, u32 meta_json_len), then packed (u32 id, f32 aspect) pairs, optional card-field bytes, and trailing UTF-8 JSON `{ groups, summary }`. */
const utf8 = new TextDecoder()
export async function search(req) {
  const buf = await invoke('search', { req })
  const ab = buf instanceof ArrayBuffer ? buf : new Uint8Array(buf).buffer
  if (ab.byteLength < 8) return { ids: new Uint32Array(0), aspects: new Float32Array(0), cardMeta: null, groups: null, summary: null }
  const view = new DataView(ab)
  const n = view.getUint32(0, true)
  const metaLen = view.getUint32(4, true)
  const ids = new Uint32Array(n)
  const aspects = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    const off = 8 + i * 8
    ids[i] = view.getUint32(off, true)
    aspects[i] = view.getFloat32(off + 4, true)
  }
  const cardMeta = req.card_fields?.length ? new Uint8Array(ab.slice(8 + n * 8, 8 + n * 9)) : null
  const meta = metaLen > 0 ? JSON.parse(utf8.decode(new Uint8Array(ab, ab.byteLength - metaLen, metaLen))) : null
  const groups = meta?.groups?.length ? meta.groups : null
  const summary = meta?.summary ?? null
  const total = req.group_by === 'folder' ? new Set(ids).size : ids.length
  return { ids, aspects, cardMeta, groups, summary, total }
}
