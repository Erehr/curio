// Plays a video while the program still converts it for this device's player: the pieces that are there are fetched and given to the player one after another (src/core/media/live.rs).
import { convertingUrl, playCompatUrl, playUrl } from '../platform/fileUrls.js'

// an iPhone has the second alone
const Source = window.MediaSource || window.ManagedMediaSource
const CODECS = { h264: 'avc1.640033', 'h264-10': 'avc1.6E0033', hevc: 'hvc1.1.6.L153.B0', 'hevc-10': 'hvc1.2.4.L153.B0', av1: 'av01.0.12M.10', vp9: 'vp09.00.51.08' }
const typeOf = ({ video, sound }) => `video/mp4; codecs="${CODECS[video]}${sound ? ',mp4a.40.2' : ''}"`

// the player has this many seconds before more are fetched
const AHEAD_S = 30
// and keeps this many it has shown when it has no room for more
const BEHIND_S = 5
// a video may show its first frame a little after its start
const LATE_S = 0.5
// where a jump finds nothing to show, the next frames may be this far
const GAP_S = 15
const LOOK_MS = 1000
// the program ends what nobody asks about, and says so when the file is there
const STILL_MS = 5000
// a pointer that moves along a video asks for places faster than they can be made
const SETTLE_MS = 150

const pause = (ms) => new Promise((ok) => setTimeout(ok, ms))

/** What is there from `at` seconds on, said in JSON before the pieces themselves; `plain` where the usual address plays by itself, as with an earlier version on the other computer, and `failed` where the video can't be converted. */
async function ask(id, compat, at, signal, still = false) {
  const r = await fetch(convertingUrl(id, compat, at, still), { signal, cache: 'no-store' })
  if (!r.ok) return { plain: true }
  const all = await r.arrayBuffer()
  const said = new DataView(all).getUint32(0, true)
  return { ...JSON.parse(new TextDecoder().decode(new Uint8Array(all, 4, said))), pieces: new Uint8Array(all, 4 + said) }
}

/**
 * The address to play video `id` from, `at` seconds in: its file's, or one that is fed while the program converts it; none where that fails. `whole` says which, and `stop` ends the feeding.
 * `media` gives the element that plays it, `made` is called once the file is there too, and `lost` with the time where only that plays on.
 */
export async function openVideo(id, { at = 0, compat = false, glance = false, media, made, lost }) {
  const usual = { url: compat ? playCompatUrl(id) : playUrl(id, glance), whole: true, stop() {} }
  if (!Source) return usual
  let first
  do first = await ask(id, compat, at).catch(() => ({ plain: true }))
  while (!first.plain && !first.failed && !first.duration)
  if (first.failed) return { url: null, whole: false, stop() {} }
  return first.plain || !Source.isTypeSupported(typeOf(first)) ? usual : feed(id, compat, at, first, media, made, lost)
}

function feed(id, compat, at, first, media, made, lost) {
  const source = new Source()
  const url = URL.createObjectURL(source)
  let over = false
  let look = () => {}
  let asking = null
  // what the player was given, as [from, to]
  let given = []
  const reach = (t) => given.find(([from, to]) => from - LATE_S <= t && t < to)?.[1]
  const changed = () => new Promise((ok) => {
    look = ok
    setTimeout(ok, LOOK_MS)
  })
  const passed = () => look()
  function moved() {
    if (reach(media().currentTime) == null) asking?.abort()
    look()
  }
  const update = (buffer, work) => new Promise((ok, no) => {
    buffer.addEventListener('updateend', ok, { once: true })
    buffer.addEventListener('error', no, { once: true })
    work()
  })
  async function give(buffer, m, { from, to, pieces }) {
    while (!over) {
      try {
        await update(buffer, () => buffer.appendBuffer(pieces))
        given.push([from, to])
        given.sort((a, b) => a[0] - b[0])
        given = given.reduce((all, [f, t]) => (all.length && f <= all.at(-1)[1] + 0.01 ? (all.at(-1)[1] = Math.max(all.at(-1)[1], t), all) : [...all, [f, t]]), [])
        return
      } catch (e) {
        if (e.name !== 'QuotaExceededError') throw e
        const seen = m.currentTime - BEHIND_S
        if (seen > 0) {
          await update(buffer, () => buffer.remove(0, seen))
          given = given.map(([f, t]) => [Math.max(f, seen), t]).filter(([f, t]) => f < t)
        }
        await changed()
        // it was sought elsewhere meanwhile
        if (reach(m.currentTime) == null) return
      }
    }
  }
  async function run() {
    const m = media()
    m.addEventListener('seeking', moved)
    m.addEventListener('timeupdate', passed)
    const buffer = source.addSourceBuffer(typeOf(first))
    source.duration = first.duration
    let [got, last, told, asked, missed] = [first, Infinity, false, performance.now(), 0]
    while (!over) {
      if (got.done && !told) {
        told = true
        made?.()
      }
      if (got.pieces?.length) await give(buffer, m, got)
      if (got.end) last = got.to
      if (over) return
      const here = m.readyState ? m.currentTime : at
      const shown = Array.from({ length: m.buffered.length }, (_, i) => [m.buffered.start(i), m.buffered.end(i)])
      let to = reach(here)
      const has = shown.some(([f, t]) => f - LATE_S <= here && here < t + LATE_S)
      if (has) missed = 0
      if (to != null && m.readyState && !has) {
        const next = shown.find(([f]) => f > here && f < here + GAP_S)
        // nothing shows here, or the player let go of what it was given
        if (next) m.currentTime = next[0]
        given = given.filter(([f, t]) => !(f - LATE_S <= here && here < t))
        to = undefined
        missed++
      } else if (to != null && m.readyState === 1) {
        const [f] = shown.find(([f, t]) => f > here && f - LATE_S <= here && here < t) ?? []
        if (f != null) m.currentTime = f
      }
      if (to >= last - 0.01 && source.readyState === 'open') source.endOfStream()
      got = {}
      if (to >= last - 0.01 || to - here > AHEAD_S) {
        await changed()
        if (performance.now() - asked < STILL_MS) continue
        asked = performance.now()
        got = await ask(id, compat, here, undefined, true).catch(() => ({}))
        if (got.plain) got = { done: true }
        continue
      }
      if (to == null && m.readyState) {
        await pause(SETTLE_MS * (1 + missed))
        if (m.currentTime !== here) continue
      }
      asking = new AbortController()
      asked = performance.now()
      got = await ask(id, compat, to ?? here, asking.signal).catch((e) => (e.name === 'AbortError' ? {} : pause(LOOK_MS).then(() => ({}))))
      if ((got.plain || got.failed) && !over) return lost?.(here)
    }
  }
  source.addEventListener('sourceopen', () => {
    URL.revokeObjectURL(url)
    // what the player can't take it tells itself
    run().catch(() => {}).finally(() => {
      media()?.removeEventListener('seeking', moved)
      media()?.removeEventListener('timeupdate', passed)
    })
  }, { once: true })
  return {
    url,
    whole: false,
    stop() {
      over = true
      asking?.abort()
      look()
    },
  }
}
