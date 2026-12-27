// What this device's player reads. The program that has a library sends a video or sound as it is where the player reads it, and converts the rest (src/core/media/player.rs).

// The program's name for each, the one shown, and what to ask the player.
const VIDEO = [
  ['h264', 'H.264', 'video/mp4; codecs="avc1.42E01E"'],
  ['h264-10', 'H.264 10-bit', 'video/mp4; codecs="avc1.6E0033"'],
  ['hevc', 'H.265', 'video/mp4; codecs="hvc1.1.6.L93.B0"'],
  ['hevc-10', 'H.265 10-bit', 'video/mp4; codecs="hvc1.2.4.L120.B0"'],
  ['av1', 'AV1', 'video/mp4; codecs="av01.0.04M.08"'],
  ['vp9', 'VP9', 'video/webm; codecs="vp09.00.10.08"'],
  ['vp8', 'VP8', 'video/webm; codecs="vp8"'],
  ['theora', 'Theora', 'video/ogg; codecs="theora"'],
  ['mkv', 'MKV', 'video/x-matroska; codecs="avc1.42E01E"'],
]
const SOUND = [
  ['aac', 'AAC', 'audio/mp4; codecs="mp4a.40.2"'],
  ['mp3', 'MP3', 'audio/mpeg'],
  ['opus', 'Opus', 'audio/ogg; codecs="opus"'],
  ['vorbis', 'Vorbis', 'audio/ogg; codecs="vorbis"'],
  ['flac', 'FLAC', 'audio/flac'],
  ['pcm', 'WAV', 'audio/wav'],
  ['ac3', 'AC-3', 'audio/mp4; codecs="ac-3"'],
  ['eac3', 'E-AC-3', 'audio/mp4; codecs="ec-3"'],
]

// a Mac's WebKit says it reads WebM's VP8 and VP9 and then plays nothing, on Intel Macs at least (WebKit bug 216652), so there they are converted
const CLAIMED_ONLY = navigator.userAgent.includes('Mac') && !/Chrome|Firefox/.test(navigator.userAgent) ? ['vp8', 'vp9'] : []

let found = null
/** What the player reads and what it doesn't: `{ plays: [[name, shown]], not: [[name, shown]] }`. */
export function playerCodecs() {
  if (found) return found
  const v = document.createElement('video')
  found = { plays: [], not: [] }
  for (const [name, shown, type] of [...VIDEO, ...SOUND]) (v.canPlayType(type) && !CLAIMED_ONLY.includes(name) ? found.plays : found.not).push([name, shown])
  return found
}
export const playerReads = () => playerCodecs().plays.map(([name]) => name)
