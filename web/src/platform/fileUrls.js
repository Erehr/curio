// The addresses the window loads a library's files from, through Curio's thumb protocol: thumbnails, originals, sized previews, media for the player, and text.
import { remote, remoteMedia } from './webBridge.js'
// Windows' web view reaches a custom protocol as http://<name>.localhost
const isWin = navigator.userAgent.includes('Windows')
const BASE = remote ? remoteMedia : isWin ? 'http://thumb.localhost' : 'thumb://localhost'

export const thumbUrl = (uid, ver) => `${BASE}/t/${uid}/${ver}`
export const originalUrl = (id, ver, fg = null) => {
  const q = []
  if (ver != null) q.push(`v=${ver}`)
  if (fg) q.push(`fg=${fg}`)
  return `${BASE}/f/${id}${q.length ? '?' + q.join('&') : ''}`
}
/** The item's own file, sent to be saved. */
export const downloadUrl = (id) => `${BASE}/o/${id}`
export const previewUrl = (id, size, ver, raw = null) => {
  const q = []
  if (ver != null) q.push(`v=${ver}`)
  if (raw) q.push(`raw=${raw}`)
  return `${BASE}/p/${id}/${size}${q.length ? '?' + q.join('&') : ''}`
}
// Linux's web view can't play media from the custom scheme, so the program offers a local address
let mediaBase = null
export const setMediaBase = (base) => (mediaBase = base || null)
export const playUrl = (id) => `${mediaBase || BASE}/v/${id}`
export const playCompatUrl = (id) => `${mediaBase || BASE}/v/${id}/compat`
export const textUrl = (id) => `${BASE}/x/${id}`
export const waveUrl = (id) => `${BASE}/w/${id}`
const encodePath = (s) => String(s).split('/').map(encodeURIComponent).join('/')
export const archiveEntryUrl = (id, name, size = 0, ver = 0) => `${BASE}/a/${id}/${size || 0}/${encodePath(name)}${ver ? '?v=' + ver : ''}`
export const modelFileUrl = (id, ver = 0) => `${BASE}/m/${id}/_${ver != null ? '?v=' + ver : ''}`
