// How each file type is shown. One viewer per family lives next to this file; to show a new format,
// add its extension here and, on the engine side, to src/core/formats/.
import { originalUrl, previewUrl, thumbUrl } from '../platform/fileUrls.js'
import { S, themeShown } from '../app/state.js'
import { toHex } from '../shared/theme.js'

export const VIDEO = ['3gp', 'avi', 'av1', 'f4v', 'flv', 'hevc', 'm4v', 'mkv', 'mov', 'mp4', 'mpeg', 'mpg', 'ogv', 'ogm', 'rm', 'rmvb', 'ts', 'vp8', 'vp9', 'webm', 'wmv', 'mts', 'm2ts']
export const AUDIO = ['mp3', 'wav', 'ogg', 'oga', 'm4a', 'flac', 'aac', 'opus', 'wma', 'aiff', 'aif']
// text documents; every file of the code kind is shown as text too
export const TEXT = ['txt', 'md', 'markdown', 'csv', 'tsv', 'log', 'srt', 'vtt', 'rst', 'adoc', 'tex', 'nfo', 'org']
// what the text viewer can show other than as written, by extension
const RENDERED = { md: 'markdown', markdown: 'markdown', html: 'web', htm: 'web', xhtml: 'web', mhtml: 'web', mht: 'web', json: 'json', jsonc: 'json', geojson: 'json', webmanifest: 'json', ipynb: 'json' }
/** How the text viewer renders a file: `markdown`, `web`, `json`, or null when only as written. */
export const renderedAs = (ext) => RENDERED[ext] || null
/** The views of a text file that renders as `rendered`: rendered, as written, or both side by side (not for a JSON tree); none for one only shown as written. */
export const textModesFor = (rendered) => (!rendered ? [] : rendered === 'json' ? ['rendered', 'source'] : ['rendered', 'source', 'split'])
// the web view draws these itself, so the original file can be shown as it is
export const WEB_IMAGE = ['jpg', 'jpeg', 'jfif', 'jpe', 'png', 'apng', 'gif', 'webp', 'avif', 'svg', 'bmp', 'ico']
// camera RAW files supporting per-request embedded vs decoded preview policy (src/core/formats/image.rs::RAW)
export const RAW_EXT = ['arw', 'cr2', 'cr3', 'crw', 'dng', 'nef', 'nrw', 'orf', 'raf', 'rw2', 'pef', 'srw', 'sr2', 'raw', '3fr', 'erf', 'x3f', 'mrw']
export const isRaw = (item) => !!item && RAW_EXT.includes(String(item.ext).toLowerCase())
// ebooks, PDFs and comics shown by the built-in reader (web/src/reader/ReaderView.vue)
export const READER = ['cbz', 'cb7', 'pdf', 'epub', 'fb2', 'fbz', 'mobi', 'azw3', 'azw', 'prc']
// 3D models shown by the built-in 3D viewer (web/src/models/ModelView.vue)
export const MODELS = ['stl', '3mf', 'ply', 'glb', 'obj', 'gltf', 'fbx', 'dae', '3ds']

export const KIND_ICON = { image: 'photo', video: 'movie', audio: 'music', document: 'file-text', code: 'code', link: 'link', archive: 'file-zip', font: 'typography', model: 'cube', other: 'file' }

// A media element taken out of the page keeps decoding until it is collected; on Linux its sound output then repeats its last buffer.
export function releaseMedia(m) {
  if (!m) return
  m.pause()
  m.removeAttribute('src')
  m.load()
}

// Whether a player gave up on what the file holds, rather than on reaching it.
export const cantDecode = (m) => m?.error?.code === MediaError.MEDIA_ERR_DECODE || m?.error?.code === MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED

// the extensions a plugin's page draws thumbnails of
let pagedExts = new Set()
export const setPagedExts = (exts) => (pagedExts = new Set(exts || []))

export function kindOf(item) {
  if (!item) return 'none'
  const e = item.ext
  if (e === 'url' || e === 'webloc') return 'link'
  // the engine tells TypeScript from video by the file's bytes (.ts, .mts)
  if (TEXT.includes(e) || item.kind === 'code') return 'text'
  if (VIDEO.includes(e)) return 'video'
  if (AUDIO.includes(e)) return 'audio'
  if (READER.includes(e)) return 'reader'
  if (MODELS.includes(e)) return 'model'
  if (item.kind === 'font') return 'font'
  // a picture a plugin's page draws is the thumbnail alone; a larger one would be the system's
  if (item.kind !== 'image' && pagedExts.has(e)) return 'other'
  if (item.kind === 'image' || item.thumb_state === 1) return 'image'
  return 'other'
}

export const isAnimated = (item) => !!item && (item.animated || item.ext === 'gif')
// Small live SVGs render directly as crisp vectors in grids and thumbnails; oversized or offline ones fall back to their cached PNG thumbnail.
const SVG_DIRECT_MAX = 128 * 1024
export const isSvg = (item) => !!item && String(item.ext).toLowerCase() === 'svg'
export const isDirectSvg = (item) => isSvg(item) && item.status === 'Ok' && !item.custom_thumb && (item.size ?? 0) <= SVG_DIRECT_MAX
/** Foreground hex (`rrggbb`) for tinting `currentColor` and uncolored SVG fills against `bg` (`auto`, `dark`, `light`). */
export function svgFgHex(bg = 'auto') {
  void S.themeVer
  if (bg === 'light') return '1c1e21'
  if (bg === 'dark') return 'eceef0'
  const raw = themeShown.theme?.tokens?.text || (typeof getComputedStyle === 'function' ? getComputedStyle(document.documentElement).getPropertyValue('--text') : '')
  return toHex(raw || '#eceef0').slice(1).toLowerCase()
}
export const svgUrl = (item, bg = 'auto') => originalUrl(item.id, item.thumb_ver ?? 0, svgFgHex(bg))

// Previews come in steps of this many pixels, so a slightly resized window reuses them.
const STEP = 256
const MAX_PREVIEW = 8192
const JPEG_EXT = ['jpg', 'jpeg', 'jfif', 'jpe']
// Native non-JPEG web images (PNG/WebP/BMP) have no scaled decoder in Rust, so decoding and re-encoding them in Rust is slower than letting the web view decode directly up to this size.
const NATIVE_DIRECT_MAX = 4096

/**
 * The cheapest picture that is sharp at this many pixels on the long edge: the original when the
 * web view decodes it faster directly (native files without meaningful Rust downscaling, or
 * animations/drawings), otherwise a scaled preview. Never more than the display can show.
 */
export function imageUrlFor(item, needPx, rawMode = null, svgBg = 'auto') {
  const native = WEB_IMAGE.includes(item.ext)
  const raw = isRaw(item) ? rawMode || 'embedded' : null
  const long = Math.max(item.width || 0, item.height || 0)
  // the version makes a file that was turned or replaced load afresh
  const ver = item.thumb_ver ?? 0
  if (native && item.ext === 'svg') return originalUrl(item.id, ver, svgFgHex(svgBg))
  if (native && (isAnimated(item) || item.ext === 'ico' || item.ext === 'avif')) return originalUrl(item.id, ver)
  // size unknown yet: ask for what the screen needs
  const step = Math.min(MAX_PREVIEW, Math.ceil(needPx / STEP) * STEP)
  if (long) {
    if (native) {
      // JPEG DCT 1/2 scaling only kicks in at >= 2x; below that (or for non-huge PNG/WebP/BMP), direct decode avoids Rust decode+resize+re-encode
      const directMax = JPEG_EXT.includes(item.ext) ? step * 2 : Math.max(NATIVE_DIRECT_MAX, step * 2)
      if (long < directMax) return originalUrl(item.id, ver)
    } else if (step >= long) {
      return previewUrl(item.id, Math.min(MAX_PREVIEW, Math.ceil(long / STEP) * STEP), ver, raw)
    }
  }
  return previewUrl(item.id, step, ver, raw)
}

// a picture with a shorter long edge than this would only blur when it fills a window
const ENLARGE_MIN = 512
/** The picture's box when fitted into an area. SVG vectors always fill it, raster pictures only with `enlarge`, as in the viewer, and never the small ones. */
export function fitBox(item, areaW, areaH, natural = null, rotation = 0, enlarge = false) {
  const w = natural?.w || item?.width || 0
  const h = natural?.h || item?.height || 0
  if (!w || !h || !areaW || !areaH) return null
  const turned = rotation % 180 !== 0
  const fit = Math.min(areaW / (turned ? h : w), areaH / (turned ? w : h))
  const s = isSvg(item) || (enlarge && Math.max(w, h) >= ENLARGE_MIN) ? fit : Math.min(1, fit)
  return { w: Math.max(1, Math.round(w * s)), h: Math.max(1, Math.round(h * s)) }
}

/** What a box needs in device pixels on its long edge. */
export const neededPixels = (box, zoom = 1) => Math.ceil(Math.max(box.w, box.h) * (window.devicePixelRatio || 1) * Math.max(1, zoom))

export const fmtTime = (t, pad = false) => {
  if (!Number.isFinite(t) || t < 0) t = 0
  const two = (n) => String(n).padStart(2, '0')
  const h = Math.floor(t / 3600)
  const m = Math.floor((t % 3600) / 60)
  const s = Math.floor(t % 60)
  return h ? `${pad ? two(h) : h}:${two(m)}:${two(s)}` : `${pad ? two(m) : m}:${two(s)}`
}

export const YT_ORIGIN = 'https://www.youtube-nocookie.com'

export function preconnectYoutube() {
  if (document.head.querySelector(`link[rel="preconnect"][href="${YT_ORIGIN}"]`)) return
  const link = document.createElement('link')
  link.rel = 'preconnect'
  link.href = YT_ORIGIN
  link.crossOrigin = 'anonymous'
  document.head.appendChild(link)
}

/** The item's thumbnail, also while one is being remade (the old file stays until the new one replaces it), as for a missing file. */
// a thumbnail being made again (state 3) is still the one before it: the new one's address answers nothing until it is done, and a picture that failed once isn't tried again
export const thumbOf = (it, svgBg = 'auto') => (!it ? null : isDirectSvg(it) ? svgUrl(it, svgBg) : it.thumb_state === 1 ? thumbUrl(it.uid, it.thumb_ver) : it.thumb_state === 3 && it.thumb_ver > 0 ? thumbUrl(it.uid, it.thumb_ver - 1) : null)
