// Hover playback shared by the grid and spectrum views: animated pictures, video/audio previews and Live Photos.
import { onBeforeUnmount, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { isAnimated, kindOf, preconnectYoutube } from '../formats/index.js'

// A card plays once the pointer has rested on it this long and until its clip shows, so moving across items never flashes controls or starts media.
// YouTube embeds load soon after the pointer enters, moving or not (still skipping fast sweeps), and stay hidden and muted until then.
const REST_MS = 250
// less than this is a hand that isn't quite still
const STILL_PX = 3
const YT_WARM_MS = 80

// by how much of itself a cover's shape differs from its file's, more than sizes rounded to whole pixels do
const OTHER_SHAPE = 0.02

/** Whether an item's card has the shape of a cover, in which what plays fits whole rather than filling it. */
export const coverShaped = (it) => it.width > 0 && it.height > 0 && it.aspect > 0 && Math.abs(it.width / it.height / it.aspect - 1) > OTHER_SHAPE

export function useHoverPlay({ text = false } = {}) {
  const hoverId = ref(null)
  const warmId = ref(null)
  // the item under the pointer that has yet to start
  let waiting = null
  let restTimer = null
  let warmTimer = null
  let restX = 0
  let restY = 0
  function clearWaiting() {
    window.removeEventListener('pointermove', moved)
    clearTimeout(restTimer)
    clearTimeout(warmTimer)
    waiting = null
  }
  function rest(e) {
    restX = e.clientX
    restY = e.clientY
    clearTimeout(restTimer)
    restTimer = setTimeout(() => {
      if (S.drag) return clearWaiting()
      clearTimeout(warmTimer)
      warmId.value = null
      hoverId.value = waiting.id
      // what has no player shows at once
      if (!canHoverPlay(waiting)) clearWaiting()
    }, REST_MS)
  }
  // the wait starts over wherever the pointer moves on, also while the clip loads
  function moved(e) {
    if (Math.hypot(e.clientX - restX, e.clientY - restY) < STILL_PX) return
    if (hoverId.value === waiting.id) {
      if (waiting.youtube) warmId.value = waiting.id
      hoverId.value = null
    }
    rest(e)
  }
  /** The player shows its clip, which goes on however the pointer moves over the card. */
  const started = () => {
    if (waiting && hoverId.value === waiting.id) clearWaiting()
  }
  const stop = () => {
    clearWaiting()
    warmId.value = null
    hoverId.value = null
  }
  const onHide = () => { if (document.hidden) stop() }
  // what plays goes on behind the viewer, with nothing there to stop it
  watch(() => !!S.drag || !!S.viewer, (busy) => busy && stop())
  window.addEventListener('blur', stop)
  document.addEventListener('visibilitychange', onHide)
  document.documentElement.addEventListener('mouseleave', stop)
  onBeforeUnmount(() => {
    clearWaiting()
    window.removeEventListener('blur', stop)
    document.removeEventListener('visibilitychange', onHide)
    document.documentElement.removeEventListener('mouseleave', stop)
  })
  const playing = (it) => isAnimated(it) && it.status === 'Ok' && (S.ui.gifAlways || hoverId.value === it.id)
  const canHoverPlay = (it) => !!it && !S.drag && S.ui.hoverPlay !== false && it.status === 'Ok' && (it.kind === 'video' || it.kind === 'audio' || !!it.motion || !!it.youtube)
  const hoverPlayable = (it) => canHoverPlay(it) && hoverId.value === it.id
  const hoverMounted = (it) => canHoverPlay(it) && (hoverId.value === it.id || (!!it.youtube && warmId.value === it.id))
  function enter(e, it) {
    if (S.drag) return
    if (!it || it.status !== 'Ok' || e.altKey || !(isAnimated(it) || it.kind === 'video' || it.kind === 'audio' || it.motion || it.youtube || (text && kindOf(it) === 'text'))) return
    if (it.youtube && S.ui.hoverPlay !== false) preconnectYoutube()
    if (hoverId.value === it.id || waiting?.id === it.id) return
    clearWaiting()
    warmId.value = null
    waiting = it
    if (it.youtube && S.ui.hoverPlay !== false) {
      warmTimer = setTimeout(() => {
        if (!S.drag) warmId.value = it.id
      }, YT_WARM_MS)
    }
    rest(e)
    window.addEventListener('pointermove', moved, { passive: true })
  }
  function leave(it) {
    if (!it) return
    if (waiting?.id === it.id) clearWaiting()
    if (warmId.value === it.id) warmId.value = null
    if (hoverId.value === it.id) hoverId.value = null
  }
  // a Live Photo plays its clip; one object per clip, so the player isn't started again on every render
  const clips = new Map()
  function hoverItem(it) {
    if (!it.motion) return it
    let c = clips.get(it.motion)
    if (!c || c.of !== it) {
      if (clips.size > 300) clips.clear()
      clips.set(it.motion, (c = { ...it, id: it.motion, kind: 'video', of: it }))
    }
    return c
  }
  return { hoverId, playing, hoverPlayable, hoverMounted, started, enter, leave, stop, hoverItem }
}
