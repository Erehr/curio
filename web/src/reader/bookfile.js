// A book's file opened for whichever reading shows it: read in parts from Curio, refused when it is locked, parsed by foliate-js.
import { RangeFile } from './rangefile.js'
import { t } from './readerText.js'
import { loadBookVendor, loadVendor } from './vendor.js'

export const BOOK_EXTS = ['epub', 'fb2', 'fbz', 'mobi', 'azw3', 'azw', 'prc', 'pdf']
// read whole: FB2 is one XML file, small, and its parser reads it at once
const WHOLE = ['fb2']
// font obfuscation, which isn't a lock on the book
const OBFUSCATION = ['http://www.idpf.org/2008/embedding', 'http://ns.adobe.com/pdf/enc#RC']
// Chromium/WebView2 delivers parent-attached listeners without allow-scripts; WebKit needs allow-scripts (WebKit bug 218086), so there the sanitizer and the injected meta CSP are what keep book scripts from running
const IS_WEBKIT = /AppleWebKit/i.test(navigator.userAgent) && !/Chrome|Edg/i.test(navigator.userAgent)
export const FRAME_SANDBOX = IS_WEBKIT ? 'allow-same-origin allow-scripts' : 'allow-same-origin'
const BOOK_CSP = "default-src 'none'; img-src blob: data:; style-src blob: 'unsafe-inline'; font-src blob: data:; media-src blob: data:; script-src 'none'; connect-src 'none'; frame-src 'none'; object-src 'none'; base-uri 'none'"
const XHTML = 'http://www.w3.org/1999/xhtml'
const XLINK = 'http://www.w3.org/1999/xlink'
const SVG = 'image/svg+xml'
// SVG animation elements can set an href to a javascript: URL after the sanitizer has looked at it; a template's content is out of its sight, and one that declares a shadow root is shown
const BAD_TAGS = new Set(['script', 'object', 'embed', 'applet', 'base', 'iframe', 'frame', 'frameset', 'portal', 'template', 'set', 'animate', 'animatemotion', 'animatetransform', 'animatecolor', 'discard', 'handler', 'listener'])
const URL_ATTRS = new Set(['href', 'src', 'action', 'formaction', 'srcdoc', 'data', 'poster', 'background'])
const BAD_URL = /^(?:javascript|vbscript|tauri|ipc|plugin):|^https?:\/\/[^/]+\.localhost\b/i
// URL parsers drop tabs and newlines anywhere and controls and spaces at the ends, so `java\tscript:` still runs
const urlForCheck = (v) => v.replace(/[\u0000-\u0020\u007f]/g, '')
const MARKUP = ['text/html', 'application/xhtml+xml', SVG]
// shown in a frame as they are, with no markup to clean
const PLAIN = /^(?:image|audio|video|font)\//
// these formats build their chapters without the transform hook, so their sections are cleaned as they load
const SECTION_FORMATS = ['mobi', 'azw3', 'azw', 'prc', 'fb2', 'fbz']

const bareType = (type) => (type || '').split(';')[0].trim().toLowerCase()
// a namespace's prefix can be any, and XML keeps the case that HTML doesn't
const bareName = (name) => name.toLowerCase().split(':').pop()

/** The style sheets an XML document names in front of its root, as addresses the book's loader made. */
function sheetsOf(doc) {
  const out = []
  for (const n of doc.childNodes) {
    if (n.nodeType !== Node.PROCESSING_INSTRUCTION_NODE || n.target !== 'xml-stylesheet') continue
    const parsed = new DOMParser().parseFromString(`<a ${n.data}/>`, 'text/xml')
    if (parsed.querySelector('parsererror')) continue
    const [type, href] = ['type', 'href'].map((k) => parsed.documentElement.getAttribute(k) || '')
    if ((!type || bareType(type) === 'text/css') && href.startsWith('blob:')) out.push(href)
  }
  return out
}

// what a book's own style sheets are known by among those the reader and foliate-js add, so they can be turned off (books.js)
export const BOOK_CSS = 'data-book-css'

/** Takes out of a document what could run or load from outside, and what another parser could read as something else: chapters are parsed again as HTML, where a comment, CDATA or a doctype may end earlier than in XML. */
function clean(doc) {
  doc.doctype?.remove()
  const walker = doc.createTreeWalker(doc, NodeFilter.SHOW_COMMENT | NodeFilter.SHOW_CDATA_SECTION | NodeFilter.SHOW_PROCESSING_INSTRUCTION)
  const odd = []
  while (walker.nextNode()) odd.push(walker.currentNode)
  for (const n of odd) n.nodeType === Node.CDATA_SECTION_NODE ? n.replaceWith(n.data) : n.remove()
  for (const el of doc.querySelectorAll('*')) {
    const tag = bareName(el.localName)
    const attrs = [...el.attributes]
    if (BAD_TAGS.has(tag) || (tag === 'meta' && attrs.some((a) => bareName(a.name) === 'http-equiv')) || (tag === 'link' && !/\bstylesheet\b/i.test(el.getAttribute('rel') || ''))) {
      el.remove()
      continue
    }
    for (const a of attrs) {
      const name = bareName(a.name)
      if (name.startsWith('on') || (URL_ATTRS.has(name) && BAD_URL.test(urlForCheck(a.value)))) el.removeAttributeNode(a)
    }
    // SVG's older kind of address, which HTML knows by one prefix only and the reader, following links itself, doesn't look for
    const address = el.getAttributeNS(XLINK, 'href')
    if (address != null) {
      el.removeAttributeNS(XLINK, 'href')
      if (!el.hasAttribute('href')) el.setAttribute('href', address)
    }
    // a drawing's own styles are its colours and lines
    if ((tag === 'style' || tag === 'link') && !el.closest('svg')) el.setAttribute(BOOK_CSS, '')
    // HTML takes the text of a style sheet as written, where XML would escape its `>`; these marks are comments to CSS in both
    if (tag === 'style' && doc.contentType !== 'text/html' && !/<|]]>/.test(el.textContent)) el.replaceChildren('/*', doc.createCDATASection(`*/${el.textContent}/*`), '*/')
  }
}

/** A cleaned XML document as a page: in XHTML when it is something else, as an SVG drawing, since foliate's paginator needs a body and only a head can carry the policy. */
function asPage(doc, sheets) {
  let page = doc
  let root = doc.documentElement
  const wrap = root?.localName !== 'html' || root.namespaceURI !== XHTML
  if (wrap) {
    page = document.implementation.createDocument(XHTML, 'html')
    const body = page.createElementNS(XHTML, 'body')
    if (root) body.append(root)
    root = page.documentElement
    root.append(body)
  }
  const make = (tag, attrs = {}, text = '') => {
    const el = page.createElementNS(XHTML, tag)
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v)
    el.textContent = text
    return el
  }
  // a head that isn't first would be no head to HTML
  const head = [...root.children].find((el) => el.localName === 'head' && el.namespaceURI === XHTML) || make('head')
  root.prepend(head)
  head.prepend(make('meta', { 'http-equiv': 'Content-Security-Policy', content: BOOK_CSP }), ...sheets.map((href) => make('link', { rel: 'stylesheet', href, ...(wrap ? {} : { [BOOK_CSS]: '' }) })))
  if (wrap) {
    const [, , w, h] = (page.querySelector('body > svg')?.getAttribute('viewBox') || '').trim().split(/[\s,]+/).map(Number)
    if (w > 0 && h > 0) head.append(make('meta', { name: 'viewport', content: `width=${w}, height=${h}` }))
    head.append(make('title'), make('style', {}, 'html,body{margin:0;height:100%}body>svg{display:block;width:100%;height:100%}'))
  }
  return page
}

/** Markup of a book, cleaned, with a policy that keeps every script out in all that is shown as a `page`; `type` answers what it became. */
function sanitizeMarkup(text, type, page = type !== SVG) {
  const parse = (as) => new DOMParser().parseFromString(text, as)
  let xml = /[/+]xml$/.test(type)
  let doc = parse(xml ? (type === SVG ? SVG : 'application/xhtml+xml') : 'text/html')
  if (xml && doc.querySelector('parsererror')) {
    xml = false
    doc = parse('text/html')
  }
  const sheets = sheetsOf(doc)
  clean(doc)
  if (type === SVG && xml && !page) return { text: new XMLSerializer().serializeToString(doc), type }
  doc = asPage(doc, sheets)
  return xml ? { text: new XMLSerializer().serializeToString(doc), type: 'application/xhtml+xml' } : { text: `<!doctype html>${doc.documentElement.outerHTML}`, type: 'text/html' }
}

async function cleanSection(url) {
  if (typeof url !== 'string' || !url.startsWith('blob:')) return url
  const blob = await fetch(url).then((r) => r.blob())
  const type = bareType(blob.type)
  if (!MARKUP.includes(type)) return url
  const made = sanitizeMarkup(await blob.text(), type)
  return URL.createObjectURL(new Blob([made.text], { type: made.type }))
}

function sanitizeBook(book, ext) {
  if (book?.transformTarget) {
    const pages = new Set(book.sections.map((s) => s.id))
    book.transformTarget.addEventListener('data', (e) => {
      const d = e.detail
      const type = bareType(d.type)
      const page = pages.has(d.name)
      // a page of a type a browser would have to guess is read as markup, as the browser may
      if (!MARKUP.includes(type) && (!page || PLAIN.test(type))) return
      const made = Promise.resolve(d.data).then(async (data) => (data ? sanitizeMarkup(typeof data === 'string' ? data : await data.text(), type, page || type !== SVG) : { text: data, type }))
      d.data = made.then((m) => m.text)
      d.type = made.then((m) => m.type)
    })
    // a search looks through the page as it is shown, so what it finds is found there again
    for (const section of book.sections) {
      const make = section.createDocument
      section.createDocument = async () => {
        const doc = await make()
        if (doc.documentElement?.localName !== 'svg') return doc
        clean(doc)
        return asPage(doc, [])
      }
    }
  }
  if (!SECTION_FORMATS.includes(ext) || !Array.isArray(book?.sections)) return
  const made = []
  for (const section of book.sections) {
    if (typeof section.load !== 'function') continue
    const load = section.load.bind(section)
    let cleaned = null
    section.load = () => (cleaned ||= Promise.resolve(load()).then(cleanSection).then((url) => (made.push(url), url), (err) => {
      cleaned = null
      throw err
    }))
  }
  const destroy = book.destroy?.bind(book)
  book.destroy = () => {
    for (const url of made) URL.revokeObjectURL(url)
    made.length = 0
    destroy?.()
  }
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
  // the ending tells foliate-js the format, in small letters only
  const name = ext ? `${rawName.toLowerCase().endsWith(`.${ext}`) ? rawName.slice(0, -ext.length - 1) : rawName}.${ext}` : rawName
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
  sanitizeBook(book, ext)
  return { file, book, fixed: book.rendition?.layout === 'pre-paginated' }
}
