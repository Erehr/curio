// The addresses the window loads a library's files from, through Curio's thumb protocol: thumbnails, originals, sized previews, media for the player, and text.
import { playerReads } from './player.js'
import { remote, remoteMedia } from './webBridge.js'
// Windows' web view reaches a custom protocol as http://<name>.localhost
const isWin = navigator.userAgent.includes('Windows')
const BASE = remote ? remoteMedia : isWin ? 'http://thumb.localhost' : 'thumb://localhost'

export const thumbUrl = (uid, ver) => `${BASE}/t/${uid}/${ver}`
// Every library numbers its items from 1, so an address by id also says which opening of a library it is for: a picture the web view keeps isn't taken for another library's.
let opened = ''
export const setOpened = (id) => (opened = String(id || ''))
/** Which opening the page shows. */
export const openedNow = () => opened
const query = (parts) => {
  const q = Object.entries({ ...parts, o: opened }).filter(([, v]) => v != null && v !== '')
  return q.length ? `?${q.map(([k, v]) => `${k}=${v}`).join('&')}` : ''
}
export const originalUrl = (id, ver, fg = null) => `${BASE}/f/${id}${query({ v: ver, fg })}`
export const previewUrl = (id, size, ver, raw = null) => `${BASE}/p/${id}/${size}${query({ v: ver, raw })}`
// Linux's web view can't play media from the custom scheme, so the program offers a local address
let mediaBase = null
export const setMediaBase = (base) => (mediaBase = base || null)
/** `glance`: it only plays under the pointer, so this device doesn't keep the whole file (src/core/remote/opened.rs). */
export const playUrl = (id, glance = false) => `${mediaBase || BASE}/v/${id}${query({ plays: playerReads(), glance: glance && remote ? 1 : null })}`
export const playCompatUrl = (id) => `${mediaBase || BASE}/v/${id}/compat${query()}`
/** What there is, from `at` seconds on, of the copy the program makes of a video for the player (src/core/media/live.rs); `still` asks only how it goes. */
export const convertingUrl = (id, compat, at, still) => `${BASE}/v/${id}${compat ? '/compat' : ''}/from/${at}${query({ plays: playerReads(), still: still ? 1 : null })}`
/** The times a video can be shown from without reading what is before them. */
export const keyframesUrl = (id) => `${mediaBase || BASE}/v/${id}/keys${query({ plays: playerReads() })}`
/** A text file, or with `start` what a thumbnail of it reads. */
export const textUrl = (id, ver, start = false) => `${BASE}/x/${id}${start ? '/thumb' : ''}${query({ v: ver })}`
export const waveUrl = (id) => `${BASE}/w/${id}${query()}`
/** Whether the copy of a library on this device, which answers while its computer is away, has what the viewer for an item's kind reads. */
export async function fileIsHere(kind, { id, thumb_ver: ver }) {
  const url = kind === 'video' || kind === 'audio' ? playUrl(id) : kind === 'text' ? textUrl(id) : kind === 'model' ? modelFileUrl(id, ver ?? 0) : originalUrl(id, ver ?? 0)
  return fetch(url, { method: 'HEAD' }).then((r) => r.status !== 404, () => true)
}
const encodePath = (s) => String(s).split('/').map(encodeURIComponent).join('/')
export const archiveEntryUrl = (id, name, size = 0, ver = 0) => `${BASE}/a/${id}/${size || 0}/${encodePath(name)}${query({ v: ver })}`
/** A file beside a model's, at `url`. */
export const besideModelUrl = (url) => (url.includes('?') ? url : url + query())
export const modelFileUrl = (id, ver = 0) => `${BASE}/m/${id}/_${query({ v: ver })}`
