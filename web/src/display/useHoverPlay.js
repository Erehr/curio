// Hover playback shared by the grid and spectrum views: animated pictures, video/audio previews and Live Photos.
import { onBeforeUnmount, ref, watch } from 'vue'
import { S } from '../app/state.js'
import { isAnimated, kindOf } from '../formats/index.js'

export function useHoverPlay({ text = false } = {}) {
  const hoverId = ref(null)
  const stop = () => { hoverId.value = null }
  const onHide = () => { if (document.hidden) stop() }
  watch(() => S.drag, (dragging) => { if (dragging) stop() })
  window.addEventListener('blur', stop)
  document.addEventListener('visibilitychange', onHide)
  document.documentElement.addEventListener('mouseleave', stop)
  onBeforeUnmount(() => {
    window.removeEventListener('blur', stop)
    document.removeEventListener('visibilitychange', onHide)
    document.documentElement.removeEventListener('mouseleave', stop)
  })
  const playing = (it) => isAnimated(it) && it.status === 'Ok' && (S.ui.gifAlways || hoverId.value === it.id)
  const hoverPlayable = (it) => !!it && !S.drag && S.ui.hoverPlay !== false && it.status === 'Ok' && (it.kind === 'video' || it.kind === 'audio' || !!it.motion) && hoverId.value === it.id
  function enter(e, it) {
    if (S.drag) return
    if (it && it.status === 'Ok' && !e.altKey && (isAnimated(it) || it.kind === 'video' || it.kind === 'audio' || it.motion || (text && kindOf(it) === 'text'))) hoverId.value = it.id
  }
  function leave(it) {
    if (it && hoverId.value === it.id) hoverId.value = null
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
