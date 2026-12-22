// A file read in parts from its address, as foliate-js reads books: zip.js and the MOBI parser only ask for slices, so a large book is never fetched whole.
// Reads are rounded out to blocks that are kept, so zip.js's many small reads of an index or a chapter cost one request.
import { t } from './readerText.js'

const BLOCK = 64 << 10
const KEPT_BYTES = 32 << 20

export class RangeFile {
  constructor(url, size, name, type = '') {
    this.url = url
    this.size = size
    this.name = name
    this.type = type
    this.blocks = new Map()
    this.requests = 0
  }

  /** The file's size from the server, when Curio didn't say. */
  static async open(url, name, size) {
    if (!size) {
      const r = await fetch(url, { headers: { Range: 'bytes=0-0' } })
      // the length of an answer in part is that of the part
      size = Number(r.headers.get('Content-Range')?.split('/')[1]) || (r.status === 200 && Number(r.headers.get('Content-Length'))) || 0
      await r.body?.cancel()
    }
    return new RangeFile(url, size, name)
  }

  slice(start = 0, end = this.size) {
    if (start < 0) start = Math.max(0, this.size + start)
    if (end < 0) end = Math.max(0, this.size + end)
    end = Math.min(end, this.size)
    start = Math.min(start, end)
    const file = this
    return {
      size: end - start,
      type: '',
      arrayBuffer: () => file.read(start, end),
      text: async () => new TextDecoder().decode(await file.read(start, end)),
      slice: (a = 0, b = end - start) => file.slice(start + a, start + Math.min(b, end - start)),
    }
  }

  arrayBuffer() {
    return this.read(0, this.size)
  }

  async text() {
    return new TextDecoder().decode(await this.read(0, this.size))
  }

  async read(start, end) {
    const out = new Uint8Array(end - start)
    if (end <= start) return out.buffer
    const first = Math.floor(start / BLOCK)
    const last = Math.floor((end - 1) / BLOCK)
    // missing blocks next to each other come in one request
    const runs = []
    for (let b = first; b <= last; b++) {
      if (this.blocks.has(b)) continue
      if (runs.length && runs[runs.length - 1][1] === b - 1) runs[runs.length - 1][1] = b
      else runs.push([b, b])
    }
    for (const [a, z] of runs) this.fetchRun(a, z)
    // hold references to our blocks before awaiting so a concurrent trim() cannot evict them mid-read
    const entries = []
    for (let b = first; b <= last; b++) entries.push([b, this.blocks.get(b)])
    const resolved = await Promise.all(entries.map(([, p]) => p))
    for (let i = 0; i < entries.length; i++) {
      const b = entries[i][0]
      const data = resolved[i]
      // most recently used last, for letting go of the oldest
      this.blocks.delete(b)
      this.blocks.set(b, data)
      const from = Math.max(start, b * BLOCK)
      const to = Math.min(end, (b + 1) * BLOCK)
      out.set(data.subarray(from - b * BLOCK, to - b * BLOCK), from - start)
    }
    this.trim(first, last)
    return out.buffer
  }

  fetchRun(a, z) {
    const from = a * BLOCK
    const to = Math.min(this.size, (z + 1) * BLOCK) - 1
    this.requests++
    const whole = this.fetchSpan(from, to)
    for (let b = a; b <= z; b++) {
      const p = whole.then((bytes) => (z === a && bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength ? bytes : bytes.slice((b - a) * BLOCK, (b - a + 1) * BLOCK)))
      this.blocks.set(b, p)
      p.catch(() => this.blocks.get(b) === p && this.blocks.delete(b))
    }
    return whole
  }

  /** The bytes `from` to `to`, asking on where an answer ends early, as Curio sends some megabytes at most at once. */
  async fetchSpan(from, to) {
    const size = to - from + 1
    let out = null
    for (let at = 0; at < size; ) {
      const r = await fetch(this.url, { headers: { Range: `bytes=${from + at}-${to}` } })
      let bytes = r.ok ? new Uint8Array(await r.arrayBuffer()) : null
      // a server that ignores Range answers the whole file
      if (r.status === 200) bytes = bytes.subarray(from + at, to + 1)
      if (!bytes?.length) throw new Error(t('reader.readFailed', { status: r.status }))
      if (bytes.length >= size) return bytes
      out ||= new Uint8Array(size)
      out.set(bytes.subarray(0, size - at), at)
      at += bytes.length
    }
    return out
  }

  trim(first, last) {
    let over = this.blocks.size - KEPT_BYTES / BLOCK
    for (const b of this.blocks.keys()) {
      if (over <= 0) break
      if (b >= first && b <= last) continue
      this.blocks.delete(b)
      over--
    }
  }
}
