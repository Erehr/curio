// What belongs to the video or song open right now: its element, the part being repeated, subtitles.
import { reactive } from 'vue'
import { S } from '../app/state.js'
import { saveUi } from '../app/preferences.js'
import { toast } from '../app/notify.js'
import { viewerFile } from '../viewer/session.js'
import { call, errorText } from '../platform/ipc.js'
import { frameOp } from './mediaEngine.js'
import { language as currentLanguage, t } from '../shared/i18n.js'
import { cueOf, languageName, readSubtitles, toVtt } from './subtitles.js'

export const P = reactive({
  el: null,
  loopIn: 0,
  loopOut: 1,
  subtitles: [],
  subtitle: null,
  // the last one ended and the next is to play, whatever Settings say about starting videos
  goOn: false,
})

/** The video or song in the viewer. */
export const openMedia = () => document.querySelector('.viewer video, .viewer audio')

export function resetPlayer() {
  P.loopIn = 0
  P.loopOut = 1
  for (const s of P.subtitles) URL.revokeObjectURL(s.url)
  P.subtitles = []
  P.subtitle = null
}

/** The speeds on offer. */
export const VIDEO_SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 5]
export const AUDIO_SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 2]

/** How loud every video and song plays, 0 to 1; muted at 0. */
export function setVolume(v) {
  S.ui.playerVolume = Math.max(0, Math.min(1, v))
  S.ui.playerMuted = S.ui.playerVolume === 0
  saveUi()
}
/** Louder or quieter by `d`; from silence when muted, where quieter changes nothing. */
export function stepVolume(d) {
  if (!S.ui.playerMuted) setVolume((S.ui.playerVolume ?? 1) + d)
  else if (d > 0) setVolume(d)
}

export const VOLUME_STEP = 0.1
// a skip is a tenth of a short clip, else a few seconds
const SKIP_SHARE = 0.1
const SKIP_MAX_SECONDS = 5
/** How far one skip goes in a video or song this long. */
export const skipSeconds = (total) => Math.min((total || 0) * SKIP_SHARE, SKIP_MAX_SECONDS)

function addTrack(name, text) {
  P.subtitles.push({ name, url: URL.createObjectURL(new Blob([toVtt(text)], { type: 'text/vtt' })) })
  P.subtitle = name
}

// a track that doesn't say its language
const ANY = '*'

/** A track inside the video: empty at first, filled as it plays. */
function addInside(track, n) {
  const language = track.language ? languageName(track.language, currentLanguage()) : ''
  let name = [language, track.title !== language && track.title].filter(Boolean).join(' - ') || t('formats.player.subtitleTrack', { n })
  if (track.forced && !/forced|sign/i.test(track.title || '')) name = t('formats.player.forced', { name })
  if (P.subtitles.some((s) => s.name === name)) name = `${name} (${n})`
  P.subtitles.push({ name, url: URL.createObjectURL(new Blob(['WEBVTT\n\n'], { type: 'text/vtt' })), stream: track.stream, codec: track.codec, language: track.language || ANY, forced: track.forced, parts: [], known: new Set(), busy: false })
}
/** What lies next to the video under its name shows by itself; a track inside it only once one in its language was chosen. */
export async function loadSubtitleTracks(id) {
  const tracks = await call('subtitle_tracks', { id }).catch(() => [])
  if (viewerFile() !== id || P.subtitles.length) return
  const beside = tracks.filter((x) => x.text != null)
  for (const x of beside) addTrack(x.name, x.text)
  tracks.filter((x) => x.stream != null).forEach((x, i) => addInside(x, i + 1))
  const wanted = P.subtitles.filter((s) => s.stream != null && s.language === S.ui.playerSubtitles)
  // the first one found is the one on show
  P.subtitle = beside[0]?.name || (wanted.find((s) => !s.forced) || wanted[0])?.name || null
}

/** Chosen in the menu; a track's language is remembered for the next video. */
export function pickSubtitle(name) {
  const s = P.subtitles.find((x) => x.name === name)
  if (!s || s.stream != null) {
    S.ui.playerSubtitles = s?.language || ''
    saveUi()
  }
  showSubtitle(name)
}

// how long before the lines run out the next ones are read
const AHEAD = 60
const LOAD_MS = 2000

/** The video's own track by that name, once it is ready for lines. */
async function readyTrack(name) {
  const el = [...(P.el?.querySelectorAll('track') || [])].find((x) => x.label === name)
  if (el && el.readyState < 2) {
    await new Promise((done) => {
      el.addEventListener('load', done, { once: true })
      setTimeout(done, LOAD_MS)
    })
  }
  return el?.track
}

/** Reads the lines around the moment shown, for a track inside the video. */
export async function fillSubtitle() {
  const s = P.subtitles.find((x) => x.name === P.subtitle)
  if (s?.stream == null || s.busy || !P.el) return
  const now = P.el.currentTime
  const part = s.parts.find((p) => now >= p.from && now < p.to)
  if (part && part.to - now > AHEAD) return
  s.busy = true
  try {
    const got = await call('subtitle_part', { id: viewerFile(), stream: s.stream, codec: s.codec, from: part?.to ?? now })
    const track = await readyTrack(s.name)
    if (!track || !P.subtitles.includes(s)) return
    for (const line of readSubtitles(got.text)) {
      const key = `${line.start} ${line.end} ${line.text}`
      if (s.known.has(key)) continue
      s.known.add(key)
      track.addCue(cueOf(line))
    }
    const to = got.to ?? Infinity
    if (part) part.to = Math.max(part.to, to)
    else s.parts.push({ from: got.from, to })
  } catch (e) {
    // not asked for again, or each moment would bring another notice
    s.parts.push({ from: 0, to: Infinity })
    toast(errorText(e), 'error')
  } finally {
    s.busy = false
  }
}

export async function loadSubtitles() {
  const id = viewerFile()
  const picked = await call('pick', { kind: 'subtitles' })
  if (!picked?.length || id == null) return
  try {
    const track = await call('subtitle_load', { id, path: picked[0] })
    if (viewerFile() !== id) return
    const old = P.subtitles.findIndex((x) => x.name === track.name)
    if (old >= 0) {
      URL.revokeObjectURL(P.subtitles[old].url)
      P.subtitles.splice(old, 1)
    }
    addTrack(track.name, track.text)
    if (track.readOnly) toast(track.why ? t('formats.subtitles.notSavedWhy', { why: track.why }) : t('formats.subtitles.readOnly'))
    else if (!track.saved) toast(t('formats.subtitles.taken'))
  } catch (e) {
    toast(errorText(e), 'error')
  }
}

/** Show one subtitle track, or none. */
export function showSubtitle(name) {
  P.subtitle = name
  const tracks = P.el?.textTracks
  if (!tracks) return
  for (const t of tracks) t.mode = t.label === name ? 'showing' : 'disabled'
  fillSubtitle()
}

const COPIED_TOAST_MS = 1000
function frame(op) {
  const id = viewerFile()
  if (id == null || !P.el) return Promise.resolve()
  return frameOp(id, P.el.currentTime, op).then((m) => toast(m, 'info', op === 'copy' ? COPIED_TOAST_MS : undefined)).catch((e) => toast(errorText(e), 'error'))
}
export const setFrameAsThumbnail = () => frame('thumb')
export const copyFrame = () => frame('copy')
export const saveFrame = () => frame('save')
