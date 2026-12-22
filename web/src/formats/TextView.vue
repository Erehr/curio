<script setup>
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from 'vue'
import { call, errorText } from '../platform/ipc.js'
import { toast } from '../app/notify.js'
import { originalUrl, textUrl } from '../platform/fileUrls.js'
import { renderMarkdown } from './markdown.js'
import { renderedAs } from './index.js'
import { parseJson, printJson } from './jsonTree.js'
import { pageFromHtml, pageFromMhtml } from './webPage.js'
import { setTextPane, textModeFor, textView } from '../viewer/viewerControls.js'
import { clearViewerSearch, refreshViewerSearch, setViewerSearch } from '../viewer/viewerSearch.js'
import { t } from '../shared/i18n.js'
import { TEXT_FIND_MAX, clearTextMarks, findTextMatches, markTextMatches, scrollToMatch } from './textSearch.js'
import TextViewJson from './TextViewJson.vue'

// Text files as a page down the middle of the viewer, in the colours of their language. Markdown, web pages and JSON also rendered (a page, a tree), as written, or side by side.
const props = defineProps({ item: Object, compact: Boolean })
const failed = ref(null)
const SMALL_PREVIEW = 3000
// larger files are shown without colours: colouring them would hold up the window
const MAX_COLORED = 500000
// what was read last, with the type it was read as: another file's text comes a moment after the item
const read = shallowRef({ id: null, ver: 0, ext: props.item?.ext || '', text: '' })
const text = computed(() => read.value.text)
const ext = computed(() => read.value.ext)
const tv = textView
const rendered = computed(() => renderedAs(ext.value))
const tree = computed(() => (rendered.value === 'json' ? parseJson(text.value) : null))
// a JSON file that doesn't read as JSON shows as written
const mode = computed(() => (props.compact || (rendered.value === 'json' && !tree.value) ? 'source' : textModeFor(rendered.value)))
const sourceEl = ref()
const renderedEl = ref()

let asked = 0
watch(() => [props.item?.id, props.item?.thumb_ver, props.item?.ext], async ([id, ver, type], old) => {
  const mine = ++asked
  failed.value = null
  try {
    const res = await fetch(textUrl(props.item.id))
    const t = await res.text()
    if (!res.ok) throw new Error(t || String(res.status))
    if (mine !== asked) return
    read.value = { id, ver, ext: type || '', text: t }
    // another file starts at its top; the same file read again stays where it was
    if (id !== old?.[0]) nextTick(() => [sourceEl.value, renderedEl.value].forEach((el) => el && (el.scrollTop = 0)))
  } catch (e) {
    if (mine === asked) failed.value = errorText(e)
  }
}, { immediate: true })

const pretty = computed(() => (ext.value === 'json' && tree.value ? printJson(tree.value) : text.value))
const markdown = computed(() => (rendered.value === 'markdown' && mode.value !== 'source' ? renderMarkdown(text.value) : ''))

// a saved page (MHTML) is read whole, past the text's limit, for the pictures it holds
const page = shallowRef('')
let pageAsked = 0
watch(() => [rendered.value === 'web' && mode.value !== 'source', read.value], async ([show, { id, ver }]) => {
  const mine = ++pageAsked
  if (!show || id == null) return (page.value = '')
  if (ext.value !== 'mhtml' && ext.value !== 'mht') return (page.value = pageFromHtml(text.value))
  try {
    const res = await fetch(originalUrl(id, ver))
    if (!res.ok) throw new Error((await res.text()) || String(res.status))
    const built = pageFromMhtml(await res.arrayBuffer())
    if (mine === pageAsked) page.value = built ?? ''
  } catch (e) {
    if (mine === pageAsked) failed.value = errorText(e)
  }
}, { immediate: true })

const showLines = computed(() => !props.compact && tv.value.lines)
const webOnly = computed(() => rendered.value === 'web' && mode.value === 'rendered')
const searchPrimary = computed(() => (mode.value === 'source' || rendered.value === 'web' ? sourceEl.value : renderedEl.value))
const searchExtra = computed(() => (mode.value === 'split' && rendered.value !== 'web' ? sourceEl.value : null))
let lastHits = []
let lastExtra = []
function selectedWord() {
  const sel = window.getSelection()
  if (!sel || sel.isCollapsed || !sel.anchorNode?.parentElement?.closest?.('.text-view')) return ''
  const s = sel.toString().trim()
  return s && s.length <= 120 && !/[\r\n]/.test(s) ? s : ''
}
function registerSearch() {
  if (props.compact) return
  if (failed.value) return clearViewerSearch('text')
  setViewerSearch({
    owner: 'text',
    itemKey: `text:${props.item?.id ?? ''}`,
    live: true,
    placeholder: () => t('formats.textSearch.placeholder'),
    hint: () => (webOnly.value ? t('formats.textSearch.webHint') : ''),
    selectedText: selectedWord,
    search(q) {
      const primary = searchPrimary.value
      if (!primary || webOnly.value) return { hits: [], more: false }
      const root = primary.querySelector('.page') || primary
      const found = findTextMatches(root, q, TEXT_FIND_MAX)
      lastHits = found.hits
      if (searchExtra.value && searchExtra.value !== primary) {
        const extraRoot = searchExtra.value.querySelector('.page') || searchExtra.value
        lastExtra = findTextMatches(extraRoot, q, TEXT_FIND_MAX).hits.map((h) => h.range)
      } else {
        lastExtra = []
      }
      if (!found.hits.length) clearTextMarks()
      return found
    },
    go(hit, { scroll = true } = {}) {
      const all = [...lastHits.map((h) => h.range), ...lastExtra]
      markTextMatches(all, hit?.range || null)
      if (scroll && hit?.range && searchPrimary.value) scrollToMatch(searchPrimary.value, hit.range)
    },
    stop() {
      lastHits = []
      lastExtra = []
      clearTextMarks()
    },
  })
}
const refreshSearchSoon = () => !props.compact && nextTick(refreshViewerSearch)
// coloured lines, once the highlighter has loaded; until then and without colours, the plain text
const colored = shallowRef(null)
let colorAsked = 0
watch(() => [!props.compact && tv.value.colors !== false && mode.value !== 'rendered', pretty.value, ext.value], async ([on, t, e]) => {
  const mine = ++colorAsked
  if (!on || t.length > MAX_COLORED) return (colored.value = null)
  const { highlightLines } = await import('./codeHighlight.js')
  if (mine === colorAsked) colored.value = highlightLines(t, e)
}, { immediate: true })
const esc = (s) => s.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c])
// a last line break ends the last line rather than starting another
const plainLines = computed(() => (showLines.value && !colored.value ? pretty.value.replace(/\r?\n$/, '').split(/\r?\n/).map(esc) : []))
const lineList = computed(() => {
  const l = colored.value || plainLines.value
  return l.length > 1 && l[l.length - 1] === '' ? l.slice(0, -1) : l
})
const lineHtml = computed(() => (showLines.value ? lineList.value.map((l) => `<div>${l}</div>`).join('') : ''))
const coloredHtml = computed(() => (colored.value && !showLines.value ? colored.value.join('\n') : ''))
watch(() => [props.compact, props.item?.id, failed.value], registerSearch, { immediate: true })
watch([pretty, markdown, lineHtml, coloredHtml, tree, mode, webOnly], refreshSearchSoon)
onBeforeUnmount(() => !props.compact && clearViewerSearch('text'))

// the keys that scroll text scroll the pane being read
watch([sourceEl, renderedEl], ([s, r]) => !props.compact && setTextPane(r || s), { immediate: true })
onBeforeUnmount(() => !props.compact && setTextPane(null))

// a larger or smaller size, another view or other wrapping keeps the same part of the text in sight
const share = (el) => (el && el.scrollHeight > el.clientHeight ? el.scrollTop / (el.scrollHeight - el.clientHeight) : 0)
const toShare = (el, s) => el && (el.scrollTop = s * (el.scrollHeight - el.clientHeight))
watch(() => [tv.value.zoom, mode.value, tv.value.wrap, tv.value.lines], () => {
  const s = share(renderedEl.value || sourceEl.value)
  nextTick(() => {
    toShare(sourceEl.value, s)
    toShare(renderedEl.value, s)
  })
}, { flush: 'pre' })

// side by side, the pane being scrolled leads and the other follows, until it has been still for a moment
const LEAD_MS = 120
let leader = null
let leadTimer = null
function follow(from, to) {
  if (mode.value !== 'split' || !from || !to || (leader && leader !== from)) return
  leader = from
  clearTimeout(leadTimer)
  leadTimer = setTimeout(() => (leader = null), LEAD_MS)
  toShare(to, share(from))
}
onBeforeUnmount(() => clearTimeout(leadTimer))

function clickRendered(e) {
  const a = e.target.closest?.('a')
  if (!a) return
  e.preventDefault()
  const href = a.getAttribute('href') || ''
  if (href.startsWith('#')) {
    let target
    try {
      target = decodeURIComponent(href.slice(1))
    } catch {
      return
    }
    renderedEl.value?.querySelector(`[data-anchor="${CSS.escape(target)}"]`)?.scrollIntoView({ block: 'start' })
  } else if (/^https?:\/\//i.test(href)) call('open_url', { url: href }).catch((err) => toast(errorText(err), 'error'))
}
</script>

<template>
  <div class="text-view" :class="{ compact, 'fills-stage': !compact }" :style="{ '--tz': tv.zoom }">
    <div v-if="failed" class="faint failed">{{ failed }}</div>
    <pre v-else-if="compact" class="small">{{ pretty.slice(0, SMALL_PREVIEW) }}</pre>
    <template v-else>
      <div v-if="mode !== 'rendered'" ref="sourceEl" class="pane" @scroll="follow(sourceEl, renderedEl)">
        <div v-if="showLines" class="page mono lines" :class="{ wrap: tv.wrap }" :style="{ '--digits': String(lineList.length).length }" v-html="lineHtml" />
        <pre v-else-if="colored" class="page mono" :class="{ wrap: tv.wrap }" v-html="coloredHtml" />
        <pre v-else class="page mono" :class="{ wrap: tv.wrap }">{{ pretty }}</pre>
      </div>
      <div v-if="mode !== 'source'" ref="renderedEl" class="pane" :class="{ web: rendered === 'web' }" @scroll="follow(renderedEl, sourceEl)">
        <iframe v-if="rendered === 'web'" class="web-page" sandbox="" referrerpolicy="no-referrer" :srcdoc="page" />
        <div v-else-if="rendered === 'json'" class="page mono json" :class="{ wrap: tv.wrap }" @click="refreshSearchSoon"><TextViewJson :key="tree" :tree="tree" /></div>
        <article v-else class="page md" v-html="markdown" @click="clickRendered" @auxclick.middle="clickRendered" />
      </div>
    </template>
  </div>
</template>

<style scoped>
/* the viewer's own background shows through, as behind pictures */
.text-view { position: absolute; inset: 0; display: flex; user-select: text; cursor: auto; }
.pane { flex: 1; min-width: 0; overflow: auto; }
.pane + .pane { border-left: 1px solid var(--border); }
.page { box-sizing: border-box; max-width: calc(60.14rem * var(--tz)); margin: 0 auto; padding: calc(2.24rem * var(--g)) calc(2.8rem * var(--g)) calc(5.03rem * var(--g)); color: var(--text); font-size: calc(0.98rem * var(--tz)); line-height: 1.6; }
.mono { font-family: var(--mono-font); font-size: calc(0.91rem * var(--tz)); line-height: 1.55; tab-size: 4; white-space: pre; }
.mono.wrap { white-space: pre-wrap; overflow-wrap: anywhere; }
/* unwrapped, long lines run on to the right and the pane scrolls sideways */
.mono:not(.wrap) { max-width: none; width: max-content; min-width: min(100%, calc(60.14rem * var(--tz))); }
.lines { counter-reset: line; }
.lines :deep(div) { position: relative; min-height: 1.55em; padding-left: calc(var(--digits) * 1ch + 2ch); }
.lines :deep(div)::before { counter-increment: line; content: counter(line); position: absolute; left: 0; width: calc(var(--digits) * 1ch); text-align: right; color: var(--text-faint); }
.failed { margin: auto; }

/* a web page on the white it was made for, at the text's size */
.pane.web { overflow: hidden; }
.web-page { display: block; width: calc(100% / var(--tz)); height: calc(100% / var(--tz)); zoom: var(--tz); border: 0; background: #fff; }

/* the language's parts in the theme's colours: its notice colours keep their hues from theme to theme, where the accent may be any */
.mono :deep(:is(.hljs-keyword, .hljs-selector-tag, .hljs-doctag, .hljs-variable.language_, .hljs-meta .hljs-keyword)) { color: color-mix(in oklab, var(--danger) 50%, var(--info)); }
.mono :deep(:is(.hljs-string, .hljs-regexp, .hljs-char, .hljs-addition, .hljs-meta .hljs-string, .hljs-template-tag)) { color: var(--success); }
.mono :deep(:is(.hljs-number, .hljs-literal, .hljs-symbol, .hljs-bullet, .hljs-variable.constant_)) { color: var(--warning); }
.mono :deep(:is(.hljs-title.function_, .hljs-section)) { color: var(--info); }
.mono :deep(:is(.hljs-title.class_, .hljs-type, .hljs-built_in, .hljs-selector-class, .hljs-selector-id)) { color: color-mix(in srgb, var(--info) 55%, var(--success)); }
.mono :deep(:is(.hljs-attr, .hljs-attribute, .hljs-property, .hljs-variable, .hljs-template-variable, .hljs-params, .hljs-selector-attr, .hljs-selector-pseudo)) { color: color-mix(in srgb, var(--info) 55%, var(--text)); }
.mono :deep(:is(.hljs-name, .hljs-deletion)) { color: var(--danger); }
.mono :deep(:is(.hljs-comment, .hljs-quote)) { color: var(--text-faint); font-style: italic; }
.mono :deep(:is(.hljs-meta, .hljs-punctuation, .hljs-operator, .hljs-tag)) { color: var(--text-muted); }
.mono :deep(.hljs-emphasis) { font-style: italic; }
.mono :deep(.hljs-strong) { font-weight: 600; }
.mono :deep(.hljs-link) { color: var(--info); text-decoration: underline; }

/* JSON's tree: members under a guide line, the toggles in the gutter before them */
.json { white-space: normal; }
.json :deep(.json-row) { position: relative; white-space: pre; }
.json.wrap :deep(.json-row) { white-space: pre-wrap; overflow-wrap: anywhere; }
.json :deep(.json-members) { margin-left: 0.5ch; padding-left: 1.5ch; border-left: 1px solid var(--border); }
.json :deep(.json-toggle) { position: absolute; left: -2ch; top: 0; width: 2ch; height: 1.55em; display: inline-flex; align-items: center; justify-content: center; padding: 0; border: 0; background: none; color: var(--text-faint); cursor: pointer; }
.json :deep(.json-toggle:hover) { color: var(--text); }
.json :deep(:is(.json-bracket, .json-summary)) { cursor: pointer; }
.json :deep(.json-summary) { color: var(--text-faint); }
.json :deep(.json-count) { margin-left: 1ch; color: var(--text-faint); font-family: var(--ui-font); font-size: 0.85em; user-select: none; }
.json :deep(.json-more) { margin: 0.2em 0; }
.json > :deep(.json-tree) { padding-left: 2ch; }

.md { font-family: var(--ui-font); overflow-wrap: break-word; }
.md > :deep(:first-child) { margin-top: 0; }
.md :deep(:is(p, ul, ol, dl, blockquote, pre, table, details)) { margin: 0 0 1em; }
.md :deep(:is(h1, h2, h3, h4, h5, h6)) { margin: 1.5em 0 0.6em; font-weight: 600; line-height: 1.3; }
.md :deep(h1) { font-size: 1.9em; padding-bottom: 0.25em; border-bottom: 1px solid var(--border); }
.md :deep(h2) { font-size: 1.45em; padding-bottom: 0.2em; border-bottom: 1px solid var(--border); }
.md :deep(h3) { font-size: 1.2em; }
.md :deep(h4) { font-size: 1.05em; }
.md :deep(:is(h5, h6)) { font-size: 1em; color: var(--text-muted); }
.md :deep(:is(ul, ol)) { padding-left: 1.6em; }
.md :deep(li + li) { margin-top: 0.25em; }
.md :deep(li > :is(ul, ol)) { margin: 0.25em 0 0; }
.md :deep(li > input[type='checkbox']) { margin: 0 0.45em 0 0; vertical-align: -0.1em; }
.md :deep(a) { color: var(--accent); text-decoration: none; }
.md :deep(a[href]:hover) { text-decoration: underline; }
.md :deep(a:not([href])) { color: inherit; text-decoration: underline dotted; }
.md :deep(:is(code, kbd, samp)) { font-family: var(--mono-font); font-size: 0.88em; }
.md :deep(code) { padding: 0.1em 0.35em; border-radius: calc(4px * var(--r)); background: var(--surface-2); }
.md :deep(pre) { padding: calc(0.84rem * var(--g)) calc(0.98rem * var(--g)); border-radius: calc(6px * var(--r)); background: var(--surface-2); overflow: auto; line-height: 1.45; }
.md :deep(pre code) { padding: 0; background: none; }
.md :deep(kbd) { padding: 0 0.35em; border: 1px solid var(--border); border-radius: calc(4px * var(--r)); }
.md :deep(blockquote) { margin-left: 0; margin-right: 0; padding-left: 1em; border-left: 3px solid var(--border); color: var(--text-muted); }
.md :deep(table) { display: block; max-width: 100%; overflow-x: auto; border-collapse: collapse; }
.md :deep(:is(th, td)) { padding: 0.35em 0.75em; border: 1px solid var(--border); }
.md :deep(th) { background: var(--surface-2); font-weight: 600; }
.md :deep(hr) { margin: 1.75em 0; border: 0; border-top: 1px solid var(--border); }
.md :deep(img) { max-width: 100%; }
.md :deep(mark) { background: color-mix(in srgb, var(--accent) 30%, transparent); color: inherit; }
.md :deep(.md-image) { color: var(--text-faint); font-style: italic; }

.text-view.compact { overflow: hidden; padding: calc(0.7rem * var(--g)) calc(0.84rem * var(--g)); background: var(--surface); border-radius: calc(8px * var(--r)); }
.small { flex: 1; min-width: 0; margin: 0; font-family: var(--mono-font); font-size: 0.68rem; white-space: pre-wrap; word-break: break-word; color: var(--text-muted); }
</style>
<style>
::highlight(curio-text-find) { background-color: color-mix(in srgb, var(--accent) 35%, transparent); color: inherit; }
::highlight(curio-text-find-at) { background-color: color-mix(in srgb, var(--accent) 60%, transparent); color: inherit; }
</style>
