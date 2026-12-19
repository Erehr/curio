// Lays out the Spectrum view away from the window's own thread, which a large library would hold up for over a second.
import { buildSpectrum } from './spectrumLayout.js'

self.onmessage = ({ data }) => {
  try {
    const built = buildSpectrum(data)
    const buffers = new Set()
    const gather = (v) => {
      if (ArrayBuffer.isView(v)) buffers.add(v.buffer)
      else if (v && typeof v === 'object') Object.values(v).forEach(gather)
    }
    gather(built)
    self.postMessage({ built }, [...buffers])
  } catch (e) {
    self.postMessage({ error: String(e?.message || e) })
  }
}
