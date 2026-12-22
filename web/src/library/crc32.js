// CRC-32 as src/core/import/uploads.rs has it: what the browser offers for sums isn't there on a page without encryption.

const TABLES = Array.from({ length: 8 }, () => new Int32Array(256))
for (let n = 0; n < 256; n++) {
  let c = n
  for (let k = 0; k < 8; k++) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1
  TABLES[0][n] = c
}
for (let n = 0; n < 256; n++) for (let t = 1; t < 8; t++) TABLES[t][n] = (TABLES[t - 1][n] >>> 8) ^ TABLES[0][TABLES[t - 1][n] & 255]

/** The sum of what `before` is the sum of, followed by `buffer`. */
export function crc32(buffer, before = 0) {
  const [t0, t1, t2, t3, t4, t5, t6, t7] = TABLES
  const bytes = new Uint8Array(buffer)
  const view = new DataView(buffer)
  let c = ~before
  let i = 0
  for (const end = bytes.length - 7; i < end; i += 8) {
    const a = c ^ view.getInt32(i, true)
    const b = view.getInt32(i + 4, true)
    c = t7[a & 255] ^ t6[(a >>> 8) & 255] ^ t5[(a >>> 16) & 255] ^ t4[a >>> 24] ^ t3[b & 255] ^ t2[(b >>> 8) & 255] ^ t1[(b >>> 16) & 255] ^ t0[b >>> 24]
  }
  for (; i < bytes.length; i++) c = t0[(c ^ bytes[i]) & 255] ^ (c >>> 8)
  return ~c >>> 0
}
