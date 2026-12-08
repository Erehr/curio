// Lazy loader for vendored foliate-js and pdf.js assets served from public/vendor/.
const vendorUrl = (p) => new URL(`./vendor/${p}`, window.location.href).href

export const loadVendor = (p) => import(/* @vite-ignore */ vendorUrl(p))

export const vendor = {
  CFI: null,
  textWalker: null,
  SectionProgress: null,
  TOCProgress: null,
  pdf: null,
}

let readyPromise = null
export function loadBookVendor() {
  return (readyPromise ||= Promise.all([
    loadVendor('foliate-js/epubcfi.js'),
    loadVendor('foliate-js/text-walker.js'),
    loadVendor('foliate-js/progress.js'),
    loadVendor('foliate-js/pdf.js'),
  ]).then(([CFI, { textWalker }, { SectionProgress, TOCProgress }, pdf]) => {
    Object.assign(vendor, { CFI, textWalker, SectionProgress, TOCProgress, pdf })
    return vendor
  }))
}

let pdfCssLoaded = false
export function ensurePdfCss() {
  if (pdfCssLoaded) return
  pdfCssLoaded = true
  for (const p of ['pdfjs/text_layer_builder.css', 'pdfjs/annotation_layer_builder.css']) {
    const link = document.createElement('link')
    link.rel = 'stylesheet'
    link.href = vendorUrl(p)
    document.head.append(link)
  }
}
