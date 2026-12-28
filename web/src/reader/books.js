// Books whose text flows (EPUB, FB2, MOBI, AZW3), styled from the reader's settings and Curio's theme: turned a page at a time by foliate-js's view, scrolled in the reader's own column (flow.js), which answers to the same names.
// One of the reader's readings (reader.js): the shell hands it the item and its kept state; it answers with the toolbar, the side strip's lists, keys and the place to keep.
import { S } from '../app/state.js'
import { forSides, sideOf } from '../viewer/sides.js'
import { WheelTurns } from './wheel.js'
import { bookFingers } from './bookFingers.js'
import { FlowView } from './flow.js'
import { layoutOptions } from './pages.js'
import { MARGINS, GAPS, NARROW_MARGIN, NARROW_PX, nearest } from './defaults.js'
import { noMarks } from './places.js'
import { BOOK_CSS } from './bookfile.js'
import { ReadingRecord } from './record.js'
import { rememberedChanges } from './remember.js'
import { loadVendor, vendor } from './vendor.js'
import { t } from './readerText.js'

const SAVE_MS = 200
const SIZE_MIN = 50
const SIZE_MAX = 300
const BOOK_ZOOM_STEPS = [50, 65, 75, 85, 100, 115, 125, 150, 175, 200, 250, 300]
const SIZE_STEP = 10
export const THEMES = ['curio', 'light', 'sepia', 'dark', 'black', 'book']
export const themeName = (theme) => (theme === 'curio' ? 'Curio' : t(`reader.themes.${theme}`))
const GENERIC_FONTS = ['serif', 'sans-serif', 'monospace']
const SLIDER_STEPS = 1000
// the font list's entry for the book's own fonts, as a select shows an empty value as nothing chosen
const BOOK_FONT = '(book)'
// and the one for Curio's own font, whatever the theme makes it
export const APP_FONT = '(app)'
// the text's width from which it is set in two columns, when they are on
const TWO_COLUMNS_PX = 900
// the view for turned pages has its own swipes sideways
const TURNED = { free: () => false, still: () => true }
const BOOK_SETTINGS = ['bookTheme', 'bookFont', 'bookSize', 'bookLineHeight', 'bookAlign', 'bookIndent', 'bookParagraph', 'bookHyphenate', 'bookStyles', 'bookPageWidth', 'bookMargin', 'bookGap', 'wheelTurns']
const STEPS = ['small', 'medium', 'large']
const stepChoice = (id, label, steps, v) => ({ type: 'choice', id, label, value: String(nearest(steps, Number(v) || 0)), options: steps.map((n, i) => ({ value: String(n), label: t(`reader.steps.${STEPS[i]}`) })) })
export const THEME_COLOURS = { light: ['#fbfbf8', '#1d1d1b', '#2a64b8'], sepia: ['#f4ecd8', '#5b4636', '#8a5a1c'], dark: ['#1f1f1f', '#d8d8d4', '#7fb2f0'], black: ['#000000', '#c4c4c0', '#7fb2f0'] }

/** The Theme swatches, for books and for pages that take the theme's colours; `key` is the setting they set, a PDF's apart from books'. */
export function themeSwatches(s, key = 'bookTheme') {
  const css = getComputedStyle(document.documentElement)
  const colour = (theme) => (theme === 'curio' ? css.getPropertyValue('--bg').trim() : THEME_COLOURS[theme]?.[0])
  return { type: 'swatches', id: key, label: t('reader.tools.theme'), value: s[key], options: THEMES.map((theme) => ({ value: theme, label: themeName(theme), icon: theme === 'book' ? 'book' : null, background: colour(theme) || null })) }
}
const MENU_MARKS = 40
const MENU_PLACES = 300

// notes that a book's text leads to and that show over it only
const NOTES = ['endnote', 'footnote', 'note', 'rearnote']
const EPUB = 'http://www.idpf.org/2007/ops'
const apart = (el) => {
  const aside = el?.closest?.('aside')
  const type = aside?.getAttributeNS(EPUB, 'type') || aside?.getAttribute('epub:type') || ''
  return NOTES.some((x) => type.split(' ').includes(x))
}

const pct = (f) => `${Math.floor(Math.min(1, Math.max(0, f || 0)) * 100)}%`
const lang = (x) => (!x ? '' : typeof x === 'string' ? x : x[Object.keys(x)[0]] ?? '')

/** The stylesheet every section gets: the reader's font, size, spacing and colours over the book's own. */
export function bookCss(s, colours, dark, appFont = 'sans-serif') {
  const font = !s.bookFont ? '' : s.bookFont === APP_FONT ? appFont : GENERIC_FONTS.includes(s.bookFont) ? s.bookFont : `"${s.bookFont.replace(/["\\]/g, '')}"`
  const align = { start: 'start !important', justify: 'justify', force: 'justify !important' }[s.bookAlign]
  const gap = Number(s.bookParagraph)
  const [bg, text, link] = colours || []
  // a frame whose colour scheme differs from the page's is drawn on opaque white or black, so it takes the page's own
  return `
@namespace epub "${EPUB}";
html { font-size: ${s.bookSize}% !important; ${colours ? `color-scheme: ${dark ? 'dark' : 'light'} !important; color: ${text} !important; background: ${bg || 'transparent'} !important;` : ''} }
${colours ? `body { background: transparent !important; color: ${text} !important; } body *:not(a):not(a *) { color: inherit !important; } a:link, a:visited { color: ${link} !important; }` : ''}
${font ? `body { font-family: ${font} !important; } body *:not(code):not(pre):not(kbd):not(samp):not(code *):not(pre *) { font-family: inherit !important; }` : ''}
p, li, blockquote, dd, div { line-height: ${s.bookLineHeight} !important; ${align ? `text-align: ${align};` : ''} }
p, li, blockquote, dd {
  -webkit-hyphens: ${s.bookHyphenate ? 'auto' : 'manual'};
  hyphens: ${s.bookHyphenate ? 'auto' : 'manual'};
  widows: 2;
  orphans: 2;
}
${s.bookIndent === 'indent' ? 'p { text-indent: 1.5em !important; }' : s.bookIndent === 'none' ? 'p { text-indent: 0 !important; }' : ''}
${s.bookParagraph !== 'book' && Number.isFinite(gap) ? `p { margin-top: 0 !important; margin-bottom: ${gap}em !important; }` : ''}
[align="left"] { text-align: left !important; }
[align="right"] { text-align: right !important; }
[align="center"] { text-align: center !important; }
img, svg { max-width: 100%; max-height: 100%; object-fit: contain; }
pre { white-space: pre-wrap !important; }
${NOTES.flatMap((x) => [`aside[epub|type~="${x}"]`, `aside[epub\\:type~="${x}"]`]).join(', ')} { display: none; }
`
}

/** A book's contents as rows, with their depth. */
function flatten(toc, depth = 0, out = []) {
  for (const entry of toc || []) {
    out.push({ key: entry.href, label: (entry.label || '').trim() || t('reader.untitled'), depth, src: entry })
    if (entry.subitems?.length) flatten(entry.subitems, depth + 1, out)
  }
  return out
}

export class Books {
  /** `host` is the reader's page area; `shell` is the reader's (reader.js). */
  constructor(host, shell) {
    this.what = 'book'
    this.host = host
    this.shell = shell
    this.curio = shell.curio
    this.el = document.createElement('div')
    this.el.className = 'book'
    this.el.hidden = true
    host.append(this.el)
    this.ribbon = document.createElement('div')
    this.ribbon.className = 'book-ribbon'
    this.ribbon.hidden = true
    host.append(this.ribbon)
    this.note = document.createElement('div')
    this.note.className = 'book-note'
    this.note.hidden = true
    host.append(this.note)
    this.view = null
    this.item = null
    this.marks = []
    this.own = {}
    this.loc = null
    this.searchRun = 0
    this.wheelTurns = new WheelTurns()
    this.fonts = null
    this.columns = 1
    // the sections in the view, and whether the book's own styles are on in them
    this.docs = new Set()
    this.styled = null
    // the page width is a share of the view's
    this.ro = new ResizeObserver(() => this.view && this.layout())
    this.ro.observe(host)
    host.addEventListener('wheel', (e) => this.wheel(e), { passive: false })
    // a press beside an open note only closes that
    this.pressed = (e) => (this.free = this.note.hidden && forSides(e))
    this.el.addEventListener('pointerdown', this.pressed)
    // the room around the text, outside the book's frames, turns pages too
    this.el.addEventListener('click', (e) => e.button === 0 && this.edgeClick(e.clientX - host.getBoundingClientRect().left))
    this.onDocDown = (e) => !this.note.hidden && !this.note.contains(e.target) && this.closeNote()
    document.addEventListener('pointerdown', this.onDocDown)
  }

  destroy() {
    this.close()
    this.ro?.disconnect()
    document.removeEventListener('pointerdown', this.onDocDown)
  }

  get shown() {
    return !!this.item
  }

  get sideable() {
    return true
  }

  firstTab() {
    return 'contents'
  }

  pageMenu() {
    return this.placesMenu()
  }

  view_() {
    const s = this.shell.settings()
    return { flow: s.bookFlow, columns: s.bookColumns, cover: s.cover, ...this.shell.remembered('book'), ...this.own }
  }

  /** Opens a book at its kept place; `opened` is its file as bookfile.js opened it. */
  async open(item, kept, it, { file, book }) {
    const token = (this.token = {})
    this.item = item
    this.own = kept.view || {}
    this.ownWas = { ...this.own }
    this.marks = (Array.isArray(kept.bookmarks) ? kept.bookmarks : []).filter((b) => b && typeof b.cfi === 'string' && vendor.CFI.isCFI.test(b.cfi)).sort((a, b) => vendor.CFI.compare(a.cfi, b.cfi))
    this.loc = null
    this.first = null
    this.moved = false
    const isReading = this.shell.readState.isReading()
    this.keptPlace = isReading && kept.cfi && vendor.CFI.isCFI.test(kept.cfi) ? { cfi: kept.cfi, fraction: kept.fraction, ...(kept.chapter ? { chapter: kept.chapter } : {}) } : null
    this.record = new ReadingRecord(kept)
    this.el.hidden = false
    this.file = file
    if (!this.fonts) this.curio.app.fonts().then((f) => (this.fonts = f), () => (this.fonts = []))
    const { FootnoteHandler } = await loadVendor('foliate-js/footnotes.js')
    if (token !== this.token) return book.destroy?.()
    this.notes(FootnoteHandler)
    this.book = book
    this.toc = flatten(book.toc)
    // each section's chapter, for search results: the first contents entry in it, or the one before
    this.sectionLabels = []
    for (const entry of this.toc) {
      const i = book.resolveHref?.(entry.key)?.index
      if (Number.isInteger(i) && this.sectionLabels[i] == null) this.sectionLabels[i] = entry.label
    }
    for (let i = 1; i < book.sections.length; i++) this.sectionLabels[i] ??= this.sectionLabels[i - 1]
    this.shell.side.load(this.toc.map(({ key, label, depth }) => ({ key, label, depth })), this.labelled())
    await this.show(this.keptPlace?.cfi)
    if (token !== this.token) return
    this.shell.say('')
  }

  /** The book in the view for how it is read now, turned or scrolled, at a place; the two take the same book and the same CFI, so the place holds from one to the other. */
  async show(cfi) {
    const token = this.token
    this.stopSearch()
    if (!this.moved) this.first = null
    this.view?.close()
    this.view?.remove()
    this.scrolled = this.view_().flow === 'scrolled'
    this.docs.clear()
    const view = this.scrolled ? new FlowView() : document.createElement('foliate-view')
    this.el.replaceChildren(view.node ?? view)
    bookFingers(view.node ?? view, this.scrolled ? {} : TURNED)
    this.view = view
    view.addEventListener('relocate', (e) => view === this.view && this.relocated(e.detail))
    view.addEventListener('load', (e) => view === this.view && this.loaded(e.detail))
    view.addEventListener('external-link', (e) => {
      e.preventDefault()
      this.externalLink(e.detail.href)
    })
    view.addEventListener('link', (e) => this.link(e))
    await view.open(this.book)
    if (token !== this.token || view !== this.view) return
    this.layout()
    this.style()
    // a book opened for the first time starts at its cover, not where its text starts
    if (cfi && vendor.CFI.isCFI.test(cfi)) await view.init({ lastLocation: cfi })
    else {
      view.history.pushState(0)
      await view.goTo(0)
    }
    if (token !== this.token || view !== this.view) return
    view.focus()
  }

  close() {
    this.token = {}
    this.save(true)
    this.closeNote()
    this.stopSearch()
    this.view?.close()
    this.view?.remove()
    this.view = null
    this.book?.destroy?.()
    this.book = null
    this.item = null
    this.file = null
    this.el.hidden = true
    this.ribbon.hidden = true
    this.el.replaceChildren()
  }

  /** Paginated or scrolled, one column or up to two, the margins and line length from the settings. */
  layout() {
    const r = this.view?.renderer
    if (!r) return
    const v = this.view_()
    const s = this.shell.settings()
    const scrolled = v.flow === 'scrolled'
    r.setAttribute('flow', scrolled ? 'scrolled' : 'paginated')
    // the text takes a share of the view's width; explicit Double always uses two columns where the view fits them
    const hostW = Math.max(1, this.host.clientWidth)
    const narrow = hostW < NARROW_PX
    const share = narrow ? 1 : Math.min(100, Math.max(20, s.bookPageWidth || 100)) / 100
    const margin = Math.round(Math.max(0, Number(s.bookMargin) || 0) * (narrow ? NARROW_MARGIN : 1))
    const width = hostW * share
    const columns = !scrolled && (v.columns === 'two' ? hostW >= 480 : v.columns !== 'one' && width >= TWO_COLUMNS_PX) ? 2 : 1
    const changed = columns !== this.columns
    this.columns = columns
    const avail = Math.max(120, hostW - 2 * margin)
    const textW = Math.max(120, Math.floor(avail * share))
    const vertical = !!r.shadowRoot?.querySelector('.vertical')
    const spread = columns > 1 && !vertical
    const gapPx = spread ? Math.max(16, Math.min(Math.floor(textW * 0.35), Math.round(textW * Math.max(GAPS[0], s.bookGap) / 100))) : 0
    // a page keeps its width whatever the gap, the spread widening around it, until the spread reaches the margins
    const pageW = spread ? Math.floor(Math.min(textW, avail - gapPx) / 2) : 0
    // the paginator pads each page with half the gap on both sides, so its container holds the pages and two gaps; the outer halves overhang the host when they don't fit
    const overhang = spread ? Math.max(0, Math.ceil((2 * pageW + 2 * gapPx - hostW) / 2)) : 0
    const viewEl = this.view.node ?? this.view
    viewEl.style.left = overhang ? `${-overhang}px` : ''
    viewEl.style.right = overhang ? `${-overhang}px` : ''
    viewEl.style.width = overhang ? 'auto' : ''
    r.setAttribute('max-column-count', String(columns))
    if (columns > 1 && v.cover) r.setAttribute('separate-covers', '')
    else r.removeAttribute('separate-covers')
    for (const side of ['top', 'bottom']) r.setAttribute(`margin-${side}`, `${margin}px`)
    if (spread) {
      r.setAttribute('gap', '0%')
      r.setAttribute('column-gap', `${gapPx}px`)
      for (const side of ['left', 'right']) r.setAttribute(`margin-${side}`, '0px')
      // the container is two of these plus one gap, and each page gives up a whole gap to its padding
      r.setAttribute('max-inline-size', `${pageW + Math.ceil(gapPx / 2)}px`)
    } else {
      r.removeAttribute('column-gap')
      r.setAttribute('gap', '0%')
      for (const side of ['left', 'right']) r.setAttribute(`margin-${side}`, `${margin}px`)
      r.setAttribute('max-inline-size', `${scrolled ? textW : Math.max(120, textW - margin)}px`)
    }
    if (changed) this.tools()
  }

  /** Single, double or continuous, as the Page panel shows it: until one is chosen, what the view has room for. */
  layoutNow() {
    const v = this.view_()
    if (v.flow === 'scrolled') return 'continuous'
    return v.columns === 'two' || (v.columns !== 'one' && this.columns > 1) ? 'double' : 'single'
  }

  dark() {
    return document.documentElement.style.colorScheme === 'dark'
  }

  colours() {
    const s = this.shell.settings()
    if (s.bookTheme === 'book') return null
    if (THEME_COLOURS[s.bookTheme]) return THEME_COLOURS[s.bookTheme]
    const css = getComputedStyle(document.documentElement)
    const get = (k, d) => css.getPropertyValue(k).trim() || d
    return ['', get('--text', '#ddd'), get('--accent', '#5aa')]
  }

  /** The stylesheet and colours, after a setting or Curio's theme changed. */
  style() {
    const r = this.view?.renderer
    if (!r) return
    const s = this.shell.settings()
    const colours = this.colours()
    const switched = s.bookStyles !== this.styled
    this.styled = s.bookStyles
    if (switched && [...this.docs].filter((doc) => doc.defaultView && this.ownStyles(doc)).length) return this.showAgain()
    r.setStyles?.(bookCss(s, colours, this.dark(), getComputedStyle(document.body).fontFamily), switched)
    if (colours) r.setAttribute('no-background', '')
    else r.removeAttribute('no-background')
    this.el.style.background = colours?.[0] || ''
    this.el.dataset.theme = s.bookTheme
  }

  /** The style sheets a section came with, on or off as set. Answers whether that turned its text upright or on its side, which the view reads only as a section loads. */
  ownStyles(doc) {
    const upright = () => [doc.body, doc.body?.firstElementChild].some((el) => el && doc.defaultView.getComputedStyle(el).writingMode.startsWith('vertical'))
    const was = upright()
    for (const el of doc.querySelectorAll(`[${BOOK_CSS}]`)) {
      if (!el.sheet) continue
      // a sheet that was off by itself, an alternate one, stays off
      if (this.styled && el.getAttribute(BOOK_CSS) === 'off') {
        el.sheet.disabled = false
        el.setAttribute(BOOK_CSS, '')
      } else if (!this.styled && !el.sheet.disabled) {
        el.sheet.disabled = true
        el.setAttribute(BOOK_CSS, 'off')
      }
    }
    return upright() !== was
  }

  settingsChanged() {
    if (!this.view) return
    this.reflow()
    this.style()
    this.tools()
  }

  /** Keys, the pointer, the wheel and turning by the page's sides from inside each section's frame, which the page's own listeners don't hear. */
  loaded({ doc }) {
    for (const d of this.docs) if (!d.defaultView) this.docs.delete(d)
    this.docs.add(doc)
    this.ownStyles(doc)
    // calibre wraps cover images in <svg preserveAspectRatio="none">, which stretches them on wide viewports
    for (const svg of doc.querySelectorAll('svg[preserveAspectRatio="none"]')) {
      if (svg.querySelector('image')) svg.setAttribute('preserveAspectRatio', 'xMidYMid meet')
    }
    // an image-only cover page without alignment sits flush left inside its column on wide viewports
    if (doc.body && !doc.body.textContent.trim() && doc.body.querySelectorAll('img, svg').length === 1) {
      doc.body.style.textAlign = 'center'
      const media = doc.body.querySelector('img, svg')
      media.style.marginLeft = 'auto'
      media.style.marginRight = 'auto'
    }
    doc.addEventListener('keydown', (e) => {
      if (this.key(e) || this.shell.passKey(e)) e.preventDefault()
    })
    bookFingers(doc, this.scrolled ? {} : { ...TURNED, still: () => doc.getSelection()?.isCollapsed !== false })
    const frame = doc.defaultView?.frameElement
    // the page's own listeners (menus placed at the pointer, closed by a press) hear the pointer over the book's frames too
    const pass = (e) => {
      const r = frame?.getBoundingClientRect()
      if (!r) return
      const k = frame.offsetWidth ? r.width / frame.offsetWidth : 1
      const opts = { bubbles: true, clientX: r.left + e.clientX * k, clientY: r.top + e.clientY * k, button: e.button, buttons: e.buttons }
      this.host.dispatchEvent(e.type === 'contextmenu' ? new MouseEvent('contextmenu', opts) : new PointerEvent(e.type, { ...opts, pointerType: e.pointerType }))
      if (e.type === 'pointerdown') window.dispatchEvent(new CustomEvent('curio-frame-down'))
    }
    doc.addEventListener('pointermove', pass, { passive: true })
    doc.addEventListener('pointerdown', this.pressed, { passive: true })
    doc.addEventListener('pointerdown', pass, { passive: true })
    doc.addEventListener('wheel', (e) => this.wheel(e), { passive: false })
    doc.addEventListener('click', (e) => {
      if (e.defaultPrevented || e.button !== 0 || e.target.closest?.('a[href]') || !doc.getSelection()?.isCollapsed) return
      const r = frame?.getBoundingClientRect()
      const k = r && frame.offsetWidth ? r.width / frame.offsetWidth : 1
      this.edgeClick((r?.left ?? 0) + e.clientX * k - this.host.getBoundingClientRect().left)
    })
    doc.addEventListener('contextmenu', (e) => {
      e.preventDefault()
      pass(e)
      const selected = doc.getSelection()?.toString().trim() || ''
      if (selected) return this.placesMenu(selected)
      const href = e.target.closest?.('a[href]')?.getAttribute('href') || ''
      if (/^(https?:|mailto:)/i.test(href)) this.linkMenu(href)
      else this.placesMenu()
    })
  }

  /** A click `x` px from the view's left edge: on either side, paged, it turns the page (Settings › Controls). */
  edgeClick(x) {
    if (!S.ui.sideClicks || !this.free || !this.view || this.view_().flow === 'scrolled') return
    const side = sideOf(x, this.host.clientWidth)
    if (side < 0) this.view.goLeft()
    else if (side) this.view.goRight()
  }

  /** Paged, the wheel turns pages: a notch at a time, more for a longer spin. Scrolled, it scrolls. */
  wheel(e) {
    if (!this.view || e.ctrlKey || e.shiftKey || this.view_().flow === 'scrolled' || !this.shell.settings().wheelTurns) return
    if (!e.deltaY || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return
    e.preventDefault()
    this.wheelTurns.feed(e, (dir) => {
      const r = this.view.renderer
      if (dir > 0 ? r.atEnd : r.atStart) return false
      dir > 0 ? this.view.next() : this.view.prev()
    }, this.host.clientHeight)
  }

  relocated(d) {
    this.loc = d
    const key = d.cfi ?? d.location?.current ?? d.fraction
    if (this.first == null) this.first = key
    if (key !== this.first) this.moved = true
    const s = this.shell
    const r = this.view?.renderer
    const atStart = !!(r?.atStart || (d.fraction ?? 0) <= 0)
    const atEnd = d.location ? d.location.next >= d.location.total : d.fraction >= 0.995
    this.showPlace()
    if (!s.readState.isReading()) return
    const chapter = d.tocItem?.label?.trim() || undefined
    if (d.cfi && (this.moved || !this.keptPlace)) this.keptPlace = { cfi: d.cfi, fraction: d.fraction, ...(chapter ? { chapter } : {}) }
    s.readState.note(this.item.id, { moved: this.moved, atStart, progress: (atEnd ? 1 : d.fraction) * 100, finished: atEnd })
    if (!s.readState.isReading()) this.keptPlace = null
    if (this.moved) this.saveSoon(!this.scrolled || !s.readState.isReading())
  }

  /** Called when the user switches the open book's reading status in the Inspector. */
  onReadingChanged(isReading) {
    if (!this.item) return
    if (!isReading) {
      this.keptPlace = null
      return
    }
    const d = this.loc
    if (!d) return
    const r = this.view?.renderer
    const atStart = !!(r?.atStart || (d.fraction ?? 0) <= 0)
    const atEnd = d.location ? d.location.next >= d.location.total : d.fraction >= 0.995
    const chapter = d.tocItem?.label?.trim() || undefined
    if (d.cfi) this.keptPlace = { cfi: d.cfi, fraction: d.fraction, ...(chapter ? { chapter } : {}) }
    this.moved = true
    this.shell.readState.note(this.item.id, { moved: true, atStart, progress: (atEnd ? 1 : d.fraction) * 100, finished: false })
    this.shell.readState.write(true)
    this.saveSoon(true)
  }

  /** The toolbar and the side strip at the place shown. */
  showPlace() {
    const shown = this.shownMarks()
    this.ribbon.hidden = !shown.size
    this.shell.side.setPlace({ contentsAt: this.toc.findIndex((x) => x.src === this.loc.tocItem), shown, markText: shown.size ? t('reader.marks.remove') : t('reader.marks.add'), pages: [] })
    this.tools()
  }

  /** Its words again, in the language the window changed to. */
  languageChanged() {
    if (!this.view || !this.loc) return
    this.shell.side.setMarks(this.labelled())
    this.showPlace()
  }

  tools() {
    if (!this.view || !this.loc) return
    const v = this.view_()
    const d = this.loc
    const chapter = d.tocItem?.label?.trim()
    const page = d.pageItem?.label ? t('reader.places.pageShort', { page: d.pageItem.label }) : ''
    const tip = [page, chapter].filter(Boolean).join(' · ') || t('reader.tools.position')
    const range = { label: tip, min: 0, max: SLIDER_STEPS, value: Math.round((d.fraction || 0) * SLIDER_STEPS), dir: this.book?.dir === 'rtl' ? 'rtl' : 'ltr' }
    this.shell.setTools({
      labels: [{ id: 'place', text: pct(d.fraction), tip, scrub: { id: 'place', ...range } }, ...(chapter ? [{ id: 'chapter', text: chapter }] : [])],
      slider: { id: 'placeSlider', ...range },
      buttons: [
        { id: 'layout', label: t('reader.tools.page'), icon: 'layout', panel: this.layoutPanel() },
        { id: 'look', label: t('reader.tools.text'), icon: 'typography', panel: this.lookPanel() },
      ],
      keys: ['side', 'bookmark', 'markBack', 'markAhead', 'chapterBack', 'chapterAhead', 'search', 'double', 'continuous', 'theme'],
    })
  }

  zoomControl() {
    // a phone's toolbar has no room for it, and the Text panel has the size too
    if (!this.view || S.phone) return null
    const size = this.shell.settings().bookSize
    return {
      owner: 'reader',
      zoom: {
        value: () => size,
        min: SIZE_MIN,
        max: SIZE_MAX,
        steps: BOOK_ZOOM_STEPS,
        set: (p) => this.textSize(p),
        reset: () => this.textSize(100),
      },
      fit: null,
    }
  }

  /** The Text panel. */
  lookPanel() {
    const s = this.shell.settings()
    const fonts = [{ value: BOOK_FONT, label: t('reader.text.default') }, { value: APP_FONT, label: 'Curio' }, ...GENERIC_FONTS.map((value) => ({ value, label: t(`reader.fonts.${value}`) })), ...(this.fonts || []).map((f) => ({ value: f, label: f }))]
    if (s.bookFont && !fonts.some((f) => f.value === s.bookFont)) fonts.push({ value: s.bookFont, label: s.bookFont })
    return [
      themeSwatches(s),
      { type: 'select', id: 'bookFont', label: t('reader.text.font'), value: s.bookFont || BOOK_FONT, options: fonts },
      { type: 'slider', id: 'bookSize', label: t('reader.text.size'), min: SIZE_MIN, max: SIZE_MAX, step: 5, unit: '%', value: s.bookSize },
      { type: 'slider', id: 'bookLineHeight', label: t('reader.text.lineHeight'), min: 1, max: 2.4, step: 0.05, value: s.bookLineHeight },
      { type: 'separator' },
      { type: 'choice', id: 'bookAlign', label: t('reader.text.alignment'), value: s.bookAlign, options: [{ value: 'justify', label: t('reader.text.default'), icon: 'book' }, { value: 'start', label: t('reader.text.left'), icon: 'align-left' }, { value: 'force', label: t('reader.text.justify'), icon: 'align-justified' }] },
      { type: 'choice', id: 'bookIndent', label: t('reader.text.indent'), value: s.bookIndent, options: [{ value: 'book', label: t('reader.text.default') }, { value: 'indent', label: t('reader.text.on') }, { value: 'none', label: t('reader.text.off') }] },
      { type: 'choice', id: 'bookParagraph', label: t('reader.text.paragraph'), value: String(s.bookParagraph), options: [{ value: 'book', label: t('reader.text.default') }, { value: '0', label: t('reader.text.none') }, { value: '0.5', label: '½' }, { value: '1', label: '1' }, { value: '1.5', label: '1½' }] },
      { type: 'toggle', id: 'bookHyphenate', label: t('reader.text.hyphenation'), value: s.bookHyphenate },
      { type: 'toggle', id: 'bookStyles', label: t('reader.text.bookStyles'), value: s.bookStyles },
    ]
  }

  /** The Page panel: single, double or continuous, the page's width, margins and gap, the wheel. */
  layoutPanel() {
    const s = this.shell.settings()
    const v = this.view_()
    const layout = this.layoutNow()
    return [
      { type: 'choice', id: 'pageLayout', label: t('reader.tools.layout'), value: layout, options: layoutOptions() },
      { type: 'separator' },
      ...(this.host.clientWidth < NARROW_PX ? [] : [{ type: 'slider', id: 'bookPageWidth', label: t('reader.tools.pageWidth'), min: 30, max: 100, step: 5, unit: '%', value: s.bookPageWidth }]),
      stepChoice('bookMargin', t('reader.tools.margins'), MARGINS, s.bookMargin),
      ...(layout === 'double' ? [stepChoice('bookGap', t('reader.tools.columnGap'), GAPS, s.bookGap), { type: 'toggle', id: 'cover', label: t('reader.tools.separateCovers'), value: !!v.cover }] : []),
      ...(layout === 'continuous' ? [] : [{ type: 'separator' }, { type: 'toggle', id: 'wheelTurns', label: t('reader.tools.wheel'), value: !!s.wheelTurns }]),
    ]
  }

  /** A toolbar button, or a value set in the toolbar; answers whether it was the book's. */
  tool(id, menu, value) {
    if (menu && id === 'bookmark') return this.placesMenu(), true
    const v = this.view_()
    if (value !== undefined) {
      if (id === 'place' || id === 'placeSlider') this.view.goToFraction(value / SLIDER_STEPS)
      else if (id === 'pageLayout') this.choose(value === 'continuous' ? { flow: 'scrolled' } : { flow: 'paginated', columns: value === 'double' ? 'two' : 'one' })
      else if (id === 'cover') this.choose({ cover: !!value })
      else if (id === 'bookMargin' || id === 'bookGap') this.shell.changeSettings({ [id]: Number(value) })
      else if (id === 'bookFont') this.shell.changeSettings({ bookFont: value === BOOK_FONT ? '' : value })
      else if (BOOK_SETTINGS.includes(id)) this.shell.changeSettings({ [id]: value })
      else return false
      return true
    }
    if (id === 'bookmark') this.toggleMark()
    else if (id === 'markBack' || id === 'markAhead') this.jump(id === 'markAhead' ? 1 : -1)
    else if (id === 'chapterBack' || id === 'chapterAhead') this.chapter(id === 'chapterAhead' ? 1 : -1)
    else if (id === 'search') this.shell.find()
    else if (id === 'continuous') this.choose({ flow: v.flow === 'scrolled' ? 'paginated' : 'scrolled' })
    else if (id === 'double') this.choose({ flow: 'paginated', columns: this.layoutNow() === 'double' ? 'one' : 'two' })
    else if (id === 'theme') this.shell.changeSettings({ bookTheme: THEMES[(THEMES.indexOf(this.shell.settings().bookTheme) + 1) % THEMES.length] })
    else return false
    return true
  }

  textSize(size) {
    size = Math.min(SIZE_MAX, Math.max(SIZE_MIN, Math.round(size)))
    this.shell.changeSettings({ bookSize: size })
  }

  /** One of this book's own choices; kept with it. */
  choose(change) {
    Object.assign(this.own, change)
    this.reflow()
    this.tools()
    this.saveSoon(true)
  }

  /** The layout as the choices have it now: set on the view, or the book shown again where turning and scrolling changed places. */
  reflow() {
    if (this.scrolled !== (this.view_().flow === 'scrolled')) this.showAgain()
    else this.layout()
  }

  showAgain() {
    return this.show(this.moved ? this.loc?.cfi : this.keptPlace?.cfi || this.loc?.cfi)
  }

  setOwn(change) {
    Object.assign(this.own, change)
    this.saveSoon(true)
  }

  /** Keys while a book is shown; answers whether it used the key. */
  key(e) {
    if (!this.view || e.altKey || e.metaKey || e.ctrlKey) return false
    if (e.target?.closest?.('input, textarea, select')) return false
    const r = this.view.renderer
    const scrolled = this.view_().flow === 'scrolled'
    const rtl = this.book?.dir === 'rtl'
    switch (e.key) {
      case 'ArrowLeft':
      case 'ArrowRight': {
        const forward = (e.key === 'ArrowRight') !== rtl
        // the reader stays with its book at either end
        if (forward ? r.atEnd : r.atStart) return true
        if (e.key === 'ArrowLeft') this.view.goLeft()
        else this.view.goRight()
        return true
      }
      case 'ArrowDown':
      case 'ArrowUp': {
        const forward = e.key === 'ArrowDown'
        if (forward ? r.atEnd : r.atStart) return true
        if (scrolled) forward ? this.view.next(80) : this.view.prev(80)
        else forward ? this.view.next() : this.view.prev()
        return true
      }
      case ' ':
        e.shiftKey ? this.view.prev() : this.view.next()
        return true
      case 'PageDown':
      case 'PageUp':
        e.key === 'PageDown' ? this.view.next() : this.view.prev()
        return true
      case 'Home':
        this.view.goTo(0)
        return true
      case 'End':
        this.view.goTo(this.book.sections.length - 1)
        return true
      case '=':
      case '+':
        this.textSize(this.shell.settings().bookSize + SIZE_STEP)
        return true
      case '-':
        this.textSize(this.shell.settings().bookSize - SIZE_STEP)
        return true
      case '0':
        this.textSize(100)
        return true
      case 'Escape':
        if (!this.note.hidden) {
          this.closeNote()
          return true
        }
        return this.shell.closeSide()
    }
    return false
  }

  goTo(target) {
    this.view?.goTo(target)
  }

  // bookmarks: a CFI where the page shown starts, the chapter it was in and how far into the book, and an optional name
  range() {
    const cfi = this.loc?.cfi
    if (!cfi) return null
    return [vendor.CFI.collapse(cfi), vendor.CFI.collapse(cfi, true)]
  }

  shownMarks() {
    const r = this.range()
    if (!r) return new Set()
    // a bookmark on an element holds the page whose first line is inside it, as scrolling starts a page within the heading a turned page started at
    const inner = (c) => c.slice(8, -1)
    const start = inner(r[0])
    const holds = (b) => start.startsWith(inner(b)) && '/:['.includes(start[inner(b).length] ?? '')
    return new Set(this.marks.filter((b) => (vendor.CFI.compare(r[0], b.cfi) <= 0 || holds(b.cfi)) && vendor.CFI.compare(b.cfi, r[1]) <= 0).map((b) => b.cfi))
  }

  labelled() {
    const fallback = this.book?.metadata?.title || this.item?.title || this.item?.name?.replace(/\.[^.]+$/, '') || t('reader.untitled')
    return this.marks.map((b) => ({ key: b.cfi, text: b.label || b.chapter || fallback, num: pct(b.fraction), label: b.label }))
  }

  setMarks(next) {
    this.marks = this.record.marks(this.marks, next).sort((a, b) => vendor.CFI.compare(a.cfi, b.cfi))
    this.shell.side.setMarks(this.labelled())
    if (this.loc) this.relocated(this.loc)
    this.saveSoon(true)
  }

  toggleMark() {
    const shown = this.shownMarks()
    if (shown.size) return this.setMarks(this.marks.filter((b) => !shown.has(b.cfi)))
    const r = this.range()
    if (!r) return
    this.setMarks([...this.marks, { cfi: r[0], at: Date.now(), fraction: this.loc.fraction, chapter: this.loc.tocItem?.label?.trim() || '' }])
  }

  removeMark(cfi) {
    this.setMarks(this.marks.filter((b) => b.cfi !== cfi))
  }

  renameMark(cfi, label) {
    this.setMarks(this.marks.map((b) => (b.cfi === cfi ? { ...b, label: label || undefined } : b)))
  }

  jump(dir) {
    const r = this.range()
    if (!r) return
    const b = dir > 0 ? this.marks.find((m) => vendor.CFI.compare(m.cfi, r[1]) > 0) : [...this.marks].reverse().find((m) => vendor.CFI.compare(m.cfi, r[0]) < 0)
    if (b) this.view.goTo(b.cfi)
    else this.curio.ui.notify({ text: !this.marks.length ? noMarks(this.shell, t) : dir > 0 ? t('reader.marks.noneAfter') : t('reader.marks.noneBefore') })
  }

  /** The contents entry after the one the page shown is in, or before it. */
  chapter(dir) {
    if (!this.toc.length) return this.curio.ui.notify({ text: t('reader.nav.noContents') })
    const at = this.toc.findIndex((x) => x.src === this.loc?.tocItem)
    const to = this.toc[at < 0 ? (dir > 0 ? 0 : -1) : at + dir]
    if (to) this.view.goTo(to.key)
    else this.curio.ui.notify({ text: dir > 0 ? t('reader.nav.noNext') : t('reader.nav.noPrevious') })
  }

  /** The page's context menu: selection actions (when text is selected), bookmark toggle, contents/search popovers, and bookmarks/contents submenus. */
  async placesMenu(selected = '') {
    const has = this.shownMarks().size > 0
    const items = []
    if (selected) {
      items.push(
        { id: 'copy', label: t('reader.selection.copy'), icon: 'copy' },
        { id: 'find', label: t('reader.selection.find', { text: selected.length > 30 ? `${selected.slice(0, 29)}…` : selected }), icon: 'search' },
        { separator: true },
      )
    }
    items.push(
      { id: 'toggle', label: has ? t('reader.marks.remove') : t('reader.marks.add'), icon: has ? 'bookmark-off' : 'bookmark-plus' },
      { id: 'search', label: t('reader.side.search'), icon: 'search' },
    )
    if (this.history()) items.push({ id: 'back', label: t('reader.nav.back'), icon: 'arrow-back-up' })
    if (this.marks.length || this.toc.length) items.push({ separator: true })
    if (this.marks.length) items.push({ label: t('reader.side.bookmarks'), icon: 'bookmark', items: this.labelled().slice(0, MENU_MARKS).map((b) => ({ id: `go:${b.key}`, label: b.text })) })
    if (this.toc.length) items.push({ label: t('reader.side.contents'), icon: 'list', items: this.toc.slice(0, MENU_PLACES).map((c) => ({ id: `go:${c.key}`, label: `${'  '.repeat(c.depth)}${c.label}` })) })
    const { id } = await this.curio.ui.menu({ items }).catch(() => ({ id: null }))
    if (id === 'copy') await this.curio.clipboard.writeText({ text: selected }).catch(() => {})
    else if (id === 'find') this.shell.find(selected.slice(0, 200))
    else if (id === 'toggle') this.toggleMark()
    else if (id === 'search') this.shell.find()
    else if (id === 'back') this.view.history.back()
    else if (id?.startsWith('go:')) this.view.goTo(id.slice(3))
  }

  history() {
    return this.view?.history?.canGoBack
  }

  // search: results by chapter, highlighted in the pages, cleared when the search is
  async *search(query) {
    if (!this.view) return
    for await (const r of this.view.search({ query })) {
      if (r === 'done') return
      if (r.progress != null) yield { progress: r.progress }
      else if (r.subitems) yield { label: r.label || this.sectionLabels[r.index] || '', items: r.subitems.map((s) => ({ key: s.cfi, excerpt: s.excerpt })) }
    }
  }

  stopSearch() {
    this.view?.clearSearch()
  }

  /** A link to a note opens it over the page; any other link is followed, and Back in the page's menu returns. */
  link(e) {
    // the view follows the link unless told otherwise at once, so the handler is there before any link is clicked
    if (!this.book) return
    const asked = (this.noteAsked = {})
    this.footnotes?.handle(this.book, e)?.catch(() => this.noteAsked === asked && this.view?.goTo(e.detail.href))
  }

  notes(FootnoteHandler) {
    if (!this.footnotes) {
      this.footnotes = new FootnoteHandler()
      this.footnotes.addEventListener('before-render', (ev) => {
        // another book was opened while the note was read
        if (ev.detail.view.book !== this.book) return ev.detail.view.close()
        // the note's view lays out only once it is in the page; it shows when its note is found
        this.mountNote(ev.detail.view)
        // capturing, so a note is styled before the handler shows it
        ev.detail.view.addEventListener('load', (e) => this.ownStyles(e.detail.doc), true)
        const r = ev.detail.view.renderer
        r.setAttribute('flow', 'scrolled')
        r.setAttribute('no-continuous-scroll', '')
        r.setAttribute('margin-top', '0px')
        r.setAttribute('margin-bottom', '0px')
        r.setAttribute('margin-left', '0px')
        r.setAttribute('margin-right', '0px')
        r.setAttribute('gap', '0%')
        r.setAttribute('no-background', '')
        r.setStyles?.(bookCss(this.shell.settings(), this.colours() || THEME_COLOURS.light, this.dark(), getComputedStyle(document.body).fontFamily))
      })
      this.footnotes.addEventListener('render', (ev) => ev.detail.view === this.noteView && this.showNote(ev.detail))
    }
  }

  mountNote(view) {
    this.noteView?.close()
    this.noteView = view
    const box = document.createElement('div')
    box.className = 'body'
    box.append(view)
    this.note.replaceChildren(box)
    this.note.style.background = this.colours()?.[0] || ''
    this.note.style.visibility = 'hidden'
    this.note.hidden = false
  }

  showNote({ href, target }) {
    this.note.querySelector('.bar')?.remove()
    this.note.style.visibility = ''
    if (apart(target)) return
    const go = document.createElement('button')
    go.className = 'btn'
    go.textContent = t('reader.links.goToNote')
    go.addEventListener('click', () => {
      this.closeNote()
      this.view?.goTo(href)
    })
    const bar = document.createElement('div')
    bar.className = 'bar'
    bar.append(go)
    this.note.append(bar)
  }

  /** The note's view holds on to its part of the book until it is closed. */
  closeNote() {
    this.noteAsked = null
    this.noteView?.close()
    this.noteView = null
    this.note.hidden = true
    this.note.replaceChildren()
  }

  /** A link out of the book opens in the browser, once Curio has shown where it goes. */
  externalLink(href) {
    this.curio.app.openUrl({ url: href }).catch((e) => this.curio.ui.notify({ text: t('reader.links.cantOpen', { error: e.message || e }), severity: 'error' }))
  }

  async linkMenu(href) {
    const short = href.length > 60 ? `${href.slice(0, 59)}…` : href
    const { id } = await this.curio.ui.menu({ items: [{ id: 'open', label: t('reader.links.open'), icon: 'external-link' }, { id: 'copy', label: t('reader.links.copy', { link: short }), icon: 'copy' }] }).catch(() => ({ id: null }))
    if (id === 'open') this.externalLink(href)
    else if (id === 'copy') await this.curio.clipboard.writeText({ text: href }).then(() => this.curio.ui.notify({ text: t('reader.links.copied') }), () => {})
  }

  saveSoon(now = false) {
    const changed = this.item && rememberedChanges(this.own, this.ownWas)
    this.ownWas = { ...this.own }
    if (changed) this.shell.remember('book', changed)
    clearTimeout(this.saving)
    if (now) this.save()
    else this.saving = setTimeout(() => this.save(), SAVE_MS)
  }

  save(leaving = false) {
    if (leaving) this.view?.flush?.()
    clearTimeout(this.saving)
    if (!this.item) return
    const place = this.shell.readState.isReading() && this.keptPlace ? this.keptPlace : null
    const value = this.record.value({ place, read: this.moved, view: this.own, bookmarks: this.marks })
    return Promise.all([value && this.shell.saved(this.item.id, value), this.shell.readState.write(true)])
  }

  /** Title and authors, for the page's title. */
  get title() {
    return lang(this.book?.metadata?.title)
  }
}
