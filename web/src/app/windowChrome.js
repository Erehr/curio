// The window's own controls that no feature owns.
import { getCurrentWindow, setFullscreen } from '../platform/windowFrame.js'
import { S } from './state.js'

/** Keep this window above the others, or stop. */
export async function toggleOnTop() {
  S.onTop = !S.onTop
  await getCurrentWindow().setAlwaysOnTop(S.onTop).catch(() => (S.onTop = false))
}

/** The window over the whole screen, without the bars of the browser or the phone, or back. */
export async function toggleWholeScreen() {
  const on = !S.wholeScreen
  await setFullscreen(on).then(() => (S.wholeScreen = on)).catch(() => {})
}
