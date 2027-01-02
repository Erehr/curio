// Pure geometry and sizing helpers for 3D models, shared by the viewer and thumbnail renderer.

// formats made by CAD programs and slicers, where Z points up as on a print bed
const Z_UP = new Set(['stl', '3mf', 'ply', '3ds'])

/** The axis the file stands on: `up` when chosen, else what the file says (`own`), else Z for CAD/slicer formats, Y for the rest. */
export const upAxis = (ext, up = 'auto', own = null) => (up === 'y' || up === 'z' ? up : own || (Z_UP.has(String(ext || '').toLowerCase()) ? 'z' : 'y'))

/** What a zip's entries unpack to, from its central directory; 0 when there is none to read. */
export function unzippedSize(bytes) {
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  for (let at = bytes.length - 22; at >= Math.max(0, bytes.length - 22 - 65535); at--) {
    if (v.getUint32(at, true) !== 0x06054b50) continue
    let entry = v.getUint32(at + 16, true)
    const count = v.getUint16(at + 10, true)
    let total = 0
    for (let i = 0; i < count && entry + 46 <= bytes.length; i++) {
      if (v.getUint32(entry, true) !== 0x02014b50) break
      total += v.getUint32(entry + 24, true)
      entry += 46 + v.getUint16(entry + 28, true) + v.getUint16(entry + 30, true) + v.getUint16(entry + 32, true)
    }
    return total
  }
  return 0
}

/** The camera's direction from the model's centre in its first view: from above, the front and the left. */
export const HOME = [-1.5, 2, 3]

/** How far from the centre the eye sits for a sphere of `radius` to fill a square view of `fov` degrees. */
export const fitDistance = (radius, fov) => radius / Math.sin((fov * Math.PI) / 360)

/** The square a model's drawing is cut to: around its opaque pixels in a `size` x `size` picture's `alpha`, with `margin` on each side; null when nothing was drawn. */
export function squareAround(alpha, size, margin) {
  let [x0, y0, x1, y1] = [size, size, -1, -1]
  for (let y = 0; y < size; y++) {
    const row = y * size
    for (let x = 0; x < size; x++) {
      if (alpha[row + x] > 8) {
        if (x < x0) x0 = x
        if (x > x1) x1 = x
        if (y < y0) y0 = y
        if (y > y1) y1 = y
      }
    }
  }
  if (x1 < 0) return null
  const side = Math.max(x1 - x0 + 1, y1 - y0 + 1) / (1 - 2 * margin)
  return { x: (x0 + x1 + 1) / 2 - side / 2, y: (y0 + y1 + 1) / 2 - side / 2, side }
}

/** A round length near `v`: 1, 2 or 5 times a power of ten. */
export function niceStep(v) {
  if (!(v > 0) || !Number.isFinite(v)) return 1
  const p = 10 ** Math.floor(Math.log10(v))
  const f = v / p
  return (f < 1.5 ? 1 : f < 3.5 ? 2 : f < 7.5 ? 5 : 10) * p
}

/** The floor grid for a model `size` across: its cell and its side, a round number of cells about twice the model. */
export function gridFor(size) {
  const cell = niceStep(size / 8)
  const cells = Math.max(4, 2 * Math.ceil((size * 1.25) / cell))
  return { cell, side: cell * cells, cells }
}
