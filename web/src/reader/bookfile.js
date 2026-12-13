// A book's file opened for whichever reading shows it: read in parts from Curio, refused when it is locked, parsed by foliate-js.
import { RangeFile } from './rangefile.js'
import { t } from './readerText.js'
import { loadBookVendor, loadVendor } from './vendor.js'

export const BOOK_EXTS = ['epub', 'fb2', 'fbz', 'mobi', 'azw3', 'azw', 'prc', 'pdf']
// read whole: FB2 is one XML file, small, and its parser reads it at once
const WHOLE = ['fb2']
// font obfuscation, which isn't a lock on the book
const OBFUSCATION = ['http://www.idpf.org/2008/embedding', 'http://ns.adobe.com/pdf/enc#RC']
// Chromium/WebView2 delivers parent-attached listeners without allow-scripts; WebKit needs allow-scripts (WebKit bug 218086) while our injected meta CSP keeps book scripts blocked
const IS_WEBKIT = /AppleWebKit/i.test(navigator.userAgent) && !/Chrome|Edg/i.test(navigator.userAgent)
export const FRAME_SANDBOX = IS_WEBKIT ? 'allow-same-origin allow-scripts' : 'allow-same-origin'
const BOOK_CSP = "default-src 'none'; img-src blob: data:; style-src blob: 'unsafe-inline'; font-src blob: data:; media-src blob: data:; script-src 'none'; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'"
const BAD_TAGS = new Set(['script', 'object', 'embed', 'applet', 'base', 'iframe', 'frame', 'frameset'])
const URL_ATTRS = new Set(['href', 'src', 'xlink:href', 'action', 'formaction', 'srcdoc'])
const BAD_URL = /^(?:javascript|vbscript|tauri|ipc|plugin):|^https?:\/\/[^/]+\.localhost\b/i

/** Strips executable elements/handlers/app URLs and injects a strict script-src 'none' CSP into every book chapter/SVG before blob: URLs are created. */
function sanitizeMarkup(text, mime) {
  const isXml = mime === 'application/xhtml+xml' || mime === 'image/svg+xml'
  const parser = new DOMParser()
  let doc = parser.parseFromString(text, isXml ? mime : 'text/html')
  if (isXml && doc.querySelector('parsererror')) doc = parser.parseFromString(text, 'text/html')
  const walk = [...doc.querySelectorAll('*')]
  for (const el of walk) {
    const tag = el.localName?.toLowerCase()
    if (BAD_TAGS.has(tag) || (tag === 'meta' && el.hasAttribute('http-equiv'))) {
      el.remove()
      continue
    }
    for (const a of [...el.attributes]) {
      const name = a.name.toLowerCase()
      if (name.startsWith('on') || (URL_ATTRS.has(name) && BAD_URL.test(a.value.trim()))) el.removeAttribute(a.name)
    }
  }
  if (mime !== 'image/svg+xml') {
    let head = doc.head || doc.querySelector('head')
    if (!head && doc.documentElement) {
      head = doc.createElementNS(doc.documentElement.namespaceURI || 'http://www.w3.org/1999/xhtml', 'head')
      doc.documentElement.prepend(head)
    }
    if (head) {
      const meta = doc.createElementNS(head.namespaceURI || 'http://www.w3.org/1999/xhtml', 'meta')
      meta.setAttribute('http-equiv', 'Content-Security-Policy')
      meta.setAttribute('content', BOOK_CSP)
      head.prepend(meta)
    }
  }
  return isXml && !doc.querySelector('parsererror') ? new XMLSerializer().serializeToString(doc) : `<!doctype html>${doc.documentElement?.outerHTML || ''}`
}

function sanitizeBook(book) {
  if (!book?.transformTarget) return
  book.transformTarget.addEventListener('data', (e) => {
    const d = e.detail
    if (!['text/html', 'application/xhtml+xml', 'image/svg+xml'].includes(d.type)) return
    d.data = Promise.resolve(d.data).then((text) => (typeof text === 'string' ? sanitizeMarkup(text, d.type) : text))
  })
}

/** Whether a book is locked: an EPUB whose encryption.xml names more than font obfuscation, or rights.xml from Adobe's DRM; a MOBI with its encryption field set. */
async function locked(curio, item, file, ext) {
  if (ext === 'epub') {
    const list = await curio.archive.list({ id: item.id, sizes: false }).catch(() => null)
    const names = new Set((list?.entries || []).map((e) => e.name))
    if (names.has('META-INF/rights.xml')) return true
    if (!names.has('META-INF/encryption.xml')) return false
    const xml = await curio.archive.entry({ id: item.id, name: 'META-INF/encryption.xml' }).then((b) => b.text()).catch(() => '')
    return [...xml.matchAll(/Algorithm\s*=\s*["']([^"']+)["']/g)].some((m) => !OBFUSCATION.includes(m[1]))
  }
  if (['mobi', 'azw3', 'azw', 'prc'].includes(ext) && file.size > 100) {
    const headBuf = await file.slice(0, 86).arrayBuffer()
    if (headBuf.byteLength < 86) return false
    const rec0 = new DataView(headBuf).getUint32(78)
    if (rec0 + 14 > file.size) return false
    const encBuf = await file.slice(rec0 + 12, rec0 + 14).arrayBuffer()
    if (encBuf.byteLength < 2) return false
    return new DataView(encBuf).getUint16(0) !== 0
  }
  return false
}

/** Opens an item's file as a book: { file, book, fixed }, `fixed` for one of pages drawn at a set size (a PDF, a fixed layout EPUB) rather than text that flows. */
export async function openBook(curio, item, it) {
  const ext = (item.ext || '').toLowerCase()
  const rawName = it?.name || it?.title || `book.${ext}`
  const name = ext && !rawName.toLowerCase().endsWith(`.${ext}`) ? `${rawName}.${ext}` : rawName
  const vendorReady = Promise.all([loadBookVendor(), loadVendor('foliate-js/view.js')])
  const { url } = await curio.item.fileUrl({ id: item.id })
  const [file, isLocked, [, { makeBook }]] = await Promise.all([
    WHOLE.includes(ext) ? fetch(url).then((r) => r.blob()).then((b) => new File([b], name)) : RangeFile.open(url, name, it?.size),
    ext === 'epub' ? locked(curio, item, null, ext) : Promise.resolve(false),
    vendorReady,
  ])
  if (isLocked || (ext !== 'epub' && (await locked(curio, item, file, ext)))) throw new Error(t('reader.drm'))
  const book = await makeBook(file).catch((e) => {
    throw e?.name === 'PasswordException' ? new Error(t('reader.password')) : e
  })
  sanitizeBook(book)
  return { file, book, fixed: book.rendition?.layout === 'pre-paginated' }
}
