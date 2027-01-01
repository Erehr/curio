// Hover playback shared by the grid and spectrum views: animated pictures, video/audio previews and Live Photos.
import { onBeforeUnmount, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { isAnimated, kindOf, preconnectYoutube } from '../formats/index.js'

// Brief dwell delay from entering a card so moving across items never flashes controls or starts media.
// YouTube embeds pre-warm earlier (still skipping fast sweeps) while staying hidden and muted until the dwell completes.
const DWELL_MS = 250
const YT_WARM_MS = 80

// by how much of itself a cover's shape differs from its file's, more than sizes rounded to whole pixels do
const OTHER_SHAPE = 0.02

/** Whether an item's card has the shape of a cover, in which what plays fits whole rather than filling it. */
export const coverShaped = (it) => it.width > 0 && it.height > 0 && it.aspect > 0 && Math.abs(it.width / it.height / it.aspect - 1) > OTHER_SHAPE

export function useHoverPlay({ text = false } = {}) {
  const hoverId = ref(null)
  const warmId = ref(null)
  let pendingId = null
  let pendingTimer = null
  let warmTimer = null
  function clearPending() {
    clearTimeout(pendingTimer)
    clearTimeout(warmTimer)
    pendingTimer = null
    warmTimer = null
    pendingId = null
  }
  const stop = () => {
    clearPending()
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
    clearPending()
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
    if (hoverId.value === it.id || pendingId === it.id) return
    clearPending()
    warmId.value = null
    pendingId = it.id
    if (it.youtube && S.ui.hoverPlay !== false) {
      warmTimer = setTimeout(() => {
        warmTimer = null
        if (pendingId === it.id && !S.drag) warmId.value = it.id
      }, YT_WARM_MS)
    }
    pendingTimer = setTimeout(() => {
      const id = pendingId
      clearPending()
      if (id != null && !S.drag) {
        warmId.value = null
        hoverId.value = id
      }
    }, DWELL_MS)
  }
  function leave(it) {
    if (!it) return
    if (pendingId === it.id) clearPending()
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
  return { hoverId, playing, hoverPlayable, hoverMounted, enter, leave, stop, hoverItem }
}
