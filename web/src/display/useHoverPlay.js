// Hover playback shared by the grid and spectrum views: animated pictures, video/audio previews and Live Photos.
import { onBeforeUnmount, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { isAnimated, kindOf, preconnectYoutube } from '../formats/index.js'

// Detect when the pointer stops over an item (a few frames without motion) so moving across cards never flashes controls or starts media.
const STOP_MS = 60
const STILL_PX = 2

export function useHoverPlay({ text = false } = {}) {
  const hoverId = ref(null)
  let pendingId = null
  let pendingTimer = null
  let lastX = 0
  let lastY = 0
  function clearPending() {
    clearTimeout(pendingTimer)
    pendingTimer = null
    if (pendingId != null) {
      pendingId = null
      window.removeEventListener('pointermove', onPendingMove)
    }
  }
  function armPending() {
    clearTimeout(pendingTimer)
    pendingTimer = setTimeout(() => {
      const id = pendingId
      clearPending()
      if (id != null && !S.drag) hoverId.value = id
    }, STOP_MS)
  }
  function onPendingMove(e) {
    if (S.drag || e.altKey) return clearPending()
    if (Math.hypot(e.clientX - lastX, e.clientY - lastY) >= STILL_PX) {
      lastX = e.clientX
      lastY = e.clientY
      armPending()
    }
  }
  const stop = () => {
    clearPending()
    hoverId.value = null
  }
  const onHide = () => { if (document.hidden) stop() }
  watch(() => S.drag, (dragging) => { if (dragging) stop() })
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
  const hoverPlayable = (it) => !!it && !S.drag && S.ui.hoverPlay !== false && it.status === 'Ok' && (it.kind === 'video' || it.kind === 'audio' || !!it.motion || !!it.youtube) && hoverId.value === it.id
  function enter(e, it) {
    if (S.drag) return
    if (!it || it.status !== 'Ok' || e.altKey || !(isAnimated(it) || it.kind === 'video' || it.kind === 'audio' || it.motion || it.youtube || (text && kindOf(it) === 'text'))) return
    if (it.youtube && S.ui.hoverPlay !== false) preconnectYoutube()
    if (hoverId.value === it.id) return
    if (pendingId == null) window.addEventListener('pointermove', onPendingMove, { passive: true })
    pendingId = it.id
    lastX = e.clientX
    lastY = e.clientY
    armPending()
  }
  function leave(it) {
    if (!it) return
    if (pendingId === it.id) clearPending()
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
  return { hoverId, playing, hoverPlayable, enter, leave, hoverItem }
}
