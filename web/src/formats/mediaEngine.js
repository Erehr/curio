// FFmpeg, or on a phone Android, reads video and sound on the program's side; this file tells it what the window's player reads, and fetches what it measured.
import { call } from '../platform/ipc.js'
import { waveUrl } from '../platform/fileUrls.js'
import { playerReads } from '../platform/player.js'
import { remote } from '../platform/webBridge.js'
import { t } from '../shared/i18n.js'

// for what the program fetches ahead; a file that is opened says it in its address (`playUrl`)
export const reportCodecs = () => call('media_codecs_found', { plays: playerReads() }).catch(() => {})

/** What to tell of a file the player gave up on. Only a file of this computer opens in another program from here, and Linux plays through the system's GStreamer, whose codecs come in optional packages. */
export function cantPlay(ext) {
  if (remote) return t('formats.video.cantPlayRemote', { ext })
  return navigator.userAgent.includes('Linux') ? t('formats.video.cantPlayLinux', { ext }) : t('formats.video.cantPlay', { ext })
}

/** A sound's loudness peaks, measured once and then kept. */
export async function loadWave(id) {
  const r = await fetch(waveUrl(id)).catch(() => null)
  return r?.ok ? new Uint8Array(await r.arrayBuffer()) : new Uint8Array(0)
}

/** Copy, save or use a frame, taken from the file. */
export const frameOp = (id, time, op) => call('video_frame_op', { id, time, op })
