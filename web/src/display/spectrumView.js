import { markRaw, reactive } from 'vue'

// What the Spectrum view shows and which part of it is on screen, shared by the view and its map in the Inspector.
// `x`, `y` are the middle of the screen and `w`, `h` its size, in the layout's units (a row's height); they outlive the view while an item is open in the viewer, so closing it returns to the same place.
// `order` and `posOf` hold the disc's row-by-row reading order (result indices) so the viewer steps through items in Spectrum's order.
// `missing` counts the items it leaves out for having no palette. `results` is the search in Spectrum's order; `source` the search it was laid out from.
export const spectrumView = reactive({ layout: null, rgb: null, x: 0, y: 0, w: 0, h: 0, key: '', missing: 0, order: null, posOf: null, results: null, source: null, points: null, pointOf: null, indexOf: null, resultsVer: -1 })

/** The geometric middle of a laid-out disc, in layout units. */
export function spectrumCenter(A) {
  return A?.n || A?.folders?.count ? [(A.min[0] + A.max[0]) / 2, (A.min[1] + A.max[1]) / 2] : [0, 0]
}

/** A new layout: the same search keeps its place while returning from the viewer; a new search or a switch into Spectrum starts in the middle. */
export function showSpectrum(layout, rgb, key, meta) {
  const hasAny = (A) => !!(A?.n || A?.folders?.count)
  const wasEmpty = !hasAny(spectrumView.layout)
  spectrumView.layout = markRaw(layout)
  spectrumView.rgb = markRaw(rgb)
  spectrumView.order = markRaw(meta.sequence.order)
  spectrumView.posOf = markRaw(meta.sequence.posOf)
  spectrumView.results = markRaw(meta.sequence.results)
  spectrumView.source = markRaw(meta.results)
  spectrumView.points = markRaw(meta.points)
  spectrumView.pointOf = markRaw(meta.pointOf)
  spectrumView.indexOf = markRaw(meta.indexOf)
  spectrumView.resultsVer = meta.resultsVer
  if (key !== spectrumView.key || (wasEmpty && hasAny(layout))) {
    const [cx, cy] = spectrumCenter(layout)
    spectrumView.x = cx
    spectrumView.y = cy
  }
  spectrumView.key = key
}

/** Clears the saved place when leaving Spectrum for another layout. */
export function resetSpectrum() {
  spectrumView.layout = null
  spectrumView.rgb = null
  spectrumView.key = ''
  spectrumView.x = 0
  spectrumView.y = 0
  spectrumView.missing = 0
  spectrumView.order = null
  spectrumView.posOf = null
  spectrumView.results = null
  spectrumView.source = null
  spectrumView.points = null
  spectrumView.pointOf = null
  spectrumView.indexOf = null
  spectrumView.resultsVer = -1
}
