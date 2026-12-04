// Web pages for the text viewer's rendered view, made inert: shown in a sandboxed frame without script, with a policy that loads nothing but what the page itself holds, and links that show where they go without going there.
// A saved page (MHTML) brings its pictures, styles and fonts along as parts, which take the place of the addresses that pointed to them.

const POLICY = "default-src 'none'; img-src data:; style-src 'unsafe-inline' data:; font-src data:; media-src data:"
// gone with what they hold: they would run, load or leave the page
const DROP = 'script, iframe, frame, frameset, object, embed, applet, portal, base, meta[http-equiv], link:not([rel~="stylesheet" i])'
const URL_ATTRS = ['src', 'href', 'poster', 'background', 'data']
const CSS_URL = /url\(\s*(['"]?)([^'")]+)\1\s*\)/gi

/** An HTML file's text as a page for the frame's `srcdoc`. */
export const pageFromHtml = (html) => inert(new DOMParser().parseFromString(html, 'text/html'))

/** A saved page's bytes (MHTML) as a page for the frame's `srcdoc`; null when it holds no HTML. */
export function pageFromMhtml(buffer) {
  const parts = mimeParts(binaryString(new Uint8Array(buffer)))
  const main = parts.find((p) => p.type === 'text/html')
  if (!main) return null
  // each part by the addresses it answers to
  const byUrl = new Map()
  for (const p of parts) {
    if (p.location) byUrl.set(p.location, p)
    if (p.id) byUrl.set(`cid:${p.id}`, p)
  }
  const resolve = (ref, base) => {
    if (!ref || ref.startsWith('data:') || ref.startsWith('#')) return null
    let url = ref.trim()
    try {
      url = new URL(url, base || undefined).href
    } catch {}
    return byUrl.get(url) || byUrl.get(ref.trim()) || null
  }
  // styles first: their own addresses point at pictures and fonts
  const done = new Map()
  const dataUrl = (p) => {
    if (done.has(p)) return done.get(p)
    done.set(p, '')
    let url
    if (p.type === 'text/css') url = `data:text/css;base64,${utf8Base64(rewriteCss(text(p), (r) => resolve(r, p.location), dataUrl))}`
    else url = `data:${p.type || 'application/octet-stream'};base64,${btoa(p.body)}`
    done.set(p, url)
    return url
  }
  const doc = new DOMParser().parseFromString(text(main), 'text/html')
  const find = (ref) => resolve(ref, main.location)
  // a frame's own page keeps the window's policy too, which takes no styles from data addresses: a style sheet is written into the page
  for (const link of doc.querySelectorAll('link[rel~="stylesheet" i][href]')) {
    const p = find(link.getAttribute('href'))
    if (p?.type !== 'text/css') continue
    const style = doc.createElement('style')
    if (link.media) style.media = link.media
    style.textContent = rewriteCss(text(p), (r) => resolve(r, p.location), dataUrl)
    link.replaceWith(style)
  }
  for (const el of doc.querySelectorAll('*')) {
    for (const a of URL_ATTRS) {
      const p = el.hasAttribute(a) && find(el.getAttribute(a))
      if (p) el.setAttribute(a, dataUrl(p))
    }
    if (el.hasAttribute('srcset')) {
      // the first picture of the set that the page holds
      const p = el.getAttribute('srcset').split(',').map((s) => find(s.trim().split(/\s+/)[0])).find(Boolean)
      if (p) el.setAttribute('src', dataUrl(p))
      el.removeAttribute('srcset')
    }
    if (el.hasAttribute('style')) el.setAttribute('style', rewriteCss(el.getAttribute('style'), find, dataUrl))
    if (el.tagName === 'STYLE') el.textContent = rewriteCss(el.textContent, find, dataUrl)
  }
  return inert(doc)
}

function rewriteCss(css, find, dataUrl) {
  return css.replace(CSS_URL, (whole, q, ref) => {
    const p = find(ref)
    return p ? `url("${dataUrl(p)}")` : whole
  })
}

function inert(doc) {
  for (const el of doc.querySelectorAll(DROP)) el.remove()
  for (const el of doc.querySelectorAll('*')) {
    for (const a of [...el.attributes]) if (a.name.startsWith('on')) el.removeAttribute(a.name)
    // where a link goes, shown on pointing at it; a link within the page still moves through it
    if ((el.tagName === 'A' || el.tagName === 'AREA') && el.hasAttribute('href')) {
      const href = el.getAttribute('href')
      if (!href.startsWith('#')) {
        el.removeAttribute('href')
        if (!el.title) el.title = href
      }
    }
  }
  const meta = doc.createElement('meta')
  meta.setAttribute('http-equiv', 'Content-Security-Policy')
  meta.setAttribute('content', POLICY)
  doc.head.prepend(meta)
  return `<!DOCTYPE html>${doc.documentElement.outerHTML}`
}

// MHTML: a MIME message, `multipart/related`, whose parts are the page and what it uses.

/** Bytes as a string of one character per byte, as `atob` and `btoa` take them. */
function binaryString(bytes) {
  let s = ''
  const STEP = 0x8000
  for (let i = 0; i < bytes.length; i += STEP) s += String.fromCharCode.apply(null, bytes.subarray(i, i + STEP))
  return s
}

function headers(block) {
  const out = {}
  for (const line of block.replace(/\r?\n[ \t]+/g, ' ').split(/\r?\n/)) {
    const c = line.indexOf(':')
    if (c > 0) out[line.slice(0, c).trim().toLowerCase()] = line.slice(c + 1).trim()
  }
  return out
}

const param = (value, name) => new RegExp(`;\\s*${name}\\s*=\\s*"?([^";]+)"?`, 'i').exec(value || '')?.[1]

function split(message) {
  const m = /\r?\n\r?\n/.exec(message)
  return m ? [message.slice(0, m.index), message.slice(m.index + m[0].length)] : [message, '']
}

function mimeParts(message) {
  const [head, body] = split(message)
  const top = headers(head)
  const boundary = param(top['content-type'], 'boundary')
  if (!boundary) return [part(top, body)]
  return body.split(`--${boundary}`).slice(1).filter((b) => !b.startsWith('--')).map((b) => {
    const [h, content] = split(b.replace(/^\r?\n/, ''))
    return part(headers(h), content)
  })
}

function part(h, content) {
  const type = (h['content-type'] || 'text/html').split(';')[0].trim().toLowerCase()
  const encoding = (h['content-transfer-encoding'] || '').toLowerCase()
  let body = content.replace(/\r?\n$/, '')
  try {
    if (encoding === 'base64') body = atob(body.replace(/[^A-Za-z0-9+/=]/g, ''))
    else if (encoding === 'quoted-printable') body = body.replace(/=\r?\n/g, '').replace(/=([0-9A-Fa-f]{2})/g, (m, x) => String.fromCharCode(parseInt(x, 16)))
  } catch {
    body = ''
  }
  return { type, charset: param(h['content-type'], 'charset') || 'utf-8', location: h['content-location'] || '', id: (h['content-id'] || '').replace(/^<|>$/g, ''), body }
}

function text(p) {
  const bytes = Uint8Array.from(p.body, (c) => c.charCodeAt(0))
  try {
    return new TextDecoder(p.charset).decode(bytes)
  } catch {
    return new TextDecoder().decode(bytes)
  }
}

const utf8Base64 = (s) => btoa(binaryString(new TextEncoder().encode(s)))
